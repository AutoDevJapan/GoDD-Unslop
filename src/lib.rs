//! Find passages in Japanese prose for the writer to review.
mod format;
pub mod relationships;
pub mod repository_skill;
pub mod rewrite;
pub mod rpc;
pub mod skill;
pub mod style;

pub use format::format_prose;

use pulldown_cmark::{Event, Options, Parser, Tag, TagEnd};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::{borrow::Cow, collections::BTreeMap, ops::Range, sync::OnceLock};

pub const MAX_TEXT_BYTES: usize = 128 * 1024;
pub const MAX_FORMAT_BYTES: usize = format::MAX_FORMAT_BYTES;
const MAX_FINDINGS: usize = 128;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Error(pub &'static str);
impl std::fmt::Display for Error {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.0)
    }
}
impl std::error::Error for Error {}

#[derive(Debug, Serialize, Deserialize, PartialEq, Eq)]
pub struct Location {
    pub byte: usize,
    pub character: usize,
    pub line: usize,
    pub column: usize,
}
fn locate(text: &str, byte: usize) -> Location {
    let head = &text[..byte];
    Location {
        byte,
        character: head.chars().count(),
        line: head.bytes().filter(|c| *c == b'\n').count() + 1,
        column: head.rsplit('\n').next().unwrap_or("").chars().count() + 1,
    }
}

#[derive(Debug, Serialize, Deserialize)]
pub struct Finding {
    pub rule: String,
    pub start: Location,
    pub end: Location,
    pub explanation: String,
    pub review_action: String,
}

#[derive(Debug, Serialize, Deserialize)]
pub struct Metrics {
    pub visible_characters: usize,
    pub sentence_units: usize,
    pub sentence_lengths: Vec<usize>,
    pub mean_sentence_length: f64,
    pub comma_count: usize,
    pub kanji_count: usize,
    pub kanji_ratio: f64,
    pub headings: usize,
    pub lists: usize,
    pub strong_spans: usize,
}
#[derive(Debug, Serialize, Deserialize)]
pub struct Analysis {
    pub metrics: Metrics,
    pub findings: Vec<Finding>,
    pub findings_limited: bool,
    pub interpretation: String,
}

fn check(text: &str) -> Result<(), Error> {
    if text.len() > MAX_TEXT_BYTES {
        Err(Error("入力する文章は UTF-8 で128KiB以内にしてください。"))
    } else {
        Ok(())
    }
}
fn numeric_re() -> &'static regex::Regex {
    static RE: OnceLock<regex::Regex> = OnceLock::new();
    RE.get_or_init(|| {
        regex::Regex::new(r"[+-]?[0-9０-９一二三四五六七八九十百千万億兆〇零]+(?:[.,．][0-9０-９]+)*(?:時間|秒|分|日|年|月|円|回|件|人|個|匹|本|枚|台|%|％)*(?:以上|以下|未満|超)?").expect("constant numeric pattern")
    })
}
fn quote_ranges(text: &str, prose: &[Range<usize>]) -> Vec<Range<usize>> {
    quote_ranges_with_ascii(text, prose, false)
}
fn quote_ranges_with_ascii(
    text: &str,
    prose: &[Range<usize>],
    include_ascii: bool,
) -> Vec<Range<usize>> {
    quote_ranges_in_prose(text, prose, include_ascii, QuoteScope::Paragraph)
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum QuoteScope {
    Paragraph,
    ConsecutiveParagraphs,
    Document,
}

static ENTITY_QUOTE: std::sync::LazyLock<regex::Regex> = std::sync::LazyLock::new(|| {
    regex::Regex::new(r"(?i)&(?:ldquo|rdquo|lsquo|rsquo|quot|#0*(?:8220|8221|8216|8217|34)|#x0*(?:201c|201d|2018|2019|22));")
        .expect("constant quote entities pattern")
});

fn quote_entity(source: &str) -> char {
    let entity = source.to_ascii_lowercase();
    let name = entity[1..entity.len() - 1]
        .trim_start_matches('#')
        .trim_start_matches('x')
        .trim_start_matches('0');
    match name {
        "ldquo" | "8220" | "201c" => '“',
        "rdquo" | "8221" | "201d" => '”',
        "lsquo" | "8216" | "2018" => '‘',
        "rsquo" | "8217" | "2019" => '’',
        _ => '"',
    }
}

fn quote_block_boundary(event: &Event<'_>) -> bool {
    matches!(
        event,
        Event::Start(
            Tag::Item
                | Tag::Heading { .. }
                | Tag::CodeBlock(_)
                | Tag::BlockQuote(_)
                | Tag::MetadataBlock(_)
                | Tag::HtmlBlock
        ) | Event::End(
            TagEnd::Item
                | TagEnd::Heading(_)
                | TagEnd::CodeBlock
                | TagEnd::BlockQuote(_)
                | TagEnd::MetadataBlock(_)
                | TagEnd::HtmlBlock
        )
    )
}

fn follows_number(text: &str) -> bool {
    let digit = |ch: char| ch.is_ascii_digit() || ('０'..='９').contains(&ch);
    let mut prefix = text.chars().rev();
    if !prefix.next().is_some_and(digit) {
        return false;
    }
    // A digit at the end of a label (BGM2, vol.2) is part of the label.
    let before_number = prefix.find(|&ch| !digit(ch) && !matches!(ch, '.' | '-' | ','));
    !before_number.is_some_and(|ch| ch.is_ascii_alphabetic())
}

fn starts_attached_quotation(tail: &str) -> bool {
    static ATTACHED_QUOTATION: std::sync::LazyLock<regex::Regex> = std::sync::LazyLock::new(|| {
        regex::Regex::new(r"^[\p{L}\p{N}]+'(?:[^A-Za-z0-9]|$)")
            .expect("constant attached quotation pattern")
    });
    ATTACHED_QUOTATION.is_match(tail)
}

struct AsciiQuoteMark {
    position: usize,
    end: usize,
    opening_score: Option<i32>,
    closing_score: i32,
}

fn ascii_quote_mark(
    text: &str,
    position: usize,
    end: usize,
    prose_end: usize,
    delimiter: char,
) -> Option<AsciiQuoteMark> {
    let before = &text[..position];
    let previous = before.chars().next_back();
    let after = &text[end..];
    let tail = if end == prose_end {
        after.trim_start_matches(['*', '_'])
    } else {
        after
    };
    let next = tail.chars().next();
    let measurement = follows_number(before);
    let internal = delimiter == '\''
        && previous.is_some_and(|ch| ch.is_ascii_alphanumeric())
        && next.is_some_and(|ch| ch.is_ascii_alphanumeric());
    let attached = !measurement && internal && starts_attached_quotation(&text[end..prose_end]);
    if internal && !attached {
        return None;
    }
    let after_word = previous.is_some_and(|ch| ch.is_ascii_alphabetic());
    let after_possessive =
        delimiter == '\'' && matches!(previous, Some('s' | 'S' | 'x' | 'X' | 'z' | 'Z'));
    let previous_boundary = previous.is_none_or(|ch| ch.is_whitespace() || is_punctuation(ch));
    let next_boundary = next.is_none_or(|ch| ch.is_whitespace() || is_punctuation(ch));

    let leading_elision = delimiter == '\''
        && previous_boundary
        && (["tis", "twas", "em", "cause", "til"].into_iter().any(|word| {
            tail.strip_prefix(word)
                .is_some_and(|rest| rest.starts_with(char::is_whitespace))
        }) || tail
            .as_bytes()
            .get(..3)
            .is_some_and(|prefix| matches!(prefix, [first, second, b's'] if first.is_ascii_digit() && second.is_ascii_digit())));
    if delimiter == '\'' && previous_boundary && tail.starts_with("n' ") {
        return None;
    }
    // Positive weights favor delimiters next to quoted text. Lower weights
    // leave ambiguous punctuation available without using it ahead of a
    // stronger opening or closing mark.
    let opening_score = if attached {
        Some(6)
    } else if measurement {
        None
    } else if leading_elision {
        Some(-4)
    } else if after_possessive && tail.starts_with(['の', 'に', 'へ', 'を', 'が']) {
        Some(-3)
    } else if previous_boundary || !next_boundary {
        Some(5)
    } else if after_word
        && next.is_some_and(|ch| {
            is_punctuation(ch) && tail[ch.len_utf8()..].starts_with(char::is_alphanumeric)
        })
    {
        Some(1)
    } else if after_word
        && next.is_some_and(is_punctuation)
        && tail
            .trim_start_matches(|ch: char| ch.is_whitespace() || is_punctuation(ch))
            .starts_with(char::is_alphanumeric)
    {
        Some(-1)
    } else if after_word && next_boundary {
        // A possessive may end here. It can still start a quote when the
        // following mark closes it more naturally than any other opener.
        if tail
            .trim_start()
            .starts_with(|ch: char| ch.is_ascii_digit())
        {
            Some(-1)
        } else {
            Some(-3)
        }
    } else {
        Some(0)
    };
    let closing_score = if previous.is_none_or(char::is_whitespace) {
        if next.is_some_and(|ch| ch.is_ascii_alphanumeric()) {
            -6
        } else if next.is_some_and(char::is_alphabetic) {
            5
        } else {
            1
        }
    } else if previous_boundary && next.is_some_and(|ch| ch.is_ascii_alphanumeric()) {
        -5
    } else if measurement {
        2
    } else if after_possessive && next_boundary {
        0
    } else if after_word {
        4
    } else {
        5
    };
    Some(AsciiQuoteMark {
        position,
        end,
        opening_score,
        closing_score,
    })
}

fn is_punctuation(ch: char) -> bool {
    static PUNCTUATION: std::sync::LazyLock<regex::Regex> = std::sync::LazyLock::new(|| {
        regex::Regex::new(r"^[\p{P}\p{S}]").expect("constant punctuation pattern")
    });
    PUNCTUATION.is_match(ch.encode_utf8(&mut [0; 4]))
}

fn append_ascii_quotes(marks: &mut Vec<AsciiQuoteMark>, quotes: &mut Vec<Range<usize>>) {
    // Keep the best completed set of quotes and the best unfinished quote.
    // On a tie prefer the later delimiter near the quoted text.
    let mut score = 0;
    let mut last_pair = None;
    let mut best_opening = None;
    let mut pairs = Vec::new();
    for mark in marks.drain(..) {
        let opener = mark.opening_score.map(|weight| (score + weight, last_pair));
        if let Some((opening_score, start, previous_pair)) = best_opening
            && opening_score + mark.closing_score > 0
            && opening_score + mark.closing_score >= score
        {
            score = opening_score + mark.closing_score;
            last_pair = Some(pairs.len());
            pairs.push((start..mark.end, previous_pair));
        }
        if let Some((opener, previous_pair)) = opener
            && best_opening.is_none_or(|(opening_score, _, _)| opener >= opening_score)
        {
            best_opening = Some((opener, mark.position, previous_pair));
        }
    }
    let first = quotes.len();
    while let Some(index) = last_pair {
        let (range, previous_pair) = &pairs[index];
        quotes.push(range.clone());
        last_pair = *previous_pair;
    }
    quotes[first..].reverse();
}

fn quote_ranges_in_prose(
    text: &str,
    prose: &[Range<usize>],
    include_ascii: bool,
    scope: QuoteScope,
) -> Vec<Range<usize>> {
    let use_typographic_quotes = scope != QuoteScope::Paragraph;
    let prefix = usize::from(text.starts_with('\u{feff}')) * '\u{feff}'.len_utf8();
    let mut open = Vec::new();
    let mut open_counts = [0usize; 6];
    let urls: Vec<_> = if include_ascii {
        url_re().find_iter(text).map(|m| m.range()).collect()
    } else {
        Vec::new()
    };
    let mut single_marks = Vec::new();
    let mut double_marks = Vec::new();
    let mut ascii_quotes = Vec::new();
    let mut quotes: Vec<Range<usize>> = Vec::new();
    for (event, range) in parser(text).into_offset_iter() {
        let range = range.start + prefix..range.end + prefix;
        match event {
            boundary if scope != QuoteScope::Document && quote_block_boundary(&boundary) => {
                append_ascii_quotes(&mut single_marks, &mut ascii_quotes);
                append_ascii_quotes(&mut double_marks, &mut ascii_quotes);
                open.clear();
                open_counts.fill(0);
            }
            Event::Rule if scope == QuoteScope::ConsecutiveParagraphs => {
                append_ascii_quotes(&mut single_marks, &mut ascii_quotes);
                append_ascii_quotes(&mut double_marks, &mut ascii_quotes);
                open.clear();
                open_counts.fill(0);
            }
            Event::Start(Tag::Paragraph) | Event::End(TagEnd::Paragraph)
                if scope == QuoteScope::Paragraph =>
            {
                open.clear();
                open_counts.fill(0);
            }
            // CommonMark does not treat every Unicode whitespace-only line
            // as a paragraph boundary; keep the same blank-line rule here.
            Event::SoftBreak | Event::HardBreak
                if scope == QuoteScope::Paragraph
                    && text[range.end..]
                        .split(['\r', '\n'])
                        .next()
                        .is_some_and(|s| s.trim().is_empty()) =>
            {
                open.clear();
                open_counts.fill(0);
            }
            Event::Text(_) => {
                let index = prose.partition_point(|p| p.end <= range.start);
                if !prose.get(index).is_some_and(|p| p == &range) {
                    continue;
                }
                // Only ranges selected as prose can open or close a quote.
                let source = &text[range.clone()];
                let entity = use_typographic_quotes
                    .then(|| ENTITY_QUOTE.find(source))
                    .flatten()
                    .filter(|item| item.start() == 0 && item.end() == source.len());
                let quoted = entity.map(|item| quote_entity(item.as_str()));
                for (offset, c) in
                    source
                        .char_indices()
                        .take(if quoted.is_some() { 1 } else { usize::MAX })
                {
                    let at = range.start + offset;
                    let c = quoted.unwrap_or(c);
                    let end = at + entity.map_or(c.len_utf8(), |item| item.len());
                    let url_index = urls.partition_point(|u| u.end <= at);
                    if urls.get(url_index).is_some_and(|u| u.contains(&at)) {
                        continue;
                    }
                    if scope == QuoteScope::ConsecutiveParagraphs && include_ascii {
                        let marks = match c {
                            '\'' => Some(&mut single_marks),
                            '"' => Some(&mut double_marks),
                            _ => None,
                        };
                        if let Some(marks) = marks {
                            marks.extend(ascii_quote_mark(text, at, end, range.end, c));
                            continue;
                        }
                    }
                    let word_character = |ch: char| {
                        if use_typographic_quotes {
                            ch.is_ascii_alphanumeric()
                        } else {
                            ch.is_alphanumeric()
                        }
                    };
                    if matches!(c, '\'' | '’')
                        && text[..at].chars().next_back().is_some_and(word_character)
                        && text[end..].chars().next().is_some_and(word_character)
                    {
                        continue;
                    }
                    let (kind, opening) = match c {
                        '「' => (0, true),
                        '『' => (1, true),
                        '」' => (0, false),
                        '』' => (1, false),
                        '"' if include_ascii => (2, open_counts[2] == 0),
                        '\'' if include_ascii => (3, open_counts[3] == 0),
                        '“' if use_typographic_quotes => (4, true),
                        '”' if use_typographic_quotes => (4, false),
                        '‘' if use_typographic_quotes => (5, true),
                        '’' if use_typographic_quotes => (5, false),
                        _ => continue,
                    };
                    if opening {
                        open.push((kind, at));
                        open_counts[kind] += 1;
                    } else if open_counts[kind] != 0 {
                        // Recover the matching outer quote after an unclosed inner one.
                        // Counts avoid rescanning the stack for repeated unmatched closers.
                        let index = open.iter().rposition(|(k, _)| *k == kind).unwrap();
                        let start = open[index].1;
                        for (discarded, _) in open.drain(index..) {
                            open_counts[discarded] -= 1;
                        }
                        while quotes.last().is_some_and(|q| q.start >= start) {
                            quotes.pop();
                        }
                        quotes.push(start..end);
                    }
                }
            }
            _ => {}
        }
    }
    append_ascii_quotes(&mut single_marks, &mut ascii_quotes);
    append_ascii_quotes(&mut double_marks, &mut ascii_quotes);
    quotes.extend(ascii_quotes);
    if scope == QuoteScope::ConsecutiveParagraphs {
        quotes.sort_unstable_by_key(|quote| (quote.start, std::cmp::Reverse(quote.end)));
        let mut end = 0;
        quotes.retain(|quote| {
            if quote.end <= end {
                false
            } else {
                end = quote.end;
                true
            }
        });
    }
    quotes
}

fn parser(text: &str) -> Parser<'_> {
    parser_with_options(text, Options::empty())
}

