//! Link and image addresses in notes: which are local files, and which note a link points to.

use std::{
    collections::{HashMap, HashSet},
    ops::Range,
    path::{Component, Path, PathBuf},
};

use crate::{
    FormatEdit, Selection, attachment,
    markdown::{Span, SpanKind, frontmatter_len},
    outline,
    search::read_note_text,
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

/// Normalizes a path for map/equality comparison (case-insensitive on Windows).
pub(crate) fn path_key(path: &Path) -> String {
    let s = path.to_string_lossy().replace('\\', "/");
    if cfg!(windows) { s.to_lowercase() } else { s }
}

/// One resolved note link occurrence found in a note's Markdown text.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct NoteLink {
    /// Target `.md` note path resolved inside the vault.
    pub target: PathBuf,
    /// Optional `#heading` anchor after `#`.
    pub anchor: Option<String>,
    /// Zero-based line number in the source note.
    pub line: usize,
    /// Byte range of the link in the source note text (BOM stripped, LF).
    pub range: Range<usize>,
    /// Short trimmed excerpt of the line where the link appears.
    pub snippet: String,
}

/// A backlink occurrence pointing from `source` to the queried note.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Backlink {
    /// Source note path containing the link.
    pub source: PathBuf,
    /// Optional `#heading` anchor.
    pub anchor: Option<String>,
    /// Zero-based line number in `source`.
    pub line: usize,
    /// Byte range of the link in `source`.
    pub range: Range<usize>,
    /// Short trimmed excerpt of the line where the link appears.
    pub snippet: String,
}

impl Backlink {
    /// Looks up the occurrence in the current source file before jumping to its byte range.
    pub fn current_range(&self, root: &Path, target: &Path) -> Option<Range<usize>> {
        let text = read_note_text(&self.source)?;
        let target = path_key(target);
        let entries = note_link_entries(root, &self.source, &text);
        let mut matching = entries
            .into_iter()
            .filter(|link| path_key(&link.target) == target && link.anchor == self.anchor);
        let first = matching.next()?;
        let Some(second) = matching.next() else {
            return Some(first.range);
        };
        [first, second]
            .into_iter()
            .chain(matching)
            .find(|link| link.range == self.range && link.snippet == self.snippet)
            .map(|link| link.range)
    }
}

/// An outgoing link occurrence from the queried note.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct OutgoingLink {
    /// Target `.md` note path (canonicalized when present in the vault).
    pub target: PathBuf,
    /// Optional `#heading` anchor.
    pub anchor: Option<String>,
    /// Zero-based line number in the source note.
    pub line: usize,
    /// Byte range of the link in the source note.
    pub range: Range<usize>,
    /// Short trimmed excerpt of the line where the link appears.
    pub snippet: String,
    /// Whether `target` currently exists in the indexed vault.
    pub exists: bool,
}

fn line_snippet(text: &str, at: usize) -> String {
    let at = at.min(text.len());
    let start = text[..at].rfind('\n').map_or(0, |i| i + 1);
    let end = text[at..].find('\n').map_or(text.len(), |i| at + i);
    let trimmed = text[start..end].trim();
    const MAX_CHARS: usize = 120;
    if trimmed.chars().count() <= MAX_CHARS {
        trimmed.to_owned()
    } else {
        let mut out: String = trimmed.chars().take(MAX_CHARS - 1).collect();
        out.push('…');
        out
    }
}

/// Extracts all resolved note link occurrences from `note_path`'s Markdown `text` (with line
/// numbers, byte ranges, optional `#heading` anchors, and line context snippets).
pub fn note_link_entries(root: &Path, note_path: &Path, text: &str) -> Vec<NoteLink> {
    let Some(from_dir) = note_path.parent() else {
        return Vec::new();
    };
    let base = frontmatter_len(text).unwrap_or(0);
    let base_lines = text[..base].bytes().filter(|&b| b == b'\n').count();
    let body = &text[base..];
    let self_key = path_key(note_path);
    let mut seen: HashSet<(String, usize)> = HashSet::new();
    let mut out = Vec::new();
    for (event, r) in pulldown_cmark::Parser::new(body).into_offset_iter() {
        if let pulldown_cmark::Event::Start(pulldown_cmark::Tag::Link { dest_url, .. }) = event
            && let Some(NoteLinkTarget {
                path: Some(target),
                anchor,
            }) = resolve_note_link_target(root, from_dir, dest_url.as_ref())
        {
            let target_key = path_key(&target);
            if target_key == self_key {
                continue;
            }
            let line = base_lines + body[..r.start].bytes().filter(|&b| b == b'\n').count();
            if !seen.insert((target_key, line)) {
                continue;
            }
            let abs_start = base + r.start;
            let abs_end = (base + r.end).min(text.len());
            out.push(NoteLink {
                target,
                anchor,
                line,
                range: abs_start..abs_end,
                snippet: line_snippet(text, abs_start),
            });
        }
    }
    out
}

