//! Quick insert: inline `{token}` auto-expansion and `{` live completion candidates.
//!
//! Pure text logic with no UI dependencies. Expanded values are plain text / standard Markdown,
//! keeping `.md` files free of proprietary syntax.

use std::ops::Range;

use chrono::{DateTime, Datelike, Days, FixedOffset, Local, Months, NaiveDate, Weekday};

use crate::{
    FormatEdit, Selection,
    markdown::{Span, SpanKind},
    motion,
};

/// Maximum characters between `{` and the caret/closing brace to consider as a quick-insert token.
const MAX_QUERY_CHARS: usize = 24;

/// Preset date formats for `{date}`, `{today}`, `{yesterday}`, `{tomorrow}`, `{datetime}`, and
/// `{date±Nu}` offsets.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum DateFormat {
    /// `2026-12-25`
    #[default]
    Iso,
    /// `2026/12/25`
    Slash,
    /// `2026.12.25`
    Dot,
    /// `2026年12月25日`
    Cjk,
}

impl DateFormat {
    pub const ALL: &'static [Self] = &[Self::Iso, Self::Slash, Self::Dot, Self::Cjk];

    pub const fn id(self) -> &'static str {
        match self {
            Self::Iso => "iso",
            Self::Slash => "slash",
            Self::Dot => "dot",
            Self::Cjk => "cjk",
        }
    }

    pub fn from_id(id: &str) -> Option<Self> {
        Self::ALL.iter().copied().find(|f| f.id() == id)
    }

    pub const fn strftime(self) -> &'static str {
        match self {
            Self::Iso => "%Y-%m-%d",
            Self::Slash => "%Y/%m/%d",
            Self::Dot => "%Y.%m.%d",
            Self::Cjk => "%Y年%m月%d日",
        }
    }

    pub fn format_date(self, date: NaiveDate) -> String {
        date.format(self.strftime()).to_string()
    }
}

/// Preset time formats for `{time}` and `{datetime}`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum TimeFormat {
    /// `13:48`
    #[default]
    Hm,
    /// `13:48:25`
    Hms,
}

impl TimeFormat {
    pub const ALL: &'static [Self] = &[Self::Hm, Self::Hms];

    pub const fn id(self) -> &'static str {
        match self {
            Self::Hm => "hm",
            Self::Hms => "hms",
        }
    }

    pub fn from_id(id: &str) -> Option<Self> {
        Self::ALL.iter().copied().find(|f| f.id() == id)
    }

    pub const fn strftime(self) -> &'static str {
        match self {
            Self::Hm => "%H:%M",
            Self::Hms => "%H:%M:%S",
        }
    }
}

/// User-facing preferences for quick insert.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct QuickInsertConfig {
    pub enabled: bool,
    pub date_format: DateFormat,
    pub time_format: TimeFormat,
}

impl Default for QuickInsertConfig {
    fn default() -> Self {
        Self {
            enabled: true,
            date_format: DateFormat::default(),
            time_format: TimeFormat::default(),
        }
    }
}

/// Runtime inputs for evaluating dynamic quick-insert tokens deterministically.
#[derive(Clone, Debug)]
pub struct ExpandContext<'a> {
    pub now: DateTime<FixedOffset>,
    pub chinese: bool,
    /// Display title of the open note (file stem with leading emoji icon stripped).
    pub note_title: Option<&'a str>,
    /// File stem of the open note (without `.md`, keeping any leading emoji icon).
    pub note_filename: Option<&'a str>,
    pub date_format: DateFormat,
    pub time_format: TimeFormat,
}

impl<'a> ExpandContext<'a> {
    /// Builds a context from the current local clock and `config`.
    pub fn now(
        config: QuickInsertConfig,
        chinese: bool,
        note_title: Option<&'a str>,
        note_filename: Option<&'a str>,
    ) -> Self {
        Self {
            now: Local::now().fixed_offset(),
            chinese,
            note_title,
            note_filename,
            date_format: config.date_format,
            time_format: config.time_format,
        }
    }