fn parser_with_options(text: &str, options: Options) -> Parser<'_> {
    Parser::new_ext(
        text.strip_prefix('\u{feff}').unwrap_or(text),
        options
            | Options::ENABLE_YAML_STYLE_METADATA_BLOCKS
            | Options::ENABLE_PLUSES_DELIMITED_METADATA_BLOCKS,
    )
}
fn identifiers() -> &'static regex::Regex {
    static RE: OnceLock<regex::Regex> = OnceLock::new();
    RE.get_or_init(|| {
        regex::Regex::new(r"Q[0-9]+|branch-[A-Za-z0-9_-]+").expect("constant identifier pattern")
    })
}
fn url_re() -> &'static regex::Regex {
    static RE: OnceLock<regex::Regex> = OnceLock::new();
    RE.get_or_init(|| {
        regex::Regex::new(r#"https?://[A-Za-z0-9._~:/?#\[\]@!$&'()*+,;=%-]+"#)
            .expect("constant ASCII URL pattern")
    })
}
fn kanji_run_re() -> &'static regex::Regex {
    static RE: OnceLock<regex::Regex> = OnceLock::new();
    RE.get_or_init(|| regex::Regex::new(r"[一-龠々]{14,}").expect("constant kanji sequence"))
}

/// CommonMark provides source ranges. Code, links, quotations and headings are not edited.
fn prose_ranges(text: &str) -> (Vec<Range<usize>>, usize, usize, usize) {
    prose_ranges_with_headings(text, false)
}

fn prose_ranges_with_headings(
    text: &str,
    include_headings: bool,
) -> (Vec<Range<usize>>, usize, usize, usize) {
    let mut ranges = Vec::new();
    let prefix_bytes = if text.starts_with('\u{feff}') {
        '\u{feff}'.len_utf8()
    } else {
        0
    };
    let (mut excluded, mut headings, mut lists, mut strong) = (0usize, 0, 0, 0);
    for (event, range) in parser(text).into_offset_iter() {
        match event {
            Event::Start(tag) => match tag {
                Tag::CodeBlock(_)
                | Tag::BlockQuote(_)
                | Tag::Link { .. }
                | Tag::Image { .. }
                | Tag::MetadataBlock(_) => excluded += 1,
                Tag::Heading { .. } => {
                    headings += 1;
                    excluded += usize::from(!include_headings);
                }
                Tag::List(_) => lists += 1,
                Tag::Strong => strong += 1,
                _ => {}
            },
            Event::End(
                TagEnd::CodeBlock
                | TagEnd::BlockQuote(_)
                | TagEnd::Link
                | TagEnd::Image
                | TagEnd::MetadataBlock(_),
            ) => excluded = excluded.saturating_sub(1),
            Event::End(TagEnd::Heading(_)) if !include_headings => {
                excluded = excluded.saturating_sub(1)
            }
            Event::Text(_) if excluded == 0 => {
                ranges.push(range.start + prefix_bytes..range.end + prefix_bytes)
            }
            _ => {}
        }
    }
    (ranges, headings, lists, strong)
}
fn visible(text: &str) -> String {
    visible_with_breaks(text, true)
}
fn visible_with_breaks(text: &str, count_line_breaks: bool) -> String {
    let mut output = String::new();
    let mut excluded = 0usize;
    for event in parser(text) {
        match event {
            Event::Start(Tag::CodeBlock(_) | Tag::MetadataBlock(_)) => excluded += 1,
            Event::End(TagEnd::CodeBlock | TagEnd::MetadataBlock(_)) => {
                excluded = excluded.saturating_sub(1)
            }
            Event::Text(t) if excluded == 0 => output.push_str(&t),
            Event::SoftBreak | Event::HardBreak if !count_line_breaks => output.push(' '),
            Event::SoftBreak
            | Event::HardBreak
            | Event::End(TagEnd::Paragraph | TagEnd::Heading(_) | TagEnd::Item) => {
                output.push('\n')
            }
            _ => {}
        }
    }
    output
}
/// Remove protected islands before rule matching rather than discarding a whole finding.
fn editable_ranges(ranges: Vec<Range<usize>>, protected: &mut [Range<usize>]) -> Vec<Range<usize>> {
    protected.sort_by_key(|range| range.start);
    let mut protected = protected.iter().peekable();
    let mut editable = Vec::new();
    for range in ranges {
        let mut cursor = range.start;
        while let Some(island) = protected.peek().filter(|island| island.start < range.end) {
            if island.end <= cursor {
                protected.next();
                continue;
            }
            if island.start > cursor {
                editable.push(cursor..island.start.min(range.end));
            }
            cursor = cursor.max(island.end.min(range.end));
            if cursor == range.end {
                break;
            }
            protected.next();
        }
        if cursor < range.end {
            editable.push(cursor..range.end);
        }
    }
    editable
}

fn additional_notice_before_request(text: &str, prose: &[Range<usize>]) -> Option<Range<usize>> {
    let first = prose.first()?;
    static NOTICE: OnceLock<regex::Regex> = OnceLock::new();
    let notice = NOTICE.get_or_init(|| {
        regex::Regex::new(
            r"^(?:(?:先ほど|先程|前回)の(?:ご)?案内には?、?)?(?:もう(?:一|1|ひと)つ|追加の)対応がありました。",
        )
        .expect("constant additional notice pattern")
    });
    let lead = text[first.clone()].trim_start();
    let opening = notice.find(lead)?;
    let start = first.end - lead.len();
    let end = start + opening.end();

    let bom = usize::from(text.starts_with('\u{feff}')) * '\u{feff}'.len_utf8();
    let mut events = parser(text).into_offset_iter();
    let paragraph_end = loop {
        match events.next()? {
            (Event::Start(Tag::Paragraph), range) => break range.end + bom,
            (Event::Start(tag @ (Tag::Heading { .. } | Tag::MetadataBlock(_))), _) => {
                let close = Event::End(tag.to_end());
                events.by_ref().find(|(event, _)| *event == close)?;
            }
            _ => return None,
        }
    };
    let first_inline = events
        .by_ref()
        .find(|(event, _)| !matches!(event, Event::Start(Tag::Emphasis | Tag::Strong)))?;
    if !matches!(first_inline.0, Event::Text(_))
        || (first_inline.1.start + bom..first_inline.1.end + bom) != *first
    {
        return None;
    }

    let paragraph_prose = &prose[..prose.partition_point(|span| span.start < paragraph_end)];
    let mut protected = quote_ranges_in_prose(
        text,
        paragraph_prose,
        true,
        QuoteScope::ConsecutiveParagraphs,
    );
    protected.extend(
        url_re()
            .find_iter(&text[..paragraph_end])
            .map(|m| m.range()),
    );
    protected.extend(format::html_literals(text));
    if protected
        .iter()
        .any(|span| span.start < end && start < span.end)
    {
        return None;
    }
    let editable = editable_ranges(paragraph_prose.to_vec(), &mut protected);
    let mut editable = &editable[editable.partition_point(|span| span.end <= end)..];

    // Inline markup and continuation breaks do not split the sentence. An
    // opaque character keeps protected text from supplying words or punctuation.
    let mut following = String::new();
    for (event, range) in std::iter::once(first_inline).chain(events) {
        let event_end = range.end + bom;
        match event {
            Event::End(TagEnd::Paragraph) => break,
            _ if event_end <= end => {}
            Event::Text(_) => {
                let mut cursor = (range.start + bom).max(end);
                while let Some((span, rest)) = editable.split_first()
                    && span.start < event_end
                {
                    if cursor < span.start {
                        following.push(PROTECTED_INLINE);
                    }
                    following.push_str(&text[cursor.max(span.start)..span.end]);
                    cursor = span.end;
                    editable = rest;
                }
                if cursor < event_end {
                    following.push(PROTECTED_INLINE);
                }
            }
            Event::Code(_)
            | Event::InlineHtml(_)
            | Event::Start(Tag::Link { .. } | Tag::Image { .. }) => {
                following.push(PROTECTED_INLINE);
            }
            _ => {}
        }
    }

    // Inspect the first sentence of the unprotected paragraph text. Quoted
    // speech can carry its own punctuation before the attribution.
    let (sentence, rest) = match following.split_once(SENTENCE_ENDS) {
        Some((sentence, rest)) => (sentence, rest.trim_start_matches(['！', '？', '!', '?'])),
        None => (following.as_str(), ""),
    };
    if !ends_with_request(sentence.trim_end(), FIRST_REQUEST_ENDINGS) {
        return None;
    }
    // A report or withdrawal applies to the preceding request. Another
    // request later in the same paragraph may still require action.
    (!request_is_neutralized(rest) || leaves_reader_request(rest)).then_some(start..end)
}

