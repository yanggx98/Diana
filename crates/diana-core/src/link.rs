//! Link and image addresses in notes: which are local files, and which note a link points to.

use std::{
    collections::{HashMap, HashSet},
    fs,
    ops::Range,
    path::{Component, Path, PathBuf},
};

use crate::{
    FormatEdit, Selection, attachment,
    markdown::{Span, SpanKind, frontmatter_len},
    outline,
};

/// Whether the address starts with a URL scheme (`http:`, `data:`, `mailto:`, ...). A single
/// letter before the colon is a Windows drive, not a scheme.
pub fn has_scheme(source: &str) -> bool {
    let Some((scheme, _)) = source.split_once(':') else {
        return false;
    };
    scheme.len() > 1
        && scheme.starts_with(|c: char| c.is_ascii_alphabetic())
        && scheme
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '+' | '-' | '.'))
}

/// Decodes `%XX` escapes (`%20` is a space). A malformed escape is kept as it is.
pub fn percent_decode(s: &str) -> String {
    let bytes = s.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%'
            && i + 2 < bytes.len()
            && let Some(byte) = std::str::from_utf8(&bytes[i + 1..i + 3])
                .ok()
                .and_then(|h| u8::from_str_radix(h, 16).ok())
        {
            out.push(byte);
            i += 3;
        } else {
            out.push(bytes[i]);
            i += 1;
        }
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// Resolves a local file link (any extension) relative to `from_dir` (or `root` when starting
/// with `/`), stripping `#fragment` / `?query` and decoding `%20`-style escapes. Returns `None`
/// for URL schemes, empty paths, or paths escaping `root`.
pub fn resolve_local_file(root: &Path, from_dir: &Path, address: &str) -> Option<PathBuf> {
    let address = address.trim();
    let address = address.split(['#', '?']).next().unwrap_or_default();
    if address.is_empty() || has_scheme(address) {
        return None;
    }
    let decoded = percent_decode(address);
    let from_root = decoded.starts_with(['/', '\\']);
    let relative = Path::new(decoded.trim_start_matches(['/', '\\']));
    let mut out = if from_root { root } else { from_dir }.to_path_buf();
    for part in relative.components() {
        match part {
            Component::Normal(name) => out.push(name),
            Component::CurDir => {}
            Component::ParentDir => {
                if !out.pop() {
                    return None;
                }
            }
            Component::Prefix(_) | Component::RootDir => return None,
        }
    }
    out.starts_with(root).then_some(out)
}

/// The path of the note a link address points to, or `None` when it is not a link to a note:
/// a web or other URL address, a bare `#heading`, or a file that is not `.md`.
///
/// `from_dir` is the folder of the note holding the link; a relative address starts there, an
/// address starting with `/` starts at the vault `root`. A `#fragment` or `?query` is dropped and
/// `%20`-style escapes are decoded. `.` and `..` are resolved by name only; an address that leads
/// out of the vault gives `None`. The note may not exist: the caller checks.
pub fn resolve_note_link(root: &Path, from_dir: &Path, address: &str) -> Option<PathBuf> {
    let out = resolve_local_file(root, from_dir, address)?;
    out.extension()
        .is_some_and(|e| e.eq_ignore_ascii_case("md"))
        .then_some(out)
}

/// Resolved target of a local note link or in-note heading anchor.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct NoteLinkTarget {
    /// Target `.md` note path, or `None` for an in-note `#heading` anchor.
    pub path: Option<PathBuf>,
    /// Decoded heading anchor after `#`, if present and non-empty.
    pub anchor: Option<String>,
}

/// Resolves a note link address (including optional `#heading` anchor) or a bare `#heading`
/// in-note anchor.
pub fn resolve_note_link_target(
    root: &Path,
    from_dir: &Path,
    address: &str,
) -> Option<NoteLinkTarget> {
    let address = address.trim();
    if address.is_empty() {
        return None;
    }
    let (before_hash, raw_anchor) = match address.split_once('#') {
        Some((before, after)) => (before, Some(after)),
        None => (address, None),
    };
    let anchor = raw_anchor
        .map(percent_decode)
        .map(|s| s.trim().to_owned())
        .filter(|s| !s.is_empty());
    if before_hash.is_empty() {
        return anchor.map(|a| NoteLinkTarget {
            path: None,
            anchor: Some(a),
        });
    }
    let path = resolve_note_link(root, from_dir, before_hash)?;
    Some(NoteLinkTarget {
        path: Some(path),
        anchor,
    })
}

