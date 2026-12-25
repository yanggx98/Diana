//! The slash menu: when typing `/` offers commands, which commands match, and the text edit
//! each one makes. Pure functions over the note text; the menu itself lives in the app.
//!
//! The menu is derived state: [`trigger`] looks at the text and the caret and says whether a
//! menu is due, so nothing has to be kept in sync with the text.

use std::ops::Range;

use crate::{
    FormatEdit, Selection,
    markdown::{Span, SpanKind},
    motion,
};

/// The characters that open the menu: `/`, and the full-width `／` and `、` that Chinese and
/// Japanese input methods type for the same key.
fn is_slash(c: char) -> bool {
    matches!(c, '/' | '\u{FF0F}' | '\u{3001}')
}

/// The longest query (in characters) after the `/`; a longer run is just text.
const MAX_QUERY_CHARS: usize = 20;

/// A `/query` before the caret that opens the menu.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SlashTrigger {
    /// Byte offset of the `/`.
    pub start: usize,
    /// What was typed after the `/` (no whitespace, at most 20 characters).
    pub query: String,
    /// Whether block commands (headings, lists, code block, table, ...) fit here: only when the
    /// line holds nothing but indentation, quote markers and at most one list marker (with its
    /// task box) before the `/`, and nothing after the caret.
    pub block_ok: bool,
    /// The `/` follows a list marker (`- /`, `1. /`, `- [ ] /`): the command's text goes
    /// inside that list item.
    pub in_list: bool,
    /// The list item already has a task box.
    pub in_task: bool,
    /// The caret is inside a blockquote or callout (`> ` prefix), where nested callouts are
    /// disallowed.
    pub in_quote: bool,
    /// Opened from the editor's right-click context menu rather than by typing `/`.
    pub context_menu: bool,
}

/// What a command does.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SlashAction {
    /// An ATX heading of this level (1 to 3).
    Heading(u8),
    Bullet,
    Numbered,
    Task,
    Quote,
    Callout,
    CodeBlock,
    Mermaid,
    PlantUml,
    Math,
    LinkCard,
    Table,
    Divider,
    Image,
    /// Not a text edit: the app opens the vector drawing canvas overlay.
    Drawing,
    /// Not a text edit: the app opens a file picker to upload and link attachments.
    Attachment,
    Link,
    /// Not a text edit: the app opens the note properties editor (or inserts front matter).
    Properties,
    /// Not a text edit: the app opens the emoji picker.
    Emoji,
    /// Inserts the current local date using the configured quick-insert format.
    Date,
    /// Inserts the current local time using the configured quick-insert format.
    Time,
    /// Inserts the current local date and time using the configured quick-insert formats.
    DateTime,
    /// Not a slash-insertion edit: formats CJK ↔ ASCII letter/digit spacing in the selection or
    /// the whole document (shown only in the right-click context menu).
    FormatSpacing,
}

impl SlashAction {
    /// Block commands only make sense on an otherwise empty line.
    pub fn is_block(self) -> bool {
        !matches!(
            self,
            Self::Image
                | Self::Drawing
                | Self::Attachment
                | Self::Link
                | Self::Properties
                | Self::Emoji
                | Self::Date
                | Self::Time
                | Self::DateTime
                | Self::FormatSpacing
        )
    }
}

/// One entry of the menu.
#[derive(Debug)]
pub struct SlashCommand {
    pub id: &'static str,
    pub title: &'static str,
    /// A short sample of what it writes, shown on the right of the row.
    pub hint: &'static str,
    /// Extra names the query is matched against (English and Chinese).
    pub keywords: &'static [&'static str],
    pub action: SlashAction,
}