const PROTECTED_INLINE: char = '\u{fffc}';
const SENTENCE_ENDS: [char; 5] = ['。', '！', '？', '!', '?'];
const FIRST_REQUEST_ENDINGS: &[&str] = &["ください", "下さい", "いただけますか", "てもらえますか"];
// A later sentence can ask for the action by naming it as a topic.
const LATER_REQUEST_ENDINGS: &[&str] = &[
    "ください",
    "下さい",
    "いただけますか",
    "てもらえますか",
    "お願いします",
    "お願いいたします",
    "お願い致します",
    "お願い申し上げます",
    "お願いできますか",
    "いただけますでしょうか",
    "てほしいです",
    "てもらえると助かります",
    "頼みます",
];

fn ends_with_request(sentence: &str, endings: &[&str]) -> bool {
    endings.iter().any(|ending| sentence.ends_with(ending))
}

/// The text after a request either quotes it or withdraws it.
fn request_is_neutralized(rest: &str) -> bool {
    continues_reported_utterance(rest) || withdraws_preceding_request(rest)
}

/// A request that applies only if something comes up leaves no task now.
fn asks_only_on_condition(sentence: &str) -> bool {
    static CONDITION: OnceLock<regex::Regex> = OnceLock::new();
    static CONTACT: OnceLock<regex::Regex> = OnceLock::new();
    let condition = CONDITION.get_or_init(|| {
        regex::Regex::new(r"場合(?:に)?[は、，,]|あれば|あったら|(?:あり|ござい)ましたら")
            .expect("constant conditional request pattern")
    });
    let optional_contact = CONTACT.get_or_init(|| {
        regex::Regex::new(concat!(
            r"(?:不明な?点[はがも]|必要に応じて|お気軽に)[、，,\s]*[^。！？、，,]*",
            r"(?:お?問(?:い)?合(?:わ)?せ|ご?連絡|ご?相談|お知らせ)",
            r"(?:ください|下さい|(?:を|くださいますよう|いただきますよう)?",
            r"お願い(?:します|いたします|致します|申し上げます))\z",
        ))
        .expect("optional contact pattern")
    });
    let Some(found) = condition
        .find(sentence)
        .or_else(|| optional_contact.find(sentence))
    else {
        return false;
    };
    !has_reader_step(&sentence[..found.start()], false)
}

// A receipt can name either a place of custody or the direction of a transfer.
const ITEM_RECEIPT: &str = concat!(
    r"(?:届いた|受け?取った|受けとった|預かった|受け付けた|",
    r"(?:受領|受付|受信|受理)(?:した|している))",
);
// A company can name a team directly or with の. In 弊社サイトで,
// the company owns the site but does not perform the check.
const WRITER: &str = concat!(
    r"(?:(?:弊社|当社)(?:の?[\p{Han}ァ-ヿ]*(?:部|課|室|局|班|チーム|グループ|[社職部]員))?",
    r"|私(?:たち|ども)?|当方|こちら)",
);
const AFFILIATION: &str = r"(?:の[\p{Han}ァ-ヿ]+(?:さん|さま)?)*";

/// Keep required work before an optional contact or a polite closing.
fn has_reader_step(lead: &str, general_closing: bool) -> bool {
    static OTHER_ACTOR: OnceLock<regex::Regex> = OnceLock::new();
    static RELATIVE_OBJECT: OnceLock<regex::Regex> = OnceLock::new();
    let other_actor = OTHER_ACTOR.get_or_init(|| {
        regex::Regex::new(concat!(
            r"(?:先方|相手|弊社|当社|私(?:たち)?|担当者?|上司|同僚)",
            r"(?:側?(?:にて|で|[がはも])|の[^を、，,]*\z|に[^を、，,]*いただ)|",
            r"(?:お客様|[\p{Han}ァ-ヿ]+(?:さん|様|氏))(?:[がは]|の[^を、，,]*\z)|",
            r"(?:システム|ツール|プログラム)(?:側)?(?:が|で|にて)自動|",
            r"(?:到着|完了|終了|納品済み)の(?:うえ|上)|",
            r"(?:察し|賢察|推察|容赦|自愛)",
            r"(?:いただき|くださり|(?:の|いただいた)(?:うえ|上)で?)\z|",
            r"(?:いつも|平素より|日頃から|日頃より|先日|このたび|この度).*?ご(?:利用|愛顧|支援|協力)いただき\z|",
            r"(?:\A|(?:先日|このたび|この度)(?:は|も)?)ご注文いただき\z",
        ))
        .expect("separate actor or event before a condition")
    });
    // In 「当社で作成した資料を確認」 the first actor authored the material.
    // Only an actor in the main clause governs the check.
    let relative_object = RELATIVE_OBJECT.get_or_init(|| {
        // Read the verb ending rather than enumerating verbs for preparing
        // an item. The head noun may have its own adjective before it.
        regex::Regex::new(concat!(
            // Exclude counts (二つ) and adverbs (早く) before the object.
            r"(?P<verb>\p{Han}[うぐすぬぶむるた]|[書描置引届聞続動働開解抜付築]く|[待持立]つ|",
            r"[いきぎしちっえけげせてでべめれ]た|[いん]だ|",
            r"したい|[すてでいえけげせべめれ]る)",
            r"(?:[一二三四五六七八九]つの)?(?:\p{Han}+(?:しい|い|な))?",
            r"(?:[\p{Han}ァ-ヿA-Za-z0-9の-]+(?:に関する|に伴う|についての|の))?",
            r"(?:お知らせ|[ごお]?[\p{Han}ァ-ヿA-Za-z0-9の-]+)を",
        ))
        .expect("modified object before a request")
    });
    static RECEIVED: OnceLock<regex::Regex> = OnceLock::new();
    let received = RECEIVED.get_or_init(|| {
        regex::Regex::new(&format!(
            r"(?:{ITEM_RECEIPT}|残る|残った|(?:保管|到着)(?:した|している))\z"
        ))
        .expect("verb describing custody of an item")
    });
    lead.split(RECEIPT_COMMAS).map(str::trim).any(|clause| {
        let Some(bound) = reader_clause(clause, general_closing) else {
            return false;
        };
        let clause = bound.as_ref();
        // に関する names the topic of the document. Unlike 作成した,
        // it does not assign a separate action to the preceding subject.
        let modifier = relative_object.captures_iter(clause).last().filter(|m| {
            let prefix = &clause[..m.name("verb").expect("object modifier").end()];
            !prefix.ends_with("に関する") && !prefix.ends_with("に伴う")
        });
        let Some(object) = modifier else {
            // The writer governs the main action here. In 弊社の担当が説明した
            // 書類, the relative clause below leaves the reader's task intact.
            static MEMBER: OnceLock<regex::Regex> = OnceLock::new();
            let member = MEMBER.get_or_init(|| {
                regex::Regex::new(&format!(
                    r"(?:\A|を){WRITER}(?:にて|で|{AFFILIATION}[がはも])"
                ))
                .expect("writer as actor")
            });
            return !other_actor.is_match(clause) && !member.is_match(clause);
        };
        let action = &clause[object.get(0).expect("whole object").end()..];
        // A place of receipt can govern the check itself. In
        // 「先方で届いた書類を確認」 keep 先方 as the actor unless the
        // request explicitly addresses the reader (e.g. ご確認).
        let prefix = &clause[..object.name("verb").expect("object modifier").end()];
        let addresses_reader = action.starts_with(['ご', 'お'])
            || ["いただ", "頂", "もら", "くださ", "下さ"]
                .iter()
                .any(|word| action.contains(word));
        if !addresses_reader
            && received.is_match(prefix)
            && (prefix.contains('で') || prefix.contains("にて"))
        {
            return !other_actor.is_match(clause);
        }
        !other_actor.is_match(action)
    })
}

fn review_prefix(clause: &str) -> Option<&str> {
    let clause = clause.strip_suffix("ますので").unwrap_or(clause);
    if let Some(stem) = clause.strip_suffix("させていただき") {
        return stem
            .strip_suffix("確認")
            .or_else(|| stem.strip_suffix("見直"));
    }
    // 資料の見直し names a task, whereas 資料を見直し continues a verb.
    clause.strip_suffix("確認し").or_else(|| {
        clause
            .strip_suffix("見直し")
            .filter(|s| !s.ends_with(['の', 'と', 'や']))
    })
}

/// Keep a concrete request before a courtesy, excluding a trailing
/// condition such as 不明点があれば even when there is no comma.
fn reader_clause(clause: &str, general_closing: bool) -> Option<Cow<'_, str>> {
    if let Some(context) = review_prefix(clause) {
        return review_clause(clause, context);
    }
    static READER_STEP: OnceLock<regex::Regex> = OnceLock::new();
    let step = READER_STEP.get_or_init(|| {
        regex::Regex::new(concat!(
            r"(読(?:み|んで)ご?\z|(?:読んで|[ごお]?[\p{Han}ァ-ヿ]+(?:して?|み|き|け|い|かめ|けて|せて|べて?)?)",
            r"(?:(?:いただき|くださり|もらい)|(?:の|た|いただいた|くださった|もらった)(?:うえ|上)(?:で)?))",
            r"(?:ご?[\p{Han}ァ-ヿ]+(?:な点)?(?:が|は|などが)?)?\z",
        ))
        .expect("reader action before a condition")
    });
    let action = step.captures(clause)?.get(1)?;
    // 先日は dates the action, while 先日の資料 dates only the document.
    if general_closing
        && (clause.ends_with("いただき") || clause.ends_with("くださり"))
        && ["先日", "昨日", "前回", "先週"].iter().any(|past| {
            clause
                .strip_prefix(past)
                .is_some_and(|s| s.starts_with(['は', 'も']))
        })
    {
        return None;
    }
    let bare_reading = matches!(action.as_str(), "読み" | "読んで");
    let context = if bare_reading {
        let context = &clause[..action.start()];
        // A named reader outranks the source of the item, regardless of
        // whether 各自で precedes or follows the object.
        if addresses_readers(context) {
            return Some(Cow::Borrowed(&clause[action.start()..]));
        }
        context
    } else if let Some(found) = acknowledgment(&clause[..action.end()]) {
        let object = &clause[..found.start()];
        if found.as_str().contains("配慮") {
            return object
                .ends_with(['を', 'に', 'へ'])
                .then_some(Cow::Borrowed(clause));
        }
        if object.ends_with("読んで") || object.ends_with("読み") {
            return Some(Cow::Borrowed(clause));
        }
        object
    } else {
        return review_clause(clause, &clause[..action.start()]);
    };

    let Some(particle) = object_particle(context) else {
        return (bare_reading && !general_closing).then_some(Cow::Borrowed(clause));
    };
    let object = &context[..particle.start()];
    let (source, start) = reading_source(object);
    if bare_reading {
        // 必ず strengthens a promise as well as an instruction. Resolve the
        // reader first; explicit requests such as お読みいただき are not bare.
        if source == ReadingSource::Received || names_another_reader(object) {
            return None;
        }
        if general_closing && describes_document_event(object) {
            return None;
        }
        if general_closing && source == ReadingSource::Unstated {
            let emphasis =
                object.starts_with("必ず") || context[particle.end()..].starts_with("必ず");
            if !(emphasis && particle.as_str() == "を" || names_reading_task(object)) {
                return None;
            }
        }
    } else if !asks_to_study(object, source) {
        return None;
    }
    Some(bind_object(clause, start, particle))
}

// 弊社の規約も marks the material, while 弊社の各部署も names the actor.
// An earlier topic can still govern the check across a relative clause.
fn review_clause<'a>(clause: &'a str, context: &str) -> Option<Cow<'a, str>> {
    if addresses_readers(context) {
        return Some(Cow::Borrowed(&clause[context.len()..]));
    }
    let Some(particle) = object_particle(context) else {
        return Some(Cow::Borrowed(clause));
    };
    let object = &context[..particle.start()];
    if names_another_reader(object) {
        return None;
    }
    if names_reading_task(object) {
        return Some(bind_object(clause, 0, particle));
    }
    Some(Cow::Borrowed(clause))
}

fn bind_object<'a>(clause: &'a str, start: usize, particle: regex::Match<'_>) -> Cow<'a, str> {
    let mut bound = Cow::Borrowed(&clause[start..]);
    if particle.as_str() != "を" {
        bound
            .to_mut()
            .replace_range(particle.start() - start..particle.end() - start, "を");
    }
    bound
}

/// Locate the argument of 読む or 理解する independently of the noun.
/// Allow adverbs between the particle and the predicate, not a second clause.
fn object_particle(context: &str) -> Option<regex::Match<'_>> {
    static OBJECT: OnceLock<regex::Regex> = OnceLock::new();
    let particle = OBJECT
        .get_or_init(|| {
            regex::Regex::new(concat!(
                r"(について[はも]?|[をはも])",
                r"(?:[ぁ-ん&&[^をはもが]]|\p{Han}+(?:しく|[くずに])|[十充]分)*\z",
            ))
            .expect("object followed by an optional modifier")
        })
        .captures(context)?
        .get(1)?;
    let object = &context[..particle.start()];
    (!object.is_empty() && !object.ends_with(['と', 'を', 'が', 'は', 'に'])).then_some(particle)
}

