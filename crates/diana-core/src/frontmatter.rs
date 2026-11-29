//! Reading and round-trip-safe editing of YAML front matter at the start of a note.
//!
//! This is not a full YAML parser. It handles what notes use in practice: `key: value`, inline
//! lists `[a, b]`, block lists (`- a` lines under the key) and `|` / `>` text blocks. Edits only
//! replace the targeted key's lines (or insert right before the closing `---`), leaving comments,
//! unrelated keys and nested maps untouched.

use std::ops::Range;

use crate::markdown::frontmatter_len;

/// A value of a front matter key.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Value {
    Text(String),
    List(Vec<String>),
}

impl Value {
    /// The value as a list of words: a list as it is, text split at commas.
    fn items(&self) -> Vec<String> {
        match self {
            Value::List(items) => items.clone(),
            Value::Text(text) => text.split(',').map(str::to_owned).collect(),
        }
    }
}

/// The keys of a note's front matter, in the order they are written.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct FrontMatter {
    pub entries: Vec<(String, Value)>,
}

impl FrontMatter {
    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    /// The value of `key` (case-insensitive).
    pub fn get(&self, key: &str) -> Option<&Value> {
        self.entries
            .iter()
            .find(|(k, _)| k.eq_ignore_ascii_case(key))
            .map(|(_, v)| v)
    }

    /// The tags (`tags` or `tag`), without a leading `#`, each once, in order. Text is split at
    /// commas and spaces: `tags: a, b` and `tags: a b` both give two tags.
    pub fn tags(&self) -> Vec<String> {
        let mut out: Vec<String> = Vec::new();
        for key in ["tags", "tag"] {
            let Some(value) = self.get(key) else {
                continue;
            };
            let words: Vec<String> = match value {
                Value::List(items) => items.clone(),
                Value::Text(text) => text
                    .split(|c: char| c == ',' || c.is_whitespace())
                    .map(str::to_owned)
                    .collect(),
            };
            for word in words {
                let tag = word.trim().trim_start_matches('#').trim();
                if !tag.is_empty() && !out.iter().any(|t| t == tag) {
                    out.push(tag.to_owned());
                }
            }
        }
        out
    }

    /// The aliases (`aliases` or `alias`), each once, in order. A text value is split at commas.
    pub fn aliases(&self) -> Vec<String> {
        let mut out: Vec<String> = Vec::new();
        for key in ["aliases", "alias"] {
            let Some(value) = self.get(key) else {
                continue;
            };
            for item in value.items() {
                let alias = item.trim();
                if !alias.is_empty() && !out.iter().any(|a| a == alias) {
                    out.push(alias.to_owned());
                }
            }
        }
        out
    }
}

/// The front matter of `text`, or `None` when the text does not start with one.
pub fn read(text: &str) -> Option<FrontMatter> {
    let len = frontmatter_len(text)?;
    let block = &text[..len];
    // the lines between the opening and the closing line
    let mut lines: Vec<&str> = block.lines().collect();
    lines.remove(0);
    lines.pop();
    Some(FrontMatter {
        entries: entries(&lines),
    })
}

fn entries(lines: &[&str]) -> Vec<(String, Value)> {
    let mut out = Vec::new();
    let mut i = 0;
    while i < lines.len() {
        let line = lines[i];
        i += 1;
        // only top-level `key: value` lines start an entry
        if line.starts_with([' ', '\t', '#', '-']) || line.trim().is_empty() {
            continue;
        }
        let Some((key, rest)) = line.split_once(':') else {
            continue;
        };
        let (key, rest) = (key.trim(), rest.trim());
        if key.is_empty() {
            continue;
        }
        // what follows on the next lines: indented text or `- item` lines
        let mut body: Vec<&str> = Vec::new();
        while i < lines.len() {
            let next = lines[i];
            let belongs = next.starts_with([' ', '\t']) || next.starts_with("- ") || next == "-";
            if next.trim().is_empty() || belongs {
                body.push(next);
                i += 1;
            } else {
                break;
            }
        }
        while body.last().is_some_and(|l| l.trim().is_empty()) {
            body.pop();
        }
        let value = if rest.is_empty() {
            let items: Vec<String> = body
                .iter()
                .filter_map(|l| l.trim().strip_prefix('-'))
                .map(|item| unquote(item.trim()))
                .collect();
            if items.is_empty() {
                // a nested map or nothing: not shown
                Value::Text(String::new())
            } else {
                Value::List(items)
            }
        } else if matches!(rest, "|" | ">" | "|-" | ">-" | "|+" | ">+") {
            let sep = if rest.starts_with('|') { "\n" } else { " " };
            let text: Vec<&str> = body.iter().map(|l| l.trim()).collect();
            Value::Text(text.join(sep).trim().to_owned())
        } else if let Some(inner) = rest.strip_prefix('[').and_then(|r| r.strip_suffix(']')) {
            Value::List(
                inner
                    .split(',')
                    .map(|item| unquote(item.trim()))
                    .filter(|item| !item.is_empty())
                    .collect(),
            )
        } else {
            Value::Text(unquote(rest))
        };
        out.push((key.to_owned(), value));
    }
    out
}