static COMMANDS: &[SlashCommand] = &[
    SlashCommand {
        id: "h1",
        title: "Heading 1",
        hint: "#",
        keywords: &["h1", "heading", "title", "标题", "一级标题"],
        action: SlashAction::Heading(1),
    },
    SlashCommand {
        id: "h2",
        title: "Heading 2",
        hint: "##",
        keywords: &["h2", "heading", "subtitle", "标题", "二级标题"],
        action: SlashAction::Heading(2),
    },
    SlashCommand {
        id: "h3",
        title: "Heading 3",
        hint: "###",
        keywords: &["h3", "heading", "标题", "三级标题"],
        action: SlashAction::Heading(3),
    },
    SlashCommand {
        id: "bullet",
        title: "Bulleted list",
        hint: "-",
        keywords: &["ul", "list", "bullet", "列表", "无序列表"],
        action: SlashAction::Bullet,
    },
    SlashCommand {
        id: "numbered",
        title: "Numbered list",
        hint: "1.",
        keywords: &["ol", "list", "number", "ordered", "列表", "有序列表"],
        action: SlashAction::Numbered,
    },
    SlashCommand {
        id: "task",
        title: "Task list",
        hint: "[ ]",
        keywords: &["todo", "task", "checkbox", "待办", "任务", "任务列表"],
        action: SlashAction::Task,
    },
    SlashCommand {
        id: "quote",
        title: "Quote",
        hint: ">",
        keywords: &["blockquote", "quote", "引用"],
        action: SlashAction::Quote,
    },
    SlashCommand {
        id: "callout",
        title: "Callout",
        hint: "[!tip]",
        keywords: &[
            "callout",
            "admonition",
            "alert",
            "tip",
            "note",
            "warning",
            "提示",
            "提示块",
            "告警",
        ],
        action: SlashAction::Callout,
    },
    SlashCommand {
        id: "code",
        title: "Code block",
        hint: "```",
        keywords: &["code", "fence", "代码", "代码块"],
        action: SlashAction::CodeBlock,
    },
    SlashCommand {
        id: "mermaid",
        title: "Mermaid diagram",
        hint: "```mermaid",
        keywords: &["diagram", "flowchart", "图表", "流程图"],
        action: SlashAction::Mermaid,
    },
    SlashCommand {
        id: "plantuml",
        title: "PlantUML diagram",
        hint: "```plantuml",
        keywords: &[
            "plantuml",
            "puml",
            "uml",
            "diagram",
            "sequence",
            "图表",
            "时序图",
        ],
        action: SlashAction::PlantUml,
    },
    SlashCommand {
        id: "math",
        title: "Math formula",
        hint: "```math",
        keywords: &["math", "latex", "formula", "equation", "公式", "数学"],
        action: SlashAction::Math,
    },
    SlashCommand {
        id: "card",
        title: "Link card",
        hint: "```card",
        keywords: &["card", "bookmark", "linkcard", "卡片", "书签", "卡片链接"],
        action: SlashAction::LinkCard,
    },
    SlashCommand {
        id: "table",
        title: "Table",
        hint: "| |",
        keywords: &["table", "grid", "表格"],
        action: SlashAction::Table,
    },
    SlashCommand {
        id: "divider",
        title: "Divider",
        hint: "---",
        keywords: &["hr", "rule", "line", "divider", "分隔线", "分割线"],
        action: SlashAction::Divider,
    },
    SlashCommand {
        id: "image",
        title: "Image",
        hint: "![]()",
        keywords: &["image", "picture", "img", "图片"],
        action: SlashAction::Image,
    },
    SlashCommand {
        id: "drawing",
        title: "Drawing",
        hint: "canvas",
        keywords: &["draw", "canvas", "board", "画板", "涂鸦"],
        action: SlashAction::Drawing,
    },
    SlashCommand {
        id: "attachment",
        title: "Attachment",
        hint: "📎",
        keywords: &[
            "attachment",
            "file",
            "upload",
            "pdf",
            "附件",
            "文件",
            "上传",
        ],
        action: SlashAction::Attachment,
    },
    SlashCommand {
        id: "link",
        title: "Link",
        hint: "[]()",
        keywords: &["link", "url", "链接"],
        action: SlashAction::Link,
    },
    SlashCommand {
        id: "properties",
        title: "Properties",
        hint: "---",
        keywords: &[
            "properties",
            "property",
            "frontmatter",
            "yaml",
            "meta",
            "属性",
            "笔记属性",
        ],
        action: SlashAction::Properties,
    },
    SlashCommand {
        id: "emoji",
        title: "Emoji",
        hint: "😀",
        keywords: &["emoji", "emoticon", "smile", "表情"],
        action: SlashAction::Emoji,
    },
    SlashCommand {
        id: "date",
        title: "Current date",
        hint: "{date}",
        keywords: &["date", "today", "日期", "今天", "当前日期"],
        action: SlashAction::Date,
    },
    SlashCommand {
        id: "time",
        title: "Current time",
        hint: "{time}",
        keywords: &["time", "clock", "时间", "当前时间"],
        action: SlashAction::Time,
    },
    SlashCommand {
        id: "datetime",
        title: "Date & time",
        hint: "{datetime}",
        keywords: &["datetime", "now", "timestamp", "日期时间", "现在"],
        action: SlashAction::DateTime,
    },
    SlashCommand {
        id: "format_spacing",
        title: "Format CJK spacing",
        hint: "Alt+Shift+F",
        keywords: &["space", "spacing", "pangu", "format", "空格", "格式化"],
        action: SlashAction::FormatSpacing,
    },
];

/// Every command, in menu order.
pub fn commands() -> &'static [SlashCommand] {
    COMMANDS
}

