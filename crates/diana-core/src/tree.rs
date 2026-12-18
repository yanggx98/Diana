use std::{collections::HashSet, path::PathBuf};

use crate::vault::Folder;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TreeRowKind {
    Folder { expanded: bool },
    Note,
    Board,
}

/// One visible line of the file tree.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TreeRow {
    /// 0 for the entries directly in the vault root.
    pub depth: usize,
    pub kind: TreeRowKind,
    /// Folder name, or note title (file name without `.md`).
    pub label: String,
    /// Absolute path of the folder or note file; unique per row, so usable as an id.
    pub path: PathBuf,
}

/// The rows to show for `root`, in display order: within a folder, sub-folders first, then
/// notes. The root itself is not a row. Only folders whose path is in `expanded` show their
/// contents.
pub fn visible_rows(root: &Folder, expanded: &HashSet<PathBuf>) -> Vec<TreeRow> {
    let mut rows = Vec::new();
    push_children(root, 0, expanded, &mut rows);
    rows
}

fn push_children(
    folder: &Folder,
    depth: usize,
    expanded: &HashSet<PathBuf>,
    rows: &mut Vec<TreeRow>,
) {
    for sub in &folder.folders {
        let open = expanded.contains(&sub.path);
        rows.push(TreeRow {
            depth,
            kind: TreeRowKind::Folder { expanded: open },
            label: sub.name.clone(),
            path: sub.path.clone(),
        });
        if open {
            push_children(sub, depth + 1, expanded, rows);
        }
    }
    let mut entries: Vec<(TreeRowKind, &crate::vault::Note)> = folder
        .notes
        .iter()
        .map(|n| (TreeRowKind::Note, n))
        .chain(folder.boards.iter().map(|b| (TreeRowKind::Board, b)))
        .collect();
    entries.sort_by_cached_key(|(kind, entry)| {
        (
            entry.title.to_lowercase(),
            matches!(kind, TreeRowKind::Board),
        )
    });
    for (kind, entry) in entries {
        rows.push(TreeRow {
            depth,
            kind,
            label: entry.title.clone(),
            path: entry.path.clone(),
        });
    }
}

/// The rows left when the tree is filtered by `query`, in the same order as [`visible_rows`].
///
/// - The query is split on whitespace; a name matches when it contains **every** term,
///   ignoring case (a note's name is its title, a folder's its folder name).
/// - A note shows if it matches. A folder shows if it matches (and then so does everything
///   inside it), or if anything inside it matches.
/// - Folders that show are expanded, except those in `collapsed`, which keep their row but hide
///   their contents. The normal expanded set is not consulted, so filtering never disturbs it.
/// - A blank query matches everything.
pub fn filter_rows(root: &Folder, query: &str, collapsed: &HashSet<PathBuf>) -> Vec<TreeRow> {
    let terms: Vec<String> = query.split_whitespace().map(str::to_lowercase).collect();
    let mut rows = Vec::new();
    filter_into(root, 0, &terms, collapsed, false, &mut rows);
    rows
}

/// How many notes match `query` (the number of note rows [`filter_rows`] would show if no
/// folder were collapsed).
pub fn count_matches(root: &Folder, query: &str) -> usize {
    filter_rows(root, query, &HashSet::new())
        .iter()
        .filter(|r| matches!(r.kind, TreeRowKind::Note | TreeRowKind::Board))
        .count()
}

fn name_matches(name: &str, terms: &[String]) -> bool {
    let name = name.to_lowercase();
    terms.iter().all(|t| name.contains(t))
}

/// `show_all` is set once an ancestor folder matched: everything below it shows.
fn filter_into(
    folder: &Folder,
    depth: usize,
    terms: &[String],
    collapsed: &HashSet<PathBuf>,
    show_all: bool,
    rows: &mut Vec<TreeRow>,
) {
    for sub in &folder.folders {
        let hit = show_all || name_matches(&sub.name, terms);
        let mut inner = Vec::new();
        filter_into(sub, depth + 1, terms, collapsed, hit, &mut inner);
        if hit || !inner.is_empty() {
            let open = !collapsed.contains(&sub.path);
            rows.push(TreeRow {
                depth,
                kind: TreeRowKind::Folder { expanded: open },
                label: sub.name.clone(),
                path: sub.path.clone(),
            });
            if open {
                rows.append(&mut inner);
            }
        }
    }
    let mut entries: Vec<(TreeRowKind, &crate::vault::Note)> = folder
        .notes
        .iter()
        .map(|n| (TreeRowKind::Note, n))
        .chain(folder.boards.iter().map(|b| (TreeRowKind::Board, b)))
        .collect();
    entries.sort_by_cached_key(|(kind, entry)| {
        (
            entry.title.to_lowercase(),
            matches!(kind, TreeRowKind::Board),
        )
    });
    for (kind, entry) in entries {
        if show_all || name_matches(&entry.title, terms) {
            rows.push(TreeRow {
                depth,
                kind,
                label: entry.title.clone(),
                path: entry.path.clone(),
            });
        }
    }
}

/// The folders directly in `root` (the ones to open by default so a fresh tree is not a single
/// closed column).
pub fn top_level_folders(root: &Folder) -> HashSet<PathBuf> {
    root.folders.iter().map(|f| f.path.clone()).collect()
}

#[cfg(test)]
mod tests {
    use std::fs;

    use super::*;
    use crate::Vault;

