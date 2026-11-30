//! Tags: `#tag` written in a note's text and the `tags` of its front matter, and an index of
//! them over a vault.
//!
//! An inline tag is a `#` that starts the text or follows white space or an opening bracket,
//! followed by letters, digits, `_`, `-` and `/` (so `#a/b` is a nested tag and `#笔记` works),
//! with at least one letter or `_` in it (`#123` is a number). It is not a tag inside code, a
//! link, an image or the front matter, and `# Heading` (a space after the `#`) is not one.

use std::{
    collections::HashMap,
    ops::Range,
    path::{Path, PathBuf},
    sync::OnceLock,
};

use regex::Regex;

use crate::{
    frontmatter,
    markdown::{self, Span, SpanKind},
    search::read_note_text,
    vault::Note,
};

fn pattern() -> &'static Regex {
    static PATTERN: OnceLock<Regex> = OnceLock::new();
    PATTERN.get_or_init(|| {
        Regex::new(r"(?m)(?:^|[\s(\[{])#([\p{L}\p{N}_/\-]+)").expect("a valid pattern")
    })
}

/// The inline tags of `text` as byte ranges that include the `#`. `spans` are the text's
/// parsed spans without tags (`markdown::parse` gives the tag spans too, built from this).
pub fn inline_tag_ranges(text: &str, spans: &[Span]) -> Vec<Range<usize>> {
    if !text.contains('#') {
        return Vec::new();
    }
    let skipped: Vec<&Range<usize>> = spans
        .iter()
        .filter(|s| {
            matches!(
                s.kind,
                SpanKind::Code
                    | SpanKind::CodeBlock
                    | SpanKind::FrontMatter
                    | SpanKind::Link
                    | SpanKind::Image
            )
        })
        .map(|s| &s.range)
        .collect();
    let mut out = Vec::new();
    for caps in pattern().captures_iter(text) {
        let Some(name) = caps.get(1) else {
            continue;
        };
        let start = name.start() - 1; // the `#`
        // a trailing `/` or `-` is punctuation after the tag
        let name_text = name.as_str().trim_end_matches(['/', '-']);
        if !name_text.chars().any(|c| c.is_alphabetic() || c == '_')
            || skipped.iter().any(|r| r.start <= start && start < r.end)
        {
            continue;
        }
        out.push(start..name.start() + name_text.len());
    }
    out
}

/// The tags of a note, each once (case-insensitively, the first spelling is kept), front matter
/// first.
pub fn note_tags(text: &str) -> Vec<String> {
    let mut tags: Vec<String> = frontmatter::read(text)
        .map(|f| f.tags())
        .unwrap_or_default();
    let spans = markdown::parse(text);
    for span in spans.iter().filter(|s| s.kind == SpanKind::Tag) {
        tags.push(text[span.range.start + 1..span.range.end].to_owned());
    }
    let mut seen: Vec<String> = Vec::new();
    tags.retain(|tag| {
        let key = tag.to_lowercase();
        let fresh = !seen.contains(&key);
        seen.push(key);
        fresh
    });
    tags
}

/// Maps a tag name (with or without leading `#`) deterministically into `0..palette_len`.
///
/// Nested tags share the color of their top-level prefix (`work/a` and `work/b` match `work`),
/// and comparison ignores letter case so `#Rust` and `#rust` always get the same hue.
pub fn color_index(tag: &str, palette_len: usize) -> usize {
    if palette_len == 0 {
        return 0;
    }
    let clean = tag.trim_start_matches('#');
    let root = clean.split('/').next().unwrap_or(clean);
    let mut hash: u32 = 2_166_136_261;
    for ch in root.chars().flat_map(char::to_lowercase) {
        for byte in ch.encode_utf8(&mut [0u8; 4]).as_bytes() {
            hash ^= u32::from(*byte);
            hash = hash.wrapping_mul(16_777_619);
        }
    }
    (hash as usize) % palette_len
}

/// A tag and how many notes carry it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TagCount {
    pub name: String,
    pub notes: usize,
}

/// The tags of every note of a vault. It holds what was read; whoever owns it keeps it up to
/// date (a saved note, a note changed outside, notes added or removed).
#[derive(Clone, Debug, Default)]
pub struct TagIndex {
    /// Every known note, with its tags (none for most).
    notes: HashMap<PathBuf, Vec<String>>,
}

impl TagIndex {
    /// Reads `text` as the text of the note at `path`.
    pub fn set(&mut self, path: &Path, text: &str) {
        self.notes.insert(path.to_path_buf(), note_tags(text));
    }

    pub fn remove(&mut self, path: &Path) {
        self.notes.remove(path);
    }

    /// Reads the note file at `path` again (or forgets it when it is gone or unreadable).
    pub fn refresh_file(&mut self, path: &Path) {
        match read_note_text(path) {
            Some(text) => self.set(path, &text),
            None => self.remove(path),
        }
    }

    /// Makes the index list exactly `notes`: forgets the others and reads the new ones. Notes it
    /// already knows are not read again.
    pub fn sync(&mut self, notes: &[Note]) {
        let listed: std::collections::HashSet<&Path> =
            notes.iter().map(|n| n.path.as_path()).collect();
        self.notes.retain(|path, _| listed.contains(path.as_path()));
        for note in notes {
            if !self.notes.contains_key(&note.path) {
                self.refresh_file(&note.path);
            }
        }
    }

    /// The tags of the note at `path`.
    pub fn tags_of(&self, path: &Path) -> &[String] {
        self.notes.get(path).map_or(&[], Vec::as_slice)
    }