/// The slash menu due at `caret`, or `None`. `spans` are the note's parsed spans (the editor
/// has them cached); no menu opens inside a code block, front matter, a table or inline code.
pub fn trigger(text: &str, caret: usize, spans: &[Span]) -> Option<SlashTrigger> {
    if caret > text.len() || !text.is_char_boundary(caret) {
        return None;
    }
    let line = motion::line_range(text, caret);
    let before = &text[line.start..caret];
    // the nearest `/` before the caret, with no whitespace between it and the caret
    let mut start = None;
    for (i, c) in before.char_indices().rev() {
        if is_slash(c) {
            start = Some(line.start + i);
            break;
        }
        if c.is_whitespace() {
            return None;
        }
    }
    let start = start?;
    let prefix = &text[line.start..start];
    if prefix
        .chars()
        .next_back()
        .is_some_and(|c| !c.is_whitespace())
    {
        return None; // `a/b`, `https://`
    }
    let query = &text[start + text[start..].chars().next().map_or(1, char::len_utf8)..caret];
    if query.chars().count() > MAX_QUERY_CHARS {
        return None;
    }
    if spans.iter().any(|s| blocks_menu(s, start)) {
        return None;
    }
    let list = list_prefix(prefix);
    let block_ok = list.is_some() && text[caret..line.end].trim().is_empty();
    let in_quote = prefix.contains('>')
        || spans.iter().any(|s| {
            matches!(s.kind, SpanKind::BlockQuote { .. })
                && s.range.start <= start
                && start <= s.range.end
        });
    Some(SlashTrigger {
        start,
        query: query.to_owned(),
        block_ok,
        in_list: list.is_some_and(|l| l.marker_end.is_some()),
        in_task: list.is_some_and(|l| l.task_box),
        in_quote,
        context_menu: false,
    })
}

/// Opens the slash menu directly at `caret` (e.g. from a right-click in the note body) without
/// requiring a typed `/` in the text. `apply` replaces `caret..caret`, leaving the note untouched
/// if the user dismisses the menu.
pub fn trigger_at(text: &str, caret: usize, spans: &[Span]) -> Option<SlashTrigger> {
    if caret > text.len() || !text.is_char_boundary(caret) {
        return None;
    }
    if spans.iter().any(|s| blocks_menu(s, caret)) {
        return None;
    }
    let line = motion::line_range(text, caret);
    let prefix = &text[line.start..caret];
    let list = list_prefix(prefix);
    let block_ok = list.is_some() && text[caret..line.end].trim().is_empty();
    let in_quote = prefix.contains('>')
        || spans.iter().any(|s| {
            matches!(s.kind, SpanKind::BlockQuote { .. })
                && s.range.start <= caret
                && caret <= s.range.end
        });
    Some(SlashTrigger {
        start: caret,
        query: String::new(),
        block_ok,
        in_list: list.is_some_and(|l| l.marker_end.is_some()),
        in_task: list.is_some_and(|l| l.task_box),
        in_quote,
        context_menu: true,
    })
}

/// What the text before the `/` is, when it is only structure.
#[derive(Clone, Copy)]
struct ListPrefix {
    /// Where the list marker and the spaces after it end; `None` without a list marker.
    marker_end: Option<usize>,
    task_box: bool,
}

/// Reads `prefix` as indentation and quote markers, then at most one list marker and task box.
/// `None` when anything else comes before the `/`.
fn list_prefix(prefix: &str) -> Option<ListPrefix> {
    let rest = prefix.trim_start_matches([' ', '\t', '>']);
    if rest.is_empty() {
        return Some(ListPrefix {
            marker_end: None,
            task_box: false,
        });
    }
    let digits = rest.bytes().take_while(u8::is_ascii_digit).count();
    let marker = if digits > 0 {
        if digits > 9 {
            return None;
        }
        rest[digits..].strip_prefix(['.', ')'])
    } else {
        rest.strip_prefix(['-', '*', '+'])
    }?;
    // the marker needs a space after it (the `/` itself follows whitespace, see `trigger`)
    if !marker.starts_with([' ', '\t']) {
        return None;
    }
    let after_spaces = marker.trim_start_matches([' ', '\t']);
    let marker_end = Some(prefix.len() - after_spaces.len());
    let (after_box, task_box) = match after_spaces.get(..3) {
        Some("[ ]" | "[x]" | "[X]") => (after_spaces[3..].trim_start_matches([' ', '\t']), true),
        _ => (after_spaces, false),
    };
    after_box.is_empty().then_some(ListPrefix {
        marker_end,
        task_box,
    })
}