    fn vault_with(files: &[&str]) -> (tempfile::TempDir, Folder) {
        let dir = tempfile::tempdir().unwrap();
        for f in files {
            let path = dir.path().join(f);
            fs::create_dir_all(path.parent().unwrap()).unwrap();
            fs::write(path, "").unwrap();
        }
        let tree = Vault::open(dir.path()).unwrap().tree().unwrap();
        (dir, tree)
    }

    fn summary(rows: &[TreeRow]) -> Vec<String> {
        rows.iter()
            .map(|r| {
                let mark = match r.kind {
                    TreeRowKind::Folder { expanded: true } => "v ",
                    TreeRowKind::Folder { expanded: false } => "> ",
                    TreeRowKind::Note => "",
                    TreeRowKind::Board => "[B] ",
                };
                format!("{}{mark}{}", "  ".repeat(r.depth), r.label)
            })
            .collect()
    }

    #[test]
    fn collapsed_folders_hide_their_contents() {
        let (_dir, tree) = vault_with(&["top.md", "work/a.md", "work/deep/b.md"]);
        let rows = visible_rows(&tree, &HashSet::new());
        assert_eq!(summary(&rows), ["> work", "top"]);
    }

    #[test]
    fn expanded_folders_show_folders_before_notes_at_every_level() {
        let (_dir, tree) = vault_with(&["z.md", "work/a.md", "work/deep/b.md", "work/c.md"]);
        let expanded: HashSet<_> = [tree.folders[0].path.clone()].into();
        let rows = visible_rows(&tree, &expanded);
        assert_eq!(summary(&rows), ["v work", "  > deep", "  a", "  c", "z"]);
    }

    #[test]
    fn a_collapsed_parent_hides_an_expanded_child() {
        let (_dir, tree) = vault_with(&["work/deep/b.md"]);
        let deep = tree.folders[0].folders[0].path.clone();
        let rows = visible_rows(&tree, &[deep].into());
        assert_eq!(summary(&rows), ["> work"]);
    }

    #[test]
    fn paths_are_unique_per_row() {
        let (_dir, tree) = vault_with(&["a/n.md", "b/n.md", "n.md"]);
        let all = top_level_folders(&tree);
        let rows = visible_rows(&tree, &all);
        let unique: HashSet<_> = rows.iter().map(|r| r.path.clone()).collect();
        assert_eq!(unique.len(), rows.len());
    }

    const NOTES: &[&str] = &[
        "Inbox.md",
        "Reading list.md",
        "Work/Weekly plan.md",
        "Work/Meeting notes.md",
        "Work/Projects/Diana.md",
        "Ideas/App concepts.md",
    ];

    fn filtered(query: &str) -> Vec<String> {
        let (_dir, tree) = vault_with(NOTES);
        summary(&filter_rows(&tree, query, &HashSet::new()))
    }

    #[test]
    fn a_blank_query_matches_everything() {
        let (_dir, tree) = vault_with(NOTES);
        assert_eq!(count_matches(&tree, ""), 6);
        assert_eq!(count_matches(&tree, "   "), 6);
    }

    #[test]
    fn a_matching_note_shows_with_its_ancestors_expanded() {
        assert_eq!(filtered("diana"), ["v Work", "  v Projects", "    Diana"]);
    }

    #[test]
    fn matching_ignores_case_and_matches_anywhere_in_the_title() {
        assert_eq!(filtered("PLAN"), ["v Work", "  Weekly plan"]);
    }

    #[test]
    fn every_term_must_match() {
        assert_eq!(filtered("weekly plan"), ["v Work", "  Weekly plan"]);
        assert_eq!(filtered("weekly diana"), Vec::<String>::new());
    }

    #[test]
    fn a_matching_folder_shows_everything_inside_it() {
        assert_eq!(
            filtered("work"),
            [
                "v Work",
                "  v Projects",
                "    Diana",
                "  Meeting notes",
                "  Weekly plan"
            ]
        );
    }

    #[test]
    fn no_match_shows_nothing() {
        assert!(filtered("zzz").is_empty());
    }

    #[test]
    fn a_collapsed_folder_keeps_its_row_but_hides_its_matches() {
        let (_dir, tree) = vault_with(NOTES);
        let work = tree.folders.iter().find(|f| f.name == "Work").unwrap();
        let collapsed: HashSet<_> = [work.path.clone()].into();
        let rows = filter_rows(&tree, "plan", &collapsed);
        assert_eq!(summary(&rows), ["> Work"]);
        // the count ignores collapsing
        assert_eq!(count_matches(&tree, "plan"), 1);
    }

    #[test]
    fn matching_is_unicode_aware() {
        let (_dir, tree) = vault_with(&["周计划.md", "Éclair.md", "other.md"]);
        let rows = |q: &str| summary(&filter_rows(&tree, q, &HashSet::new()));
        assert_eq!(rows("计划"), ["周计划"]);
        assert_eq!(rows("éclair"), ["Éclair"]);
    }

    #[test]
    fn filtering_does_not_need_the_expanded_set() {
        // the same tree, filtered, shows matches even though nothing is in `expanded`
        let (_dir, tree) = vault_with(NOTES);
        assert_eq!(visible_rows(&tree, &HashSet::new()).len(), 4);
        assert_eq!(
            summary(&filter_rows(&tree, "concepts", &HashSet::new())),
            ["v Ideas", "  App concepts"]
        );
    }

    #[test]
    fn top_level_folders_are_the_root_children_only() {
        let (_dir, tree) = vault_with(&["a/x/n.md", "b/n.md"]);
        assert_eq!(top_level_folders(&tree).len(), 2);
    }
}