const GROUP_ADDRESS: &str = r"(?:皆|みな)(?:様|さま|さん)";
const CUSTOMER_ADDRESS: &str = r"お客(?:様|さま)";
const SERVICE_USER: &str = r"ご(?:利用|契約)中?の";

fn addresses_readers(context: &str) -> bool {
    static READERS: OnceLock<regex::Regex> = OnceLock::new();
    READERS
        .get_or_init(|| {
            regex::Regex::new(&format!(
                r"(?x)(?:\A|[のをはも])(?:{GROUP_ADDRESS}[はもで]|各自[はもで]|あなた[はも])
                    | (?:\A|を)(?:{SERVICE_USER})?{CUSTOMER_ADDRESS}[はも] | (?:いただいた|頂いた)方[はも]",
            ))
            .expect("explicit reader of a document")
        })
        .is_match(context)
}

/// 弊社は marks the topic of the sentence. With 弊社が配布した資料,
/// the company may instead be the subject of the relative clause.
fn names_another_reader(object: &str) -> bool {
    static TOPIC: OnceLock<regex::Regex> = OnceLock::new();
    TOPIC
        .get_or_init(|| {
            regex::Regex::new(&format!(
                r"\A{WRITER}(?:でも|{AFFILIATION}[はも])|の(?:{CUSTOMER_ADDRESS}|[\p{{Han}}ァ-ヿ]+(?:さん|様|氏))[はも]"
            ))
            .expect("writer or third party as reader")
        })
        .is_match(object)
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum ReadingSource<'a> {
    Unstated,
    Received,
    Sent(&'a str),
    Attachment(&'a str),
    Located(&'a str),
}

/// Return the direction of transfer and the end of any relative clause
/// naming the sender. A new object or addressee resets the earlier source.
fn reading_source(object: &str) -> (ReadingSource<'_>, usize) {
    use ReadingSource::*;
    static SOURCE: OnceLock<regex::Regex> = OnceLock::new();
    let markers = SOURCE.get_or_init(|| {
        regex::Regex::new(&format!(
            r"(?x)
            (?P<sent>
                配布(?:した|された|の) | (?:お送り|ご案内|送付|共有)した
                | {WRITER}{AFFILIATION}(?:から|より)(?:の|{ITEM_RECEIPT})
                | (?:{GROUP_ADDRESS}|各自|あなた|(?P<customer>(?:{SERVICE_USER})?{CUSTOMER_ADDRESS}))
                  (?:が{ITEM_RECEIPT}|(?:の(?:お?手元|ご?自宅))?に届いた)
                | (?P<implicit>(?:お手元|ご自宅)に届いた)
            )
            | (?P<received>
                いただいた | 頂いた | くださった | [てで]くれた | 寄せられた | {ITEM_RECEIPT}
                | (?:提出|投稿|返送)された | ご(?:提出|投稿|返送)の | (?:様|さま|さん)(?:から|より)
            )
            | (?P<owner>(?:{GROUP_ADDRESS}|{CUSTOMER_ADDRESS})の)
            | (?P<place>(?:[上下前後][記述]|以[上下])の)
            | (?P<attachment>(?:添付|同封|記載|掲載)(?:した|された|の)|別添の)
            | を | (?:方|者|様|さま|さん)[はもが]"
        ))
        .expect("source of reading material or change of topic")
    });
    let mut source = (Unstated, 0);
    for m in markers.captures_iter(object) {
        let marker = m.get(0).expect("whole source marker");
        let subject = &object[marker.end()..];
        let prefix = &object[..marker.start()];
        if m.name("place").is_some() {
            // A location can follow a qualifier or a transfer clause.
            // Preserve receipt and avoid taking 以上・以下 in a quantity as a position.
            let after_transfer = matches!(source.0,
                Sent(item) | Attachment(item) if item == &object[marker.start()..]);
            if source.0 != Received
                && (prefix.is_empty() || prefix.ends_with('の') || after_transfer)
            {
                source.0 = Located(subject);
            }
            continue;
        }
        // 別紙に記載の… locates an item. In URLの記載の延期, 記載 is a noun.
        if prefix.ends_with('の') && matches!(marker.as_str(), "記載の" | "掲載の") {
            continue;
        }
        let role = if m.name("attachment").is_some() {
            Attachment(subject)
        } else if prefix.ends_with('の')
            && (m.name("implicit").is_some() || m.name("customer").is_some())
        {
            // 先方のご自宅 and 取引先のお客様 refer to someone else.
            Received
        } else if m.name("sent").is_some() {
            Sent(subject)
        } else if m.name("received").is_some() {
            Received
        } else if m.name("owner").is_some() {
            // In 共有したお客様の声 the customer supplied the opinion.
            // The writer still shared it with the reader.
            if source.0 != Unstated {
                continue;
            }
            Received
        } else {
            Unstated
        };
        let start = if matches!(role, Attachment(_) | Sent(_)) && marker.as_str().ends_with("した")
        {
            marker.end()
        } else {
            0
        };
        source = (role, start);
    }
    source
}

/// 内容 describes the preceding item; it does not itself assign a task.
fn names_reading_task(object: &str) -> bool {
    let item = object.strip_suffix("内容").unwrap_or(object);
    let item = item.strip_suffix('の').unwrap_or(item);
    is_material_reference(item, false)
        || ["お知らせ", "通知", "案内文", "案内状", "様式", "書式"]
            .iter()
            .any(|title| item.ends_with(title))
}

/// Both a location and a transfer can identify a table or list.
fn referenced_text(item: &str) -> bool {
    let head = item.rsplit('の').next().unwrap_or_default();
    // A referenced 表 can have a short name. Exclude surfaces,
    // announcements and representatives regardless of delivery method.
    matches!(head, "記載" | "票")
        || head.ends_with("伝票")
        || head.ends_with("一覧")
        || head.strip_suffix('表').is_some_and(|stem| {
            !matches!(stem, "地" | "裏" | "意") && !stem.ends_with(['発', '公', '代'])
        })
}

/// A sender can announce an event as easily as a document. Only a
/// concrete reference (e.g. an attachment) establishes material by itself.
fn asks_to_study(object: &str, source: ReadingSource<'_>) -> bool {
    let object = object.strip_suffix("の両方").unwrap_or(object);

    // A supplied document and a location both identify the text to read.
    // Keep the topic between that reference and the title in either case.
    let reference = match source {
        ReadingSource::Located(s) | ReadingSource::Attachment(s) | ReadingSource::Sent(s) => {
            Some(s)
        }
        ReadingSource::Unstated | ReadingSource::Received => None,
    };
    let mut subject = reference.unwrap_or(object);
    let mut direct_attachment = matches!(source, ReadingSource::Attachment(_));
    // Read the subject before the whole modifier to distinguish
    // 手順についてのお知らせ from 休業に伴うお知らせ.
    static NOTICE: OnceLock<regex::Regex> = OnceLock::new();
    let notice = NOTICE.get_or_init(|| {
        regex::Regex::new(
            r"(?:\A|についての|に関する|に伴う|の)(?:通知書?|お知らせ|ご?案内[状文]?)\z",
        )
        .expect("notice qualifier and title")
    });
    if let Some(title) = notice.find(subject) {
        let topic = &subject[..title.start()];
        if !topic.is_empty() {
            subject = topic;
            direct_attachment = false;
        } else if reference.is_some() {
            return true;
        }
    }

    if describes_document_event(subject) {
        return false;
    }
    if is_material_reference(subject, reference.is_some()) {
        return true;
    }
    // A supplied document can be followed by a field or section. An
    // attachment can also point directly to an unfamiliar title.
    let document_part = reference.is_some()
        && subject
            .split('の')
            .any(|part| is_material_reference(part, true));
    if !direct_attachment && !document_part {
        return false;
    }
    // A person, department or rejected 表 compound is not a title.
    !subject.ends_with(['表', '部', '課', '局', '者', '長', '様', '氏'])
        && !subject.ends_with("さん")
        && !subject.ends_with("さま")
}

/// Only the last predicate governs the acknowledgment. 配布中止 is an
/// event, while 配布中止に伴う変更箇所 still points to content to read.
fn describes_document_event(subject: &str) -> bool {
    static EVENT: OnceLock<regex::Regex> = OnceLock::new();
    EVENT
        .get_or_init(|| {
            regex::Regex::new(concat!(
                r"(?:こと|[ぁ-ん]旨|",
                // Timing and status, including compounds such as 受付終了.
                r"開始|終了|[廃中停]止|延期|遅延|撤回|解除|承認|",
                // Handover, circulation and retrieval.
                r"到着|提出|受理|受領|受け取り|送付|[発郵再返配]送|返却|配布|回収|破棄|",
                // Operations on the document or its terms.
                r"変更|改定|[改訂修]正|見直し|差し替え|更新|取り下げ|作成|発行|",
                r"施行|適用|導入|公開|公表|発表|発売|実施|締結|値上げ)\z",
            ))
            .expect("event concerning the material")
        })
        .is_match(subject)
}

fn is_material_reference(item: &str, referenced: bool) -> bool {
    let known = |name: &str| named_material(name) || referenced && referenced_text(name);
    if known(item) {
        return true;
    }
    // An identifier can qualify a material name. A quoted label stays opaque.
    if let Some(name) = item.strip_suffix(PROTECTED_INLINE) {
        return known(name.trim_end());
    }
    static LABEL: OnceLock<regex::Regex> = OnceLock::new();
    LABEL
        .get_or_init(|| {
            regex::Regex::new(r"[A-Za-z0-9]+(?:[._-][A-Za-z0-9]+)*\z").expect("identifier")
        })
        .find(item)
        .is_some_and(|label| known(item[..label.start()].trim_end()))
}

fn named_material(object: &str) -> bool {
    static INSTRUCTION: OnceLock<regex::Regex> = OnceLock::new();
    INSTRUCTION.get_or_init(|| {
        regex::Regex::new(concat!(
            r"(?:書|誌|\p{Han}{2}図|資料|書類|別紙|内容|案内|説明|仕様|手順|手引き|方法|\p{Han}[ぁ-ん&&[^の]]+方|",
            r"手続き?(?:の流れ)?|心得|注意|(?:変更|注意)点|規[約則定程]|約款|条[件項文]|",
            r"事項|[方指]針|要[項件領綱]|リスト|ガイド(?:ライン)?|マニュアル|ルール|ポリシー|",
            r"(?:申込|応募|記入)用?はがき|書き|ブック|ページ|よくあるご?質問|FAQ)\z",
        ))
        .expect("material supplied or instructions to follow")
    })
    .is_match(object)
}

fn acknowledgment(clause: &str) -> Option<regex::Match<'_>> {
    static ACKNOWLEDGMENT: OnceLock<regex::Regex> = OnceLock::new();
    let acknowledgment = ACKNOWLEDGMENT.get_or_init(|| {
        regex::Regex::new(
            r"ご?(?:理解|了承|承知|配慮)(?:いただき|くださり|(?:の|いただいた)(?:うえ|上)で?)\z",
        )
        .expect("acknowledgment before a request")
    });
    acknowledgment.find(clause)
}

/// A sign-off is not a new request unless it names a task or object.
fn is_sign_off(sentence: &str) -> bool {
    static CLOSING: OnceLock<regex::Regex> = OnceLock::new();
    static COURTESY: OnceLock<regex::Regex> = OnceLock::new();
    let closing = CLOSING.get_or_init(|| {
        regex::Regex::new(
            r"(?:(?:今後と?も|これからも|引き続き)?(?:よろしく|宜しく)|[、，,]\s*ご協力を?)\s*お願い(?:します|いたします|致します|申し上げます)\z",
        )
        .expect("closing salutation")
    });
    let Some(found) = closing.find(sentence) else {
        return false;
    };
    // Keep named tasks, including loanwords, and classify each part of
    // a sign-off separately. A polite introduction can include a modifier.
    let courtesy = COURTESY.get_or_init(|| {
        regex::Regex::new(concat!(
            r"(?:(?:手数|恐縮|ご面倒)(?:で(?:は)?ござい)?|恐れ入り|すみ|すい|",
            r"お(?:か|掛)け(?:し(?:ており|てしまい)?|いたし|する(?:かと|とは)(?:思い|存じ))|",
            r"申し訳(?:あり|ござい|ないの?|なく存じ)|失礼(?:し|いたし)|勝手を申し|",
            r"(?:お忙しい(?:時期)?|ご多(?:忙|用)中?)(?:とは|かと)(?:存じ|思い)|",
            r"(?:寒|暑|涼し|暖か|遅)くなり)",
            r"(?:ます|です|ません|ました|でした)(?:が|けれども?|けど)\z|",
            r"\A(?:以上|(?:それ)?では|改めて|引き続き|取り急ぎ|今後とも|何卒|どうぞ|",
            r"(?:お手数ながら|悪いけど)|",
            r"(?:(?:[今来本翌毎]|再来)(?:日|回|週|月|年|年度|週末)|年末年始|週明け|今後|明日|これから|引き続き)(?:以降)?も|",
            r"皆(?:さま|様|さん)|各位|[\p{Han}ァ-ヿ]+(?:さん|様|氏|一同))+\z",
        ))
        .expect("courtesy before a salutation")
    });
    // An apology about specific work can still name the requested task.
    static TASK: OnceLock<regex::Regex> = OnceLock::new();
    let named_task = TASK.get_or_init(|| {
        regex::Regex::new(concat!(
            r"(?:のご?(?:確認|修正|作成|提出|送付|入力|手配|対応|チェック|レビュー)|",
            r"(?:確認|修正|作成|準備|入力|提出|送付|記入|登録|チェック|レビュー)作業)で(?:お手数|ご面倒)",
        ))
            .expect("task before a courtesy")
    });
    static WRITER_WORK: OnceLock<regex::Regex> = OnceLock::new();
    let writer_work = WRITER_WORK.get_or_init(|| {
        regex::Regex::new(concat!(
            r"(?:当社|弊社|先方|同僚|担当者|私ども|こちら)(?:で|側)?の(?:データ)?",
            r"(?:確認|修正|作成|準備|提出|送付|入力|手配|対応|記入|登録|チェック|レビュー)(?:作業)?で(?:お手数|ご面倒)",
        ))
        .expect("work attributed to another actor")
    });
    let lead = &sentence[..found.start()];
    lead.split(RECEIPT_COMMAS)
        .flat_map(str::split_whitespace)
        .all(|phrase| {
            let verb = phrase.strip_suffix("いただき").unwrap_or(phrase);
            acknowledgment(phrase).is_some()
                || phrase.ends_with("ありがとうございました")
                || verb.ends_with("読み")
                || verb.ends_with("読んで")
                || review_prefix(phrase).is_some()
                || courtesy.is_match(phrase)
                    && (writer_work.is_match(phrase) || !named_task.is_match(phrase))
        })
        && !has_reader_step(lead, true)
}

/// Asking the reader to accept or disregard a change leaves no task.
fn asks_for_acceptance(sentence: &str) -> bool {
    static ACCEPTANCE: OnceLock<regex::Regex> = OnceLock::new();
    let acceptance = ACCEPTANCE
        .get_or_init(|| {
            regex::Regex::new(concat!(
                r"(?:放念|安心|了承|承知おき|容赦|理解|許し|自愛|愛顧|引き立て|鞭撻|",
                r"(?P<task>(?:アンケート(?:調査)?|記入|回答|提出|入力|返送)(?:への|に|の)\s*)?",
                r"ご理解(?:と|・|、|及び)?ご協力|",
                r"(?P<continued>(?:今後と?も|これからも|引き続き)ご(?:協力|支援))|",
                r"\A(?:何卒|どうぞ|引き続き|今後とも)*(?:格別の|特段の)?ご配慮(?:の(?:ほど|程)|を?賜りますよう)|",
                r"(?:変わらぬ|日頃の)ご支援)",
                r"(?:の(?:ほど|程)?|を)?[、，,\s]*(?:ください|下さい|",
                r"(?:(?:ください|いただき|賜り)ますよう[、，,\s]*)?",
                r"(?:(?:何卒|どうぞ)[、，,\s]*)?(?:よろしく|宜しく)?",
                r"お願い(?:します|いたします|致します|申し上げます))\z",
            ))
            .expect("constant acceptance request pattern")
        })
        .captures(sentence);
    acceptance.is_some_and(|found| {
        let lead = &sentence[..found.get(0).expect("whole closing").start()];
        found.name("task").is_none() && !has_reader_step(lead, found.name("continued").is_some())
    })
}

/// Read each later sentence of the paragraph, including the clause that
/// follows a withdrawal or an attribution, and keep a request that is
/// neither quoted nor withdrawn by the text after it.
fn leaves_reader_request(rest: &str) -> bool {
    // Keep a pause after the topic from separating it from its predicate.
    static PAUSE: OnceLock<regex::Regex> = OnceLock::new();
    let pause = PAUSE.get_or_init(|| {
        regex::Regex::new(&format!(
            r"(?x)(\A{WRITER}(?:にて|で|{AFFILIATION}[がはも]))[、，,]\s*
                | ([をはも])[、，,]\s*([^、，,をはもが]*?(?:ご?(?:理解|承知|了承|確認)|見直し|読(?:み|んで)))",
        ))
        .expect("pause before acknowledgment or reading")
    });
    let mut remaining = rest;
    while !remaining.is_empty() {
        let (sentence, after) = match remaining.split_once(SENTENCE_ENDS) {
            Some((sentence, after)) => (sentence, after.trim_start_matches(['！', '？', '!', '?'])),
            None => (remaining, ""),
        };
        let sentence = sentence.trim().trim_end_matches('ね');
        if ends_with_request(sentence, LATER_REQUEST_ENDINGS) {
            let joined = pause.replace_all(sentence, "$1$2$3");
            if !asks_only_on_condition(&joined)
                && !asks_for_acceptance(&joined)
                && !is_sign_off(&joined)
                && !request_is_neutralized(after)
            {
                return true;
            }
        }
        remaining = after;
    }
    false
}

const RECEIPT_COMMAS: [char; 3] = ['、', '，', ','];
const RECEIPT_MESSAGE: &str = r"(?:メール|連絡|案内|報告|問い合わせ|依頼)";
const RECEIPT_REFERENCE: &str = r"(?:同じ|この|その|元の)";
const RECEIPT_PARTICIPANT: &str = r"(?:[おご]?[\p{Han}\p{Katakana}ー]+(?:さん)?|みんな)";
const RECEIPT_POSITIVE: &str = r"(?:
    ありました | あった
    | (?:届き|来)ました | 届いた | 来た
    | (?:届いて|来て)い(?:ました|ます|た|る)
    | (?:受領|受信)し(?:ました|た) | 受け(?:取(?:りました|った)|ました|た)
)";
const RECEIPT_NEGATIVE: &str = r"(?:
    届(?:きません(?:でした)?|か(?:なかった|ない))
    | 来(?:ません(?:でした)?|なかった|ない)
    | (?:届いて|来て)い(?:ません(?:でした)?|なかった|ない)
    | (?:受領|受信)し(?:ません(?:でした)?|なかった|ない)
    | 受け(?:取ら)?(?:なかった|ない)
)";
const NEGATED_PREDICATE_SUFFIX: &str = r"(?:ません(?:でした)?|なかった|ない)";
const WITHDRAWS: &str = r"(?:撤回し|取り消し|取消し)(?:ました|ます|た)";
const WITHDRAWN: &str = r"(?:撤回|取り消|取消)され(?:ました|た)";