/// The text each further line of a multi-line block must start with so it stays in the same
/// quote and list item: the line's structure before the `/`, with a list marker (and its task
/// box) replaced by as many spaces.
fn continuation(prefix: &str) -> String {
    let end = list_prefix(prefix)
        .and_then(|l| l.marker_end)
        .unwrap_or(prefix.len());
    prefix[..end]
        .chars()
        .map(|c| if matches!(c, '\t' | '>') { c } else { ' ' })
        .collect()
}

fn blocks_menu(span: &Span, at: usize) -> bool {
    matches!(
        span.kind,
        SpanKind::CodeBlock
            | SpanKind::FrontMatter
            | SpanKind::TableRow { .. }
            | SpanKind::TableDelimiter
            | SpanKind::Code
    ) && span.range.start <= at
        && at < span.range.end
}

/// The commands matching `query` (case-insensitive, against the title and the keywords): names
/// that start with it first, then names that contain it, each group in menu order. Block
/// commands are left out unless `block_ok`.
pub fn filter(query: &str, block_ok: bool) -> Vec<&'static SlashCommand> {
    filter_with(query, block_ok, false, |_| None)
}

fn filter_with(
    query: &str,
    block_ok: bool,
    context_menu: bool,
    translated_title: impl Fn(&SlashCommand) -> Option<&'static str>,
) -> Vec<&'static SlashCommand> {
    let q = query.to_lowercase();
    let mut hits: Vec<(u8, &SlashCommand)> = COMMANDS
        .iter()
        .filter(|c| {
            (block_ok || !c.action.is_block())
                && (context_menu || c.action != SlashAction::FormatSpacing)
        })
        .filter_map(|c| {
            let names = || {
                std::iter::once(c.title)
                    .chain(c.keywords.iter().copied())
                    .chain(translated_title(c))
                    .map(str::to_lowercase)
            };
            if names().any(|n| n.starts_with(&q)) {
                Some((0, c))
            } else if names().any(|n| n.contains(&q)) {
                Some((1, c))
            } else {
                None
            }
        })
        .collect();
    hits.sort_by_key(|(rank, _)| *rank); // stable: menu order within a rank
    hits.into_iter().map(|(_, c)| c).collect()
}

/// The commands the menu offers for `trigger`: [`filter`] for its query, without the ones that do
/// not fit in a list item (a divider would read as `- ---`; a task box needs no second one).
pub fn filter_for(trigger: &SlashTrigger) -> Vec<&'static SlashCommand> {
    filter_for_with(trigger, |_| None)
}

pub fn filter_for_with(
    trigger: &SlashTrigger,
    translated_title: impl Fn(&SlashCommand) -> Option<&'static str>,
) -> Vec<&'static SlashCommand> {
    let mut hits = filter_with(
        &trigger.query,
        trigger.block_ok,
        trigger.context_menu,
        translated_title,
    );
    hits.retain(|c| match c.action {
        SlashAction::Divider => !trigger.in_list,
        SlashAction::Task => !trigger.in_task,
        SlashAction::Callout => !trigger.in_quote,
        _ => true,
    });
    hits
}