/// Produces a GitHub-style heading slug (lowercase, whitespace to `-`, keeping Unicode letters and
/// digits).
pub fn heading_slug(text: &str) -> String {
    let mut out = String::new();
    let mut last_dash = false;
    for ch in text.trim().chars() {
        if ch.is_alphanumeric() || ch == '_' {
            for lower in ch.to_lowercase() {
                out.push(lower);
            }
            last_dash = false;
        } else if (ch.is_whitespace() || ch == '-') && !out.is_empty() && !last_dash {
            out.push('-');
            last_dash = true;
        }
    }
    out.trim_end_matches('-').to_owned()
}

/// Finds the zero-based line number of the heading matching `anchor` (exact text, case-insensitive
/// text, or GitHub-style slug).
pub fn find_heading_line(text: &str, anchor: &str) -> Option<usize> {
    let anchor = anchor.trim().trim_start_matches('#').trim();
    if anchor.is_empty() {
        return None;
    }
    let anchor_lower = anchor.to_lowercase();
    let anchor_slug = heading_slug(anchor);
    let headings = outline::headings(text);
    headings
        .iter()
        .find(|h| {
            h.text == anchor
                || h.text.to_lowercase() == anchor_lower
                || (!anchor_slug.is_empty() && heading_slug(&h.text) == anchor_slug)
        })
        .map(|h| h.line)
}

/// Extracts deduplicated paths of other notes linked from `note_path`'s Markdown `text`.
pub fn note_links_in(root: &Path, note_path: &Path, text: &str) -> Vec<PathBuf> {
    let Some(from_dir) = note_path.parent() else {
        return Vec::new();
    };
    let body = match frontmatter_len(text) {
        Some(len) => &text[len..],
        None => text,
    };
    let mut seen = HashSet::new();
    let mut out = Vec::new();
    for event in pulldown_cmark::Parser::new(body) {
        if let pulldown_cmark::Event::Start(pulldown_cmark::Tag::Link { dest_url, .. }) = event
            && let Some(target) = resolve_note_link(root, from_dir, dest_url.as_ref())
            && target != note_path
            && seen.insert(target.clone())
        {
            out.push(target);
        }
    }
    out
}

/// In-memory index of outgoing note links so backlinks to any open note can be queried instantly.
#[derive(Clone, Debug, Default)]
pub struct BacklinkIndex {
    outgoing: HashMap<PathBuf, Vec<PathBuf>>,
}

impl BacklinkIndex {
    /// Updates the outgoing links recorded for `note_path`.
    pub fn set(&mut self, root: &Path, note_path: PathBuf, text: &str) {
        let links = note_links_in(root, &note_path, text);
        self.outgoing.insert(note_path, links);
    }

    /// Reads `note_path` from disk and updates its outgoing links (removes it if missing).
    pub fn refresh_file(&mut self, root: &Path, note_path: &Path) {
        match fs::read_to_string(note_path) {
            Ok(text) => self.set(root, note_path.to_path_buf(), &text),
            Err(_) => {
                self.outgoing.remove(note_path);
            }
        }
    }

    /// Drops removed notes and reads any notes not yet indexed.
    pub fn sync(&mut self, root: &Path, notes: &[PathBuf]) {
        let present: HashSet<&PathBuf> = notes.iter().collect();
        self.outgoing.retain(|path, _| present.contains(path));
        for path in notes {
            if !self.outgoing.contains_key(path) {
                self.refresh_file(root, path);
            }
        }
    }

    /// Returns the sorted paths of all notes that link to `target`.
    pub fn backlinks_to(&self, target: &Path) -> Vec<PathBuf> {
        let mut sources: Vec<PathBuf> = self
            .outgoing
            .iter()
            .filter(|(src, links)| *src != target && links.iter().any(|l| l == target))
            .map(|(src, _)| src.clone())
            .collect();
        sources.sort();
        sources
    }
}

/// How a note-link completion popup was triggered at the caret.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LinkTriggerKind {
    /// User typed `[[query` (replaced with standard Markdown `[Title](rel_path.md)`).
    DoubleBracket,
    /// User is typing inside `[label](query` (replaces `query` with `rel_path.md` and closes `)`).
    MarkdownDest,
}

/// Active note-link completion trigger at the caret.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LinkTrigger {
    /// Byte range to replace when a note is chosen.
    pub range: Range<usize>,
    /// Filter query typed by the user.
    pub query: String,
    pub kind: LinkTriggerKind,
}

/// Maximum query length for link completion.
const MAX_LINK_QUERY_CHARS: usize = 64;