/// `"a b"` and `'a b'` without their quotes; an unquoted value loses a trailing ` # comment`.
fn unquote(value: &str) -> String {
    let value = value.trim();
    for quote in ['"', '\''] {
        if let Some(inner) = value
            .strip_prefix(quote)
            .and_then(|v| v.strip_suffix(quote))
            .filter(|_| value.len() >= 2)
        {
            return if quote == '"' {
                inner.replace("\\\"", "\"").replace("\\\\", "\\")
            } else {
                inner.replace("''", "'")
            };
        }
    }
    match value.find(" #") {
        Some(at) => value[..at].trim_end().to_owned(),
        None => value.to_owned(),
    }
}

/// Sets or appends a front matter property, returning the byte range in `text` to replace and the
/// replacement text. Unrelated keys, comments and nested maps are preserved verbatim.
pub fn set_property(text: &str, key: &str, value: &Value) -> Option<(Range<usize>, String)> {
    let key = valid_key(key)?;
    let formatted = format_entry(key, value);
    let Some(fm_len) = frontmatter_len(text) else {
        return Some((0..0, format!("---\n{formatted}---\n")));
    };
    let spans = entry_spans(text, fm_len);
    if let Some((_, range)) = spans
        .iter()
        .find(|(existing, _)| existing.eq_ignore_ascii_case(key))
    {
        return Some((range.clone(), formatted));
    }
    let insert_at = closing_line_start(text, fm_len);
    Some((insert_at..insert_at, formatted))
}

/// Removes a front matter property (case-insensitive). If no non-empty lines remain in the front
/// matter block, removes the entire front matter block.
pub fn remove_property(text: &str, key: &str) -> Option<(Range<usize>, String)> {
    let key = valid_key(key)?;
    let fm_len = frontmatter_len(text)?;
    let spans = entry_spans(text, fm_len);
    let (_, range) = spans
        .iter()
        .find(|(existing, _)| existing.eq_ignore_ascii_case(key))?;
    let body_start = opening_line_end(text, fm_len);
    let close_start = closing_line_start(text, fm_len);
    let before = &text[body_start..range.start];
    let after = &text[range.end..close_start];
    if before.trim().is_empty() && after.trim().is_empty() {
        Some((0..fm_len, String::new()))
    } else {
        Some((range.clone(), String::new()))
    }
}

/// Adds a tag to the note's front matter (`tags`, or `tag` if already present). Returns `None` if
/// the tag is empty/invalid or already present.
pub fn add_tag(text: &str, tag: &str) -> Option<(Range<usize>, String)> {
    let tag = clean_tag(tag)?;
    let existing = read(text);
    let mut tags = existing.as_ref().map_or_else(Vec::new, FrontMatter::tags);
    if tags.iter().any(|t| t == tag) {
        return None;
    }
    tags.push(tag.to_owned());
    let key = existing
        .as_ref()
        .and_then(|fm| {
            fm.entries
                .iter()
                .find(|(k, _)| k.eq_ignore_ascii_case("tags") || k.eq_ignore_ascii_case("tag"))
                .map(|(k, _)| k.as_str())
        })
        .unwrap_or("tags");
    set_property(text, key, &Value::List(tags))
}

/// Removes a tag from the note's front matter. Removes the `tags`/`tag` key when no tags remain.
pub fn remove_tag(text: &str, tag: &str) -> Option<(Range<usize>, String)> {
    let tag = clean_tag(tag)?;
    let existing = read(text)?;
    let mut tags = existing.tags();
    let before = tags.len();
    tags.retain(|t| t != tag);
    if tags.len() == before {
        return None;
    }
    let key = existing
        .entries
        .iter()
        .find(|(k, _)| k.eq_ignore_ascii_case("tags") || k.eq_ignore_ascii_case("tag"))
        .map(|(k, _)| k.as_str())
        .unwrap_or("tags");
    if tags.is_empty() {
        remove_property(text, key)
    } else {
        set_property(text, key, &Value::List(tags))
    }
}

fn valid_key(key: &str) -> Option<&str> {
    let key = key.trim();
    if key.is_empty() || key.contains(['\n', '\r', ':']) || key.starts_with([' ', '\t', '#', '-']) {
        return None;
    }
    Some(key)
}

fn clean_tag(tag: &str) -> Option<&str> {
    let tag = tag.trim().trim_start_matches('#').trim();
    if tag.is_empty() || tag.contains(['\n', '\r', ',']) {
        return None;
    }
    Some(tag)
}