fn continues_reported_utterance(rest: &str) -> bool {
    let Some(attribution) = rest.trim_start().strip_prefix('と') else {
        return false;
    };
    let attribution = trim_receipt_pause(attribution);
    if reports_quoted_request(attribution) {
        return true;
    }
    static REPORT: OnceLock<regex::Regex> = OnceLock::new();
    let report = REPORT.get_or_init(|| {
        let separator = r"[\s、，,]*";
        let sender = receipt_sender(separator);
        regex::Regex::new(&format!(
            r"(?x)\A(?:
                の(?:こと|お話)(?:です|でした|だ)(?:\z|[。！!])
                | {RECEIPT_PARTICIPANT}(?:[がは]|から){separator}
                    (?:(?:案内し|報告し|依頼し|伝え|尋ね)(?:ました|た)
                    | 言(?:いました|った) | [書聞](?:きました|いた)
                    | (?:書いて|聞いて|言って)い(?:ます|ました|る|た))
                | (?P<receipt>
                    (?:(?:いう|の){separator})?(?:{sender})?
                    (?P<topic>{RECEIPT_MESSAGE})[がはを]{separator}(?:{sender})?
                )
            )",
        ))
        .expect("constant reported speech pattern")
    });
    if let Some(report) = report.captures(attribution) {
        let Some(receipt) = report.name("receipt") else {
            return true;
        };
        let topic = report.name("topic").map(|m| m.as_str());
        return reports_receipt(&attribution[receipt.end()..], topic)
            || report.name("topic").is_some_and(|message| {
                matches!(
                    receipt_check(&attribution[message.start()..]),
                    Some(ReceiptCheck::Confirmed)
                )
            });
    }

    [
        "言いま",
        "言った",
        "言ってい",
        "伝え",
        "書",
        "話し",
        "尋ね",
        "聞",
        "頼",
        "依頼",
        "記載",
        "案内",
        "報告",
        "メール",
    ]
    .iter()
    .any(|prefix| attribution.starts_with(prefix))
}

fn reports_quoted_request(attribution: &str) -> bool {
    static REQUEST: OnceLock<regex::Regex> = OnceLock::new();
    let request = REQUEST.get_or_init(|| {
        let separator = r"[\s、，,]*";
        let actor = format!(r"{RECEIPT_PARTICIPANT}(?:から|[がは]){separator}");
        let verification = completed_check_suffix(separator);
        regex::Regex::new(&format!(
            r"(?x)\A
                (?P<subject>(?:いう|の){separator}
                    (?:{RECEIPT_PARTICIPANT}からの{separator})?依頼[がはをも]{separator}
                    (?:{actor})?)
                (?P<inactive>(?:{WITHDRAWS}|{WITHDRAWN}
                    | (?:し|受け)(?:てい)?{NEGATED_PREDICATE_SUFFIX}
                    | なかった | ありません(?:でした)?){verification})?",
        ))
        .expect("constant quoted request pattern")
    });
    let Some(request) = request.captures(attribution) else {
        return false;
    };
    if let Some(inactive) = request.name("inactive") {
        return receipt_clause_boundary(&attribution[inactive.end()..], inactive.as_str())
            .is_some();
    }
    let subject = request
        .name("subject")
        .expect("the matched request subject");
    reports_receipt(&attribution[subject.end()..], Some("依頼"))
}

fn withdraws_preceding_request(rest: &str) -> bool {
    static WITHDRAWAL: OnceLock<regex::Regex> = OnceLock::new();
    let withdrawal = WITHDRAWAL.get_or_init(|| {
        let separator = r"[\s、，,]*";
        let lead_in = receipt_clause_lead_in(separator);
        let withdrawal = withdrawal_predicate(separator);
        let verification = completed_check_suffix(separator);
        // A bare request topic in the immediately following sentence refers back to the request.
        regex::Regex::new(&format!(
            r"(?x)\A{separator}{lead_in}(?:(?:この|その)\s*)?依頼{withdrawal}{verification}",
        ))
        .expect("constant request withdrawal pattern")
    });
    withdrawal
        .find(rest)
        .is_some_and(|m| receipt_clause_boundary(&rest[m.end()..], m.as_str()).is_some())
}

fn withdrawal_predicate(separator: &str) -> String {
    format!(r"(?:[はをも]{separator}{WITHDRAWS}|[はがも]{separator}{WITHDRAWN})")
}

fn receipt_sender(separator: &str) -> String {
    format!(r"{RECEIPT_PARTICIPANT}から{separator}")
}

fn reports_receipt(text: &str, topic: Option<&str>) -> bool {
    static REPORT: OnceLock<regex::Regex> = OnceLock::new();
    let pattern = REPORT.get_or_init(|| {
        let separator = r"[\s、，,]*";
        let verification = completed_check_suffix(separator);
        regex::Regex::new(&format!(
            r"(?x)\A(?:{RECEIPT_ADVERB}{separator})?
                (?:(?P<positive>{RECEIPT_POSITIVE})|{RECEIPT_NEGATIVE}){verification}",
        ))
        .expect("constant receipt report pattern")
    });
    let Some(report) = pattern.captures(text) else {
        return false;
    };
    let predicate = report.get(0).expect("the matched receipt report");
    let tail = &text[predicate.end()..];
    let initial = if report.name("positive").is_some() {
        ReceiptCheck::Confirmed
    } else {
        ReceiptCheck::Pending
    };

    let clause = trim_receipt_pause(tail);
    if matches!(initial, ReceiptCheck::Confirmed)
        && let Some(frame) = clause.strip_prefix('と').map(str::trim_start)
    {
        if let Some(fact) = frame.strip_prefix("いう事実") {
            return confirms_receipt_fact(fact.trim_start(), topic);
        }
        if let Some(consequence) = frame.strip_prefix("いうことで") {
            return asserts_quotative_consequence(consequence, topic);
        }
    }
    asserted_receipt_result(text, predicate, topic, initial)
}