/// Detects a note-link completion trigger at `caret` (`[[query` or `[label](query`).
/// Returns `None` inside code blocks, inline code, or front matter.
pub fn link_trigger(text: &str, spans: &[Span], caret: usize) -> Option<LinkTrigger> {
    if caret > text.len() || !text.is_char_boundary(caret) {
        return None;
    }
    let blocked = spans.iter().any(|s| {
        matches!(
            s.kind,
            SpanKind::Code | SpanKind::CodeBlock | SpanKind::FrontMatter
        ) && s.range.start < caret
            && caret <= s.range.end
    });
    if blocked {
        return None;
    }
    let line_start = text[..caret].rfind('\n').map_or(0, |i| i + 1);
    let before = &text[line_start..caret];

    // 1. Check `[[query`
    if let Some(rel_open) = before.rfind("[[") {
        let query = &before[rel_open + 2..];
        if !query.contains(']')
            && !query.contains('[')
            && query.chars().count() <= MAX_LINK_QUERY_CHARS
        {
            let start = line_start + rel_open;
            let end = if text[caret..].starts_with("]]") {
                caret + 2
            } else {
                caret
            };
            return Some(LinkTrigger {
                range: start..end,
                query: query.to_owned(),
                kind: LinkTriggerKind::DoubleBracket,
            });
        }
    }

    // 2. Check `[label](query`
    if let Some(rel_paren) = before.rfind("](") {
        let query = &before[rel_paren + 2..];
        let has_open_bracket = before[..rel_paren].contains('[');
        if has_open_bracket
            && !query.contains(')')
            && !query.contains('\n')
            && !query.chars().any(char::is_whitespace)
            && !has_scheme(query)
            && query.chars().count() <= MAX_LINK_QUERY_CHARS
        {
            let start = line_start + rel_paren + 2;
            return Some(LinkTrigger {
                range: start..caret,
                query: query.to_owned(),
                kind: LinkTriggerKind::MarkdownDest,
            });
        }
    }

    None
}

/// Computes a portable, percent-encoded relative Markdown link from `from_dir` to `target`.
pub fn relative_note_link(from_dir: &Path, target: &Path) -> Option<String> {
    let from_parts: Vec<Component<'_>> = from_dir.components().collect();
    let target_parts: Vec<Component<'_>> = target.components().collect();
    let common = from_parts
        .iter()
        .zip(target_parts.iter())
        .take_while(|(a, b)| a == b)
        .count();
    let mut segments: Vec<String> = Vec::new();
    for _ in common..from_parts.len() {
        segments.push("..".to_owned());
    }
    for part in &target_parts[common..] {
        match part {
            Component::Normal(s) => segments.push(s.to_string_lossy().into_owned()),
            _ => return None,
        }
    }
    if segments.is_empty() {
        return None;
    }
    let joined = segments.join("/");
    Some(attachment::encode_link(&joined))
}