fn format_entry(key: &str, value: &Value) -> String {
    match value {
        Value::Text(text) => {
            let trimmed = text.trim();
            if trimmed.is_empty() {
                format!("{key}:\n")
            } else {
                format!("{key}: {}\n", format_scalar(trimmed, false))
            }
        }
        Value::List(items) => {
            let rendered: Vec<String> = items
                .iter()
                .map(|item| format_scalar(item.trim(), true))
                .filter(|item| !item.is_empty())
                .collect();
            format!("{key}: [{}]\n", rendered.join(", "))
        }
    }
}

fn format_scalar(value: &str, in_list: bool) -> String {
    if value.is_empty() {
        return String::new();
    }
    let needs_quotes = value.starts_with([
        '[', '{', '"', '\'', '-', '?', '|', '>', '*', '&', '!', '%', '@', '`', '#',
    ]) || value.contains(": ")
        || value.contains(" #")
        || value.contains(['\n', '\r'])
        || (in_list && value.contains([',', ']']))
        || value.ends_with(':');
    if needs_quotes {
        let escaped = value
            .replace('\\', "\\\\")
            .replace('"', "\\\"")
            .replace('\n', "\\n");
        format!("\"{escaped}\"")
    } else {
        value.to_owned()
    }
}

/// Byte offset right after the opening `---\n` line.
fn opening_line_end(text: &str, fm_len: usize) -> usize {
    let block = &text[..fm_len];
    block.find('\n').map_or(fm_len, |i| i + 1)
}

/// Byte offset of the start of the closing `---` / `...` line inside `text[..fm_len]`.
fn closing_line_start(text: &str, fm_len: usize) -> usize {
    let block = &text[..fm_len];
    let trimmed = block.strip_suffix('\n').unwrap_or(block);
    let trimmed = trimmed.strip_suffix('\r').unwrap_or(trimmed);
    trimmed.rfind('\n').map_or(0, |i| i + 1)
}