/// Extracts deduplicated paths of other notes linked from `note_path`'s Markdown `text`.
pub fn note_links_in(root: &Path, note_path: &Path, text: &str) -> Vec<PathBuf> {
    let mut seen = HashSet::new();
    let mut out = Vec::new();
    for entry in note_link_entries(root, note_path, text) {
        if seen.insert(path_key(&entry.target)) {
            out.push(entry.target);
        }
    }
    out
}

/// In-memory index of note links across a vault so backlinks, outgoing links, context snippets,
/// and broken-link status for any note can be queried instantly.
#[derive(Clone, Debug, Default)]
pub struct BacklinkIndex {
    outgoing: HashMap<PathBuf, Vec<NoteLink>>,
    known_keys: HashMap<String, PathBuf>,
}

/// Alias for [`BacklinkIndex`], reflecting its bidirectional (outgoing + backlink) role.
pub type LinkIndex = BacklinkIndex;

impl BacklinkIndex {
    /// Updates the outgoing links recorded for `note_path` from its in-memory `text`.
    pub fn set(&mut self, root: &Path, note_path: PathBuf, text: &str) {
        let links = note_link_entries(root, &note_path, text);
        self.insert_links(note_path, links);
    }

    pub(crate) fn insert_links(&mut self, note_path: PathBuf, links: Vec<NoteLink>) {
        self.known_keys
            .insert(path_key(&note_path), note_path.clone());
        self.outgoing.insert(note_path, links);
    }

    /// Reads `note_path` from disk and updates its outgoing links (removes it if missing).
    pub fn refresh_file(&mut self, root: &Path, note_path: &Path) {
        match read_note_text(note_path) {
            Some(text) => self.set(root, note_path.to_path_buf(), &text),
            None => {
                self.outgoing.remove(note_path);
                self.known_keys.remove(&path_key(note_path));
            }
        }
    }

    /// Drops removed notes and reads any notes not yet indexed.
    pub fn sync(&mut self, root: &Path, notes: &[PathBuf]) {
        let present: HashSet<&PathBuf> = notes.iter().collect();
        self.outgoing.retain(|path, _| present.contains(path));
        self.known_keys.clear();
        for path in notes {
            self.known_keys.insert(path_key(path), path.clone());
        }
        for path in notes {
            if !self.outgoing.contains_key(path) {
                self.refresh_file(root, path);
            }
        }
    }

    /// Returns the sorted paths of all notes that link to `target`.
    pub fn backlinks_to(&self, target: &Path) -> Vec<PathBuf> {
        let target_key = path_key(target);
        let mut sources: Vec<PathBuf> = self
            .outgoing
            .iter()
            .filter(|(src, links)| {
                path_key(src) != target_key
                    && links.iter().any(|l| path_key(&l.target) == target_key)
            })
            .map(|(src, _)| src.clone())
            .collect();
        sources.sort();
        sources
    }

    /// Returns all backlink occurrences pointing to `target`, with line numbers, byte ranges,
    /// anchors, and line context snippets, sorted by source path and line number.
    pub fn backlink_entries_to(&self, target: &Path) -> Vec<Backlink> {
        let target_key = path_key(target);
        let mut out: Vec<Backlink> = Vec::new();
        for (src, links) in &self.outgoing {
            if path_key(src) == target_key {
                continue;
            }
            for link in links {
                if path_key(&link.target) == target_key {
                    out.push(Backlink {
                        source: src.clone(),
                        anchor: link.anchor.clone(),
                        line: link.line,
                        range: link.range.clone(),
                        snippet: link.snippet.clone(),
                    });
                }
            }
        }
        out.sort_by(|a, b| {
            a.source
                .cmp(&b.source)
                .then_with(|| a.line.cmp(&b.line))
                .then_with(|| a.range.start.cmp(&b.range.start))
        });
        out
    }

