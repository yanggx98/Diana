//! A read-only look at the YAML front matter at the start of a note: its keys and values, and
//! the tags and aliases among them.
//!
//! This is not a YAML parser. It reads what notes use in practice: `key: value`, an inline list
//! `[a, b]`, a block list (`- a` lines under the key) and a `|` or `>` text block. Anything else,
//! such as nested maps, is skipped. Nothing here ever writes: the front matter stays in the note
//! exactly as it was written.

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
}
