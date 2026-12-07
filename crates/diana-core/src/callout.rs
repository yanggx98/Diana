//! Callout (admonition) blocks: parsing, defaults and header editing.
//!
//! Syntax (compatible with Obsidian and GitHub Alerts, plus Diana's `color=` / `icon=` options):
//! ```markdown
//! > [!tip] Optional title
//! > [!tip]- Collapsed by default
//! > [!tip]+ Expanded by default (foldable)
//! > [!tip|color=blue icon=🚀] Custom color and emoji
//! ```
//!
//! Unknown callout types fall back to `note`'s visual defaults while preserving the original
//! type name verbatim. Unknown `key=value` options are preserved on header edits.

use crate::{FormatEdit, Selection, motion};

/// The nine theme-aware callout palette colors.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum CalloutColor {
    Red,
    Orange,
    Yellow,
    Green,
    Teal,
    Blue,
    Purple,
    Pink,
    Gray,
}

impl CalloutColor {
    pub const ALL: [CalloutColor; 9] = [
        Self::Red,
        Self::Orange,
        Self::Yellow,
        Self::Green,
        Self::Teal,
        Self::Blue,
        Self::Purple,
        Self::Pink,
        Self::Gray,
    ];

    pub fn parse(s: &str) -> Option<Self> {
        match s.trim().to_ascii_lowercase().as_str() {
            "red" => Some(Self::Red),
            "orange" => Some(Self::Orange),
            "yellow" => Some(Self::Yellow),
            "green" => Some(Self::Green),
            "teal" => Some(Self::Teal),
            "blue" => Some(Self::Blue),
            "purple" => Some(Self::Purple),
            "pink" => Some(Self::Pink),
            "gray" | "grey" => Some(Self::Gray),
            _ => None,
        }
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Self::Red => "red",
            Self::Orange => "orange",
            Self::Yellow => "yellow",
            Self::Green => "green",
            Self::Teal => "teal",
            Self::Blue => "blue",
            Self::Purple => "purple",
            Self::Pink => "pink",
            Self::Gray => "gray",
        }
    }
}

/// Whether a callout can be folded and its default state.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum CalloutFold {
    #[default]
    None,
    /// `+`: foldable, expanded by default.
    Expanded,
    /// `-`: foldable, collapsed by default.
    Collapsed,
}

/// Built-in callout types offered in the style menu: `(id, default_color, default_icon)`.
pub const BUILTIN_TYPES: &[(&str, CalloutColor, &str)] = &[
    ("note", CalloutColor::Blue, "📝"),
    ("tip", CalloutColor::Teal, "💡"),
    ("info", CalloutColor::Blue, "ℹ️"),
    ("warning", CalloutColor::Orange, "⚠️"),
    ("danger", CalloutColor::Red, "🔥"),
    ("success", CalloutColor::Green, "✅"),
    ("question", CalloutColor::Purple, "❓"),
    ("example", CalloutColor::Purple, "📋"),
    ("quote", CalloutColor::Gray, "💬"),
];

/// Default color for a callout type (case-insensitive, including common GitHub/Obsidian aliases).
pub fn default_color(kind: &str) -> CalloutColor {
    match kind.to_ascii_lowercase().as_str() {
        "note" => CalloutColor::Blue,
        "tip" | "hint" => CalloutColor::Teal,
        "info" => CalloutColor::Blue,
        "important" | "abstract" | "summary" | "tldr" => CalloutColor::Purple,
        "warning" | "caution" | "attention" => CalloutColor::Orange,
        "danger" | "error" | "bug" | "fail" | "failure" => CalloutColor::Red,
        "success" | "check" | "done" => CalloutColor::Green,
        "question" | "help" | "faq" => CalloutColor::Purple,
        "example" => CalloutColor::Purple,
        "quote" | "cite" => CalloutColor::Gray,
        _ => CalloutColor::Blue,
    }
}

/// Default emoji icon for a callout type (case-insensitive).
pub fn default_icon(kind: &str) -> &'static str {
    match kind.to_ascii_lowercase().as_str() {
        "note" => "📝",
        "tip" | "hint" => "💡",
        "info" => "ℹ️",
        "important" => "❗",
        "abstract" | "summary" | "tldr" => "📋",
        "warning" | "caution" | "attention" => "⚠️",
        "danger" | "error" | "bug" | "fail" | "failure" => "🔥",
        "success" | "check" | "done" => "✅",
        "question" | "help" | "faq" => "❓",
        "example" => "📋",
        "quote" | "cite" => "💬",
        _ => "📝",
    }
}

/// Parsed first line of a callout (`> [!type|color=... icon=...]+ title`).
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct CalloutHeader {
    /// Raw type name as written in the source (preserved on round-trip).
    pub kind: String,
    /// Custom palette color from `color=...` (or alias `c=...`).
    pub color: Option<CalloutColor>,
    /// Custom emoji icon from `icon=...`.
    pub icon: Option<String>,
    /// Unrecognised `key=value` pairs preserved verbatim on header edits.
    pub extras: Vec<(String, String)>,
    pub fold: CalloutFold,
    /// Explicit title text after the marker; empty when omitted.
    pub title: String,
}