/// The edit that runs `action` for `trigger` with the caret at `caret` (the end of the query):
/// the `/query` is replaced by what the command writes. `None` for [`SlashAction::Emoji`]
/// (not a text edit) and for a block command where blocks do not fit.
pub fn apply(
    text: &str,
    trigger: &SlashTrigger,
    caret: usize,
    action: SlashAction,
) -> Option<FormatEdit> {
    if matches!(
        action,
        SlashAction::Drawing
            | SlashAction::Emoji
            | SlashAction::Date
            | SlashAction::Time
            | SlashAction::DateTime
            | SlashAction::Attachment
            | SlashAction::Properties
            | SlashAction::FormatSpacing
    ) || (action.is_block() && !trigger.block_ok)
        || (action == SlashAction::Divider && trigger.in_list)
        || (action == SlashAction::Task && trigger.in_task)
        || (action == SlashAction::Callout && trigger.in_quote)
    {
        return None;
    }
    let line = motion::line_range(text, trigger.start);
    // what the following lines of a multi-line block must repeat: indentation and quote markers
    let p = continuation(&text[line.start..trigger.start]);
    let p = p.as_str();
    let range = trigger.start..caret;
    // (replacement, selection in bytes relative to `range.start`)
    let (replacement, sel): (String, Range<usize>) = match action {
        SlashAction::Heading(n) => {
            let s = format!("{} ", "#".repeat(usize::from(n.clamp(1, 3))));
            let end = s.len();
            (s, end..end)
        }
        SlashAction::Bullet => ("- ".into(), 2..2),
        SlashAction::Numbered => ("1. ".into(), 3..3),
        // after a list marker the item only needs the box
        SlashAction::Task if trigger.in_list => ("[ ] ".into(), 4..4),
        SlashAction::Task => ("- [ ] ".into(), 6..6),
        SlashAction::Quote => ("> ".into(), 2..2),
        SlashAction::Callout => {
            let head = "> [!tip] ";
            let at = head.len();
            (format!("{head}\n{p}> "), at..at)
        }
        SlashAction::CodeBlock => {
            let at = 4 + p.len(); // the empty middle line
            (format!("```\n{p}\n{p}```"), at..at)
        }
        SlashAction::Mermaid => {
            let header = "```mermaid";
            let body = "flowchart LR";
            let at = header.len() + body.len() + p.len() + 1;
            (format!("{header}\n{p}{body}\n{p}  A --> B\n{p}```"), at..at)
        }
        SlashAction::PlantUml => {
            let header = "```plantuml";
            let body = "Alice -> Bob: Hello";
            let at = header.len() + body.len() + p.len() + 1;
            (format!("{header}\n{p}{body}\n{p}```"), at..at)
        }
        SlashAction::Math => {
            let header = "```math";
            let body = "E = mc^2";
            let at = header.len() + body.len() + p.len() + 1;
            (format!("{header}\n{p}{body}\n{p}```"), at..at)
        }
        SlashAction::LinkCard => {
            let header = "```card";
            let body = "url: https://";
            let at = header.len() + 1 + p.len() + body.len();
            (format!("{header}\n{p}{body}\n{p}```"), at..at)
        }
        SlashAction::Table => {
            let head = "| Column 1 | Column 2 | Column 3 |";
            (
                format!("{head}\n{p}| --- | --- | --- |\n{p}|  |  |  |"),
                2..10, // the first header's placeholder, so typing replaces it
            )
        }
        SlashAction::Divider => return Some(divider(text, trigger, caret, &line, p)),
        SlashAction::Image => ("![]()".into(), 2..2),
        SlashAction::Link => ("[]()".into(), 1..1),
        SlashAction::Drawing
        | SlashAction::Emoji
        | SlashAction::Date
        | SlashAction::Time
        | SlashAction::DateTime
        | SlashAction::Attachment
        | SlashAction::Properties
        | SlashAction::FormatSpacing => return None,
    };
    Some(FormatEdit {
        selection: Selection {
            anchor: range.start + sel.start,
            head: range.start + sel.end,
        },
        range,
        replacement,
    })
}