/// Builds the [`FormatEdit`] that inserts a standard Markdown note link for `trigger`.
pub fn apply_link_completion(
    text: &str,
    trigger: &LinkTrigger,
    title: &str,
    rel_path: &str,
) -> FormatEdit {
    match trigger.kind {
        LinkTriggerKind::DoubleBracket => {
            let escaped_title = title.replace('[', "\\[").replace(']', "\\]");
            let replacement = format!("[{escaped_title}]({rel_path})");
            let caret = trigger.range.start + replacement.len();
            FormatEdit {
                range: trigger.range.clone(),
                replacement,
                selection: Selection::caret(caret),
            }
        }
        LinkTriggerKind::MarkdownDest => {
            let has_closing_paren = text[trigger.range.end..].starts_with(')');
            let replacement = if has_closing_paren {
                rel_path.to_owned()
            } else {
                format!("{rel_path})")
            };
            let caret = trigger.range.start + replacement.len() + usize::from(has_closing_paren);
            FormatEdit {
                range: trigger.range.clone(),
                replacement,
                selection: Selection::caret(caret),
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn schemes_are_told_from_drives() {
        assert!(has_scheme("https://x.y"));
        assert!(has_scheme("mailto:a@b.c"));
        assert!(!has_scheme("C:\\notes\\a.md"));
        assert!(!has_scheme("notes/a.md"));
    }

    #[test]
    fn percent_escapes_are_decoded() {
        assert_eq!(percent_decode("a%20b%E4%B8%AD"), "a b中");
        assert_eq!(percent_decode("100%"), "100%");
    }

    #[test]
    fn note_links_resolve_relative_to_the_notes_folder() {
        let root = Path::new("/v");
        let from = Path::new("/v/Work");
        let at = |a: &str| resolve_note_link(root, from, a);
        assert_eq!(at("b.md"), Some(PathBuf::from("/v/Work/b.md")));
        assert_eq!(at("./sub/b.md"), Some(PathBuf::from("/v/Work/sub/b.md")));
        assert_eq!(at("../a.md"), Some(PathBuf::from("/v/a.md")));
        assert_eq!(at("/top.md"), Some(PathBuf::from("/v/top.md")));
        assert_eq!(
            at("My%20Note.MD#intro"),
            Some(PathBuf::from("/v/Work/My Note.MD"))
        );
        assert_eq!(at("b.md?x=1"), Some(PathBuf::from("/v/Work/b.md")));
    }

    #[test]
    fn other_addresses_are_not_note_links() {
        let root = Path::new("/v");
        let from = Path::new("/v/Work");
        for a in [
            "",
            "#heading",
            "https://x.y/a.md",
            "mailto:a@b.c",
            "pic.png",
            "folder",
            "../../out.md",
            "../../../out.md",
        ] {
            assert_eq!(resolve_note_link(root, from, a), None, "{a:?}");
        }
    }

    #[test]
    fn resolves_heading_anchors_and_finds_matching_heading_lines() {
        let root = Path::new("/v");
        let from = Path::new("/v/Work");
        assert_eq!(
            resolve_note_link_target(root, from, "#Getting%20Started"),
            Some(NoteLinkTarget {
                path: None,
                anchor: Some("Getting Started".into()),
            })
        );
        assert_eq!(
            resolve_note_link_target(root, from, "b.md#section-2"),
            Some(NoteLinkTarget {
                path: Some(PathBuf::from("/v/Work/b.md")),
                anchor: Some("section-2".into()),
            })
        );
        let note = "# Getting Started\n\nIntro\n\n## 第二节 架构\n\nText\n";
        assert_eq!(find_heading_line(note, "getting-started"), Some(0));
        assert_eq!(find_heading_line(note, "Getting Started"), Some(0));
        assert_eq!(find_heading_line(note, "第二节-架构"), Some(4));
        assert_eq!(find_heading_line(note, "missing"), None);
    }

    #[test]
    fn backlink_index_tracks_links_across_notes() {
        let root = Path::new("/v");
        let a = PathBuf::from("/v/a.md");
        let b = PathBuf::from("/v/sub/b.md");
        let c = PathBuf::from("/v/c.md");
        let mut index = BacklinkIndex::default();
        index.set(
            root,
            a.clone(),
            "See [B](sub/b.md#top) and [B again](sub/b.md)",
        );
        index.set(root, b.clone(), "Back to [A](../a.md)");
        index.set(root, c.clone(), "Also [B](sub/b.md)");
        assert_eq!(index.backlinks_to(&b), vec![a.clone(), c.clone()]);
        assert_eq!(index.backlinks_to(&a), vec![b.clone()]);
        assert!(index.backlinks_to(&c).is_empty());
    }

    #[test]
    fn link_trigger_detects_double_bracket_and_markdown_dest() {
        let t1 = "See [[arch";
        let trig1 = link_trigger(t1, &[], t1.len()).expect("trigger");
        assert_eq!(trig1.kind, LinkTriggerKind::DoubleBracket);
        assert_eq!(trig1.range, 4..10);
        assert_eq!(trig1.query, "arch");

        let edit1 = apply_link_completion(t1, &trig1, "Architecture", "docs/Architecture.md");
        let mut out1 = t1.to_owned();
        out1.replace_range(edit1.range, &edit1.replacement);
        assert_eq!(out1, "See [Architecture](docs/Architecture.md)");

        let t2 = "See [Arch](docs/ar)";
        let trig2 = link_trigger(t2, &[], t2.len() - 1).expect("dest trigger");
        assert_eq!(trig2.kind, LinkTriggerKind::MarkdownDest);
        assert_eq!(trig2.query, "docs/ar");
        let edit2 = apply_link_completion(t2, &trig2, "Arch", "docs/Architecture.md");
        let mut out2 = t2.to_owned();
        out2.replace_range(edit2.range, &edit2.replacement);
        assert_eq!(out2, "See [Arch](docs/Architecture.md)");
        assert_eq!(edit2.selection.head, out2.len());

        // Relative path calculation with spaces encoded.
        let rel = relative_note_link(
            Path::new("/vault/Work"),
            Path::new("/vault/Notes/My Plan.md"),
        )
        .unwrap();
        assert_eq!(rel, "../Notes/My%20Plan.md");
        assert_eq!(
            resolve_note_link(Path::new("/vault"), Path::new("/vault/Work"), &rel),
            Some(PathBuf::from("/vault/Notes/My Plan.md"))
        );
    }
}