    /// Returns all outgoing note link occurrences from `source` in document order, annotated with
    /// whether each target note currently exists in the indexed vault.
    pub fn outgoing_from(&self, source: &Path) -> Vec<OutgoingLink> {
        let entries = self.outgoing.get(source).or_else(|| {
            let key = path_key(source);
            self.known_keys
                .get(&key)
                .and_then(|canonical| self.outgoing.get(canonical))
        });
        let Some(entries) = entries else {
            return Vec::new();
        };
        entries
            .iter()
            .map(|link| {
                let key = path_key(&link.target);
                let canonical = self.known_keys.get(&key);
                OutgoingLink {
                    target: canonical.cloned().unwrap_or_else(|| link.target.clone()),
                    anchor: link.anchor.clone(),
                    line: link.line,
                    range: link.range.clone(),
                    snippet: link.snippet.clone(),
                    exists: canonical.is_some(),
                }
            })
            .collect()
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

impl LinkTrigger {
    /// Splits a `DoubleBracket` query into `(note_query, anchor_query, custom_label)`.
    /// Examples:
    /// - `"arch"` -> `("arch", None, None)`
    /// - `"#intro"` -> `("", Some("intro"), None)`
    /// - `"arch#intro|My Arch"` -> `("arch", Some("intro"), Some("My Arch"))`
    /// - `"arch|Custom"` -> `("arch", None, Some("Custom"))`
    pub fn parsed_query(&self) -> (&str, Option<&str>, Option<&str>) {
        let (target_part, label_part) = match self.query.split_once('|') {
            Some((left, right)) => (left, Some(right)),
            None => (self.query.as_str(), None),
        };
        let (note_part, anchor_part) = match target_part.split_once('#') {
            Some((n, a)) => (n, Some(a)),
            None => (target_part, None),
        };
        (note_part, anchor_part, label_part)
    }
}

/// Maximum query length for link completion.
const MAX_LINK_QUERY_CHARS: usize = 64;

/// Detects a note-link completion trigger at `caret` (`[[query`, `【【query`, or `[label](query`).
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

    // 1. Check `[[query` or full-width `【【query` (pick whichever is closest to caret)
    let ascii_open = before.rfind("[[").map(|i| (i, "[[", "]]"));
    let full_open = before.rfind("【【").map(|i| (i, "【【", "】】"));
    let chosen_open = match (ascii_open, full_open) {
        (Some(a), Some(b)) => Some(if a.0 >= b.0 { a } else { b }),
        (Some(a), None) => Some(a),
        (None, Some(b)) => Some(b),
        (None, None) => None,
    };
    if let Some((rel_open, open_pat, close_pat)) = chosen_open {
        let query = &before[rel_open + open_pat.len()..];
        if !query.contains(']')
            && !query.contains('[')
            && !query.contains('】')
            && !query.contains('【')
            && query.chars().count() <= MAX_LINK_QUERY_CHARS
        {
            let start = line_start + rel_open;
            let end = if text[caret..].starts_with(close_pat) {
                caret + close_pat.len()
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
    apply_link_completion_with_anchor(text, trigger, title, rel_path, None)
}

/// Builds the [`FormatEdit`] that inserts a standard Markdown note link (optionally with a
/// `#heading` anchor and honoring any `|custom label` suffix in `trigger.query`).
pub fn apply_link_completion_with_anchor(
    text: &str,
    trigger: &LinkTrigger,
    title: &str,
    rel_path: &str,
    anchor: Option<&str>,
) -> FormatEdit {
    let dest = match anchor.filter(|a| !a.is_empty()) {
        Some(a) if rel_path.is_empty() => format!("#{a}"),
        Some(a) => format!("{rel_path}#{a}"),
        None => rel_path.to_owned(),
    };
    match trigger.kind {
        LinkTriggerKind::DoubleBracket => {
            let (_, _, custom_label) = trigger.parsed_query();
            let chosen_label = custom_label
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .unwrap_or(title);
            let escaped_title = chosen_label.replace('[', "\\[").replace(']', "\\]");
            let replacement = format!("[{escaped_title}]({dest})");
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
                dest
            } else {
                format!("{dest})")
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

/// One byte-exact destination path rewrite inside a Markdown note.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LinkRewrite {
    /// Byte range of ONLY the path portion of the link destination in the source text.
    pub range: Range<usize>,
    pub old_dest: String,
    pub new_dest: String,
}

/// Computes a raw (unencoded) relative path with `/` separators from `from_dir` to `target`.
fn raw_relative_path(from_dir: &Path, target: &Path) -> Option<String> {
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
    (!segments.is_empty()).then(|| segments.join("/"))
}

/// Formats `new_target` relative to `new_from_dir` (or `root` if `old_raw` started with `/`),
/// preserving `./`, leading `/`, and `<...>` encoding conventions from `old_raw`.
fn format_rewritten_dest(
    root: &Path,
    new_from_dir: &Path,
    new_target: &Path,
    old_raw: &str,
    angle_bracketed: bool,
) -> Option<String> {
    let leading_slash = old_raw.starts_with('/');
    let leading_dot_slash = old_raw.starts_with("./");
    let raw = if leading_slash {
        let rel = new_target.strip_prefix(root).ok()?;
        let parts: Vec<String> = rel
            .components()
            .filter_map(|c| match c {
                Component::Normal(s) => Some(s.to_string_lossy().into_owned()),
                _ => None,
            })
            .collect();
        if parts.is_empty() {
            return None;
        }
        format!("/{}", parts.join("/"))
    } else {
        let rel = raw_relative_path(new_from_dir, new_target)?;
        if leading_dot_slash && !rel.starts_with("../") {
            format!("./{rel}")
        } else {
            rel
        }
    };
    Some(if angle_bracketed {
        raw
    } else {
        attachment::encode_link(&raw)
    })
}

/// Computes byte-exact link destination rewrites in `text` for a note moving/staying from
/// `old_file_path` to `new_file_path`, given all `(old_path, new_path)` renames in the vault.
///
/// Only the path bytes of standard Markdown links (`[t](dest)`), images (`![a](dest)`), and
/// reference definitions (`[id]: dest`) are rewritten. Code blocks, inline code, front matter,
/// HTML comments, external URLs, bare `#anchors`, and link titles/fragments are untouched.
pub fn rewrite_links_in_text(
    root: &Path,
    old_file_path: &Path,
    new_file_path: &Path,
    text: &str,
    renames: &[(PathBuf, PathBuf)],
) -> Vec<LinkRewrite> {
    let (Some(old_dir), Some(new_dir)) = (old_file_path.parent(), new_file_path.parent()) else {
        return Vec::new();
    };
    let dir_changed = path_key(old_dir) != path_key(new_dir);
    let rename_map: HashMap<String, &PathBuf> = renames
        .iter()
        .map(|(old_p, new_p)| (path_key(old_p), new_p))
        .collect();
    if !dir_changed && rename_map.is_empty() {
        return Vec::new();
    }

    // Build sorted skip ranges: front matter, code blocks, inline code, HTML comments.
    let mut skip: Vec<Range<usize>> = Vec::new();
    let fm_len = frontmatter_len(text).unwrap_or(0);
    if fm_len > 0 {
        skip.push(0..fm_len);
    }
    for span in crate::markdown::parse(text) {
        if matches!(span.kind, SpanKind::Code | SpanKind::CodeBlock) {
            skip.push(span.range);
        }
    }
    // HTML comments `<!-- ... -->`
    let mut search_from = fm_len;
    while let Some(rel) = text[search_from..].find("<!--") {
        let start = search_from + rel;
        let end = text[start + 4..]
            .find("-->")
            .map_or(text.len(), |i| start + 4 + i + 3);
        skip.push(start..end);
        search_from = end;
    }
    let is_skipped = |pos: usize| skip.iter().any(|r| r.start <= pos && pos < r.end);

    let mut candidates: Vec<(Range<usize>, bool)> = Vec::new();
    let bytes = text.as_bytes();
    let mut i = fm_len;

    // 1. Inline links and images: `](dest ...)`
    while i + 1 < bytes.len() {
        if is_skipped(i) {
            i += 1;
            continue;
        }
        if bytes[i] == b']'
            && bytes[i + 1] == b'('
            && !is_escaped(bytes, i)
            && let Some((path_range, angle)) = parse_inline_dest_path(text, i + 2)
        {
            candidates.push((path_range.clone(), angle));
            i = path_range.end;
            continue;
        }
        i += 1;
    }

    // 2. Reference link definitions at line start: `[id]: dest`
    let mut pos = fm_len;
    while pos < text.len() {
        let le = text[pos..].find('\n').map_or(text.len(), |n| pos + n);
        if !is_skipped(pos)
            && let Some((path_range, angle)) = parse_ref_def_path(text, pos, le)
        {
            candidates.push((path_range, angle));
        }
        pos = (le + 1).min(text.len());
    }

    candidates.sort_by_key(|(r, _)| r.start);
    let mut rewrites = Vec::new();
    let mut last_end = 0usize;
    for (range, angle) in candidates {
        if range.start < last_end || range.is_empty() {
            continue;
        }
        let old_raw = &text[range.clone()];
        if old_raw.starts_with('#') || has_scheme(old_raw) {
            continue;
        }
        let Some(resolved) = resolve_local_file(root, old_dir, old_raw) else {
            continue;
        };
        let key = path_key(&resolved);
        let (target_changed, new_target) = match rename_map.get(&key) {
            Some(new_p) => (true, (*new_p).as_path()),
            None => (false, resolved.as_path()),
        };
        if !target_changed && !dir_changed {
            continue;
        }
        if let Some(new_dest) = format_rewritten_dest(root, new_dir, new_target, old_raw, angle)
            && new_dest != old_raw
        {
            last_end = range.end;
            rewrites.push(LinkRewrite {
                range,
                old_dest: old_raw.to_owned(),
                new_dest,
            });
        }
    }
    rewrites
}

/// Applies non-overlapping [`LinkRewrite`] edits to `text`, leaving all other bytes untouched.
pub fn apply_link_rewrites(text: &str, rewrites: &[LinkRewrite]) -> String {
    let mut out = text.to_owned();
    let mut sorted: Vec<&LinkRewrite> = rewrites.iter().collect();
    sorted.sort_by_key(|r| std::cmp::Reverse(r.range.start));
    for rw in sorted {
        out.replace_range(rw.range.clone(), &rw.new_dest);
    }
    out
}

fn is_escaped(bytes: &[u8], idx: usize) -> bool {
    let mut backslashes = 0usize;
    let mut p = idx;
    while p > 0 && bytes[p - 1] == b'\\' {
        backslashes += 1;
        p -= 1;
    }
    backslashes % 2 == 1
}

/// Parses the path portion of an inline Markdown destination starting right after `](`.
/// Returns `(path_byte_range, was_angle_bracketed)`.
fn parse_inline_dest_path(text: &str, mut start: usize) -> Option<(Range<usize>, bool)> {
    let bytes = text.as_bytes();
    while start < bytes.len() && matches!(bytes[start], b' ' | b'\t') {
        start += 1;
    }
    if start >= bytes.len() || matches!(bytes[start], b'\n' | b'\r' | b')') {
        return None;
    }
    if bytes[start] == b'<' {
        let inner_start = start + 1;
        let mut p = inner_start;
        while p < bytes.len() && !matches!(bytes[p], b'>' | b'\n' | b'\r') {
            p += 1;
        }
        if p >= bytes.len() || bytes[p] != b'>' {
            return None;
        }
        let path_end = text[inner_start..p]
            .find(['#', '?'])
            .map_or(p, |i| inner_start + i);
        return (path_end > inner_start).then_some((inner_start..path_end, true));
    }
    let mut p = start;
    let mut parens = 0usize;
    while p < bytes.len() {
        match bytes[p] {
            b' ' | b'\t' | b'\n' | b'\r' => break,
            b'(' if !is_escaped(bytes, p) => {
                parens += 1;
                p += 1;
            }
            b')' if !is_escaped(bytes, p) => {
                if parens == 0 {
                    break;
                }
                parens -= 1;
                p += 1;
            }
            _ => p += 1,
        }
    }
    let path_end = text[start..p].find(['#', '?']).map_or(p, |i| start + i);
    (path_end > start).then_some((start..path_end, false))
}

/// Parses the path portion of a reference link definition (`[id]: dest`) on `line_start..line_end`.
fn parse_ref_def_path(
    text: &str,
    line_start: usize,
    line_end: usize,
) -> Option<(Range<usize>, bool)> {
    let line = &text[line_start..line_end];
    let trimmed = line.trim_start_matches(' ');
    if line.len() - trimmed.len() > 3 || !trimmed.starts_with('[') {
        return None;
    }
    let close = trimmed.find("]:")?;
    if close <= 1 {
        return None;
    }
    let after_colon = line_start + (line.len() - trimmed.len()) + close + 2;
    parse_inline_dest_path(text, after_colon)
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

        // Rich backlink entries carry line numbers, anchors, byte ranges, and line snippets.
        let entries = index.backlink_entries_to(&b);
        assert_eq!(entries.len(), 2);
        assert_eq!(entries[0].source, a);
        assert_eq!(entries[0].anchor.as_deref(), Some("top"));
        assert_eq!(entries[0].line, 0);
        assert_eq!(
            entries[0].snippet,
            "See [B](sub/b.md#top) and [B again](sub/b.md)"
        );
        assert_eq!(entries[1].source, c);
        assert_eq!(entries[1].anchor, None);

        // Outgoing links distinguish existing notes from broken (missing) targets.
        let d = PathBuf::from("/v/d.md");
        index.set(
            root,
            d.clone(),
            "---\ntags: [x]\n---\nGo to [B](sub/b.md#intro)\nMissing [Ghost](ghost.md)",
        );
        let out = index.outgoing_from(&d);
        assert_eq!(out.len(), 2);
        assert_eq!(out[0].target, b);
        assert_eq!(out[0].anchor.as_deref(), Some("intro"));
        assert_eq!(out[0].line, 3);
        assert!(out[0].exists);
        assert_eq!(out[1].target, PathBuf::from("/v/ghost.md"));
        assert_eq!(out[1].line, 4);
        assert!(!out[1].exists);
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

        // Full-width `【【` trigger and `#anchor|alias` completion.
        let t3 = "参考 【【架构#核心|系统设计】】";
        let caret3 = t3.len() - "】】".len();
        let trig3 = link_trigger(t3, &[], caret3).expect("full-width trigger");
        assert_eq!(
            trig3.parsed_query(),
            ("架构", Some("核心"), Some("系统设计"))
        );
        let edit3 =
            apply_link_completion_with_anchor(t3, &trig3, "核心", "docs/Arch.md", Some("核心"));
        let mut out3 = t3.to_owned();
        out3.replace_range(edit3.range, &edit3.replacement);
        assert_eq!(out3, "参考 [系统设计](docs/Arch.md#核心)");

        // In-note `[[#heading` completion produces `[Heading](#slug)`.
        let t4 = "See [[#intro";
        let trig4 = link_trigger(t4, &[], t4.len()).expect("in-note anchor");
        assert_eq!(trig4.parsed_query(), ("", Some("intro"), None));
        let edit4 = apply_link_completion_with_anchor(t4, &trig4, "Intro", "", Some("intro"));
        let mut out4 = t4.to_owned();
        out4.replace_range(edit4.range, &edit4.replacement);
        assert_eq!(out4, "See [Intro](#intro)");
    }

    #[test]
    fn rewrites_links_byte_exactly_on_rename_and_move() {
        let root = Path::new("/v");
        let a = PathBuf::from("/v/a.md");
        let old_b = PathBuf::from("/v/Old Note.md");
        let new_b = PathBuf::from("/v/sub/New Note.md");
        let renames = vec![(old_b.clone(), new_b.clone())];

        let doc = concat!(
            "---\nref: Old Note.md\n---\n",
            "Rel [One](./Old%20Note.md#sec \"Title\")\n",
            "Angle [Two](<Old Note.md>#top)\n",
            "Ref [Three][r1]\n",
            "Code `[Skip](Old%20Note.md)`\n",
            "<!-- [Comment](Old%20Note.md) -->\n",
            "Ext [Web](https://example.com/Old%20Note.md) and [Hash](#Old)\n",
            "\n",
            "[r1]: /Old%20Note.md \"ref\"\n",
        );
        let rewrites = rewrite_links_in_text(root, &a, &a, doc, &renames);
        let updated = apply_link_rewrites(doc, &rewrites);
        let expected = concat!(
            "---\nref: Old Note.md\n---\n",
            "Rel [One](./sub/New%20Note.md#sec \"Title\")\n",
            "Angle [Two](<sub/New Note.md>#top)\n",
            "Ref [Three][r1]\n",
            "Code `[Skip](Old%20Note.md)`\n",
            "<!-- [Comment](Old%20Note.md) -->\n",
            "Ext [Web](https://example.com/Old%20Note.md) and [Hash](#Old)\n",
            "\n",
            "[r1]: /sub/New%20Note.md \"ref\"\n",
        );
        assert_eq!(updated, expected);

        // Moving `old_b` into `sub/` also recalculates its own outgoing links to `a.md` and assets.
        let moved_doc = "Back to [A](a.md) and ![Img](assets/pic.png)";
        let moved_rw = rewrite_links_in_text(root, &old_b, &new_b, moved_doc, &renames);
        assert_eq!(
            apply_link_rewrites(moved_doc, &moved_rw),
            "Back to [A](../a.md) and ![Img](../assets/pic.png)"
        );
    }
}
