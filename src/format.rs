use crate::{Error, QuoteScope, editable_ranges, parser, prose_ranges, quote_ranges_in_prose};
use pulldown_cmark::Event;
use regex::{Captures, Regex};
use std::{borrow::Cow, sync::LazyLock};

pub(crate) const MAX_FORMAT_BYTES: usize = 2 * 1024 * 1024;

static WORDING: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(設定の確認|確認|点検|修正|作成|保存|記録|テスト|再試行)を行(いました|います)")
        .expect("constant wording pattern")
});
static VERSION: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(
        r"((?:アプリ|ソフトウェア|CLI|API|SDK|パッケージ|サービス|製品|仕様|ライブラリ)の)[ \t]*([0-9]+\.[0-9]+\.[0-9]+)版",
    )
    .expect("constant version pattern")
});
static LITERAL: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r#"(?i)(?:[a-z][a-z0-9+.-]*://|[/\\])[^\s<>"'、。！？「」『』]+"#)
        .expect("constant literal pattern")
});
static HTML_TAG: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r#"(?is)^<(/?)(code|pre|kbd|samp|q|cite)(?:\s+(?:[^<>"']|"[^"]*"|'[^']*')*)?\s*>$"#)
        .expect("constant protected HTML tag pattern")
});
static CONFIG_LINE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r#"^[ \t]*(?:-[ \t]+)?(?:[\p{L}_][\p{L}\p{N}_.-]*|"(?:[^"\\]|\\.)+"|'(?:[^']|'')+')[ \t]*(?:=[ \t]*\S|:[ \t]+\S|:[ \t]*$)"#)
        .expect("constant configuration pattern")
});
static DIFF_BEGIN: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?m)^(?:diff --git [^\r\n]+|--- [^\r\n]+\r?\n\+\+\+ [^\r\n]+)(?:\r?$)")
        .expect("constant diff header pattern")
});

fn delimited_records(text: &str, delimiter: char) -> bool {
    let mut columns = None;
    let mut records = 0;
    let mut separators = 0;
    let mut has_content = false;
    let mut quoted = false;
    for ch in text.chars().chain(std::iter::once('\n')) {
        match ch {
            '"' => {
                quoted = !quoted;
                has_content = true;
            }
            '\n' if !quoted && has_content => {
                if separators == 0 || *columns.get_or_insert(separators) != separators {
                    return false;
                }
                records += 1;
                separators = 0;
                has_content = false;
            }
            ch if ch == delimiter && !quoted => {
                separators += 1;
                has_content = true;
            }
            ch if !ch.is_whitespace() => has_content = true,
            _ => {}
        }
    }
    !quoted
        && (records >= 2
            || (records == 1
                && text.split_once(delimiter).is_some_and(|(first, _)| {
                    let first = first.trim().trim_matches('"');
                    !first.is_empty() && first.bytes().all(|byte| byte.is_ascii_digit())
                })))
}

pub(super) fn html_literals(text: &str) -> Vec<std::ops::Range<usize>> {
    let mut ranges = Vec::new();
    let mut open: Vec<(&str, usize)> = Vec::new();
    let prefix = if text.starts_with('\u{feff}') {
        '\u{feff}'.len_utf8()
    } else {
        0
    };
    for (event, range) in parser(text).into_offset_iter() {
        if !matches!(event, Event::InlineHtml(_)) {
            continue;
        }
        let range = range.start + prefix..range.end + prefix;
        let Some(captures) = HTML_TAG.captures(&text[range.clone()]) else {
            continue;
        };
        let tag = captures.get(2).unwrap().as_str();
        if &captures[1] == "/" {
            if let Some((opening, start)) = open.last()
                && tag.eq_ignore_ascii_case(opening)
            {
                let start = *start;
                open.pop();
                if open.is_empty() {
                    ranges.push(start..range.end);
                }
            }
        } else {
            open.push((tag, range.start));
        }
    }
    if let Some((_, start)) = open.first() {
        ranges.push(*start..text.len());
    }
    ranges
}

fn is_yaml_marker(line: &str) -> bool {
    matches!(line, "---" | "..." | "%YAML 1.1" | "%YAML 1.2")
        || ["---", "...", "%YAML 1.1", "%YAML 1.2"]
            .iter()
            .any(|marker| {
                line.strip_prefix(marker).is_some_and(|tail| {
                    tail.starts_with([' ', '\t']) && tail.trim_start().starts_with('#')
                })
            })
}