fn starts_receipt_qualification(clause: &str) -> bool {
    let clause = trim_receipt_pause(clause);
    let quoted = clause.strip_prefix("など").map_or(clause, str::trim_start);
    static QUALIFICATION: OnceLock<regex::Regex> = OnceLock::new();
    let qualification = QUALIFICATION.get_or_init(|| {
        regex::Regex::new(
            r"(?x)\A(?:なんて|と\s*(?:
                いう|の|言|思|考|認識|判断|仮定|想定
                | は|も(?:言|い|限)
                | し(?:た|て|ます|ましょう)|する(?:と|なら)|すれば
            ))",
        )
        .expect("constant receipt qualification pattern")
    });
    qualification.is_match(quoted) || asks_about_stated_receipt(clause)
}

fn asks_about_stated_receipt(clause: &str) -> bool {
    let clause = clause.trim_start();
    if !clause.starts_with(['で', 'と']) {
        return false;
    }
    static QUESTION: OnceLock<regex::Regex> = OnceLock::new();
    QUESTION
        .get_or_init(|| {
            regex::Regex::new(&format!(
                r"(?x)\A(?:で|という(?:認識|理解|こと)で)\s*{RECEIPT_ACCURACY_QUESTION}",
            ))
            .expect("constant question about a stated receipt")
        })
        .is_match(clause)
}

fn trim_receipt_pause(text: &str) -> &str {
    text.trim_start_matches(|ch: char| ch.is_whitespace() || RECEIPT_COMMAS.contains(&ch))
}

#[derive(Clone, Copy)]
enum ReceiptBoundary<'a> {
    End,
    Continues(&'a str),
}

/// Classify the clause ending before applying its evidence or scanning the next clause.
fn receipt_clause_boundary<'a>(ending: &'a str, predicate: &str) -> Option<ReceiptBoundary<'a>> {
    let tail = ending.trim_start();
    if tail.is_empty() || tail.starts_with(['。', '！', '!']) {
        return Some(ReceiptBoundary::End);
    }
    let next = concessive_continuation(trim_receipt_pause(tail))
        .or_else(|| tail.strip_prefix(RECEIPT_COMMAS))
        .or_else(|| {
            if let Some(clause) = tail.strip_prefix('が') {
                // A desiderative suffix can start with the same が after the matched stem.
                return (!clause.starts_with(['っ', 'ら', 'り', 'る', 'れ', 'ろ']))
                    .then_some(clause);
            }
            if let Some(clause) = tail.strip_prefix("ので").or_else(|| {
                tail.strip_prefix("なので").filter(|_| {
                    ["未確認", "確認中", "不明", "確認済み"]
                        .iter()
                        .any(|status| predicate.ends_with(status))
                })
            }) {
                return asserted_causal_continuation(clause).then_some(clause);
            }
            tail.strip_prefix("から").filter(|clause| {
                let clause = trim_receipt_pause(clause);
                !clause.starts_with("といって") && !clause.starts_with("と言って")
            })
        })?;
    let next = trim_receipt_pause(next);
    (!next.starts_with(['？', '?']) && !starts_receipt_qualification(next))
        .then_some(ReceiptBoundary::Continues(next))
}

fn concessive_continuation(tail: &str) -> Option<&str> {
    let clause = tail
        .strip_prefix("とはいえ")
        .or_else(|| tail.strip_prefix("とは言え"))?;
    // The potential verb and the concessive conjunction share their initial form.
    static INFLECTION: OnceLock<regex::Regex> = OnceLock::new();
    let inflection = INFLECTION.get_or_init(|| {
        regex::Regex::new(r"\A(?:な(?:い|く|かった|ければ)|ま(?:す|せん|した)|て(?:い|お|は|も)|ず|ぬ|る|れば|そう)")
            .expect("constant potential verb inflection")
    });
    (!inflection.is_match(clause)).then_some(clause)
}

fn asserted_causal_continuation(clause: &str) -> bool {
    let clause = clause.trim_start();
    if clause.starts_with(['？', '?']) {
        return false;
    }
    // Causal ので and ということで can share the start of a copular form.
    static NONASSERTIVE_COPULA: OnceLock<regex::Regex> = OnceLock::new();
    let copula = NONASSERTIVE_COPULA.get_or_init(|| {
        regex::Regex::new(
            r"(?x)\A(?:
                (?:は\s*)?(?:な(?:い|く|かった|ければ|きゃ)|ありません)
                | す(?:か|[？?]) | は\s*(?:[。？?]|\z) | しょう
                | あれば | あっても | (?:ある|あった|した)(?:ら|なら|場合)
            )",
        )
        .expect("constant explanatory copula pattern")
    });
    !copula.is_match(clause)
}

fn asserts_quotative_consequence(tail: &str, topic: Option<&str>) -> bool {
    if !asserted_causal_continuation(tail) {
        return false;
    }
    let tail = tail.trim_start();
    let clause = tail
        .strip_prefix(['、', '，', ','])
        .unwrap_or(tail)
        .trim_start();
    let Some(first_sentence) = clause.split_inclusive(['。', '！', '!', '？', '?']).next()
    else {
        return false;
    };
    let statement = first_sentence
        .trim_end_matches(['。', '！', '!'])
        .trim_end();
    if statement.is_empty() {
        return false;
    }
    let consequence_is_asserted = match receipt_check(statement) {
        Some(ReceiptCheck::Confirmed) => true,
        Some(ReceiptCheck::Pending) => false,
        None => !statement.ends_with(['？', '?', 'か']) || asks_about_next_action(statement),
    };
    consequence_is_asserted
        && matches!(
            receipt_check_in_continuation(clause, topic, ReceiptCheck::Confirmed),
            ReceiptCheck::Confirmed
        )
}

enum ReceiptCheck {
    Confirmed,
    Pending,
}

const RECEIPT_CHECK_COMPLEMENT: &str = r"(?:と|こと[をはが])";
const COMPLETED_CHECK: &str = r"(?:
    確認(?:(?:でき|し)(?:ました|た)|済み(?:です)?)
    | (?:分か|わか)(?:りました|った)
    | 判明し(?:ました|た)
)";
const RECEIPT_REVIEW_OUTCOME: &str = r"(?:ました|た)(?:ところ|結果)";
const RECEIPT_ACCURACY_QUESTION: &str = r"(?:
    (?:お)?間違い(?:\s*[がは])?\s*(?:ない(?:です)?|なかった|ありません)
    | 合ってい(?:ます|ました|る|た)
    | 本当(?:だ|です)?
)\s*(?:の\s*)?(?:[？?]|か(?:[^ら]|\z))";

const RECEIPT_ADVERB: &str = r"(?:実際に|確かに|既に|すでに)";

fn completed_check_suffix(separator: &str) -> String {
    format!(r"(?:{separator}{RECEIPT_CHECK_COMPLEMENT}{separator}{COMPLETED_CHECK})?")
}

fn receipt_check(text: &str) -> Option<ReceiptCheck> {
    static RECEIPT_VERIFICATION: OnceLock<regex::Regex> = OnceLock::new();
    let verification = RECEIPT_VERIFICATION.get_or_init(|| {
        let separator = r"[\s、，,]*";
        let factuality = r"(?:本当に|実際に)";
        // An addressee can precede the topic. A destination such as 共有先
        // remains a separate topic.
        let addressee = r"(?:[おご]?[\p{Han}\p{Katakana}ー]+(?:者|さん|様)|担当|先方)に[はも]?";
        let modifiers = format!(r"(?:(?:念のため|次[はに]|直接(?:に)?|{factuality}){separator})*");
        let sender = receipt_sender(separator);
        regex::Regex::new(&format!(
            r"(?x)\A
                {modifiers}(?:{addressee}{separator}{modifiers})?
                (?:
                    (?:{RECEIPT_REFERENCE}\s*)?(?P<topic>{RECEIPT_MESSAGE})[がはを]
                    {separator}(?:{sender})?(?:{factuality}{separator})?{RECEIPT_POSITIVE}\s*
                    (?:
                        {RECEIPT_CHECK_COMPLEMENT}{separator}
                            (?:(?P<confirmation>{COMPLETED_CHECK})|確認(?:でき|し|す|済み))
                        | ら|なら|場合
                        | (?:の\s*)?(?:[？?]|(?P<question>か)(?:[^ら]|\z))
                    )
                    | 間違い(?:\s*[がは])?\s*(?:なければ|なかったら|ない(?:なら|場合))
                    | 合って(?:いれば|いたら|いる(?:なら|場合))
                    | {RECEIPT_ACCURACY_QUESTION}
                )",
        ))
        .expect("constant receipt verification pattern")
    });
    let check = verification.captures(text)?;
    let topic = check.name("topic").map(|m| m.as_str());
    let confirmed = if let (Some(question), Some(topic)) = (check.name("question"), topic) {
        reports_receipt_check_result(&text[question.end()..], topic)
    } else {
        check
            .name("confirmation")
            .is_some_and(|m| asserted_receipt_result(text, m, topic, ReceiptCheck::Confirmed))
    };
    Some(if confirmed {
        ReceiptCheck::Confirmed
    } else {
        ReceiptCheck::Pending
    })
}

fn reports_receipt_check_result(tail: &str, topic: &str) -> bool {
    static CHECK_RESULT: OnceLock<regex::Regex> = OnceLock::new();
    let pattern = CHECK_RESULT.get_or_init(|| {
        let separator = r"[\s、，,]*";
        let adverb = format!(r"(?:{RECEIPT_ADVERB}{separator})?");
        let result_topic = format!(
            r"(?:{RECEIPT_REFERENCE}\s*)?(?P<result_topic>{RECEIPT_MESSAGE})[がはを]{separator}",
        );
        let verification = completed_check_suffix(separator);
        regex::Regex::new(&format!(
            r"(?x)\A
                {separator}(?:どうか{separator})?(?:を{separator})?
                (?:確認し|調べ|確かめ){RECEIPT_REVIEW_OUTCOME}{separator}
                (?:{adverb}{result_topic})?
                {adverb}(?:(?P<positive>{RECEIPT_POSITIVE})|{RECEIPT_NEGATIVE}){verification}",
        ))
        .expect("constant receipt check outcome pattern")
    });
    let Some(result) = pattern.captures(tail) else {
        return false;
    };
    let predicate = result.get(0).expect("the matched receipt outcome");
    let initial = if result.name("positive").is_some() {
        ReceiptCheck::Confirmed
    } else {
        ReceiptCheck::Pending
    };
    result
        .name("result_topic")
        .is_none_or(|m| m.as_str() == topic)
        && asserted_receipt_result(tail, predicate, Some(topic), initial)
}

fn asserted_receipt_result(
    sentence: &str,
    predicate: regex::Match<'_>,
    topic: Option<&str>,
    initial: ReceiptCheck,
) -> bool {
    let ending = &sentence[predicate.end()..];
    match receipt_clause_boundary(ending, predicate.as_str()) {
        // The next sentence can qualify the same receipt just as a following
        // clause does. Only a clause about that message changes the result.
        Some(ReceiptBoundary::End) => matches!(
            receipt_check_in_continuation(next_sentence_about_receipt(ending), topic, initial),
            ReceiptCheck::Confirmed
        ),
        Some(ReceiptBoundary::Continues(tail)) => matches!(
            receipt_check_in_continuation(tail, topic, initial),
            ReceiptCheck::Confirmed
        ),
        None => false,
    }
}

/// The sentence after a receipt report, without its opening connective.
fn next_sentence_about_receipt(ending: &str) -> &str {
    let mut next = ending
        .trim_start()
        .trim_start_matches(['。', '！', '!'])
        .trim_start();
    while let Some((sentence, rest)) = next.split_once(SENTENCE_ENDS) {
        if !["聞きました", "尋ねました", "確認しました"]
            .iter()
            .any(|verb| {
                sentence
                    .trim_end()
                    .strip_suffix(verb)
                    .is_some_and(|subject| {
                        subject.ends_with('に')
                            || subject.ends_with("にも")
                            || subject.ends_with("から")
                    })
            })
        {
            break;
        }
        next = rest.trim_start();
    }
    for connective in [
        "ただし",
        "けれども",
        "ところが",
        "しかしながら",
        "しかし",
        "ですが",
        "だが",
        "とはいえ",
        "とは言え",
        "なお",
        "ただ",
        "でも",
    ] {
        if let Some(clause) = next.strip_prefix(connective) {
            let paused = trim_receipt_pause(clause);
            // ただちに and なおさら share the start of a connective.
            if paused.len() < clause.len()
                || !clause.starts_with(|ch: char| ('\u{3041}'..='\u{309f}').contains(&ch))
            {
                return paused;
            }
        }
    }
    next
}