    /// Formats the current date according to `date_format`.
    pub fn format_date(&self) -> String {
        self.date_format.format_date(self.now.date_naive())
    }

    /// Formats the current time according to `time_format`.
    pub fn format_time(&self) -> String {
        self.now.format(self.time_format.strftime()).to_string()
    }

    /// Formats the current date and time separated by a space.
    pub fn format_datetime(&self) -> String {
        format!("{} {}", self.format_date(), self.format_time())
    }
}

/// Returns whether `c` is an accepted quick-insert opening brace (`{` or full-width `｛`).
pub fn is_opening_brace(c: char) -> bool {
    matches!(c, '{' | '\u{FF5B}')
}

/// Returns whether `c` is an accepted quick-insert closing brace (`}` or full-width `｝`).
pub fn is_closing_brace(c: char) -> bool {
    matches!(c, '}' | '\u{FF5D}')
}

/// Returns whether `s` is a single closing brace character (`"}"` or `"｝"`).
pub fn is_closing_brace_str(s: &str) -> bool {
    matches!(s, "}" | "\u{FF5D}")
}

/// Semantic category for choosing an icon in the completion popover.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CandidateKind {
    Date,
    Time,
    DateTime,
    RelativeDate,
    Week,
    Timestamp,
    Note,
}

/// One built-in token entry offered by the `{` completion popover.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct QuickInsertCandidate {
    /// Canonical token name without braces (e.g. `"date"`, `"date+1d"`).
    pub token: String,
    /// Stable i18n key suffix (e.g. `"date"`, `"date_offset"`).
    pub label_id: &'static str,
    pub kind: CandidateKind,
    /// Live evaluated preview string inserted when accepted.
    pub value: String,
}

/// Active `{query` trigger at the caret for the live completion popover.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct QuickInsertTrigger {
    /// Byte range from the opening `{` / `｛` up to the caret.
    pub range: Range<usize>,
    /// Query text typed after the opening brace.
    pub query: String,
}

struct BuiltinSpec {
    token: &'static str,
    label_id: &'static str,
    kind: CandidateKind,
    aliases: &'static [&'static str],
    keywords: &'static [&'static str],
}

static BUILTINS: &[BuiltinSpec] = &[
    BuiltinSpec {
        token: "date",
        label_id: "date",
        kind: CandidateKind::Date,
        aliases: &["today"],
        keywords: &["日期", "今天", "今日", "current date"],
    },
    BuiltinSpec {
        token: "time",
        label_id: "time",
        kind: CandidateKind::Time,
        aliases: &[],
        keywords: &["时间", "现在", "当前时间", "clock"],
    },
    BuiltinSpec {
        token: "datetime",
        label_id: "datetime",
        kind: CandidateKind::DateTime,
        aliases: &["now"],
        keywords: &["日期时间", "当前时间", "此刻"],
    },
    BuiltinSpec {
        token: "tomorrow",
        label_id: "tomorrow",
        kind: CandidateKind::RelativeDate,
        aliases: &[],
        keywords: &["明天", "明日", "next day"],
    },
    BuiltinSpec {
        token: "yesterday",
        label_id: "yesterday",
        kind: CandidateKind::RelativeDate,
        aliases: &[],
        keywords: &["昨天", "昨日", "prev day"],
    },
    BuiltinSpec {
        token: "weekday",
        label_id: "weekday",
        kind: CandidateKind::Week,
        aliases: &[],
        keywords: &["星期", "周几", "礼拜", "day of week"],
    },
    BuiltinSpec {
        token: "week",
        label_id: "week",
        kind: CandidateKind::Week,
        aliases: &[],
        keywords: &["周数", "周次", "第几周", "iso week"],
    },
    BuiltinSpec {
        token: "timestamp",
        label_id: "timestamp",
        kind: CandidateKind::Timestamp,
        aliases: &[],
        keywords: &["时间戳", "unix", "epoch"],
    },
    BuiltinSpec {
        token: "title",
        label_id: "title",
        kind: CandidateKind::Note,
        aliases: &[],
        keywords: &["标题", "笔记标题", "note title"],
    },
    BuiltinSpec {
        token: "filename",
        label_id: "filename",
        kind: CandidateKind::Note,
        aliases: &[],
        keywords: &["文件名", "file name"],
    },
];

