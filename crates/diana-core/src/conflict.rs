//! Byte ranges in a Git worktree file, always in document (LF) coordinates.
use std::ops::Range;
use unicode_segmentation::UnicodeSegmentation;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Operation {
    Merge,
    Rebase,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Choice {
    Local,
    Remote,
    Both,
}

#[derive(Debug, PartialEq, Eq)]
pub struct Conflict {
    pub range: Range<usize>,
    pub local: Range<usize>,
    pub remote: Range<usize>,
}

impl Conflict {
    pub fn replacement(&self, text: &str, choice: Choice) -> String {
        let local = &text[self.local.clone()];
        let remote = &text[self.remote.clone()];
        match choice {
            Choice::Local => local.to_owned(),
            Choice::Remote => remote.to_owned(),
            Choice::Both => format!("{local}{remote}"),
        }
    }
}

fn marker(line: &str) -> Option<u8> {
    let ch = *line.as_bytes().first()?;
    if !matches!(ch, b'<' | b'>' | b'|' | b'=') {
        return None;
    }
    let width = line.bytes().take_while(|b| *b == ch).count();
    (width >= 7 && (line.len() == width || line.as_bytes()[width] == b' ')).then_some(ch)
}

pub fn has_markers(text: &str) -> bool {
    // A line of equals on its own is a valid Markdown Setext heading underline.
    text.trim_start_matches('\u{feff}')
        .lines()
        .any(|line| matches!(marker(line), Some(b'<' | b'>' | b'|')))
}

/// Refuse partial or nested groups. A diff3 ancestor is never part of either side.
pub fn parse(text: &str, op: Operation) -> Vec<Conflict> {
    let mut result = Vec::new();
    let mut start = None;
    let mut ancestor = None;
    let mut separator = None;
    let mut offset = 0;
    for raw in text.split_inclusive('\n') {
        let at = offset;
        offset += raw.len();
        let line = raw.trim_end_matches(['\r', '\n']);
        let Some(kind) = marker(line) else { continue };
        let width = line.bytes().take_while(|b| *b == kind).count();
        if kind == b'<' && start.is_none() {
            start = Some((at, offset, width));
            continue;
        }
        let Some((from, body, n)) = start else {
            continue;
        };
        if n != width {
            continue;
        }
        match kind {
            b'|' if ancestor.is_none() && separator.is_none() => ancestor = Some(at),
            b'=' if separator.is_none() && line.len() == n => separator = Some((at, offset)),
            b'>' if separator.is_some() => {
                let (end, next) = separator.take().unwrap();
                let first = body..ancestor.take().unwrap_or(end);
                let second = next..at;
                // During rebase Git replays our local commit onto upstream HEAD.
                let (local, remote) = match op {
                    Operation::Merge => (first, second),
                    Operation::Rebase => (second, first),
                };
                result.push(Conflict {
                    range: from..offset,
                    local,
                    remote,
                });
                start = None;
            }
            _ => return Vec::new(),
        }
    }
    if start.is_some() {
        result.clear()
    }
    result
}

/// Changed word ranges on each side. Bound the cost for wholesale rewrites.
pub fn differences(a: &str, b: &str) -> [Vec<Range<usize>>; 2] {
    use similar::{Algorithm, DiffTag, capture_diff_slices};
    if a.len() + b.len() > 16384 {
        return Default::default();
    }
    let tokens = |s: &str| {
        s.split_word_bound_indices()
            .map(|(i, _)| i)
            .chain([s.len()])
            .collect::<Vec<_>>()
    };
    let (ai, bi) = (tokens(a), tokens(b));
    if ai.len() + bi.len() > 1500 {
        return Default::default();
    }
    let av: Vec<_> = a.split_word_bounds().collect();
    let bv: Vec<_> = b.split_word_bounds().collect();
    let mut out = [vec![], vec![]];
    for op in capture_diff_slices(Algorithm::Myers, &av, &bv) {
        if op.tag() == DiffTag::Equal {
            continue;
        }
        for (side, r, indices) in [(0, op.old_range(), &ai), (1, op.new_range(), &bi)] {
            if !r.is_empty() {
                out[side].push(indices[r.start]..indices[r.end])
            }
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn diff3_rebase_and_empty_sides() {
        let s = "前\n<<<<<<< HEAD\n远\n||||||| base\n旧\n=======\n本\n>>>>>>> commit\n后\n<<<<<<< HEAD\n=======\n新\n>>>>>>> commit";
        let blocks = parse(s, Operation::Rebase);
        assert_eq!(blocks.len(), 2);
        assert_eq!(blocks[0].replacement(s, Choice::Both), "本\n远\n");
        assert_eq!(blocks[1].replacement(s, Choice::Remote), "");
        assert_eq!(blocks[1].range.end, s.len());
        assert_eq!(
            parse(s, Operation::Merge)[0].replacement(s, Choice::Local),
            "远\n"
        );
        assert!(parse("<<<<<<< HEAD\nx\n=======\n", Operation::Merge).is_empty());
    }
    #[test]
    fn manual_merge_can_keep_setext_headings() {
        assert!(!has_markers("Heading\n=======\ncombined\n"));
        assert!(has_markers("\u{feff}<<<<<<< HEAD\r\nlocal\r\n"));
        assert!(has_markers("combined\n>>>>>>> commit\n"));
    }

    #[test]
    fn highlights_disjoint_unicode_changes() {
        let a = "九点东门 👩‍💻";
        let [local, _] = differences(a, "十点南门 👩‍💻");
        assert_eq!(
            local.iter().map(|r| &a[r.clone()]).collect::<Vec<_>>(),
            ["九", "东"]
        );
    }
}