/// A rule needs a blank line above it, or the text above would turn into a setext heading.
fn divider(
    text: &str,
    trigger: &SlashTrigger,
    caret: usize,
    line: &Range<usize>,
    p: &str,
) -> FormatEdit {
    let prev_blank = line.start == 0 || {
        let prev = motion::line_range(text, line.start - 1);
        text[prev].trim_matches([' ', '\t', '>']).is_empty()
    };
    let (range, replacement) = if prev_blank {
        (trigger.start..caret, format!("---\n{p}"))
    } else {
        // a quote's blank line keeps its marker only as far as it is needed to stay in the quote
        (line.start..caret, format!("{}\n{p}---\n{p}", p.trim_end()))
    };
    let at = range.start + replacement.len();
    FormatEdit {
        range,
        replacement,
        selection: Selection::caret(at),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::markdown;

    const BAR: char = '‸';

    /// Splits `input` at the caret marker.
    fn split(input: &str) -> (String, usize) {
        let at = input.find(BAR).expect("caret marker");
        (input.replace(BAR, ""), at)
    }

    fn trig(input: &str) -> Option<SlashTrigger> {
        let (text, caret) = split(input);
        trigger(&text, caret, &markdown::parse(&text))
    }

    /// Runs the first command with `id` on `input` and shows the result with the selection
    /// marked: `‸` for a caret, `«…»` for a selection.
    fn run(input: &str, id: &str) -> String {
        let (text, caret) = split(input);
        let t = trigger(&text, caret, &markdown::parse(&text)).expect("a trigger");
        let action = COMMANDS
            .iter()
            .find(|c| c.id == id)
            .expect("command")
            .action;
        let edit = apply(&text, &t, caret, action).expect("an edit");
        let mut out = text.clone();
        out.replace_range(edit.range.clone(), &edit.replacement);
        let sel = edit.selection;
        if sel.is_empty() {
            out.insert(sel.head, BAR);
        } else {
            out.insert(sel.range().end, '»');
            out.insert(sel.range().start, '«');
        }
        out
    }

    #[test]
    fn opens_on_an_empty_line_and_after_whitespace() {
        let t = trig("/‸").expect("trigger");
        assert_eq!((t.start, t.query.as_str()), (0, ""));
        let t = trig("/he‸").expect("trigger");
        assert_eq!((t.start, t.query.as_str(), t.block_ok), (0, "he", true));
        let t = trig("one\n  /ta‸").expect("trigger");
        assert_eq!((t.start, t.query.as_str(), t.block_ok), (6, "ta", true));
        let t = trig("some text /ima‸").expect("trigger");
        assert_eq!((t.start, t.query.as_str(), t.block_ok), (10, "ima", false));
    }

    #[test]
    fn mermaid_inserts_a_closed_flowchart_fence() {
        let text = "/mermaid";
        let trigger = trigger(text, text.len(), &[]).unwrap();
        let command = filter_for(&trigger)[0];
        assert_eq!(command.action, SlashAction::Mermaid);
        let edit = apply(text, &trigger, text.len(), command.action).unwrap();
        assert_eq!(edit.replacement, "```mermaid\nflowchart LR\n  A --> B\n```");
        assert_eq!(edit.range, 0..text.len());
        assert_eq!(edit.selection.head, "```mermaid\nflowchart LR".len());
    }

    #[test]
    fn plantuml_inserts_a_closed_sequence_fence() {
        let text = "/plantuml";
        let trigger = trigger(text, text.len(), &[]).unwrap();
        let command = filter_for(&trigger)[0];
        assert_eq!(command.action, SlashAction::PlantUml);
        let edit = apply(text, &trigger, text.len(), command.action).unwrap();
        assert_eq!(edit.replacement, "```plantuml\nAlice -> Bob: Hello\n```");
        assert_eq!(edit.range, 0..text.len());
        assert_eq!(
            edit.selection.head,
            "```plantuml\nAlice -> Bob: Hello".len()
        );
    }

    #[test]
    fn a_slash_inside_a_word_or_url_does_not_open() {
        assert_eq!(trig("a/b‸"), None);
        assert_eq!(trig("see https://x‸"), None);
        assert_eq!(trig("1/2‸"), None);
        assert_eq!(trig("//‸"), None);
    }

    #[test]
    fn whitespace_after_the_slash_closes_it() {
        assert_eq!(trig("/he llo‸"), None);
        assert_eq!(trig("/ ‸"), None);
        assert_eq!(trig("/\n‸"), None);
    }

    #[test]
    fn a_long_query_is_just_text() {
        assert!(trig(&format!("/{}‸", "a".repeat(20))).is_some());
        assert_eq!(trig(&format!("/{}‸", "a".repeat(21))), None);
    }

    #[test]
    fn the_caret_before_the_slash_does_not_open() {
        assert_eq!(trig("‸/he"), None);
    }

    #[test]
    fn quote_and_indent_keep_blocks_allowed_but_other_text_does_not() {
        assert!(trig("> /‸").expect("trigger").block_ok);
        assert!(trig("> > /‸").expect("trigger").block_ok);
        assert!(!trig("word /‸").expect("trigger").block_ok);
        assert!(!trig("- word /‸").expect("trigger").block_ok);
        assert!(!trig("-x /‸").expect("trigger").block_ok);
    }

    #[test]
    fn a_list_marker_before_the_slash_keeps_blocks_allowed() {
        for input in [
            "- /‸",
            "  * /‸",
            "+ /‸",
            "1. /‸",
            "12) /‸",
            "> - /‸",
            "- [ ] /‸",
        ] {
            let t = trig(input).unwrap_or_else(|| panic!("{input:?}"));
            assert!(t.block_ok && t.in_list, "{input:?}");
        }
        assert!(!trig("/‸").expect("trigger").in_list);
        assert!(trig("- [x] /‸").expect("trigger").in_task);
        assert!(!trig("- /‸").expect("trigger").in_task);
        // too many digits is not a marker
        assert!(!trig("1234567890. /‸").expect("trigger").block_ok);
    }

    #[test]
    fn full_width_slashes_open_the_menu_too() {
        for (input, query) in [
            ("/‸", ""),
            ("／he‸", "he"),
            ("、表格‸", "表格"),
            ("行\n 、ta‸", "ta"),
        ] {
            let t = trig(input).unwrap_or_else(|| panic!("{input:?}"));
            assert_eq!(t.query, query, "{input:?}");
        }
        // inside a word the Chinese enumeration comma is just punctuation
        assert_eq!(trig("苹果、香蕉‸"), None);
        assert_eq!(run("、h1‸", "h1"), "# ‸");
        assert_eq!(run("好 ／li‸", "link"), "好 [‸]()");
    }

    #[test]
    fn commands_inside_a_list_item_go_after_the_marker() {
        assert_eq!(run("- /h2‸", "h2"), "- ## ‸");
        assert_eq!(run("1. /q‸", "quote"), "1. > ‸");
        // a bullet gets its box; a box is not added twice
        assert_eq!(run("- /ta‸", "task"), "- [ ] ‸");
        assert_eq!(run("1. /ta‸", "task"), "1. [ ] ‸");
        let (text, caret) = split("- [ ] /ta‸");
        let t = trigger(&text, caret, &[]).expect("trigger");
        assert_eq!(apply(&text, &t, caret, SlashAction::Task), None);
        // further lines of a block stay inside the item
        assert_eq!(run("- /co‸", "code"), "- ```\n  ‸\n  ```");
        let out = run("1. /ta‸", "table");
        assert!(
            out.contains("\n   | --- | --- | --- |\n   |  |  |  |"),
            "{out}"
        );
        // a divider would read as `- ---`
        let (text, caret) = split("- /di‸");
        let t = trigger(&text, caret, &[]).expect("trigger");
        assert_eq!(apply(&text, &t, caret, SlashAction::Divider), None);
        assert!(filter_for(&t).iter().all(|c| c.id != "divider"));
        let t = trig("- /‸").expect("trigger");
        assert!(filter_for(&t).iter().all(|c| c.id != "divider"));
        assert!(filter_for(&t).iter().any(|c| c.id == "task"));
    }

    #[test]
    fn text_after_the_caret_rules_out_blocks() {
        assert!(!trig("/‸ rest").is_some_and(|t| t.block_ok));
        assert!(trig("/he‸   ").expect("trigger").block_ok);
    }

    #[test]
    fn no_menu_in_code_front_matter_tables_or_inline_code() {
        assert_eq!(trig("```\n/‸\n```"), None);
        assert_eq!(trig("---\ntitle: x /‸\n---\n"), None);
        assert_eq!(trig("| a | b |\n| - | - |\n| /‸ | y |"), None);
        assert_eq!(trig("`code /‸`"), None);
        // an unclosed fence is not a code block yet
        assert!(trig("```\n/‸").is_some());
        // after the block it works again
        assert!(trig("```\nx\n```\n/‸").is_some());
    }

    #[test]
    fn filter_matches_titles_keywords_and_chinese() {
        let ids = |q: &str, block| filter(q, block).iter().map(|c| c.id).collect::<Vec<_>>();
        assert_eq!(ids("table", true), ["table"]);
        assert_eq!(ids("表格", true), ["table"]);
        assert_eq!(ids("TODO", true), ["task"]);
        assert_eq!(ids("h2", true), ["h2"]);
        assert_eq!(ids("zzz", true), Vec::<&str>::new());
    }

    #[test]
    fn filter_puts_prefix_matches_first_and_keeps_menu_order() {
        let ids: Vec<_> = filter("list", true).iter().map(|c| c.id).collect();
        // "list" is a keyword of the bullet and numbered lists (prefix) and a title word of the
        // task list (contained only in the title "Task list")
        assert_eq!(ids, ["bullet", "numbered", "task"]);
        let ids: Vec<_> = filter("h", true).iter().map(|c| c.id).collect();
        assert_eq!(&ids[..3], ["h1", "h2", "h3"]);
    }

    #[test]
    fn an_empty_query_lists_everything_and_inline_only_drops_blocks() {
        assert_eq!(
            filter("", true).len(),
            COMMANDS
                .iter()
                .filter(|c| c.action != SlashAction::FormatSpacing)
                .count()
        );
        let inline: Vec<_> = filter("", false).iter().map(|c| c.id).collect();
        assert_eq!(
            inline,
            [
                "image",
                "drawing",
                "attachment",
                "link",
                "properties",
                "emoji",
                "date",
                "time",
                "datetime",
            ]
        );
    }

    #[test]
    fn line_prefix_commands() {
        assert_eq!(run("/h1‸", "h1"), "# ‸");
        assert_eq!(run("/‸", "h3"), "### ‸");
        assert_eq!(run("/bu‸", "bullet"), "- ‸");
        assert_eq!(run("/‸", "numbered"), "1. ‸");
        assert_eq!(run("/‸", "task"), "- [ ] ‸");
        assert_eq!(run("/q‸", "quote"), "> ‸");
        assert_eq!(run("intro\n/‸\nafter", "h2"), "intro\n## ‸\nafter");
    }

    #[test]
    fn code_block_leaves_the_caret_on_the_empty_line() {
        assert_eq!(run("/co‸", "code"), "```\n‸\n```");
        // inside a quote every line keeps the marker
        assert_eq!(run("> /co‸", "code"), "> ```\n> ‸\n> ```");
        assert_eq!(run("  /co‸\nnext", "code"), "  ```\n  ‸\n  ```\nnext");
    }

    #[test]
    fn table_selects_the_first_header_placeholder() {
        assert_eq!(
            run("/ta‸", "table"),
            "| «Column 1» | Column 2 | Column 3 |\n| --- | --- | --- |\n|  |  |  |"
        );
        let out = run("> /‸", "table");
        assert!(out.starts_with("> | «Column 1» |"));
        assert!(out.contains("\n> | --- | --- | --- |\n> |  |  |  |"));
    }

    #[test]
    fn the_table_parses_as_a_table() {
        let (text, caret) = split("/ta‸");
        let t = trigger(&text, caret, &[]).expect("trigger");
        let edit = apply(&text, &t, caret, SlashAction::Table).expect("edit");
        let mut out = text;
        out.replace_range(edit.range, &edit.replacement);
        let spans = markdown::parse(&out);
        let rows = spans
            .iter()
            .filter(|s| matches!(s.kind, SpanKind::TableRow { .. }))
            .count();
        assert_eq!(rows, 2);
        assert!(spans.iter().any(|s| s.kind == SpanKind::TableDelimiter));
    }

    #[test]
    fn divider_needs_a_blank_line_above() {
        assert_eq!(run("/di‸", "divider"), "---\n‸");
        assert_eq!(run("text\n\n/di‸", "divider"), "text\n\n---\n‸");
        // text directly above: add the blank line so it does not become a setext heading
        assert_eq!(run("text\n/di‸", "divider"), "text\n\n---\n‸");
        assert_eq!(run("> text\n> /di‸", "divider"), "> text\n>\n> ---\n> ‸");
    }

    #[test]
    fn divider_does_not_make_a_heading_of_the_line_above() {
        let (text, caret) = split("text\n/di‸");
        let t = trigger(&text, caret, &[]).expect("trigger");
        let edit = apply(&text, &t, caret, SlashAction::Divider).expect("edit");
        let mut out = text;
        out.replace_range(edit.range, &edit.replacement);
        let spans = markdown::parse(&out);
        assert!(spans.iter().any(|s| s.kind == SpanKind::Rule));
        assert!(!spans.iter().any(|s| matches!(s.kind, SpanKind::Heading(_))));
    }

    #[test]
    fn inline_commands_work_mid_sentence() {
        assert_eq!(run("see /li‸", "link"), "see [‸]()");
        assert_eq!(run("a /im‸", "image"), "a ![‸]()");
    }

    #[test]
    fn blocks_are_refused_mid_sentence_and_emoji_is_not_an_edit() {
        let (text, caret) = split("word /ta‸");
        let t = trigger(&text, caret, &[]).expect("trigger");
        assert_eq!(apply(&text, &t, caret, SlashAction::Table), None);
        assert_eq!(apply(&text, &t, caret, SlashAction::Emoji), None);
    }

    #[test]
    fn multibyte_text_keeps_offsets_on_boundaries() {
        assert_eq!(run("你好 /ta‸", "link"), "你好 [‸]()");
        assert_eq!(run("日本語\n/q‸", "quote"), "日本語\n> ‸");
    }

    #[test]
    fn callout_disallows_nested_callout_but_allows_other_blocks() {
        let (text, caret) = split("> [!tip] Title\n> /cal‸");
        let spans = markdown::parse(&text);
        let t = trigger(&text, caret, &spans).expect("trigger");
        assert!(t.in_quote);
        assert!(
            !filter_for(&t)
                .iter()
                .any(|c| c.action == SlashAction::Callout)
        );
        assert_eq!(apply(&text, &t, caret, SlashAction::Callout), None);
        // Other blocks (code block, table) keep `> ` on continuation lines
        assert_eq!(
            run("> [!tip] Title\n> /co‸", "code"),
            "> [!tip] Title\n> ```\n> ‸\n> ```"
        );
    }

    #[test]
    fn drawing_command_matches_keywords_and_is_non_block_non_text_edit() {
        assert!(!SlashAction::Drawing.is_block());
        for query in ["draw", "canvas", "board", "画板", "涂鸦"] {
            let input = format!("/{query}");
            let t = trigger(&input, input.len(), &[]).expect("trigger");
            let hits = filter_for(&t);
            assert!(
                hits.iter().any(|c| c.action == SlashAction::Drawing),
                "expected Drawing for query {query:?}, got {hits:?}"
            );
            assert_eq!(hits[0].action, SlashAction::Drawing, "query {query:?}");
            assert_eq!(apply(&input, &t, input.len(), SlashAction::Drawing), None);
        }
        // Works mid-sentence too because it is not a block command
        let (text, caret) = split("see /draw‸");
        let t = trigger(&text, caret, &[]).expect("trigger");
        assert!(!t.block_ok);
        assert!(
            filter_for(&t)
                .iter()
                .any(|c| c.action == SlashAction::Drawing)
        );
    }
}