fn localized_weekday(day: Weekday, chinese: bool) -> &'static str {
    if chinese {
        match day {
            Weekday::Mon => "星期一",
            Weekday::Tue => "星期二",
            Weekday::Wed => "星期三",
            Weekday::Thu => "星期四",
            Weekday::Fri => "星期五",
            Weekday::Sat => "星期六",
            Weekday::Sun => "星期日",
        }
    } else {
        match day {
            Weekday::Mon => "Monday",
            Weekday::Tue => "Tuesday",
            Weekday::Wed => "Wednesday",
            Weekday::Thu => "Thursday",
            Weekday::Fri => "Friday",
            Weekday::Sat => "Saturday",
            Weekday::Sun => "Sunday",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum OffsetUnit {
    Day,
    Week,
    Month,
    Year,
}

fn apply_date_offset(
    base: NaiveDate,
    sign: i8,
    amount: u32,
    unit: OffsetUnit,
) -> Option<NaiveDate> {
    if amount == 0 {
        return Some(base);
    }
    match unit {
        OffsetUnit::Day => {
            if amount > 9999 {
                return None;
            }
            let days = Days::new(u64::from(amount));
            if sign >= 0 {
                base.checked_add_days(days)
            } else {
                base.checked_sub_days(days)
            }
        }
        OffsetUnit::Week => {
            if amount > 9999 {
                return None;
            }
            let days = Days::new(u64::from(amount) * 7);
            if sign >= 0 {
                base.checked_add_days(days)
            } else {
                base.checked_sub_days(days)
            }
        }
        OffsetUnit::Month => {
            if amount > 1200 {
                return None;
            }
            let months = Months::new(amount);
            if sign >= 0 {
                base.checked_add_months(months)
            } else {
                base.checked_sub_months(months)
            }
        }
        OffsetUnit::Year => {
            if amount > 100 {
                return None;
            }
            let months = Months::new(amount * 12);
            if sign >= 0 {
                base.checked_add_months(months)
            } else {
                base.checked_sub_months(months)
            }
        }
    }
}

/// Parses a date offset token such as `date+1d`, `date-7d`, `date+2w`, `today+1m`, `date-1y`.
fn parse_date_offset(lower: &str) -> Option<(i8, u32, OffsetUnit)> {
    let rest = lower
        .strip_prefix("date")
        .or_else(|| lower.strip_prefix("today"))?;
    let (sign, rest) = rest
        .strip_prefix('+')
        .map(|r| (1i8, r))
        .or_else(|| rest.strip_prefix('-').map(|r| (-1i8, r)))?;
    if rest.len() < 2 {
        return None;
    }
    let unit = match rest.as_bytes().last().copied()? {
        b'd' => OffsetUnit::Day,
        b'w' => OffsetUnit::Week,
        b'm' => OffsetUnit::Month,
        b'y' => OffsetUnit::Year,
        _ => return None,
    };
    let num_str = &rest[..rest.len() - 1];
    if num_str.is_empty() || !num_str.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    let amount: u32 = num_str.parse().ok()?;
    (amount > 0).then_some((sign, amount, unit))
}

/// Evaluates `token` (without surrounding braces, ASCII case-insensitive) against `ctx`.
pub fn resolve_token(token: &str, ctx: &ExpandContext<'_>) -> Option<String> {
    let lower = token.to_ascii_lowercase();
    let date = ctx.now.date_naive();
    match lower.as_str() {
        "date" | "today" => Some(ctx.format_date()),
        "time" => Some(ctx.format_time()),
        "datetime" | "now" => Some(ctx.format_datetime()),
        "yesterday" => date
            .checked_sub_days(Days::new(1))
            .map(|d| ctx.date_format.format_date(d)),
        "tomorrow" => date
            .checked_add_days(Days::new(1))
            .map(|d| ctx.date_format.format_date(d)),
        "weekday" => Some(localized_weekday(date.weekday(), ctx.chinese).to_owned()),
        "week" => {
            let iso = date.iso_week();
            Some(format!("{:04}-W{:02}", iso.year(), iso.week()))
        }
        "timestamp" => Some(ctx.now.timestamp().to_string()),
        "title" => ctx.note_title.filter(|s| !s.is_empty()).map(str::to_owned),
        "filename" => ctx
            .note_filename
            .filter(|s| !s.is_empty())
            .map(str::to_owned),
        _ => {
            let (sign, amount, unit) = parse_date_offset(&lower)?;
            let target = apply_date_offset(date, sign, amount, unit)?;
            Some(ctx.date_format.format_date(target))
        }
    }
}

/// Returns whether `offset` is preceded by an odd number of backslashes (i.e. escaped).
fn is_escaped(text: &str, offset: usize) -> bool {
    text[..offset]
        .bytes()
        .rev()
        .take_while(|&b| b == b'\\')
        .count()
        % 2
        == 1
}

/// Returns whether `offset` lies inside an unescaped inline math span (`$...$` or `$$...$$`) on
/// its line, skipping any inline code spans so `` `$` {date} `` is not misclassified.
fn in_inline_math(text: &str, spans: &[Span], offset: usize) -> bool {
    let line = motion::line_range(text, offset);
    let line_str = &text[line.clone()];
    let rel_target = offset - line.start;
    let bytes = line_str.as_bytes();
    let mut i = 0usize;
    let mut open_delim: Option<usize> = None; // Some(1) for `$`, Some(2) for `$$`

    while i < bytes.len() {
        let abs = line.start + i;
        if let Some(code) = spans
            .iter()
            .find(|s| s.kind == SpanKind::Code && s.range.start <= abs && abs < s.range.end)
        {
            i = code.range.end.min(line.end) - line.start;
            continue;
        }
        if bytes[i] == b'\\' {
            i = (i + 2).min(bytes.len());
            continue;
        }
        if bytes[i] == b'$' {
            let run = bytes[i..].iter().take_while(|&&b| b == b'$').count();
            let delim = if run >= 2 { 2 } else { 1 };
            let next_i = i + delim;
            match open_delim {
                None => {
                    // Single `$` followed by whitespace is usually a currency sign, not LaTeX.
                    if delim == 2
                        || line_str
                            .get(next_i..)
                            .and_then(|s| s.chars().next())
                            .is_some_and(|c| !c.is_whitespace())
                    {
                        if rel_target < i {
                            return false;
                        }
                        open_delim = Some(delim);
                    }
                }
                Some(active) if active == delim => {
                    if rel_target >= i {
                        open_delim = None;
                    } else {
                        return true;
                    }
                }
                Some(_) => {}
            }
            i = next_i;
            continue;
        }
        i += 1;
    }

    // Even an unclosed `$...` or `$$...` currently being typed suppresses expansion inside it.
    open_delim.is_some()
}

/// Returns whether quick insert is blocked at the opening brace position `open_pos`.
fn is_blocked(text: &str, spans: &[Span], open_pos: usize) -> bool {
    if is_escaped(text, open_pos) {
        return true;
    }
    if spans.iter().any(|s| {
        matches!(s.kind, SpanKind::CodeBlock | SpanKind::Code)
            && s.range.start <= open_pos
            && open_pos < s.range.end
    }) {
        return true;
    }
    in_inline_math(text, spans, open_pos)
}

/// Attempts to expand a completed `{token}` / `｛token｝` ending right before `caret`.
///
/// Intended to be called immediately after inserting a single closing brace (`}` or `｝`), so the
/// returned [`FormatEdit`] can be applied as its own undo step (allowing one `Ctrl+Z` to restore
/// the literal `{token}`).
pub fn try_expand_at(
    text: &str,
    spans: &[Span],
    caret: usize,
    ctx: &ExpandContext<'_>,
) -> Option<FormatEdit> {
    if caret == 0 || caret > text.len() || !text.is_char_boundary(caret) {
        return None;
    }
    let before_caret = &text[..caret];
    let closer = before_caret.chars().next_back()?;
    if !is_closing_brace(closer) {
        return None;
    }
    let close_start = caret - closer.len_utf8();
    let line = motion::line_range(text, close_start);
    let before_close = &text[line.start..close_start];

    let mut open_pos = None;
    let mut open_len = 0usize;
    let mut chars_seen = 0usize;
    for (i, c) in before_close.char_indices().rev() {
        if is_opening_brace(c) {
            open_pos = Some(line.start + i);
            open_len = c.len_utf8();
            break;
        }
        if c.is_whitespace() || is_closing_brace(c) {
            return None;
        }
        chars_seen += 1;
        if chars_seen > MAX_QUERY_CHARS {
            return None;
        }
    }
    let open_pos = open_pos?;
    let token = &text[open_pos + open_len..close_start];
    if token.is_empty() || is_blocked(text, spans, open_pos) {
        return None;
    }
    let replacement = resolve_token(token, ctx)?;
    let end = open_pos + replacement.len();
    Some(FormatEdit {
        range: open_pos..caret,
        replacement,
        selection: Selection::caret(end),
    })
}

/// Detects an open `{query` or `｛query` immediately before `caret` for the live completion menu.
pub fn trigger(text: &str, spans: &[Span], caret: usize) -> Option<QuickInsertTrigger> {
    if caret == 0 || caret > text.len() || !text.is_char_boundary(caret) {
        return None;
    }
    let line = motion::line_range(text, caret);
    let before = &text[line.start..caret];

    let mut open_pos = None;
    let mut open_len = 0usize;
    let mut chars_seen = 0usize;
    for (i, c) in before.char_indices().rev() {
        if is_opening_brace(c) {
            open_pos = Some(line.start + i);
            open_len = c.len_utf8();
            break;
        }
        if c.is_whitespace() || is_closing_brace(c) {
            return None;
        }
        chars_seen += 1;
        if chars_seen > MAX_QUERY_CHARS {
            return None;
        }
    }
    let open_pos = open_pos?;
    if is_blocked(text, spans, open_pos) {
        return None;
    }
    let query = text[open_pos + open_len..caret].to_owned();
    Some(QuickInsertTrigger {
        range: open_pos..caret,
        query,
    })
}

/// Suggests date-offset candidates when the user types partial or complete offset queries such as
/// `date+`, `date-`, `date+3`, or `date+1d`.
fn offset_candidates(query: &str, ctx: &ExpandContext<'_>) -> Vec<QuickInsertCandidate> {
    let lower = query.to_ascii_lowercase();
    let Some((base, rest)) = lower
        .strip_prefix("date")
        .map(|r| ("date", r))
        .or_else(|| lower.strip_prefix("today").map(|r| ("today", r)))
    else {
        return Vec::new();
    };
    let Some((sign_ch, after_sign)) = rest
        .strip_prefix('+')
        .map(|r| ('+', r))
        .or_else(|| rest.strip_prefix('-').map(|r| ('-', r)))
    else {
        return Vec::new();
    };

    // Complete offset like `date+1d` -> evaluate directly.
    if let Some(value) = resolve_token(&lower, ctx) {
        return vec![QuickInsertCandidate {
            token: lower,
            label_id: "date_offset",
            kind: CandidateKind::RelativeDate,
            value,
        }];
    }

    // Partial offset: `date+` or `date+3` (digits with no unit yet).
    if after_sign.is_empty() {
        let presets = ["1d", "7d", "1w", "1m"];
        return presets
            .into_iter()
            .filter_map(|suffix| {
                let token = format!("{base}{sign_ch}{suffix}");
                let value = resolve_token(&token, ctx)?;
                Some(QuickInsertCandidate {
                    token,
                    label_id: "date_offset",
                    kind: CandidateKind::RelativeDate,
                    value,
                })
            })
            .collect();
    }

    if after_sign.bytes().all(|b| b.is_ascii_digit()) {
        return ['d', 'w', 'm', 'y']
            .into_iter()
            .filter_map(|unit| {
                let token = format!("{base}{sign_ch}{after_sign}{unit}");
                let value = resolve_token(&token, ctx)?;
                Some(QuickInsertCandidate {
                    token,
                    label_id: "date_offset",
                    kind: CandidateKind::RelativeDate,
                    value,
                })
            })
            .collect();
    }

    Vec::new()
}

/// Returns matching quick-insert candidates for `query` with their live evaluated previews.
/// Returns an empty list when nothing matches so the popover hides automatically.
pub fn filter(query: &str, ctx: &ExpandContext<'_>) -> Vec<QuickInsertCandidate> {
    let offsets = offset_candidates(query, ctx);
    if !offsets.is_empty() {
        return offsets;
    }

    let q = query.to_lowercase();
    let mut ranked: Vec<(u8, QuickInsertCandidate)> = Vec::new();

    for spec in BUILTINS {
        let Some(value) = resolve_token(spec.token, ctx) else {
            continue;
        };
        let rank = if q.is_empty() {
            0
        } else {
            let names = || {
                std::iter::once(spec.token)
                    .chain(spec.aliases.iter().copied())
                    .chain(spec.keywords.iter().copied())
                    .map(str::to_lowercase)
            };
            if names().any(|n| n == q) {
                0
            } else if names().any(|n| n.starts_with(&q)) {
                1
            } else if names().any(|n| n.contains(&q)) {
                2
            } else {
                continue;
            }
        };
        ranked.push((
            rank,
            QuickInsertCandidate {
                token: spec.token.to_owned(),
                label_id: spec.label_id,
                kind: spec.kind,
                value,
            },
        ));
    }

    ranked.sort_by_key(|(rank, _)| *rank);
    ranked.into_iter().map(|(_, c)| c).collect()
}

/// Produces the [`FormatEdit`] that replaces an active `{query` trigger with `value`, also
/// consuming one immediately following `}` or `｝` if present.
pub fn apply_candidate(text: &str, trigger: &QuickInsertTrigger, value: &str) -> FormatEdit {
    let mut end = trigger.range.end.min(text.len());
    if let Some(ch) = text.get(end..).and_then(|s| s.chars().next())
        && is_closing_brace(ch)
    {
        end += ch.len_utf8();
    }
    let caret = trigger.range.start + value.len();
    FormatEdit {
        range: trigger.range.start..end,
        replacement: value.to_owned(),
        selection: Selection::caret(caret),
    }
}

#[cfg(test)]
mod tests {
    use chrono::TimeZone;

    use super::*;
    use crate::markdown;

    fn sample_ctx<'a>(
        chinese: bool,
        date_format: DateFormat,
        time_format: TimeFormat,
    ) -> ExpandContext<'a> {
        let tz = FixedOffset::east_opt(8 * 3600).unwrap();
        let now = tz.with_ymd_and_hms(2026, 12, 25, 13, 48, 25).unwrap();
        ExpandContext {
            now,
            chinese,
            note_title: Some("Weekly Plan"),
            note_filename: Some("📅 Weekly Plan"),
            date_format,
            time_format,
        }
    }

    #[test]
    fn resolves_all_builtin_tokens() {
        let en = sample_ctx(false, DateFormat::Iso, TimeFormat::Hm);
        assert_eq!(resolve_token("date", &en).as_deref(), Some("2026-12-25"));
        assert_eq!(resolve_token("TODAY", &en).as_deref(), Some("2026-12-25"));
        assert_eq!(resolve_token("time", &en).as_deref(), Some("13:48"));
        assert_eq!(
            resolve_token("datetime", &en).as_deref(),
            Some("2026-12-25 13:48")
        );
        assert_eq!(
            resolve_token("now", &en).as_deref(),
            Some("2026-12-25 13:48")
        );
        assert_eq!(
            resolve_token("yesterday", &en).as_deref(),
            Some("2026-12-24")
        );
        assert_eq!(
            resolve_token("tomorrow", &en).as_deref(),
            Some("2026-12-26")
        );
        assert_eq!(resolve_token("weekday", &en).as_deref(), Some("Friday"));
        assert_eq!(resolve_token("week", &en).as_deref(), Some("2026-W52"));
        assert_eq!(
            resolve_token("timestamp", &en).as_deref(),
            Some(en.now.timestamp().to_string().as_str())
        );
        assert_eq!(resolve_token("title", &en).as_deref(), Some("Weekly Plan"));
        assert_eq!(
            resolve_token("filename", &en).as_deref(),
            Some("📅 Weekly Plan")
        );

        let zh = sample_ctx(true, DateFormat::Cjk, TimeFormat::Hms);
        assert_eq!(
            resolve_token("date", &zh).as_deref(),
            Some("2026年12月25日")
        );
        assert_eq!(resolve_token("time", &zh).as_deref(), Some("13:48:25"));
        assert_eq!(resolve_token("weekday", &zh).as_deref(), Some("星期五"));
    }

    #[test]
    fn resolves_date_offsets() {
        let ctx = sample_ctx(false, DateFormat::Iso, TimeFormat::Hm);
        assert_eq!(
            resolve_token("date+1d", &ctx).as_deref(),
            Some("2026-12-26")
        );
        assert_eq!(
            resolve_token("date-7d", &ctx).as_deref(),
            Some("2026-12-18")
        );
        assert_eq!(
            resolve_token("date+2w", &ctx).as_deref(),
            Some("2027-01-08")
        );
        assert_eq!(
            resolve_token("date+1m", &ctx).as_deref(),
            Some("2027-01-25")
        );
        assert_eq!(
            resolve_token("today-1y", &ctx).as_deref(),
            Some("2025-12-25")
        );
        assert_eq!(
            resolve_token("DATE+1D", &ctx).as_deref(),
            Some("2026-12-26")
        );
        assert_eq!(resolve_token("date+0d", &ctx), None);
        assert_eq!(resolve_token("date+99999d", &ctx), None);
        assert_eq!(resolve_token("date+1x", &ctx), None);
    }

    #[test]
    fn expands_ascii_and_cjk_braces() {
        let ctx = sample_ctx(false, DateFormat::Iso, TimeFormat::Hm);
        for (input, expected) in [
            ("Today is {date}", "Today is 2026-12-25"),
            ("今天是｛date｝", "今天是2026-12-25"),
            ("混合{date｝", "混合2026-12-25"),
            ("混合｛date+1d}", "混合2026-12-26"),
        ] {
            let spans = markdown::parse(input);
            let edit = try_expand_at(input, &spans, input.len(), &ctx).unwrap();
            let mut out = input.to_owned();
            out.replace_range(edit.range, &edit.replacement);
            assert_eq!(out, expected);
            assert_eq!(edit.selection, Selection::caret(out.len()));
        }
    }

    #[test]
    fn guards_code_math_and_escapes_but_allows_frontmatter() {
        let ctx = sample_ctx(false, DateFormat::Iso, TimeFormat::Hm);

        // Blocked inside fenced code block
        let code_block = "```rust\nlet x = \"{date}\";\n```";
        let pos = code_block.find('}').unwrap() + 1;
        assert!(try_expand_at(code_block, &markdown::parse(code_block), pos, &ctx).is_none());

        // Blocked inside inline code
        let inline_code = "Use `{date}` here";
        let pos = inline_code.find('}').unwrap() + 1;
        assert!(try_expand_at(inline_code, &markdown::parse(inline_code), pos, &ctx).is_none());

        // Allowed immediately after inline code
        let after_code = "`code`{date}";
        assert!(
            try_expand_at(
                after_code,
                &markdown::parse(after_code),
                after_code.len(),
                &ctx
            )
            .is_some()
        );

        // Blocked inside inline math `$...$` and `$$...$$`
        let math = "Value $x_{date}$ end";
        let pos = math.find('}').unwrap() + 1;
        assert!(try_expand_at(math, &markdown::parse(math), pos, &ctx).is_none());

        let display_math = "$$\\text{date}$$";
        let pos = display_math.find('}').unwrap() + 1;
        assert!(try_expand_at(display_math, &markdown::parse(display_math), pos, &ctx).is_none());

        // Allowed after closing `$` or after literal `$` inside inline code
        let after_math = "$x$ {date}";
        assert!(
            try_expand_at(
                after_math,
                &markdown::parse(after_math),
                after_math.len(),
                &ctx
            )
            .is_some()
        );
        let code_dollar = "`$` {date}";
        assert!(
            try_expand_at(
                code_dollar,
                &markdown::parse(code_dollar),
                code_dollar.len(),
                &ctx
            )
            .is_some()
        );

        // Blocked when escaped
        let escaped = r"\{date}";
        assert!(try_expand_at(escaped, &markdown::parse(escaped), escaped.len(), &ctx).is_none());

        // Allowed in YAML front matter
        let fm = "---\ndate: {date}\n---\nBody";
        let pos = fm.find('}').unwrap() + 1;
        let edit = try_expand_at(fm, &markdown::parse(fm), pos, &ctx).unwrap();
        assert_eq!(edit.replacement, "2026-12-25");
    }

    #[test]
    fn trigger_and_filter_behave_as_expected() {
        let ctx = sample_ctx(true, DateFormat::Iso, TimeFormat::Hm);

        let text = "计划 {da";
        let trig = trigger(text, &markdown::parse(text), text.len()).unwrap();
        assert_eq!(trig.query, "da");
        let hits = filter(&trig.query, &ctx);
        assert!(
            hits.iter()
                .any(|c| c.token == "date" && c.value == "2026-12-25")
        );
        assert!(hits.iter().any(|c| c.token == "datetime"));

        // Chinese keyword matching
        let zh_hits = filter("日期", &ctx);
        assert_eq!(zh_hits[0].token, "date");

        // Dynamic date offset suggestions
        let plus_hits = filter("date+", &ctx);
        assert_eq!(plus_hits[0].token, "date+1d");
        assert_eq!(plus_hits[0].value, "2026-12-26");

        let exact_offset = filter("date-7d", &ctx);
        assert_eq!(exact_offset.len(), 1);
        assert_eq!(exact_offset[0].value, "2026-12-18");

        // Unknown token yields no candidates so popup stays hidden
        assert!(filter("foobar", &ctx).is_empty());

        // Applying candidate consumes trailing closing brace if present
        let with_close = "hello {da} world";
        let caret = with_close.find('}').unwrap();
        let trig = trigger(with_close, &markdown::parse(with_close), caret).unwrap();
        let edit = apply_candidate(with_close, &trig, "2026-12-25");
        let mut out = with_close.to_owned();
        out.replace_range(edit.range, &edit.replacement);
        assert_eq!(out, "hello 2026-12-25 world");
    }
}