    /// Every tag with its number of notes, the most used first, then by name. Tags that differ
    /// only in letter case are one tag, named as the first note spells it.
    pub fn tags(&self) -> Vec<TagCount> {
        let mut counts: HashMap<String, TagCount> = HashMap::new();
        // paths in order, so the spelling that wins does not depend on the hash order
        let mut paths: Vec<&PathBuf> = self.notes.keys().collect();
        paths.sort();
        for path in paths {
            for tag in &self.notes[path] {
                counts
                    .entry(tag.to_lowercase())
                    .or_insert_with(|| TagCount {
                        name: tag.clone(),
                        notes: 0,
                    })
                    .notes += 1;
            }
        }
        let mut out: Vec<TagCount> = counts.into_values().collect();
        out.sort_by(|a, b| {
            b.notes
                .cmp(&a.notes)
                .then_with(|| a.name.to_lowercase().cmp(&b.name.to_lowercase()))
        });
        out
    }

    /// The notes that carry `tag` or a tag nested under it (`a` finds `a/b`), by path (ignoring
    /// letter case).
    pub fn notes_with(&self, tag: &str) -> Vec<PathBuf> {
        let tag = tag.trim_start_matches('#').to_lowercase();
        let nested = format!("{tag}/");
        let mut out: Vec<PathBuf> = self
            .notes
            .iter()
            .filter(|(_, tags)| {
                tags.iter().any(|t| {
                    let t = t.to_lowercase();
                    t == tag || t.starts_with(&nested)
                })
            })
            .map(|(path, _)| path.clone())
            .collect();
        out.sort_by_key(|p| p.to_string_lossy().to_lowercase());
        out
    }
}

#[cfg(test)]
mod tests {
    use std::fs;

    use super::*;

    fn found(text: &str) -> Vec<&str> {
        let spans = markdown::parse(text);
        // the tags `parse` made, read back as text
        spans
            .iter()
            .filter(|s| s.kind == SpanKind::Tag)
            .map(|s| &text[s.range.clone()])
            .collect()
    }

    #[test]
    fn tags_start_after_white_space_or_a_bracket() {
        assert_eq!(found("#a b #c/d (#e) x#f"), ["#a", "#c/d", "#e"]);
        assert_eq!(found("line\n#next"), ["#next"]);
        assert_eq!(found("笔记 #中文 #a_b-c"), ["#中文", "#a_b-c"]);
        // trailing punctuation belongs to the sentence
        assert_eq!(
            found("see #tag, #other. #x/ #y-"),
            ["#tag", "#other", "#x", "#y"]
        );
    }

    #[test]
    fn numbers_headings_and_html_entities_are_not_tags() {
        assert!(found("#123 #4/5").is_empty());
        assert!(found("# Heading\n## Another").is_empty());
        assert!(found("&#123; and a#b").is_empty());
        assert_eq!(found("#1a"), ["#1a"]);
    }

    #[test]
    fn no_tags_in_code_links_images_or_front_matter() {
        assert!(found("`#code` and\n\n```\n#fenced\n```").is_empty());
        assert!(found("[go](#section) and ![i](a#b.png) <https://x/#y>").is_empty());
        assert!(found("---\ntitle: #x\n---\nbody").is_empty());
        assert_eq!(found("---\ntitle: x\n---\n#real"), ["#real"]);
    }

    #[test]
    fn a_note_has_its_front_matter_and_inline_tags_once() {
        let text = "---\ntags: [Rust, todo]\n---\nuse #rust and #New and #new again";
        assert_eq!(note_tags(text), ["Rust", "todo", "New"]);
        assert!(note_tags("nothing here").is_empty());
    }

    #[test]
    fn the_index_counts_groups_and_nests() {
        let mut index = TagIndex::default();
        index.set(Path::new("/v/a.md"), "#Rust #idea/big");
        index.set(Path::new("/v/b.md"), "#rust only");
        index.set(Path::new("/v/c.md"), "no tags");
        index.set(Path::new("/v/d.md"), "#idea");
        let names: Vec<(String, usize)> = index
            .tags()
            .into_iter()
            .map(|t| (t.name, t.notes))
            .collect();
        assert_eq!(
            names,
            [
                ("Rust".to_owned(), 2),
                ("idea".to_owned(), 1),
                ("idea/big".to_owned(), 1)
            ]
        );
        // a parent tag finds the nested ones; letter case does not matter
        assert_eq!(
            index.notes_with("#IDEA"),
            [PathBuf::from("/v/a.md"), PathBuf::from("/v/d.md")]
        );
        assert_eq!(index.notes_with("idea/big"), [PathBuf::from("/v/a.md")]);
        assert_eq!(index.notes_with("ide"), Vec::<PathBuf>::new());
        assert_eq!(index.tags_of(Path::new("/v/b.md")), ["rust"]);
        index.remove(Path::new("/v/b.md"));
        assert_eq!(index.tags()[0].notes, 1);
    }

    #[test]
    fn sync_reads_new_notes_and_forgets_removed_ones() {
        let dir = tempfile::tempdir().unwrap();
        let (a, b) = (dir.path().join("a.md"), dir.path().join("b.md"));
        fs::write(&a, "#one").unwrap();
        fs::write(&b, "#two").unwrap();
        let note = |p: &Path| Note {
            path: p.to_path_buf(),
            title: String::new(),
        };
        let mut index = TagIndex::default();
        index.sync(&[note(&a), note(&b)]);
        assert_eq!(index.tags().len(), 2);
        // a known note is not read again; a removed one goes
        fs::write(&a, "#changed").unwrap();
        index.sync(&[note(&a)]);
        assert_eq!(index.tags_of(&a), ["one"]);
        assert!(index.tags_of(&b).is_empty());
        index.refresh_file(&a);
        assert_eq!(index.tags_of(&a), ["changed"]);
        fs::remove_file(&a).unwrap();
        index.refresh_file(&a);
        assert!(index.tags().is_empty());
    }
}
