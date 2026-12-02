use crate::{Error, editable_ranges, prose_ranges, quote_ranges_in_prose};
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
static HTML_CODE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?is)<(?:code|pre|kbd|samp)(?:\s[^>]*)?>.*?</(?:code|pre|kbd|samp)\s*>")
        .expect("constant inline code pattern")
});
static CONFIG_LINE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"^[ \t]*[A-Za-z_][A-Za-z0-9_.-]*[ \t]*(?:=[ \t]*|:[ \t]+)\S")
        .expect("constant configuration pattern")
});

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
    let mut config = text
        .lines()
        .filter(|line| !line.trim().is_empty() && !line.trim_start().starts_with('#'));
    if config
        .next()
        .is_some_and(|first| CONFIG_LINE.is_match(first))
        && config.all(|line| CONFIG_LINE.is_match(line) || line.starts_with([' ', '\t']))
    {
        return true;
    }
    let mut table = records;
    let Some(first) = table.next() else {
        return false;
    };
    let Some(second) = table.next() else {
        return false;
    };
    [',', '\t'].into_iter().any(|delimiter| {
        let columns = first.matches(delimiter).count();
        columns > 0
            && second.matches(delimiter).count() == columns
            && table
                .clone()
                .all(|line| line.matches(delimiter).count() == columns)
    })
}

/// Apply small, repeatable edits to editable prose before displaying or delivering it.
/// Keep source bytes outside the matched phrases, including Markdown and line endings.
pub fn format_prose(text: &str) -> Result<Cow<'_, str>, Error> {
    if text.len() > MAX_FORMAT_BYTES {
        return Err(Error("補正する文章はUTF-8で2MiBまでです。"));
    }
    let content = text.trim_start_matches(['\u{feff}', ' ', '\t', '\r', '\n']);
    if structured(content) {
        return Ok(Cow::Borrowed(text));
    }
    let (prose, _, _, _) = prose_ranges(text);
    let mut protected = quote_ranges_in_prose(text, &prose, true, true);
    protected.extend(LITERAL.find_iter(text).map(|item| item.range()));
    protected.extend(HTML_CODE.find_iter(text).map(|item| item.range()));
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
            if action == "設定の確認" {
                return format!("設定を確認{ending}");
            }
            // A preceding の may make the phrase a noun modifier.
            if text[..range.start + matched.start()]
                .trim_end_matches(['*', '_', '~'])
                .ends_with('の')
            {
                return matched.as_str().to_owned();
            }
            format!("{action}{ending}")
        });
        let edited = VERSION.replace_all(&wording, |captures: &Captures<'_>| {
            let matched = captures.get(0).expect("full match");
            let suffix = wording[matched.end()..].chars().next();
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
    Ok(Cow::Owned(rewritten))
}