fn receipt_check_in_continuation(
    continuation: &str,
    topic: Option<&str>,
    mut status: ReceiptCheck,
) -> ReceiptCheck {
    static RECEIPT_CONTINUATION: OnceLock<(regex::Regex, regex::Regex)> = OnceLock::new();
    let (pattern, reported_identity) = RECEIPT_CONTINUATION.get_or_init(|| {
        let separator = r"[\s、，,]*";
        let receipt_verb = RECEIPT_POSITIVE;
        let reference_kind = RECEIPT_REFERENCE;
        let message = format!(r"{RECEIPT_MESSAGE}|件");
        let reference = format!(r"(?P<reference_kind>{reference_kind})\s*(?P<reference>{message})");
        let formal_receipt = r"(?:受領|受信)し";
        let receiving_past = format!(
            r"(?:受け(?:取(?:った|りました)|た|ました)|{formal_receipt}(?:た|ました))"
        );
        let implicit_subject = format!(r"(?:{receipt_verb}\s*(?:の|もの)|それ)[はが]");
        let subject = format!(
            r"(?:(?P<subject_kind>{reference_kind})\s*(?P<subject_reference>{message})[はがも]
                |{implicit_subject})"
        );
        let other = format!(r"(?:別件(?:の{RECEIPT_MESSAGE})?|別の(?:{RECEIPT_MESSAGE}|件))");
        let verified_receipt_suffix = completed_check_suffix(separator);
        let identity_copula = r"(?:だ|である)";
        let quoted_identity = format!(r"{identity_copula}とは?");
        let nominalized_identity =
            format!(r"(?:である|{identity_copula}{separator}という)こと[をはが]");
        let identity_report = format!(
            r"と{separator}(?:のこと(?:でした|です)|いう{separator}報告[がは]{separator}{receipt_verb})"
        );
        // Both identities use the same predicate ending. The subject and topic
        // determine which receipt a confirmed identity updates.
        let confirmed_identity = format!(
            r"(?:(?:{quoted_identity}|{nominalized_identity}){separator}{COMPLETED_CHECK}
                |(?:でした|です|だった|だ))
                (?:{separator}{identity_report})?"
        );
        let different_receipt = format!(r"{other}{confirmed_identity}");
        let identity_denial = format!(
            r"(?:では|じゃ)(?:ありません(?:でした)?|なかった|ない(?:です)?
                |なく{separator}{different_receipt})"
        );
        // Time and place adjuncts can come between a marked subject and its verb.
        // Keep the search within that predicate, before any other marked subject.
        let noun = r"[\p{Han}\p{Katakana}ー0-9０-９]+";
        let adjuncts = format!(
            r"(?:(?:(?:同じ|ほぼ)?{noun}(?:の{noun})*(?:に|で|から|まで)[はも]?
                |先ほど|別途|{RECEIPT_ADVERB}|[今昨][朝日夜晩]){separator})*"
        );
        let marked_topic = format!(r"[はがもを]{separator}{adjuncts}");
        let other_origin =
            format!(r"(?:別の|他の)\s*[\p{{Han}}\p{{Katakana}}ー]+からも{separator}");
        let other_arrival = format!(
            r"(?:(?:{receipt_verb}|(?:届いて|来て)おり(?:ました|ます)){verified_receipt_suffix}
                |(?P<arrival_link>(?:届いて|来て)(?:いて|おり)|届き|あり))"
        );
        let receiving_stem = format!(r"(?:受け取って|{formal_receipt}て)");
        let other_reception = format!(
            r"(?:(?:{receiving_past}|{receiving_stem}(?:い(?:る|た|ます|ました)|おり(?:ます|ました)))
                    {verified_receipt_suffix}
                |(?P<receiving_link>{receiving_stem}(?:いて|おり)?|受け取り|{formal_receipt}))"
        );
        let negative = NEGATED_PREDICATE_SUFFIX;
        let embedded_question = r"(?:なの|の)?か(?:どうか)?[はをが]?";
        let uncertain = format!(
            r"(?:{embedded_question}|{quoted_identity}){separator}(?:まだ{separator})?
                (?:
                    確認(?:(?:できて|して|されて)は?い|でき){negative}
                    | (?:分か|わか)(?:りません(?:でした)?|らなかった|らない|っては?い{negative})
                    | (?:未確認|確認中|不明)(?:でした|です)?
                )"
        );
        // The comparison is part of the predicate when a subject precedes it.
        let comparison = format!(r"(?:{reference_kind})\s*(?:{message}){separator}");
        // Read the reporter and review lead-in before deciding what the receipt clause asserts.
        let lead_in = receipt_clause_lead_in(separator);
        let pattern = regex::Regex::new(&format!(
            r"(?x)\A{separator}{lead_in}
                (?:
                    (?:
                        (?:(?:別の|追加の|他の|別件の)\s*|{other_origin})
                            (?P<other_topic>{RECEIPT_MESSAGE})
                        | (?P<other_case>別件)
                    ){separator}
                        (?:[はがも]{separator}{adjuncts}{other_arrival}
                            |[はもを]{separator}{adjuncts}{other_reception})
                    | {subject}{separator}
                        (?:{different_receipt}
                            | {comparison}(?:{identity_denial}|{uncertain}
                                |(?P<identified>{confirmed_identity}))
                        )
                    | {different_receipt}
                    | {reference}{separator}
                        (?:
                            (?:{marked_topic}{receipt_verb}{separator})?{uncertain}
                            | {marked_topic}(?:まだ{separator})?{RECEIPT_NEGATIVE}
                                {verified_receipt_suffix}
                            | {identity_denial}
                            | (?P<confirmed>
                                {confirmed_identity}
                                | {marked_topic}{receipt_verb}{verified_receipt_suffix}
                            )
                            | (?P<topic_only>[はがもを])
                        )
                    | (?P<implicit_topic_only>{implicit_subject})
                )",
        ))
        .expect("constant receipt continuation pattern");
        let reported_identity = regex::Regex::new(&format!(r"(?x){identity_report}\z"))
            .expect("constant identity report suffix");
        (pattern, reported_identity)
    });

    // A competing topic needs its own asserted receipt. A mention of another
    // item in a question, denial or condition leaves the reference in place.
    let mut other_topic = None;
    let mut sentences = continuation.split_inclusive(['。', '！', '？', '!', '?']);
    let mut rest = sentences.next().unwrap_or_default();
    while !rest.is_empty() {
        let Some(clause) = pattern.captures(rest) else {
            rest = after_receipt_separator(rest);
            continue;
        };
        let matched = clause.get(0).expect("the matched receipt clause");
        let ending = rest[matched.end()..].trim_start();
        let topic_only =
            clause.name("topic_only").is_some() || clause.name("implicit_topic_only").is_some();
        let receipt_link =
            clause.name("arrival_link").is_some() || clause.name("receiving_link").is_some();
        let questioned = !topic_only
            && ending
                .strip_prefix(RECEIPT_COMMAS)
                .is_some_and(asks_about_stated_receipt);
        let linked_receipt = !questioned && receipt_link && pattern.is_match(ending);
        let boundary = receipt_clause_boundary(ending, matched.as_str());

        if reported_identity.is_match(matched.as_str()) {
            let correction = match boundary {
                Some(ReceiptBoundary::Continues(next)) => Some(next),
                // Only an explicit withdrawal can connect this report to the next sentence.
                Some(ReceiptBoundary::End) => sentences.next(),
                None => None,
            };
            if let Some(after_retraction) = correction.and_then(retracted_identity_report_tail) {
                rest = after_retraction;
                continue;
            }
        }

        rest = if topic_only {
            after_receipt_separator(trim_receipt_pause(ending))
        } else if questioned {
            ""
        } else if linked_receipt {
            ending
        } else if let Some(ReceiptBoundary::Continues(tail)) = boundary {
            tail
        } else {
            after_receipt_separator(ending)
        };
        let asserted = !questioned
            && (linked_receipt
                || matches!(boundary, Some(ReceiptBoundary::Continues(_)))
                || !receipt_link && matches!(boundary, Some(ReceiptBoundary::End)));

        if let Some(other) = clause
            .name("other_topic")
            .or_else(|| clause.name("other_case"))
        {
            if asserted {
                other_topic = Some(other.as_str());
            }
            continue;
        }

        // A named comparison in the predicate does not replace the subject.
        let about_original = if let Some(reference) = clause
            .name("subject_reference")
            .or_else(|| clause.name("reference"))
        {
            let reference = reference.as_str();
            let kind = clause
                .name("subject_kind")
                .or_else(|| clause.name("reference_kind"))
                .map(|m| m.as_str());
            let scope = match kind {
                Some("元の") => true,
                Some("同じ") => other_topic.is_none(),
                _ => other_topic.is_none_or(|other| other != reference && reference != "件"),
            };
            scope && topic.is_none_or(|t| t == reference || reference == "件")
        } else {
            other_topic.is_none()
        };
        if about_original && (topic_only || asserted || questioned) {
            other_topic = None;
            if !topic_only {
                let confirmed =
                    clause.name("confirmed").is_some() || clause.name("identified").is_some();
                status = if asserted && confirmed {
                    ReceiptCheck::Confirmed
                } else {
                    ReceiptCheck::Pending
                };
            }
        }
    }
    status
}

fn receipt_review_lead_in(separator: &str) -> String {
    let manner = r"よく|詳しく|改めて";
    format!(
        r"(?:(?:{manner}){separator})?(?:
            (?:見|調べ|確かめ)(?:ると|て|{RECEIPT_REVIEW_OUTCOME})
            |(?:照合|(?:再)?確認)(?:すると|し(?:て|{RECEIPT_REVIEW_OUTCOME}))
        )"
    )
}

fn receipt_clause_lead_in(separator: &str) -> String {
    let writer = r"(?:私|わたし|わたくし)[はがも]";
    let introduction = r"実は|実際は|念のため(?:に)?";
    let review = receipt_review_lead_in(separator);
    format!(r"(?:(?:{writer}|{introduction}|{review}){separator})*")
}

fn retracted_identity_report_tail(next: &str) -> Option<&str> {
    static RETRACTION: OnceLock<regex::Regex> = OnceLock::new();
    let predicate = RETRACTION
        .get_or_init(|| {
            let separator = r"[\s、，,]*";
            let lead_in = receipt_clause_lead_in(separator);
            let withdrawal = withdrawal_predicate(separator);
            let verification = completed_check_suffix(separator);
            regex::Regex::new(&format!(
                r"(?x)\A{separator}{lead_in}(?:その|この)\s*報告
                    (?:{withdrawal}|[はが]{separator}(?:誤り|間違い)(?:でした|だった|です|だ))
                    {verification}",
            ))
            .expect("constant identity report retraction pattern")
        })
        .find(next)?;
    match receipt_clause_boundary(&next[predicate.end()..], predicate.as_str())? {
        ReceiptBoundary::End => Some(""),
        ReceiptBoundary::Continues(tail) => Some(tail),
    }
}

fn after_receipt_separator(text: &str) -> &str {
    static SEPARATOR: OnceLock<regex::Regex> = OnceLock::new();
    SEPARATOR
        .get_or_init(|| {
            // A subject can take が too. Look for a polite or plain predicate
            // ending before treating an unpunctuated が as a conjunction.
            regex::Regex::new(
                r"(?x)[、，,]|ので|
                    (?:です|でした|ます|ました|ません|ない|なかった|
                       [いしっ]た|[いん]だ|\p{Han}た|[てで]いる)が",
            )
            .expect("constant receipt clause separator")
        })
        .find(text)
        .map_or("", |m| &text[m.end()..])
}

fn asks_about_next_action(statement: &str) -> bool {
    // Direct questions can depend on a reported receipt as an established fact.
    // Require an action predicate for this use of the quotative frame.
    static NEXT_ACTION_QUESTION: OnceLock<regex::Regex> = OnceLock::new();
    NEXT_ACTION_QUESTION
        .get_or_init(|| {
            let action = r"(?:共有|転送|送付|連絡|回答|返信|提出|何を|どう)";
            let acceptable = r"(?:よろしい|よい|いい)(?:です|でしょう)";
            regex::Regex::new(&format!(
                r"(?x)(?:
                    (?:{action}し|送り)(?:ます|ましょう)
                    | (?:{action}して|送って)も?{acceptable}
                    | (?:{action}すれ|送れ)ば{acceptable}
                )か\s*[？?]?\z",
            ))
            .expect("constant next action question pattern")
        })
        .is_match(statement)
}

fn confirms_receipt_fact(fact: &str, topic: Option<&str>) -> bool {
    static CONFIRMATION: OnceLock<regex::Regex> = OnceLock::new();
    CONFIRMATION
        .get_or_init(|| {
            regex::Regex::new(
                r"(?x)\A(?:
                    [はがを][\s、]*確認済み(?:です)?
                    | [はを][\s、]*確認し(?:ました|た)
                    | [はが][\s、]*確認され(?:ました|た)
                )",
            )
            .expect("constant fact confirmation pattern")
        })
        .find(fact)
        .is_some_and(|confirmed| {
            asserted_receipt_result(fact, confirmed, topic, ReceiptCheck::Confirmed)
        })
}