fn structured(text: &str) -> bool {
    let records = text.lines().map(str::trim).filter(|line| !line.is_empty());
    if text.starts_with(['{', '[', '"'])
        && (serde_json::from_str::<serde::de::IgnoredAny>(text).is_ok()
            || records.clone().all(|line| {
                line.starts_with(['{', '['])
                    && serde_json::from_str::<serde::de::IgnoredAny>(line).is_ok()
            }))
    {
        return true;
    }
    let mut config = text.lines().filter(|line| {
        let line = line.trim();
        !line.is_empty() && !line.starts_with('#') && !is_yaml_marker(line)
    });
    if config
        .next()
        .is_some_and(|first| CONFIG_LINE.is_match(first))
        && config.all(|line| CONFIG_LINE.is_match(line) || line.starts_with([' ', '\t']))
    {
        return true;
    }
    [',', '\t']
        .into_iter()
        .any(|delimiter| delimited_records(text, delimiter))
}

/// Apply the wording rules to prose before display or delivery. Copy every byte
/// outside a replacement, including Markdown markup and line endings.
pub fn format_prose(text: &str) -> Result<Cow<'_, str>, Error> {
    if text.len() > MAX_FORMAT_BYTES {
        return Err(Error("補正する文章はUTF-8で2MiBまでです。"));
    }
    let content = text.trim_start_matches(['\u{feff}', ' ', '\t', '\r', '\n']);
    if structured(content) {
        return Ok(Cow::Borrowed(text));
    }
    let (prose, _, _, _) = prose_ranges(text);
    let mut protected = quote_ranges_in_prose(text, &prose, true, QuoteScope::Document);
    protected.extend(LITERAL.find_iter(text).map(|item| item.range()));
    protected.extend(html_literals(text));
    if let Some(diff) = DIFF_BEGIN.find_iter(text).find(|diff| {
        let index = prose.partition_point(|part| part.end <= diff.start());
        prose
            .get(index)
            .is_some_and(|part| part.start <= diff.start())
    }) {
        protected.push(diff.start()..text.len());
    }
    let mut rewritten = String::new();
    let mut copied = 0;
    for range in editable_ranges(prose, &mut protected) {
        let part = &text[range.clone()];
        let wording = WORDING.replace_all(part, |captures: &Captures<'_>| {
            let matched = captures.get(0).expect("full match");
            let action = &captures[1];
            let ending = if &captures[2] == "いました" {
                "しました"
            } else {
                "します"
            };
            let before_match = &text[..range.start + matched.start()];
            let raw_prefix = before_match
                .strip_prefix('\u{feff}')
                .unwrap_or(before_match)
                .trim_end_matches(['*', '_', '~'])
                .trim_end_matches([' ', '\t']);
            let prefix = raw_prefix.trim_end();
            if action == "設定の確認" {
                // Change the object marker only at the start of a sentence or paragraph.
                return if prefix.ends_with(['。', '！', '？'])
                    || prefix.is_empty()
                    || raw_prefix.ends_with("\n\n")
                    || raw_prefix.ends_with("\r\n\r\n")
                {
                    format!("設定を確認{ending}")
                } else {
                    matched.as_str().to_owned()
                };
            }
            let clause_end = prefix.trim_end_matches(['、', ',']).trim_end();
            if ["の", "と", "や", "および", "及び", "または", "並びに"]
                .iter()
                .any(|suffix| clause_end.ends_with(suffix))
            {
                return matched.as_str().to_owned();
            }
            format!("{action}{ending}")
        });
        let edited = VERSION.replace_all(&wording, |captures: &Captures<'_>| {
            let matched = captures.get(0).expect("full match");
            let tail = if matched.end() == wording.len() {
                &text[range.end..]
            } else {
                &wording[matched.end()..]
            };
            let suffix = tail.trim_start_matches(['*', '_', '~']).chars().next();
            if suffix.is_none_or(|ch| {
                ch.is_whitespace()
                    || "はがをでとのにもかへ、。！？・:：）」]以上以下未超".contains(ch)
            }) {
                format!("{}バージョン{}", &captures[1], &captures[2])
            } else {
                matched.as_str().to_owned()
            }
        });
        if edited != part {
            rewritten.push_str(&text[copied..range.start]);
            rewritten.push_str(&edited);
            copied = range.end;
        }
    }
    if copied == 0 {
        return Ok(Cow::Borrowed(text));
    }
    rewritten.push_str(&text[copied..]);
    if rewritten.len() > MAX_FORMAT_BYTES {
        return Ok(Cow::Borrowed(text));
    }
    Ok(Cow::Owned(rewritten))
}