impl CalloutHeader {
    pub fn effective_color(&self) -> CalloutColor {
        self.color.unwrap_or_else(|| default_color(&self.kind))
    }

    pub fn effective_icon(&self) -> &str {
        self.icon
            .as_deref()
            .unwrap_or_else(|| default_icon(&self.kind))
    }

    /// Title to display: the explicit title, or the type name with its first letter capitalised.
    pub fn display_title(&self) -> String {
        if !self.title.is_empty() {
            return self.title.clone();
        }
        let mut chars = self.kind.chars();
        match chars.next() {
            Some(first) => {
                let mut out: String = first.to_uppercase().collect();
                out.push_str(&chars.as_str().to_lowercase());
                out
            }
            None => "Note".to_owned(),
        }
    }
}

/// Strips a single blockquote marker (`> ` or `>`) from `line`, returning `(prefix, rest)`.
/// Returns `None` if `line` does not start with a single `>` (nested `>>` is not a top-level
/// callout header).
fn strip_single_quote(line: &str) -> Option<(&str, &str)> {
    let trimmed = line.trim_start_matches([' ', '\t']);
    let indent = line.len() - trimmed.len();
    if indent > 3 {
        return None;
    }
    let after_gt = trimmed.strip_prefix('>')?;
    let after_space = after_gt.strip_prefix(' ').unwrap_or(after_gt);
    if after_space.trim_start_matches([' ', '\t']).starts_with('>') {
        return None;
    }
    let prefix_len = line.len() - after_space.len();
    Some((&line[..prefix_len], after_space))
}

/// Parses a callout header line (`> [!type|color=... icon=...][+-] title`).
/// Returns `None` when `line` is not a valid callout header.
pub fn parse_header_line(line: &str) -> Option<CalloutHeader> {
    parse_header(line).map(|(header, _)| header)
}

/// Editable title bytes, excluding the first whitespace separator after the marker.
pub fn title_range(line: &str) -> Option<std::ops::Range<usize>> {
    parse_header(line).map(|(_, title)| title)
}

fn parse_header(line: &str) -> Option<(CalloutHeader, std::ops::Range<usize>)> {
    let (_, rest) = strip_single_quote(line)?;
    let rest = rest.trim_start_matches([' ', '\t']);
    let inner_and_after = rest.strip_prefix("[!")?;
    let close = inner_and_after.find(']')?;
    let spec = &inner_and_after[..close];
    let after = &inner_and_after[close + 1..];

    let (raw_kind, raw_params) = match spec.split_once('|') {
        Some((k, p)) => (k.trim(), Some(p)),
        None => (spec.trim(), None),
    };
    if raw_kind.is_empty() || raw_kind.chars().any(char::is_whitespace) {
        return None;
    }

    let mut color = None;
    let mut icon = None;
    let mut extras = Vec::new();
    if let Some(params) = raw_params {
        for token in params.split_whitespace() {
            if let Some((k, v)) = token.split_once('=') {
                let key = k.trim();
                let val = v.trim();
                if val.is_empty() {
                    continue;
                }
                match key.to_ascii_lowercase().as_str() {
                    "color" | "c" => {
                        if let Some(parsed) = CalloutColor::parse(val) {
                            color = Some(parsed);
                        } else {
                            extras.push((key.to_owned(), val.to_owned()));
                        }
                    }
                    "icon" => {
                        icon = Some(val.to_owned());
                    }
                    _ => extras.push((key.to_owned(), val.to_owned())),
                }
            } else if !token.is_empty() {
                extras.push((token.to_owned(), String::new()));
            }
        }
    }

    let (fold, title_raw) = if let Some(rem) = after.strip_prefix('-') {
        if rem.is_empty() || rem.starts_with(char::is_whitespace) {
            (CalloutFold::Collapsed, rem)
        } else {
            return None;
        }
    } else if let Some(rem) = after.strip_prefix('+') {
        if rem.is_empty() || rem.starts_with(char::is_whitespace) {
            (CalloutFold::Expanded, rem)
        } else {
            return None;
        }
    } else if after.is_empty() || after.starts_with(char::is_whitespace) {
        (CalloutFold::None, after)
    } else {
        return None;
    };

    let separator = title_raw.chars().next().map_or(0, char::len_utf8);
    let title_range = line.len() - title_raw.len() + separator..line.len();
    Some((
        CalloutHeader {
            kind: raw_kind.to_owned(),
            color,
            icon,
            extras,
            fold,
            title: title_raw.trim().to_owned(),
        },
        title_range,
    ))
}