pub fn analyze(text: &str) -> Result<Analysis, Error> {
    check(text)?;
    let (prose, headings, lists, strong_spans) = prose_ranges(text);
    let notice = additional_notice_before_request(text, &prose);
    let mut quotes = quote_ranges(text, &prose);
    quotes.extend(url_re().find_iter(text).map(|m| m.range()));
    let prose = editable_ranges(prose, &mut quotes);
    let mut findings = Vec::new();
    let mut limited = false;
    let mut add = |range: Range<usize>, rule: &str, why: &str, action: &str| {
        if findings.len() >= MAX_FINDINGS {
            limited = true;
            return;
        }
        findings.push(Finding {
            rule: rule.into(),
            start: locate(text, range.start),
            end: locate(text, range.end),
            explanation: why.into(),
            review_action: action.into(),
        });
    };
    let plain = visible(text);
    if plain
        .lines()
        .next()
        .is_some_and(|line| line.starts_with("状態: 完了") || line.starts_with("状態：完了"))
    {
        for r in &prose {
            let s = &text[r.clone()];
            for marker in ["未完了", "まだ実行していません", "これから確認"] {
                for (at, _) in s.match_indices(marker) {
                    add(
                        r.start + at..r.start + at + marker.len(),
                        "reader.status_alignment",
                        "完了と書いた範囲に、残っている作業が含まれていないか確認してください。",
                        "終わった作業と残っている作業が分かるように、状態と本文をそろえてください。",
                    );
                }
            }
        }
    }
    for range in &prose {
        let s = &text[range.clone()];
        let character_length = s.chars().count();
        for m in kanji_run_re().find_iter(s) {
            add(
                range.start + m.start()..range.start + m.end(),
                "reader.noun_relationship",
                "漢字が長く続いています。名称や専門用語か、名詞を重ねて動作を説明している箇所かを確認してください。",
                "名称は保ってください。動作の説明なら、誰が何をするか分かっている範囲で動詞を使って書けます。",
            );
        }
        for m in identifiers().find_iter(s) {
            if character_length < 32 {
                add(
                    range.start + m.start()..range.start + m.end(),
                    "reader.identifier_meaning",
                    "短い説明に内部の番号があります。読み手に何を指すか伝わるか確認してください。",
                    "参照番号に加え、何を選ぶか、選ぶと何が起きるかを添えてください。",
                );
            }
        }
        for word in ["ローカル", "既定", "フォールバック", "見送り"] {
            for (at, _) in s.match_indices(word) {
                add(
                    range.start + at..range.start + at + word.len(),
                    "reader.ambiguous_term",
                    "読み手によって指す場所や動作が変わる語です。",
                    "何を指すかが前後から分かるなら残し、不明なら具体的な説明を添えてください。",
                );
            }
        }
        if s.matches('の').count() >= 4 && character_length >= 24 {
            add(
                range.clone(),
                "reader.noun_relationship",
                "「の」が多い箇所です。前に戻って読み直さなくても、どの語がどれにかかるか分かるか確かめてください。",
                "確定している主体と動作を動詞で書けるか確認し、名前や引用は変えないでください。",
            );
        }
        for marker in ["推進してまいります", "展開を実施"] {
            for (at, _) in s.match_indices(marker) {
                add(
                    range.start + at..range.start + at + marker.len(),
                    "reader.action_visibility",
                    "何を進めるのか、何を実行したのかが具体的に伝わるか確認してください。",
                    "敬語かため口かは変えず、確定した主体と動作を具体的に示してください。",
                );
            }
        }
        for unit in s.split_inclusive(['。', '！', '？', '\n']) {
            if unit.chars().count() > 80 {
                let at = unit.as_ptr() as usize - s.as_ptr() as usize;
                add(
                    range.start + at..range.start + at + unit.len(),
                    "reader.long_relationship",
                    "長い文です。どの条件で何が起きるか、読んで分かるか確認してください。",
                    "意味のつながる語句や節を保ち、話題や主体が変わる箇所で区切れるか確認してください。\n文字数だけを理由に分割したり、情報を削ったりしないでください。",
                );
            }
        }
    }
    let lead = prose.first().map(|r| &text[r.clone()]).unwrap_or("");
    if (lead.starts_with("背景として") || lead.starts_with("今回の背景"))
        && let Some(r) = prose.first()
    {
        add(
            r.clone(),
            "reader.result_location",
            "背景から始まっています。結果や依頼を知りたい読み手が、そこまでたどり着けるか確認してください。",
            "読み手が知りたい結果や必要な操作を先に置けるか確認し、理解に欠かせない前提は保ってください。",
        );
    } else if let Some(opening) = notice {
        add(
            opening,
            "reader.result_location",
            "読み手への依頼は、追加の対応を知らせる文のあとにあります。",
            "次の文の依頼を、条件も含めて先に伝えられるか確認してください。",
        );
    }
    findings.sort_by_key(|f| (f.start.byte, f.end.byte));
    let chars = plain.chars().filter(|c| !c.is_whitespace()).count();
    let sentence_text = visible_with_breaks(text, false);
    let sentence_lengths: Vec<usize> = sentence_text
        .split(['。', '！', '？', '\n'])
        .map(|s| s.chars().filter(|c| !c.is_whitespace()).count())
        .filter(|n| *n > 0)
        .collect();
    let kanji_count = plain
        .chars()
        .filter(|c| matches!(*c as u32, 0x3400..=0x4DBF | 0x4E00..=0x9FFF | 0x20000..=0x323AF))
        .count();
    let metrics = Metrics {
        visible_characters: chars,
        sentence_units: sentence_lengths.len(),
        mean_sentence_length: if sentence_lengths.is_empty() {
            0.0
        } else {
            sentence_lengths.iter().sum::<usize>() as f64 / sentence_lengths.len() as f64
        },
        sentence_lengths,
        comma_count: plain.matches('、').count(),
        kanji_count,
        kanji_ratio: if chars == 0 {
            0.0
        } else {
            kanji_count as f64 / chars as f64
        },
        headings,
        lists,
        strong_spans,
    };
    Ok(Analysis {
        metrics,
        findings,
        findings_limited: limited,
        interpretation:
            "指摘された箇所の前後を読み、読み手が迷うところを見直してください。\n書き手が人間かAIかの判定や、内容の正しさの確認には使えません。"
                .into(),
    })
}

pub fn features() -> Value {
    json!({"version":env!("CARGO_PKG_VERSION"),"max_text_bytes":MAX_TEXT_BYTES,"automatic_rewrite":false,"authorship_detection":false,"rules":["reader.result_location","reader.identifier_meaning","reader.ambiguous_term","reader.noun_relationship","reader.action_visibility","reader.long_relationship","reader.status_alignment"],"metrics":["visible_characters","sentence_units","sentence_lengths","mean_sentence_length","comma_count","kanji_count","kanji_ratio","headings","lists","strong_spans"]})
}
pub fn plan(text: &str, context: &str) -> Result<Value, Error> {
    check(context)?;
    let report = analyze(text)?;
    Ok(
        json!({"original":text,"context":context,"analysis":report,"performs_rewrite":false,"steps":[
            "渡された資料を読み、誰に何を知らせ、何を頼むのかを確かめる。",
            "元の事実、数量、日時、期限、条件、例外、否定、比較の向き、確かさ、依頼や決定の強さを控える。",
            "指摘された箇所の前後を読む。\n理解を妨げる表現を直し、自然な表現は残す。\n同じ説明や長い前置きは、事実や条件を落とさずに短くまとめてよい。",
            "読み手が知りたい結果や必要な操作を先に伝え、分かる範囲で主語と動作を具体的に示す。",
            "元の質問が分かる場合は、答える範囲を照らし合わせる。質問に答えない段落や頼まれていない助言を省き、答えに必要な条件や注意は残す。",
            "分からない主体や理由、架空の実績や経験を補わず、未確定の点はそのまま示す。",
            "敬語かため口かで良し悪しを判断しない。\n日本語の本文は、原則として句点「。」のあとで改行する。\n一続きで読む意味がある短い文は同じ行に置いてよい。\n補足は次の行に置き、必要なら「※」を付ける。\n別の話題に移るところで空行を入れる。\n意味のある段落の切れ目や箇条書きは元の形を優先する。",
            "コード、URL、引用、名前、正確な値を保ったうえで、改稿と原文を見比べて意味の変化を確認する。"
        ]}),
    )
}
fn numeric_fragments(text: &str) -> Vec<String> {
    numeric_re()
        .find_iter(text)
        .map(|m| m.as_str().to_owned())
        .collect()
}
fn meaning_markers(text: &str) -> BTreeMap<&'static str, usize> {
    [
        "場合",
        "だけ",
        "除く",
        "しません",
        "しない",
        "かもしれ",
        "必要",
        "必ず",
        "ください",
        "予定",
        "できる",
        "できます",
        "まで",
        "より",
    ]
    .into_iter()
    .map(|s| (s, text.matches(s).count()))
    .collect()
}
pub fn compare(original: &str, rewrite: &str) -> Result<Value, Error> {
    check(original)?;
    check(rewrite)?;
    let mut prefix = 0;
    for (a, b) in original.chars().zip(rewrite.chars()) {
        if a != b {
            break;
        }
        prefix += a.len_utf8();
    }
    let (mut o_end, mut r_end) = (original.len(), rewrite.len());
    for (a, b) in original[prefix..]
        .chars()
        .rev()
        .zip(rewrite[prefix..].chars().rev())
    {
        if a != b {
            break;
        }
        o_end -= a.len_utf8();
        r_end -= b.len_utf8();
    }
    Ok(
        json!({"changed":original != rewrite,"changed_region":{"original_start":locate(original,prefix),"original_end":locate(original,o_end),"rewrite_start":locate(rewrite,prefix),"rewrite_end":locate(rewrite,r_end)},
        "numeric_fragments_changed":numeric_fragments(original)!=numeric_fragments(rewrite),"numeric_fragments_original":numeric_fragments(original),"numeric_fragments_rewrite":numeric_fragments(rewrite),
        "listed_marker_counts_changed":meaning_markers(original)!=meaning_markers(rewrite),"original_markers":meaning_markers(original),"rewrite_markers":meaning_markers(rewrite),
        "comparison_scope":"数字や漢数字を抜き出し、対応する単位や「以上」などが直後にあれば一緒に比べます。比べる順序は文章に出てくる順です。\n対象外の数量表現もあります。語の件数だけでは意味が保たれたかは分かりません。",
        "original_analysis":analyze(original)?,"rewrite_analysis":analyze(rewrite)?,"semantic_equality":"not_established","review":"最初に変わった箇所から、最後に変わった箇所までを一つの範囲で示します。\n語の数が同じでも条件や主体が変わることがあるため、原文と改稿の全文を読み比べてください。"}),
    )
}
pub fn dispatch(input: &Value) -> Result<Value, Error> {
    let obj = input
        .as_object()
        .ok_or(Error("入力には JSON オブジェクトを指定してください。"))?;
    let action = obj
        .get("action")
        .and_then(Value::as_str)
        .ok_or(Error("action に操作名を文字列で指定してください。"))?;
    let fields: &[&str] = match action {
        "rewrite" => &[
            "action", "text", "profile", "preserve", "context", "question",
        ],
        "analyze" => &["action", "text"],
        "compare" => &["action", "original", "rewrite"],
        "plan" => &["action", "text", "context"],
        "features" => &["action", "text"],
        "style_learn" => &["action", "examples", "profile"],
        "style_review" => &["action", "text", "profile"],
        _ => return Err(Error("action に未対応の操作が指定されています。")),
    };
    if obj.keys().any(|key| !fields.contains(&key.as_str())) {
        return Err(Error("この action で使える項目だけを指定してください。"));
    }
    let required = |key| {
        obj.get(key)
            .and_then(Value::as_str)
            .ok_or(Error("必要な文章を文字列で指定してください。"))
    };
    match action {
        "analyze" => serde_json::to_value(analyze(required("text")?)?)
            .map_err(|_| Error("結果を変換できません。")),
        "rewrite" => rewrite::run(input),
        "compare" => compare(required("original")?, required("rewrite")?),
        "style_learn" => style::learn(input),
        "style_review" => style::review(input),
        "plan" => {
            let context = if obj.contains_key("context") {
                required("context")?
            } else {
                ""
            };
            plan(required("text")?, context)
        }
        _ => {
            if obj.contains_key("text") {
                Ok(json!({"definitions":features(),"metrics":analyze(required("text")?)?.metrics}))
            } else {
                Ok(features())
            }
        }
    }
}