/// Byte ranges of each top-level `key: ...` entry (including its indented / `- ` continuation
/// lines, up to and including the trailing newline).
fn entry_spans(text: &str, fm_len: usize) -> Vec<(&str, Range<usize>)> {
    let body_start = opening_line_end(text, fm_len);
    let close_start = closing_line_start(text, fm_len);
    if body_start >= close_start {
        return Vec::new();
    }
    let body = &text[body_start..close_start];
    let mut lines: Vec<(usize, usize, &str)> = Vec::new();
    let mut pos = body_start;
    for raw in body.split_inclusive('\n') {
        let len = raw.len();
        let content = raw.trim_end_matches(['\r', '\n']);
        lines.push((pos, pos + len, content));
        pos += len;
    }

    let mut out = Vec::new();
    let mut i = 0;
    while i < lines.len() {
        let (start, mut end, line) = lines[i];
        i += 1;
        if line.starts_with([' ', '\t', '#', '-']) || line.trim().is_empty() {
            continue;
        }
        let Some((key, _)) = line.split_once(':') else {
            continue;
        };
        let key = key.trim();
        if key.is_empty() {
            continue;
        }
        let mut last_non_blank_end = end;
        while i < lines.len() {
            let (_, next_end, next) = lines[i];
            let belongs = next.starts_with([' ', '\t']) || next.starts_with("- ") || next == "-";
            if next.trim().is_empty() {
                i += 1;
            } else if belongs {
                last_non_blank_end = next_end;
                i += 1;
            } else {
                break;
            }
        }
        end = last_non_blank_end;
        out.push((key, start..end));
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn text(s: &str) -> Value {
        Value::Text(s.to_owned())
    }

    fn list(items: &[&str]) -> Value {
        Value::List(items.iter().map(|s| (*s).to_owned()).collect())
    }

    #[test]
    fn no_front_matter_means_none() {
        assert_eq!(read("just text"), None);
        assert_eq!(read("x\n---\na: 1\n---\n"), None);
        assert_eq!(read("---\na: 1\n"), None, "never closed");
        assert!(read("---\n---\nbody").unwrap().is_empty());
    }

    #[test]
    fn plain_quoted_and_commented_values() {
        let fm = read(
            "---\ntitle: Reading list\nauthor: \"Ann: B\"\nmood: 'it''s fine'\nstatus: draft # not final\nempty:\n---\nbody",
        )
        .unwrap();
        assert_eq!(fm.get("title"), Some(&text("Reading list")));
        assert_eq!(fm.get("author"), Some(&text("Ann: B")));
        assert_eq!(fm.get("mood"), Some(&text("it's fine")));
        assert_eq!(fm.get("status"), Some(&text("draft")));
        assert_eq!(fm.get("empty"), Some(&text("")));
        assert_eq!(fm.get("TITLE"), Some(&text("Reading list")));
        let keys: Vec<_> = fm.entries.iter().map(|(k, _)| k.as_str()).collect();
        assert_eq!(keys, ["title", "author", "mood", "status", "empty"]);
    }

    #[test]
    fn inline_and_block_lists() {
        let fm = read(
            "---\ntags: [rust, \"to read\", ]\naliases:\n  - One\n  - 'Two'\nlinks:\n- a\n- b\ndone: true\n---\n",
        )
        .unwrap();
        assert_eq!(fm.get("tags"), Some(&list(&["rust", "to read"])));
        assert_eq!(fm.get("aliases"), Some(&list(&["One", "Two"])));
        assert_eq!(fm.get("links"), Some(&list(&["a", "b"])));
        assert_eq!(fm.get("done"), Some(&text("true")));
    }

    #[test]
    fn text_blocks_and_nested_maps() {
        let fm = read(
            "---\nsummary: |\n  line one\n  line two\nnote: >\n  folded\n  text\nmeta:\n  a: 1\n  b: 2\nafter: ok\n---\n",
        )
        .unwrap();
        assert_eq!(fm.get("summary"), Some(&text("line one\nline two")));
        assert_eq!(fm.get("note"), Some(&text("folded text")));
        // a nested map has no value to show, and does not swallow the next key
        assert_eq!(fm.get("meta"), Some(&text("")));
        assert_eq!(fm.get("after"), Some(&text("ok")));
    }

    #[test]
    fn tags_and_aliases_are_cleaned() {
        let fm = read("---\ntags: [\"#a\", b, a, '']\nalias: Short, Other name\n---\n").unwrap();
        assert_eq!(fm.tags(), ["a", "b"]);
        assert_eq!(fm.aliases(), ["Short", "Other name"]);
        let fm = read("---\ntags: x, y z #w\n---\n").unwrap();
        assert_eq!(fm.tags(), ["x", "y", "z"].map(String::from));
        let fm = read("---\ntitle: t\n---\n").unwrap();
        assert!(fm.tags().is_empty() && fm.aliases().is_empty());
    }

    #[test]
    fn crlf_notes_read_the_same() {
        let fm = read("---\r\ntitle: A\r\ntags: [x]\r\n---\r\nbody").unwrap();
        assert_eq!(fm.get("title"), Some(&text("A")));
        assert_eq!(fm.tags(), ["x"]);
    }

    fn apply_edit(text: &str, edit: Option<(Range<usize>, String)>) -> String {
        let (range, replacement) = edit.expect("expected edit");
        let mut out = text.to_owned();
        out.replace_range(range, &replacement);
        out
    }

    #[test]
    fn set_and_remove_property_preserves_other_lines_and_comments() {
        let note = "---\n# keep comment\ntitle: Old\nmeta:\n  nested: 1\nauthor: Ann\n---\nBody";
        let updated = apply_edit(note, set_property(note, "title", &text("New: Title")));
        assert_eq!(
            updated,
            "---\n# keep comment\ntitle: \"New: Title\"\nmeta:\n  nested: 1\nauthor: Ann\n---\nBody"
        );
        let added = apply_edit(&updated, set_property(&updated, "status", &text("draft")));
        assert_eq!(
            added,
            "---\n# keep comment\ntitle: \"New: Title\"\nmeta:\n  nested: 1\nauthor: Ann\nstatus: draft\n---\nBody"
        );
        let removed = apply_edit(&added, remove_property(&added, "author"));
        assert_eq!(
            removed,
            "---\n# keep comment\ntitle: \"New: Title\"\nmeta:\n  nested: 1\nstatus: draft\n---\nBody"
        );
    }

    #[test]
    fn set_property_creates_front_matter_when_missing_and_remove_cleans_up_empty() {
        let note = "Hello";
        let with_fm = apply_edit(note, set_property(note, "author", &text("Bob")));
        assert_eq!(with_fm, "---\nauthor: Bob\n---\nHello");
        let back = apply_edit(&with_fm, remove_property(&with_fm, "author"));
        assert_eq!(back, "Hello");
    }

    #[test]
    fn add_and_remove_tags_round_trips_cleanly() {
        let note = "---\ntags:\n  - rust\nauthor: Ann\n---\nBody";
        assert!(add_tag(note, "#rust").is_none());
        let added = apply_edit(note, add_tag(note, "#gpui"));
        assert_eq!(added, "---\ntags: [rust, gpui]\nauthor: Ann\n---\nBody");
        let one_left = apply_edit(&added, remove_tag(&added, "rust"));
        assert_eq!(one_left, "---\ntags: [gpui]\nauthor: Ann\n---\nBody");
        let none_left = apply_edit(&one_left, remove_tag(&one_left, "gpui"));
        assert_eq!(none_left, "---\nauthor: Ann\n---\nBody");
    }
}