/// Formats `header` back into a Markdown callout header line using canonical `color=` and `icon=`.
pub fn format_header_line(quote_prefix: &str, header: &CalloutHeader) -> String {
    let mut params = Vec::new();
    if let Some(color) = header.color {
        params.push(format!("color={}", color.as_str()));
    }
    if let Some(icon) = &header.icon {
        params.push(format!("icon={icon}"));
    }
    for (k, v) in &header.extras {
        if v.is_empty() {
            params.push(k.clone());
        } else {
            params.push(format!("{k}={v}"));
        }
    }
    let mut out = String::new();
    out.push_str(quote_prefix);
    out.push_str("[!");
    out.push_str(&header.kind);
    if !params.is_empty() {
        out.push('|');
        out.push_str(&params.join(" "));
    }
    out.push(']');
    match header.fold {
        CalloutFold::None => {}
        CalloutFold::Expanded => out.push('+'),
        CalloutFold::Collapsed => out.push('-'),
    }
    if !header.title.is_empty() {
        out.push(' ');
        out.push_str(&header.title);
    }
    out
}

/// Changes to apply to a callout's header line.
#[derive(Clone, Debug, Default)]
pub struct CalloutUpdate {
    pub kind: Option<String>,
    /// `Some(Some(c))` sets `color=c`, `Some(None)` clears it, `None` leaves it unchanged.
    pub color: Option<Option<CalloutColor>>,
    /// `Some(Some(e))` sets `icon=e`, `Some(None)` clears it, `None` leaves it unchanged.
    pub icon: Option<Option<String>>,
    pub fold: Option<CalloutFold>,
}

/// Rewrites the callout header line at `line_start` in `text` according to `update`.
pub fn update_header(text: &str, line_start: usize, update: CalloutUpdate) -> Option<FormatEdit> {
    if line_start > text.len() || !text.is_char_boundary(line_start) {
        return None;
    }
    let range = motion::line_range(text, line_start);
    let line = &text[range.clone()];
    let (prefix, _) = strip_single_quote(line)?;
    let (mut header, title) = parse_header(line)?;
    let title_suffix = if let Some(separator) = line[..title.start]
        .chars()
        .next_back()
        .filter(|ch| ch.is_whitespace())
    {
        &line[title.start - separator.len_utf8()..]
    } else {
        &line[title.start..]
    };
    if let Some(kind) = update.kind {
        header.kind = kind;
    }
    if let Some(color) = update.color {
        header.color = color;
    }
    if let Some(icon) = update.icon {
        header.icon = icon;
    }
    if let Some(fold) = update.fold {
        header.fold = fold;
    }
    header.title.clear();
    let mut replacement = format_header_line(prefix, &header);
    replacement.push_str(title_suffix);
    let caret = range.start + replacement.len();
    Some(FormatEdit {
        range,
        replacement,
        selection: Selection::caret(caret),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_standard_fold_and_custom_color_icon_headers() {
        let h = parse_header_line("> [!tip] Quick hint").unwrap();
        assert_eq!(h.kind, "tip");
        assert_eq!(h.color, None);
        assert_eq!(h.icon, None);
        assert_eq!(h.fold, CalloutFold::None);
        assert_eq!(h.title, "Quick hint");
        assert_eq!(h.effective_color(), CalloutColor::Teal);
        assert_eq!(h.effective_icon(), "💡");

        let custom = parse_header_line("> [!warning|color=blue icon=🚀]- Heads up").unwrap();
        assert_eq!(custom.kind, "warning");
        assert_eq!(custom.color, Some(CalloutColor::Blue));
        assert_eq!(custom.icon.as_deref(), Some("🚀"));
        assert_eq!(custom.fold, CalloutFold::Collapsed);
        assert_eq!(custom.title, "Heads up");
        assert_eq!(custom.effective_color(), CalloutColor::Blue);
        assert_eq!(custom.effective_icon(), "🚀");

        // `c=` alias is also accepted when reading
        let alias = parse_header_line("> [!note|c=pink]+").unwrap();
        assert_eq!(alias.color, Some(CalloutColor::Pink));
        assert_eq!(alias.fold, CalloutFold::Expanded);
        assert_eq!(alias.display_title(), "Note");

        // Non-callouts return None
        assert!(parse_header_line("> regular quote").is_none());
        assert!(parse_header_line(">> [!tip] nested").is_none());
        assert!(parse_header_line("> [!tip]x invalid suffix").is_none());
    }

    #[test]
    fn updates_header_with_canonical_color_and_icon_preserving_extras() {
        let text = "> [!tip|foo=bar] Title\n> body";
        let edit = update_header(
            text,
            0,
            CalloutUpdate {
                color: Some(Some(CalloutColor::Purple)),
                icon: Some(Some("✨".to_owned())),
                fold: Some(CalloutFold::Collapsed),
                ..Default::default()
            },
        )
        .unwrap();
        assert_eq!(edit.range, 0..22);
        assert_eq!(
            edit.replacement,
            "> [!tip|color=purple icon=✨ foo=bar]- Title"
        );
    }
}
