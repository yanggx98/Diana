use std::{fs, time::Duration};

use gpui::{TestAppContext, VisualTestContext};

use super::*;

mod canvas;
mod save_actions;

const BOM: &[u8] = &[0xEF, 0xBB, 0xBF];

struct Fixture {
    dir: tempfile::TempDir,
    ws: Entity<Workspace>,
    vault: Vault,
}

fn open_vault<'a>(
    files: &[(&str, &[u8])],
    cx: &'a mut TestAppContext,
) -> (Fixture, &'a mut VisualTestContext) {
    cx.update(|cx| {
        gpui_kit::init(cx);
        crate::editor::init(cx);
    });
    let dir = tempfile::tempdir().unwrap();
    for (name, bytes) in files {
        let path = dir.path().join(name);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, bytes).unwrap();
    }
    let vault = Vault::open(dir.path()).unwrap();
    let v = vault.clone();
    let (ws, cx) = cx.add_window_view(|window, cx| Workspace::new(Some(Ok(v)), window, cx));
    cx.run_until_parked();
    (Fixture { dir, ws, vault }, cx)
}

fn note(f: &Fixture, name: &str) -> Note {
    Note {
        path: f.dir.path().join(name),
        title: name.trim_end_matches(".md").to_owned(),
    }
}

fn open_note(f: &Fixture, name: &str, cx: &mut VisualTestContext) {
    let n = note(f, name);
    f.ws.update(cx, |w, cx| w.select_note(n, cx));
    cx.run_until_parked();
}

fn type_text(f: &Fixture, text: &str, cx: &mut VisualTestContext) {
    let editor =
        f.ws.read_with(cx, |w, _| w.session.editor().cloned())
            .unwrap();
    editor.update(cx, |e, cx| e.edit(cx, |d, now| d.insert(text, now)));
}

fn save_state(f: &Fixture, cx: &VisualTestContext) -> SaveState {
    f.ws.read_with(cx, |w, _| w.session.save.clone())
}

#[test]
fn new_notes_go_in_the_selected_notes_folder() {
    let root = Path::new("/v");
    let note = Note {
        path: PathBuf::from("/v/Work/Projects/a.md"),
        title: "a".into(),
    };
    assert_eq!(
        target_folder(Some(&note), root),
        PathBuf::from("/v/Work/Projects")
    );
    assert_eq!(target_folder(None, root), PathBuf::from("/v"));
}

#[gpui::test]
fn new_note_is_created_opened_and_never_overwrites(cx: &mut TestAppContext) {
    let (f, cx) = open_vault(&[("Untitled.md", b"mine"), ("Work/x.md", b"x")], cx);
    open_note(&f, "Work/x.md", cx);
    f.ws.update(cx, |w, cx| w.new_note(cx));
    cx.run_until_parked();
    let created = f.dir.path().join("Work").join("Untitled.md");
    assert!(created.exists());
    assert_eq!(fs::read(f.dir.path().join("Untitled.md")).unwrap(), b"mine");
    let selected =
        f.ws.read_with(cx, |w, _| w.session.selected().cloned())
            .unwrap();
    assert_eq!(selected.path, created);
    assert!(f.ws.read_with(cx, |w, _| w.session.editor().is_some()));
    // from the root, with the first name taken
    f.ws.update(cx, |w, cx| {
        w.session = NoteSession::default();
        w.new_note(cx)
    });
    cx.run_until_parked();
    assert!(f.dir.path().join("Untitled 2.md").exists());
}

#[gpui::test]
fn new_note_starts_inline_rename_and_escape_cancels(cx: &mut TestAppContext) {
    let (f, cx) = open_vault(&[("a.md", b"a")], cx);
    f.ws.update(cx, |w, cx| w.new_note(cx));
    cx.run_until_parked();
    let created = f.dir.path().join("Untitled.md");
    f.ws.read_with(cx, |w, cx| {
        let rename = w
            .rename
            .as_ref()
            .expect("new note should start inline rename");
        assert!(rename.target.is_note_path(&created));
        assert!(!w.overlays.is_covering());
        assert_eq!(rename.input.read(cx).value().as_ref(), "Untitled");
    });
    // Escape cancels inline rename without deleting or renaming the note
    cx.simulate_keystrokes("escape");
    cx.run_until_parked();
    f.ws.read_with(cx, |w, _| {
        assert!(w.rename.is_none());
    });
    assert!(created.exists());
}

fn start_rename(f: &Fixture, name: &str, to: &str, cx: &mut VisualTestContext) {
    let n = note(f, name);
    cx.update(|window, cx| f.ws.update(cx, |w, cx| w.start_rename(n, window, cx)));
    let to = to.to_owned();
    cx.update(|window, cx| {
        f.ws.update(cx, |w, cx| {
            let input = w.rename.as_ref().unwrap().input.clone();
            input.update(cx, |i, cx| i.set_value(to, window, cx));
        })
    });
    f.ws.update(cx, |w, cx| w.commit_rename(cx));
    cx.run_until_parked();
}

#[gpui::test]
fn renaming_the_open_note_saves_it_first_and_reopens_it(cx: &mut TestAppContext) {
    let (f, cx) = open_vault(&[("a.md", b"a")], cx);
    open_note(&f, "a.md", cx);
    type_text(&f, "!", cx);
    start_rename(&f, "a.md", "b", cx);
    assert!(!f.dir.path().join("a.md").exists());
    assert_eq!(fs::read(f.dir.path().join("b.md")).unwrap(), b"!a");
    f.ws.read_with(cx, |w, _| {
        assert!(w.rename.is_none());
        assert_eq!(w.session.selected().unwrap().title, "b");
        assert!(w.session.editor().is_some());
        assert_eq!(w.tree.as_ref().unwrap().notes[0].title, "b");
    });
}

#[gpui::test]
fn a_refused_rename_keeps_the_dialog_open_with_the_reason(cx: &mut TestAppContext) {
    let (f, cx) = open_vault(&[("a.md", b"a"), ("b.md", b"b")], cx);
    start_rename(&f, "a.md", "b", cx);
    f.ws.read_with(cx, |w, _| {
        assert!(w.rename.as_ref().unwrap().error.is_some());
    });
    assert!(f.dir.path().join("a.md").exists());
    assert_eq!(fs::read(f.dir.path().join("b.md")).unwrap(), b"b");
}

#[gpui::test]
fn deleting_the_open_note_closes_it(cx: &mut TestAppContext) {
    let (f, cx) = open_vault(&[("a.md", b"a"), ("b.md", b"b")], cx);
    open_note(&f, "a.md", cx);
    let n = note(&f, "a.md");
    f.ws.update(cx, |w, cx| {
        w.overlays.delete = Some(n);
        w.commit_delete(cx)
    });
    cx.run_until_parked();
    assert!(!f.dir.path().join("a.md").exists());
    f.ws.read_with(cx, |w, _| {
        assert!(w.session.selected().is_none() && w.session.editor().is_none());
        assert_eq!(w.tree.as_ref().unwrap().notes.len(), 1);
    });
}

/// Fills the open name dialog with `name` and confirms it.
fn confirm_name(f: &Fixture, name: &str, cx: &mut VisualTestContext) {
    let name = name.to_owned();
    cx.update(|window, cx| {
        f.ws.update(cx, |w, cx| {
            let input = w.rename.as_ref().unwrap().input.clone();
            input.update(cx, |i, cx| i.set_value(name, window, cx));
        })
    });
    f.ws.update(cx, |w, cx| w.commit_rename(cx));
    cx.run_until_parked();
}

#[gpui::test]
fn a_new_folder_is_created_and_shown(cx: &mut TestAppContext) {
    let (f, cx) = open_vault(&[("a.md", b"a")], cx);
    let root = f.dir.path().to_path_buf();
    cx.update(|window, cx| {
        f.ws.update(cx, |w, cx| w.start_new_folder(root.clone(), window, cx))
    });
    confirm_name(&f, "Projects", cx);
    assert!(f.dir.path().join("Projects").is_dir());
    f.ws.read_with(cx, |w, _| {
        assert!(w.rename.is_none());
        assert_eq!(w.tree.as_ref().unwrap().folders[0].name, "Projects");
    });
    // a taken name keeps the inline input open with the reason
    cx.update(|window, cx| {
        f.ws.update(cx, |w, cx| w.start_new_folder(root.clone(), window, cx))
    });
    confirm_name(&f, "Projects", cx);
    f.ws.read_with(cx, |w, _| {
        assert!(w.rename.as_ref().unwrap().error.is_some());
        assert!(!w.overlays.is_covering());
    });
}

#[gpui::test]
fn creating_nested_folder_expands_parents_inline_and_switches_to_notes_tab(
    cx: &mut TestAppContext,
) {
    let (f, cx) = open_vault(&[("Work/a.md", b"a")], cx);
    let root = f.dir.path().to_path_buf();
    let work = root.join("Work");
    f.ws.update(cx, |w, _| {
        w.sidebar.tab = SidebarTab::Tags;
        w.sidebar.expanded.clear();
    });
    cx.update(|window, cx| {
        f.ws.update(cx, |w, cx| w.start_new_folder(work.clone(), window, cx))
    });
    f.ws.read_with(cx, |w, _| {
        assert!(w.sidebar.tab == SidebarTab::Notes);
        assert!(w.sidebar.expanded.contains(&work));
        assert!(!w.overlays.is_covering());
        let rows = visible_rows(w.tree.as_ref().unwrap(), &w.sidebar.expanded);
        assert_eq!(new_folder_insert_pos(&rows, &root, Some(&root)), (0, 0));
        assert_eq!(new_folder_insert_pos(&rows, &work, Some(&root)), (1, 1));
    });
    confirm_name(&f, "2026/Q4", cx);
    let q4 = work.join("2026").join("Q4");
    assert!(q4.is_dir());
    f.ws.read_with(cx, |w, _| {
        assert!(w.rename.is_none());
        assert!(w.sidebar.expanded.contains(&work));
        assert!(w.sidebar.expanded.contains(&work.join("2026")));
        assert!(!w.sidebar.expanded.contains(&root));
        assert!(w.sidebar.expanded.iter().all(|p| p.starts_with(&root)));
    });
    // blurring an empty new-folder input cancels it
    cx.update(|window, cx| {
        f.ws.update(cx, |w, cx| w.start_new_folder(work.clone(), window, cx))
    });
    f.ws.update(cx, |w, cx| w.on_rename_blur(cx));
    f.ws.read_with(cx, |w, _| {
        assert!(w.rename.is_none());
    });
}

#[test]
fn active_folder_range_covers_direct_parent_and_collapses_to_visible_ancestor() {
    let root = PathBuf::from("vault");
    let work = root.join("Work");
    let y2026 = work.join("2026");
    let q4 = y2026.join("Q4.md");
    let plan = y2026.join("plan.md");
    let inbox = work.join("inbox.md");
    let readme = root.join("readme.md");

    let folder = |path: &PathBuf, depth: usize, expanded: bool| {
        SidebarRow::Tree(TreeRow {
            path: path.clone(),
            label: path.file_name().unwrap().to_string_lossy().into_owned(),
            depth,
            kind: TreeRowKind::Folder { expanded },
        })
    };
    let note = |path: &PathBuf, depth: usize| {
        SidebarRow::Tree(TreeRow {
            path: path.clone(),
            label: path.file_stem().unwrap().to_string_lossy().into_owned(),
            depth,
            kind: TreeRowKind::Note,
        })
    };

    // Expanded tree: Work(0), 2026(1), Q4(2), plan(2), inbox(1), readme(0)
    let rows = vec![
        folder(&work, 0, true),
        folder(&y2026, 1, true),
        note(&q4, 2),
        note(&plan, 2),
        note(&inbox, 1),
        note(&readme, 0),
    ];
    assert_eq!(active_folder_range(&rows, &q4, &root), Some((1, 3)));
    assert_eq!(active_folder_range(&rows, &inbox, &root), Some((0, 4)));
    assert_eq!(active_folder_range(&rows, &readme, &root), None);

    // Direct parent 2026 collapsed: Work(0), 2026(1), inbox(1), readme(0)
    let collapsed_direct = vec![
        folder(&work, 0, true),
        folder(&y2026, 1, false),
        note(&inbox, 1),
        note(&readme, 0),
    ];
    assert_eq!(
        active_folder_range(&collapsed_direct, &q4, &root),
        Some((1, 1))
    );

    // Top ancestor Work collapsed: Work(0), readme(0)
    let collapsed_top = vec![folder(&work, 0, false), note(&readme, 0)];
    assert_eq!(
        active_folder_range(&collapsed_top, &q4, &root),
        Some((0, 0))
    );
}

#[gpui::test]
fn renaming_a_folder_reopens_the_open_note_inside_it(cx: &mut TestAppContext) {
    let (f, cx) = open_vault(&[("Work/x.md", b"x"), ("Work/Deep/y.md", b"y")], cx);
    open_note(&f, "Work/x.md", cx);
    type_text(&f, "!", cx);
    let work = f.dir.path().join("Work");
    f.ws.update(cx, |w, _| w.sidebar.expanded.insert(work.join("Deep")));
    cx.update(|window, cx| {
        f.ws.update(cx, |w, cx| w.start_rename_folder(work.clone(), window, cx))
    });
    confirm_name(&f, "Job", cx);
    assert!(!work.exists());
    assert_eq!(
        fs::read(f.dir.path().join("Job").join("x.md")).unwrap(),
        b"!x"
    );
    f.ws.read_with(cx, |w, _| {
        assert_eq!(
            w.session.selected().unwrap().path,
            f.dir.path().join("Job").join("x.md")
        );
        assert!(w.session.editor().is_some());
        assert!(
            w.sidebar
                .expanded
                .contains(&f.dir.path().join("Job").join("Deep"))
        );
        assert_eq!(w.tree.as_ref().unwrap().folders[0].name, "Job");
    });
}

#[gpui::test]
fn deleting_a_folder_closes_the_open_note_inside_it(cx: &mut TestAppContext) {
    let (f, cx) = open_vault(&[("Work/x.md", b"x"), ("keep.md", b"k")], cx);
    open_note(&f, "Work/x.md", cx);
    let work = f.dir.path().join("Work");
    f.ws.update(cx, |w, cx| {
        w.overlays.delete_folder = Some(work.clone());
        w.commit_delete_folder(cx)
    });
    cx.run_until_parked();
    assert!(!work.exists());
    assert!(f.dir.path().join("keep.md").exists());
    f.ws.read_with(cx, |w, _| {
        assert!(w.session.selected().is_none() && w.session.editor().is_none());
        assert!(w.tree.as_ref().unwrap().folders.is_empty());
    });
}

#[gpui::test]
fn a_note_link_opens_the_note_and_a_broken_one_says_so(cx: &mut TestAppContext) {
    let (f, cx) = open_vault(
        &[
            ("Work/x.md", b"[b](../b%20c.md) [gone](nope.md)"),
            ("b c.md", b"b"),
        ],
        cx,
    );
    open_note(&f, "Work/x.md", cx);
    // Ctrl-click inside the first link, then inside the second
    for at in [1, 21] {
        // reopening the note made a new editor
        let editor =
            f.ws.read_with(cx, |w, _| w.session.editor().cloned())
                .unwrap();
        // what the mouse handler does with the press
        editor.update(cx, |e, cx| {
            if let crate::editor::Press::NoteLink(address) = e.press(at, 1, false, true, cx) {
                e.request_note_link(address, cx);
            }
        });
        cx.run_until_parked();
        if at == 1 {
            f.ws.read_with(cx, |w, _| {
                assert_eq!(
                    w.session.selected().unwrap().path,
                    f.dir.path().join("b c.md")
                );
            });
            open_note(&f, "Work/x.md", cx);
        }
    }
    f.ws.read_with(cx, |w, _| {
        let open = w.session.selected().unwrap();
        assert_eq!(open.path, f.dir.path().join("Work").join("x.md"));
        assert!(w.status.as_ref().unwrap().contains("nope.md"));
    });
}

#[test]
fn a_heading_with_the_notes_name_makes_the_title_block_redundant() {
    assert!(duplicates_title("# Reading\n\ntext", "Reading"));
    assert!(duplicates_title("\n\n  # Reading #  \nx", "Reading"));
    assert!(!duplicates_title("# Reading list", "Reading"));
    assert!(!duplicates_title("text\n# Reading", "Reading"));
    assert!(!duplicates_title("## Reading", "Reading"));
    assert!(!duplicates_title("", "Reading"));
    assert!(!duplicates_title("#Reading", "Reading"));
}

#[test]
fn the_space_above_the_note_grows_with_minimal_mode() {
    assert_eq!(note_top_padding(0.0), NOTE_TOP);
    assert_eq!(note_top_padding(1.0), NOTE_TOP_MINIMAL);
    assert!(note_top_padding(0.5) > NOTE_TOP && note_top_padding(0.5) < NOTE_TOP_MINIMAL);
}

/// Switches minimal mode and lets the whole transition run.
fn minimal(f: &Fixture, on: bool, cx: &mut VisualTestContext) {
    cx.update(|window, cx| f.ws.update(cx, |w, cx| w.set_minimal(on, window, cx)));
    f.ws.update(cx, |w, cx| w.advance_animations(10.0, cx));
}

#[gpui::test]
fn a_notes_properties_are_read_from_its_front_matter_and_follow_edits(cx: &mut TestAppContext) {
    let (f, cx) = open_vault(
        &[
            ("a.md", b"---\ntags: [x, y]\nauthor: Ann\n---\ntext"),
            ("b.md", b"no front matter"),
        ],
        cx,
    );
    open_note(&f, "a.md", cx);
    let front = |f: &Fixture, cx: &VisualTestContext| f.ws.read_with(cx, |w, _| w.front_matter());
    let fm = front(&f, cx).expect("front matter");
    assert_eq!(fm.tags(), ["x", "y"]);
    assert_eq!(fm.get("author"), Some(&Value::Text("Ann".into())));
    // closed it is a row, and the toggle only changes how it shows
    f.ws.update(cx, |w, cx| {
        w.props_open = true;
        cx.notify()
    });
    cx.run_until_parked();
    // the block follows the text: the key typed in the note shows up
    let editor =
        f.ws.read_with(cx, |w, _| w.session.editor().cloned())
            .unwrap();
    editor.update(cx, |e, cx| e.select_range(4..4, cx));
    type_text(&f, "tags: [z]\n", cx);
    cx.run_until_parked();
    assert!(front(&f, cx).unwrap().tags().contains(&"z".to_owned()));
    // Source mode shows the front matter as text, not a second copy of it
    assert!(f.ws.read_with(cx, |w, _| w.visible_properties().is_some()));
    cx.dispatch_action(ToggleView);
    assert!(f.ws.read_with(cx, |w, _| w.visible_properties().is_none()));
    cx.dispatch_action(ToggleView);
    assert!(f.ws.read_with(cx, |w, _| w.visible_properties().is_some()));
    // a note without any has no block
    open_note(&f, "b.md", cx);
    assert!(front(&f, cx).is_none());
}

#[gpui::test]
fn inline_property_edits_update_front_matter_and_preserve_body(cx: &mut TestAppContext) {
    let (f, cx) = open_vault(
        &[("a.md", b"---\ntags: [rust]\nauthor: Ann\n---\nHello body")],
        cx,
    );
    open_note(&f, "a.md", cx);
    f.ws.update(cx, |w, cx| {
        let text = w.session.editor().unwrap().read(cx).doc.text().to_owned();
        w.apply_frontmatter_edit(frontmatter::add_tag(&text, "gpui"), cx);
    });
    cx.run_until_parked();
    let text = f.ws.read_with(cx, |w, cx| {
        w.session.editor().unwrap().read(cx).doc.text().to_owned()
    });
    assert_eq!(
        text,
        "---\ntags: [rust, gpui]\nauthor: Ann\n---\nHello body"
    );
    f.ws.update(cx, |w, cx| {
        w.remove_frontmatter_tag("rust", cx);
    });
    f.ws.update(cx, |w, cx| {
        w.remove_frontmatter_property("author", cx);
    });
    cx.run_until_parked();
    let text = f.ws.read_with(cx, |w, cx| {
        w.session.editor().unwrap().read(cx).doc.text().to_owned()
    });
    assert_eq!(text, "---\ntags: [gpui]\n---\nHello body");
}

#[gpui::test]
fn the_tag_index_follows_the_vault_and_saves(cx: &mut TestAppContext) {
    let (f, cx) = open_vault(
        &[
            ("a.md", b"#rust and #idea"),
            ("Work/b.md", b"---\ntags: [rust]\n---\ntext"),
            ("c.md", b"nothing"),
        ],
        cx,
    );
    let names = |f: &Fixture, cx: &VisualTestContext| {
        f.ws.read_with(cx, |w, _| {
            w.indexes
                .tag_index()
                .tags()
                .into_iter()
                .map(|t| (t.name, t.notes))
                .collect::<Vec<_>>()
        })
    };
    // read in the background once the tree is there
    assert_eq!(
        names(&f, cx),
        [("rust".to_owned(), 2), ("idea".to_owned(), 1)]
    );
    // a save brings the new tags of the note
    open_note(&f, "c.md", cx);
    type_text(&f, "#fresh ", cx);
    f.ws.update(cx, |w, cx| w.flush_save(cx));
    cx.run_until_parked();
    assert!(names(&f, cx).contains(&("fresh".to_owned(), 1)));
    // a note changed outside is read again, a deleted one is forgotten
    fs::write(f.dir.path().join("a.md"), b"#other").unwrap();
    fs::remove_file(f.dir.path().join("Work").join("b.md")).unwrap();
    f.ws.update(cx, |w, cx| {
        w.apply_changes(
            watched(
                &[
                    f.dir.path().join("a.md"),
                    f.dir.path().join("Work").join("b.md"),
                ],
                true,
            ),
            cx,
        )
    });
    cx.run_until_parked();
    let now = names(&f, cx);
    assert!(now.contains(&("other".to_owned(), 1)) && now.contains(&("fresh".to_owned(), 1)));
    assert!(
        !now.iter().any(|(n, _)| n == "rust" || n == "idea"),
        "{now:?}"
    );
}

#[gpui::test]
fn switching_notes_cancels_only_the_previous_backlink_query(cx: &mut TestAppContext) {
    let (fixture, cx) = open_vault(
        &[
            ("source.md", b"#rust [target](target.md)"),
            ("target.md", b"text"),
        ],
        cx,
    );
    open_note(&fixture, "target.md", cx);
    let source = note(&fixture, "source.md");
    fixture.ws.update(cx, |workspace, cx| {
        assert_eq!(workspace.indexes.backlinks().len(), 1);
        assert_eq!(workspace.indexes.backlinks()[0].source, source.path);
        workspace.refresh_backlinks(cx);
        workspace.select_note(source, cx);
        assert!(workspace.indexes.backlinks().is_empty());
    });
    cx.run_until_parked();
    fixture.ws.read_with(cx, |workspace, _| {
        assert!(workspace.indexes.backlinks().is_empty());
        assert_eq!(workspace.indexes.tag_index().notes_with("rust").len(), 1);
    });
}

#[gpui::test]
fn switching_vault_discards_pending_index_work(cx: &mut TestAppContext) {
    let (fixture, cx) = open_vault(
        &[
            ("source.md", b"#old [target](target.md)"),
            ("target.md", b"text"),
        ],
        cx,
    );
    open_note(&fixture, "target.md", cx);
    let other = tempfile::tempdir().unwrap();
    fs::write(other.path().join("target.md"), b"#new").unwrap();
    cx.update(|window, cx| {
        fixture.ws.update(cx, |workspace, cx| {
            workspace.refresh_tags_of(vec![fixture.dir.path().join("source.md")], cx);
            workspace.refresh_backlinks(cx);
            workspace.toggle_graph(window, cx);
            assert!(workspace.switch_vault(other.path().to_path_buf(), cx));
            assert!(workspace.indexes.tag_index().tags().is_empty());
            assert!(workspace.indexes.backlinks().is_empty());
        });
    });
    cx.run_until_parked();
    fixture.ws.read_with(cx, |workspace, _| {
        assert!(workspace.overlays.graph.is_none());
        assert!(workspace.indexes.backlinks().is_empty());
        let tags = workspace.indexes.tag_index();
        assert!(tags.notes_with("old").is_empty());
        assert_eq!(tags.notes_with("new").len(), 1);
    });
}

#[gpui::test]
fn clicking_a_tag_shows_its_notes_in_the_sidebar(cx: &mut TestAppContext) {
    let (f, cx) = open_vault(
        &[
            ("a.md", b"text #rust here"),
            ("Work/b.md", b"#rust"),
            ("c.md", b"#other"),
        ],
        cx,
    );
    open_note(&f, "a.md", cx);
    minimal(&f, true, cx);
    let editor =
        f.ws.read_with(cx, |w, _| w.session.editor().cloned())
            .unwrap();
    editor.update(cx, |e, cx| e.request_tag("rust".to_owned(), cx));
    cx.run_until_parked();
    f.ws.read_with(cx, |w, _| {
        assert!(w.sidebar.tab == SidebarTab::Tags);
        assert_eq!(w.sidebar.selected_tag.as_deref(), Some("rust"));
        // the sidebar was folded away: it comes back to show them
        assert!(!w.animation.minimal.target_on());
        let rows = w.side_rows();
        assert!(matches!(&rows[0], SideRow::Back(t, 2) if t == "rust"));
        let titles: Vec<_> = rows[1..]
            .iter()
            .map(|r| match r {
                SideRow::Note(n, folder) => (n.title.clone(), folder.clone()),
                _ => panic!("only notes after the way back"),
            })
            .collect();
        assert_eq!(
            titles,
            [
                ("a".to_owned(), String::new()),
                ("b".to_owned(), "Work".to_owned())
            ]
        );
    });
    // with no tag chosen the rows are the tags, narrowed by the search box
    f.ws.update(cx, |w, _| {
        w.sidebar.selected_tag = None;
        w.sidebar.query = "oth".to_owned();
    });
    f.ws.read_with(cx, |w, _| {
        let rows = w.side_rows();
        assert_eq!(rows.len(), 1);
        assert!(matches!(&rows[0], SideRow::Tag(t) if t.name == "other"));
    });
}

#[gpui::test]
fn pasted_and_dropped_images_are_stored_beside_the_note_and_linked(cx: &mut TestAppContext) {
    use diana_core::attachment::ImageSource;
    let (f, cx) = open_vault(&[("Work/n.md", b"before after")], cx);
    // a file from outside the vault, to be dropped
    let outside = tempfile::tempdir().unwrap();
    let photo = outside.path().join("my photo.PNG");
    fs::write(&photo, b"photo").unwrap();
    open_note(&f, "Work/n.md", cx);
    let editor =
        f.ws.read_with(cx, |w, _| w.session.editor().cloned())
            .unwrap();
    editor.update(cx, |e, cx| e.select_range(7..7, cx));
    editor.update(cx, |e, cx| {
        e.request_images(
            vec![
                ImageSource::Bytes {
                    extension: "png".to_owned(),
                    bytes: vec![7, 7],
                },
                ImageSource::File(photo.clone()),
                // a directory: refused, and said so
                ImageSource::File(outside.path().to_path_buf()),
            ],
            cx,
        )
    });
    // the work is done off the UI thread
    for _ in 0..50 {
        cx.run_until_parked();
        if editor.read_with(cx, |e, _| e.doc().text().contains("![")) {
            break;
        }
        std::thread::sleep(Duration::from_millis(20));
    }
    let assets = f.dir.path().join("Work").join("assets");
    let mut names: Vec<_> = fs::read_dir(&assets)
        .unwrap()
        .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
        .collect();
    names.sort();
    assert_eq!(names.len(), 2, "{names:?}");
    assert!(
        names
            .iter()
            .any(|n| n.starts_with("Pasted image ") && n.ends_with(".png"))
    );
    assert!(names.contains(&"my photo.png".to_owned()));
    assert_eq!(fs::read(assets.join("my photo.png")).unwrap(), b"photo");
    // the Markdown went in at the caret, one line each, as one text
    let text = editor.read_with(cx, |e, _| e.doc().text().to_owned());
    assert!(
        text.starts_with("before ![](assets/Pasted%20image%20"),
        "{text}"
    );
    assert!(
        text.contains("\n![my photo](assets/my%20photo.png)after"),
        "{text}"
    );
    assert!(f.ws.read_with(cx, |w, _| {
        w.status
            .as_ref()
            .is_some_and(|s| s.contains("not a regular file"))
    }));
}

#[gpui::test]
fn a_clicked_picture_opens_in_a_lightbox_that_escape_closes(cx: &mut TestAppContext) {
    /// A 1x1 PNG.
    const PNG: &[u8] = &[
        0x89, 0x50, 0x4E, 0x47, 0x0D, 0x0A, 0x1A, 0x0A, 0x00, 0x00, 0x00, 0x0D, 0x49, 0x48, 0x44,
        0x52, 0x00, 0x00, 0x00, 0x01, 0x00, 0x00, 0x00, 0x01, 0x08, 0x06, 0x00, 0x00, 0x00, 0x1F,
        0x15, 0xC4, 0x89, 0x00, 0x00, 0x00, 0x0D, 0x49, 0x44, 0x41, 0x54, 0x78, 0xDA, 0x63, 0x64,
        0x60, 0xF8, 0x5F, 0x0F, 0x00, 0x02, 0x87, 0x01, 0x80, 0xEB, 0x47, 0xBA, 0x92, 0x00, 0x00,
        0x00, 0x00, 0x49, 0x45, 0x4E, 0x44, 0xAE, 0x42, 0x60, 0x82,
    ];
    let (f, cx) = open_vault(&[("n.md", b"![pic](p.png)\n\nbelow"), ("p.png", PNG)], cx);
    open_note(&f, "n.md", cx);
    let editor =
        f.ws.read_with(cx, |w, _| w.session.editor().cloned())
            .unwrap();
    // the caret is below the picture, so it is drawn; let it load
    editor.update(cx, |e, cx| e.select_range(15..15, cx));
    for _ in 0..5 {
        cx.run_until_parked();
        cx.update(|window, _| window.refresh());
    }
    let middle = editor.read_with(cx, |e, _| e.picture_middle_for_test());
    let middle = middle.expect("the picture was loaded and drawn");
    assert!(editor.update(cx, |e, cx| e.enlarge_picture_at_local(middle, cx)));
    cx.run_until_parked();
    f.ws.read_with(cx, |w, _| {
        assert!(w.overlays.lightbox.is_some());
        assert!(
            w.overlays.is_covering(),
            "the wheel and the menus see it as an overlay"
        );
        assert_eq!(w.overlays.lightbox.as_ref().unwrap().current().alt, "pic");
    });
    // Escape closes it
    cx.simulate_keystrokes("escape");
    f.ws.read_with(cx, |w, _| assert!(w.overlays.lightbox.is_none()));
    // and so does opening another note while it is up
    assert!(editor.update(cx, |e, cx| e.enlarge_picture_at_local(middle, cx)));
    cx.run_until_parked();
    f.ws.read_with(cx, |w, _| assert!(w.overlays.lightbox.is_some()));
    f.ws.update(cx, |w, cx| w.close_note(cx));
    f.ws.read_with(cx, |w, _| assert!(w.overlays.lightbox.is_none()));
}

#[gpui::test]
fn files_dropped_on_the_note_are_added_or_refused_with_a_message(cx: &mut TestAppContext) {
    let (f, cx) = open_vault(&[("n.md", b"text")], cx);
    let outside = tempfile::tempdir().unwrap();
    let picture = outside.path().join("p.png");
    fs::write(&picture, b"png").unwrap();
    let other = outside.path().join("a.pdf");
    fs::write(&other, b"pdf").unwrap();
    let drop = |f: &Fixture, paths: &[&std::path::Path], cx: &mut VisualTestContext| {
        let files = ExternalPaths(paths.iter().map(|p| p.to_path_buf()).collect());
        cx.update(|window, cx| {
            f.ws.update(cx, |w, cx| w.on_files_dropped(&files, window, cx))
        });
        for _ in 0..50 {
            cx.run_until_parked();
            std::thread::sleep(Duration::from_millis(10));
        }
    };
    let status = |f: &Fixture, cx: &VisualTestContext| {
        f.ws.read_with(cx, |w, _| w.status.as_ref().map(|s| s.to_string()))
    };
    // no note open: say so
    drop(&f, &[&picture], cx);
    assert!(status(&f, cx).unwrap().contains("Open a note first"));
    // a directory is refused with a message
    open_note(&f, "n.md", cx);
    let subdir = outside.path().join("sub");
    fs::create_dir(&subdir).unwrap();
    f.ws.update(cx, |w, _| w.status = None);
    drop(&f, &[&subdir], cx);
    assert!(status(&f, cx).is_some());
    assert!(!f.dir.path().join("assets").exists());
    // both pictures and other files are stored next to the note and linked in it
    f.ws.update(cx, |w, _| w.status = None);
    drop(&f, &[&picture, &other], cx);
    assert!(f.dir.path().join("assets").join("p.png").exists());
    assert!(f.dir.path().join("assets").join("a.pdf").exists());
    let editor =
        f.ws.read_with(cx, |w, _| w.session.editor().cloned())
            .unwrap();
    let text = editor.read_with(cx, |e, _| e.doc().text().to_owned());
    assert!(text.contains("![p](assets/p.png)"), "{text}");
    assert!(text.contains("[a.pdf](assets/a.pdf)"), "{text}");
    assert_eq!(status(&f, cx), None);
}

#[gpui::test]
fn slash_properties_opens_quick_property_editor(cx: &mut TestAppContext) {
    let (f, cx) = open_vault(&[("n.md", b"hello")], cx);
    open_note(&f, "n.md", cx);
    let editor =
        f.ws.read_with(cx, |w, _| w.session.editor().cloned())
            .unwrap();
    editor.update(cx, |e, cx| e.insert_text("\n/prop", cx));
    cx.run_until_parked();
    f.ws.update(cx, |w, cx| w.on_slash_picked(SlashAction::Properties, cx));
    cx.run_until_parked();
    f.ws.read_with(cx, |w, _| {
        assert!(w.props_open);
        assert!(matches!(
            w.prop_edit.as_ref().map(|p| &p.kind),
            Some(PropEditKind::AddProperty { .. })
        ));
        assert!(w.visible_properties().is_some());
    });
}

#[gpui::test]
fn card_settings_follow_the_handle_block_instead_of_the_caret(cx: &mut TestAppContext) {
    let source = "> [!note] First\n> One\n\n> [!tip] Second\n> Two";
    let (f, cx) = open_vault(&[("n.md", source.as_bytes())], cx);
    open_note(&f, "n.md", cx);
    let editor =
        f.ws.read_with(cx, |w, _| w.session.editor().cloned())
            .unwrap();
    let caret = source.find("Second").unwrap() + 3;
    editor.update(cx, |e, cx| e.select_range(caret..caret, cx));
    f.ws.update(cx, |w, cx| {
        w.overlays.block_menu = Some((0, gpui::point(px(100.0), px(150.0))));
        w.overlays.block_menu_page = BlockMenuPage::Callout;
        w.apply_callout_settings(
            0,
            CalloutUpdate {
                color: Some(Some(CalloutColor::Purple)),
                ..Default::default()
            },
            cx,
        );
    });
    cx.run_until_parked();
    editor.read_with(cx, |e, _| {
        let text = e.doc().text();
        assert_eq!(
            text,
            "> [!note|color=purple] First\n> One\n\n> [!tip] Second\n> Two"
        );
        assert_eq!(e.doc().selection().head, text.find("Second").unwrap() + 3);
    });
    f.ws.read_with(cx, |w, _| {
        assert!(
            w.overlays.block_menu_page == BlockMenuPage::Callout && w.overlays.block_menu.is_some()
        )
    });
    editor.update(cx, |e, cx| {
        e.edit(cx, |doc, _| {
            doc.undo();
        })
    });
    assert_eq!(
        editor.read_with(cx, |e, _| e.doc().text().to_owned()),
        source
    );
}

#[gpui::test]
fn a_right_click_in_a_table_cell_opens_the_table_menu(cx: &mut TestAppContext) {
    let (f, cx) = open_vault(&[("n.md", b"intro\n\n| a | b |\n|---|---|\n| 1 | 2 |")], cx);
    open_note(&f, "n.md", cx);
    let editor =
        f.ws.read_with(cx, |w, _| w.session.editor().cloned())
            .unwrap();
    editor.update(cx, |e, cx| e.select_range(0..0, cx));
    for _ in 0..3 {
        cx.run_until_parked();
        cx.update(|window, _| window.refresh());
    }
    let inside = editor.read_with(cx, |e, _| e.table_cell_position_for_test());
    let inside = inside.expect("the table is laid out");
    let event = gpui::MouseDownEvent {
        button: MouseButton::Right,
        position: inside,
        modifiers: gpui::Modifiers::default(),
        click_count: 1,
        first_mouse: false,
    };
    cx.update(|window, cx| editor.update(cx, |e, cx| e.on_right_mouse_down(&event, window, cx)));
    cx.run_until_parked();
    f.ws.read_with(cx, |w, _| {
        assert_eq!(w.overlays.table_menu, Some(inside));
        assert!(w.overlays.is_covering());
    });
    // one of its entries edits the table and closes the menu
    editor.update(cx, |e, cx| e.table_op(TableOp::InsertRowBelow, cx));
    let text = editor.read_with(cx, |e, _| e.doc().text().to_owned());
    assert!(text.ends_with("| 1 | 2 |\n|  |  |"), "{text}");
}

#[gpui::test]
fn minimal_mode_shows_the_note_name_unless_the_text_has_it(cx: &mut TestAppContext) {
    let (f, cx) = open_vault(&[("a.md", b"text"), ("b.md", b"# b\ntext")], cx);
    open_note(&f, "a.md", cx);
    let height = |f: &Fixture, cx: &VisualTestContext| {
        f.ws.read_with(cx, |w, cx| (w.title_block_height(cx), w.lead_height(cx)))
    };
    assert_eq!(height(&f, cx), (0.0, NOTE_TOP));
    minimal(&f, true, cx);
    assert_eq!(
        height(&f, cx),
        (TITLE_BLOCK_HEIGHT, NOTE_TOP_MINIMAL + TITLE_BLOCK_HEIGHT)
    );
    // a note that opens with its own name as a heading does not repeat it
    open_note(&f, "b.md", cx);
    assert_eq!(height(&f, cx).0, 0.0);
    minimal(&f, false, cx);
    assert_eq!(height(&f, cx), (0.0, NOTE_TOP));
    f.ws.read_with(cx, |w, _| assert!(!w.animation.minimal.target_on()));
}

#[gpui::test]
fn the_transition_keeps_a_scrolled_note_where_it_is(cx: &mut TestAppContext) {
    // long enough to scroll, or the draw puts the offset back to 0
    let long = "line\n".repeat(300);
    let dup_long = format!("# b\n{long}");
    let (f, cx) = open_vault(
        &[("a.md", long.as_bytes()), ("b.md", dup_long.as_bytes())],
        cx,
    );
    open_note(&f, "a.md", cx);
    let editor_y = |f: &Fixture, cx: &mut VisualTestContext| -> Pixels {
        cx.run_until_parked();
        f.ws.read_with(cx, |w, cx| {
            w.session
                .editor()
                .as_ref()
                .unwrap()
                .read(cx)
                .last_bounds()
                .unwrap()
                .origin
                .y
        })
    };
    f.ws.update(cx, |w, cx| {
        w.session
            .scroll
            .set_offset(gpui::point(px(0.0), px(-200.0)));
        cx.notify();
    });
    let y_normal = editor_y(&f, cx);
    // midway through the transition and once settled, the editor stays at the same screen Y
    cx.update(|window, cx| f.ws.update(cx, |w, cx| w.set_minimal(true, window, cx)));
    f.ws.update(cx, |w, cx| w.advance_animations(MINIMAL_SECONDS * 0.5, cx));
    let y_mid = editor_y(&f, cx);
    assert!(
        (y_mid - y_normal).abs() < px(0.5),
        "midway jump: y_normal={y_normal:?}, y_mid={y_mid:?}"
    );
    f.ws.update(cx, |w, cx| w.advance_animations(10.0, cx));
    let offset = f.ws.read_with(cx, |w, _| w.session.scroll.offset().y);
    // chrome shrank by HEADER_HEIGHT while top_pad + title_block grew; net screen shift is
    // TITLE_BLOCK_HEIGHT + (NOTE_TOP_MINIMAL - NOTE_TOP - HEADER_HEIGHT) = TITLE_BLOCK_HEIGHT
    let grown = TITLE_BLOCK_HEIGHT + NOTE_TOP_MINIMAL - NOTE_TOP - HEADER_HEIGHT;
    assert_eq!(offset, px(-200.0 - grown));
    let y_minimal = editor_y(&f, cx);
    assert!(
        (y_minimal - y_normal).abs() < px(0.5),
        "minimal jump: y_normal={y_normal:?}, y_minimal={y_minimal:?}"
    );
    minimal(&f, false, cx);
    assert_eq!(
        f.ws.read_with(cx, |w, _| w.session.scroll.offset().y),
        px(-200.0)
    );
    let y_back = editor_y(&f, cx);
    assert!(
        (y_back - y_normal).abs() < px(0.5),
        "return jump: y_normal={y_normal:?}, y_back={y_back:?}"
    );
    // a note at the top stays at the top
    f.ws.update(cx, |w, _| {
        w.session.scroll.set_offset(gpui::point(px(0.0), px(0.0)))
    });
    minimal(&f, true, cx);
    assert_eq!(
        f.ws.read_with(cx, |w, _| w.session.scroll.offset().y),
        px(0.0)
    );
    minimal(&f, false, cx);
    // a note whose first heading duplicates its title does not move vertically even at y = 0
    open_note(&f, "b.md", cx);
    let y_dup_normal = editor_y(&f, cx);
    minimal(&f, true, cx);
    assert!((editor_y(&f, cx) - y_dup_normal).abs() < px(0.5));
    minimal(&f, false, cx);
    assert!((editor_y(&f, cx) - y_dup_normal).abs() < px(0.5));
}

#[gpui::test]
fn the_peek_comes_and_goes_and_starts_over_with_minimal_mode(cx: &mut TestAppContext) {
    let (f, cx) = open_vault(&[("a.md", b"text")], cx);
    open_note(&f, "a.md", cx);
    // there is no peek outside minimal mode
    cx.update(|window, cx| f.ws.update(cx, |w, cx| w.open_peek(window, cx)));
    f.ws.read_with(cx, |w, _| assert!(!w.animation.peek.target_on()));
    minimal(&f, true, cx);
    cx.update(|window, cx| f.ws.update(cx, |w, cx| w.open_peek(window, cx)));
    f.ws.update(cx, |w, cx| w.advance_animations(10.0, cx));
    f.ws.read_with(cx, |w, _| assert_eq!(w.animation.peek.eased(), 1.0));
    // the mouse leaves: it waits, then goes
    cx.update(|window, cx| f.ws.update(cx, |w, cx| w.schedule_peek_close(window, cx)));
    cx.executor().advance_clock(PEEK_CLOSE_DELAY * 2);
    cx.run_until_parked();
    f.ws.update(cx, |w, cx| w.advance_animations(10.0, cx));
    f.ws.read_with(cx, |w, _| assert_eq!(w.animation.peek.eased(), 0.0));
    // leaving minimal mode drops an open peek at once
    cx.update(|window, cx| f.ws.update(cx, |w, cx| w.open_peek(window, cx)));
    f.ws.update(cx, |w, cx| w.advance_animations(10.0, cx));
    minimal(&f, false, cx);
    f.ws.read_with(cx, |w, _| {
        assert!(!w.animation.peek.target_on() && w.animation.peek.eased() == 0.0)
    });
}

/// The mouse moves to `y` px below the top of the window.
fn pointer(f: &Fixture, y: f32, cx: &mut VisualTestContext) {
    cx.update(|window, cx| {
        f.ws.update(cx, |w, cx| w.on_pointer_move(px(y), window, cx))
    });
}

#[gpui::test]
fn the_peek_follows_where_the_mouse_is(cx: &mut TestAppContext) {
    let (f, cx) = open_vault(&[("a.md", b"text")], cx);
    open_note(&f, "a.md", cx);
    let shown = |f: &Fixture, cx: &mut VisualTestContext| {
        f.ws.update(cx, |w, cx| w.advance_animations(10.0, cx));
        f.ws.read_with(cx, |w, _| w.animation.peek.eased() == 1.0)
    };
    // not in normal mode, and not while the transition is still going
    pointer(&f, 2.0, cx);
    assert!(!shown(&f, cx));
    minimal(&f, true, cx);
    // away from the top edge: nothing
    pointer(&f, 300.0, cx);
    assert!(!shown(&f, cx));
    // at the top edge: it comes in, and stays while the mouse is on it
    pointer(&f, 2.0, cx);
    assert!(shown(&f, cx));
    pointer(&f, HEADER_HEIGHT, cx);
    pointer(&f, PEEK_HEIGHT, cx);
    f.ws.read_with(cx, |w, _| assert!(w.animation.peek_close.is_none()));
    // well below it: it goes after the wait
    pointer(&f, 300.0, cx);
    f.ws.read_with(cx, |w, _| assert!(w.animation.peek_close.is_some()));
    cx.executor().advance_clock(PEEK_CLOSE_DELAY * 2);
    cx.run_until_parked();
    assert!(!shown(&f, cx));
    // back on it before the wait is over: it stays
    pointer(&f, 2.0, cx);
    assert!(shown(&f, cx));
    pointer(&f, 300.0, cx);
    pointer(&f, 20.0, cx);
    cx.executor().advance_clock(PEEK_CLOSE_DELAY * 2);
    cx.run_until_parked();
    assert!(shown(&f, cx));
}

#[gpui::test]
fn a_covering_menu_keeps_the_peek_open_until_dismissed(cx: &mut TestAppContext) {
    let (fixture, cx) = open_vault(&[("a.md", b"text")], cx);
    open_note(&fixture, "a.md", cx);
    minimal(&fixture, true, cx);
    pointer(&fixture, 2.0, cx);
    pointer(&fixture, 300.0, cx);
    fixture.ws.update(cx, |workspace, cx| {
        workspace.open_menu(note(&fixture, "a.md"), gpui::point(px(50.0), px(50.0)), cx);
    });
    cx.executor().advance_clock(PEEK_CLOSE_DELAY * 2);
    cx.run_until_parked();
    fixture.ws.update(cx, |workspace, _| {
        assert!(workspace.animation.peek.target_on());
        assert!(workspace.animation.peek_close.is_none());
        workspace.overlays.menu = None;
    });
    pointer(&fixture, 300.0, cx);
    cx.executor().advance_clock(PEEK_CLOSE_DELAY * 2);
    cx.run_until_parked();
    fixture.ws.read_with(cx, |workspace, _| {
        assert!(!workspace.animation.peek.target_on());
    });
}

#[gpui::test]
fn the_view_shortcut_switches_between_live_and_source(cx: &mut TestAppContext) {
    let (f, cx) = open_vault(&[("a.md", b"text")], cx);
    open_note(&f, "a.md", cx);
    f.ws.read_with(cx, |w, _| assert!(w.view == ViewMode::Live));
    cx.dispatch_action(ToggleView);
    f.ws.read_with(cx, |w, _| {
        assert!(w.view == ViewMode::Source);
    });
    cx.dispatch_action(ToggleView);
    f.ws.read_with(cx, |w, _| assert!(w.view == ViewMode::Live));
}

fn pick(f: &Fixture, target: PickerTarget, event: PickerEvent, cx: &mut VisualTestContext) {
    cx.update(|window, cx| {
        f.ws.update(cx, |w, cx| w.open_emoji_picker(target, window, cx))
    });
    let view = f.ws.read_with(cx, |w, _| {
        w.overlays.emoji_picker.as_ref().map(|p| p.view.clone())
    });
    let view = view.expect("the picker opened");
    view.update(cx, |_, cx| cx.emit(event));
    cx.run_until_parked();
    assert!(f.ws.read_with(cx, |w, _| w.overlays.emoji_picker.is_none()));
}

fn search_panel(f: &Fixture, cx: &mut VisualTestContext) -> Entity<SearchPanel> {
    cx.update(|window, cx| f.ws.update(cx, |w, cx| w.open_search(window, cx)));
    f.ws.read_with(cx, |w, _| {
        w.overlays.search_panel.as_ref().map(|p| p.view.clone())
    })
    .expect("the panel opened")
}

fn selection_text(f: &Fixture, cx: &mut VisualTestContext) -> String {
    let editor =
        f.ws.read_with(cx, |w, _| w.session.editor().cloned())
            .unwrap();
    editor.read_with(cx, |e, _| {
        let range = e.doc().selection().range();
        e.doc().text()[range].to_owned()
    })
}

#[gpui::test]
fn typing_in_the_search_panel_lists_the_matches(cx: &mut TestAppContext) {
    let (f, cx) = open_vault(
        &[
            ("a.md", b"one\nfind me"),
            ("b.md", b"nothing"),
            ("c.md", b"Find"),
        ],
        cx,
    );
    let panel = search_panel(&f, cx);
    let input = panel.read_with(cx, |p, _| p.input.clone());
    cx.update(|window, cx| input.update(cx, |i, cx| i.set_value("find", window, cx)));
    // `set_value` is silent; a keystroke would report the change
    panel.update(cx, |p, cx| p.query_changed(cx));
    cx.executor().advance_clock(Duration::from_secs(1));
    cx.run_until_parked();
    let (hits, notes) = panel.read_with(cx, |p, _| {
        let hits = p
            .rows
            .iter()
            .filter(|r| matches!(r, crate::search_panel::Row::Hit { .. }))
            .count();
        let notes = p.rows.len() - hits;
        (hits, notes)
    });
    assert_eq!((hits, notes), (2, 2));
}

#[gpui::test]
fn the_search_includes_unsaved_edits_and_can_use_a_regex(cx: &mut TestAppContext) {
    let (f, cx) = open_vault(&[("a.md", b"plain"), ("b.md", b"Find")], cx);
    open_note(&f, "a.md", cx);
    type_text(&f, "find7 ", cx);
    let panel = search_panel(&f, cx);
    let input = panel.read_with(cx, |p, _| p.input.clone());
    let hits = |cx: &mut VisualTestContext, query: &str| {
        let query = query.to_owned();
        cx.update(|window, cx| input.update(cx, |i, cx| i.set_value(query, window, cx)));
        panel.update(cx, |p, cx| p.query_changed(cx));
        cx.executor().advance_clock(Duration::from_secs(1));
        cx.run_until_parked();
        panel.read_with(cx, |p, _| {
            p.rows
                .iter()
                .filter(|r| matches!(r, crate::search_panel::Row::Hit { .. }))
                .count()
        })
    };
    // the typed text is not on disk, yet it is found next to the other note's hit
    assert_eq!(hits(cx, "find"), 2);
    // match case: only `Find` in b.md
    panel.update(cx, |p, _| p.options.case_sensitive = true);
    assert_eq!(hits(cx, "find"), 1);
    assert_eq!(hits(cx, "Find"), 1);
    // regular expression
    panel.update(cx, |p, _| {
        p.options.case_sensitive = false;
        p.options.regex = true;
    });
    assert_eq!(hits(cx, r"find\d"), 1);
    // a broken expression lists nothing instead of failing
    assert_eq!(hits(cx, "find("), 0);
}

#[gpui::test]
fn escape_closes_the_search_panel(cx: &mut TestAppContext) {
    let (f, cx) = open_vault(&[("a.md", b"one")], cx);
    open_note(&f, "a.md", cx);
    let _panel = search_panel(&f, cx);
    cx.run_until_parked();
    cx.simulate_keystrokes("escape");
    cx.run_until_parked();
    assert!(f.ws.read_with(cx, |w, _| w.overlays.search_panel.is_none()));
}

#[gpui::test]
fn the_search_shortcut_opens_and_closes_the_panel(cx: &mut TestAppContext) {
    let (f, cx) = open_vault(&[("a.md", b"one")], cx);
    open_note(&f, "a.md", cx);
    // the shortcut reaches the window from wherever the focus is; here, the editor
    let editor =
        f.ws.read_with(cx, |w, _| w.session.editor().cloned())
            .unwrap();
    cx.update(|window, cx| editor.read(cx).focus_handle(cx).focus(window, cx));
    cx.dispatch_action(FindInVault);
    cx.run_until_parked();
    assert!(f.ws.read_with(cx, |w, _| w.overlays.search_panel.is_some()));
    cx.dispatch_action(FindInVault);
    cx.run_until_parked();
    assert!(f.ws.read_with(cx, |w, _| w.overlays.search_panel.is_none()));
}

#[gpui::test]
fn ctrl_space_opens_and_closes_the_search_panel(cx: &mut TestAppContext) {
    let (f, cx) = open_vault(&[("a.md", b"one")], cx);
    cx.update(|_, cx| init(cx));
    // no click, no focus: this is the app right after start
    cx.simulate_keystrokes("ctrl-space");
    cx.run_until_parked();
    assert!(f.ws.read_with(cx, |w, _| w.overlays.search_panel.is_some()));
    cx.simulate_keystrokes("ctrl-space");
    cx.run_until_parked();
    assert!(f.ws.read_with(cx, |w, _| w.overlays.search_panel.is_none()));
}

#[gpui::test]
fn shift_f_and_p_open_search_while_editor_has_focus(cx: &mut TestAppContext) {
    let (f, cx) = open_vault(&[("a.md", b"hello world")], cx);
    cx.update(|_, cx| {
        crate::editor::init(cx);
        init(cx);
    });
    open_note(&f, "a.md", cx);
    let editor_focus = f.ws.read_with(cx, |w, cx| {
        w.session.editor().unwrap().read(cx).focus_handle(cx)
    });
    cx.update(|window, cx| editor_focus.focus(window, cx));
    cx.run_until_parked();

    cx.simulate_keystrokes(command!("shift-f"));
    cx.run_until_parked();
    assert!(f.ws.read_with(cx, |w, _| w.overlays.search_panel.is_some()));
    cx.simulate_keystrokes("escape");
    cx.run_until_parked();
    assert!(f.ws.read_with(cx, |w, _| w.overlays.search_panel.is_none()));

    cx.simulate_keystrokes(command!("p"));
    cx.run_until_parked();
    assert!(f.ws.read_with(cx, |w, _| w.overlays.search_panel.is_some()));
}

#[gpui::test]
fn a_click_outside_closes_the_search_panel(cx: &mut TestAppContext) {
    let (f, cx) = open_vault(&[("a.md", b"one")], cx);
    open_note(&f, "a.md", cx);
    let _panel = search_panel(&f, cx);
    cx.run_until_parked();
    cx.simulate_click(
        gpui::point(gpui::px(300.0), gpui::px(900.0)),
        gpui::Modifiers::default(),
    );
    cx.run_until_parked();
    assert!(f.ws.read_with(cx, |w, _| w.overlays.search_panel.is_none()));
}

#[gpui::test]
fn choosing_a_match_opens_the_note_and_selects_it(cx: &mut TestAppContext) {
    let (f, cx) = open_vault(&[("a.md", b"first"), ("b.md", b"say needle now")], cx);
    open_note(&f, "a.md", cx);
    let panel = search_panel(&f, cx);
    let b = note(&f, "b.md");
    panel.update(cx, |_, cx| {
        cx.emit(SearchEvent::Open {
            note: b,
            range: 4..10,
        })
    });
    cx.run_until_parked();
    assert!(f.ws.read_with(cx, |w, _| w.overlays.search_panel.is_none()));
    assert_eq!(
        f.ws.read_with(cx, |w, _| w.session.selected().cloned())
            .unwrap()
            .title,
        "b"
    );
    assert_eq!(selection_text(&f, cx), "needle");
}

#[gpui::test]
fn choosing_a_match_in_the_open_note_just_selects_it(cx: &mut TestAppContext) {
    let (f, cx) = open_vault(&[("a.md", b"say needle now")], cx);
    open_note(&f, "a.md", cx);
    let panel = search_panel(&f, cx);
    let a = note(&f, "a.md");
    panel.update(cx, |_, cx| {
        cx.emit(SearchEvent::Open {
            note: a,
            range: 4..10,
        })
    });
    cx.run_until_parked();
    assert_eq!(selection_text(&f, cx), "needle");
}

#[gpui::test]
fn a_picked_emoji_is_inserted_at_the_caret_as_its_own_undo_step(cx: &mut TestAppContext) {
    let (f, cx) = open_vault(&[("a.md", b"a")], cx);
    open_note(&f, "a.md", cx);
    pick(
        &f,
        PickerTarget::Insert,
        PickerEvent::Picked("🚀".into()),
        cx,
    );
    let editor =
        f.ws.read_with(cx, |w, _| w.session.editor().cloned())
            .unwrap();
    assert_eq!(
        editor.read_with(cx, |e, _| e.doc().text().to_owned()),
        "🚀a"
    );
    editor.update(cx, |e, cx| {
        e.edit(cx, |d, _| {
            d.undo();
        })
    });
    assert_eq!(editor.read_with(cx, |e, _| e.doc().text().to_owned()), "a");
}

#[gpui::test]
fn the_emoji_picker_needs_an_open_note_to_insert_into(cx: &mut TestAppContext) {
    let (f, cx) = open_vault(&[("a.md", b"a")], cx);
    cx.update(|window, cx| {
        f.ws.update(cx, |w, cx| {
            w.open_emoji_picker(PickerTarget::Insert, window, cx)
        })
    });
    assert!(f.ws.read_with(cx, |w, _| w.overlays.emoji_picker.is_none()));
}

#[gpui::test]
fn the_icon_picker_sets_replaces_and_removes_the_icon_in_the_database(cx: &mut TestAppContext) {
    let (f, cx) = open_vault(&[("a.md", b"a")], cx);
    let a = note(&f, "a.md");
    pick(
        &f,
        PickerTarget::Icon(a.clone()),
        PickerEvent::Picked("📚".into()),
        cx,
    );
    assert!(f.dir.path().join("a.md").exists());
    assert_eq!(
        f.ws.read_with(cx, |w, _| w.note_icons.get(&a.path).cloned()),
        Some("📚".to_owned())
    );
    pick(
        &f,
        PickerTarget::Icon(a.clone()),
        PickerEvent::Picked("🎉".into()),
        cx,
    );
    assert_eq!(
        f.ws.read_with(cx, |w, _| w.note_icons.get(&a.path).cloned()),
        Some("🎉".to_owned())
    );
    let db = VaultDb::open(f.dir.path()).unwrap();
    assert_eq!(db.icon("a.md").unwrap().as_deref(), Some("🎉"));

    pick(&f, PickerTarget::Icon(a.clone()), PickerEvent::Removed, cx);
    assert_eq!(
        f.ws.read_with(cx, |w, _| w.note_icons.get(&a.path).cloned()),
        None
    );
    assert_eq!(db.icon("a.md").unwrap(), None);
    assert_eq!(
        f.ws.read_with(cx, |w, _| w.tree.as_ref().unwrap().notes[0].title.clone()),
        "a"
    );
}

#[gpui::test]
fn renaming_a_note_keeps_its_database_icon(cx: &mut TestAppContext) {
    let (f, cx) = open_vault(&[("a.md", b"a"), ("b.md", b"b")], cx);
    let a = note(&f, "a.md");
    let b = note(&f, "b.md");
    pick(
        &f,
        PickerTarget::Icon(a.clone()),
        PickerEvent::Picked("📚".into()),
        cx,
    );
    pick(
        &f,
        PickerTarget::Icon(b.clone()),
        PickerEvent::Picked("📚".into()),
        cx,
    );
    assert_eq!(f.ws.read_with(cx, |w, _| w.note_icons.len()), 2);
    f.ws.update(cx, |w, cx| w.perform_rename(a, "c".into(), cx));
    cx.run_until_parked();
    let c_path = f.dir.path().join("c.md");
    assert_eq!(
        f.ws.read_with(cx, |w, _| w.note_icons.get(&c_path).cloned()),
        Some("📚".to_owned())
    );
    let db = VaultDb::open(f.dir.path()).unwrap();
    assert_eq!(db.icon("a.md").unwrap(), None);
    assert_eq!(db.icon("c.md").unwrap().as_deref(), Some("📚"));
}

#[gpui::test]
fn folder_icon_sets_persists_follows_rename_and_removes(cx: &mut TestAppContext) {
    let (f, cx) = open_vault(&[("work/a.md", b"a")], cx);
    let work = f.dir.path().join("work");
    pick(
        &f,
        PickerTarget::FolderIcon(work.clone()),
        PickerEvent::Picked("📁".into()),
        cx,
    );
    assert_eq!(
        f.ws.read_with(cx, |w, _| w.note_icons.get(&work).cloned()),
        Some("📁".to_owned())
    );
    let db = VaultDb::open(f.dir.path()).unwrap();
    assert_eq!(db.icon("work").unwrap().as_deref(), Some("📁"));

    // Renaming the folder preserves its icon in both memory and SQLite.
    f.ws.update(cx, |w, cx| {
        w.perform_rename_folder(work.clone(), "projects".into(), cx)
    });
    cx.run_until_parked();
    let projects = f.dir.path().join("projects");
    assert_eq!(
        f.ws.read_with(cx, |w, _| w.note_icons.get(&work).cloned()),
        None
    );
    assert_eq!(
        f.ws.read_with(cx, |w, _| w.note_icons.get(&projects).cloned()),
        Some("📁".to_owned())
    );
    assert_eq!(db.icon("work").unwrap(), None);
    assert_eq!(db.icon("projects").unwrap().as_deref(), Some("📁"));

    // Removing the folder icon clears it from memory and SQLite.
    pick(
        &f,
        PickerTarget::FolderIcon(projects.clone()),
        PickerEvent::Removed,
        cx,
    );
    assert_eq!(
        f.ws.read_with(cx, |w, _| w.note_icons.get(&projects).cloned()),
        None
    );
    assert_eq!(db.icon("projects").unwrap(), None);
}

#[gpui::test]
fn toggling_a_folder_while_searching_keeps_the_normal_open_set(cx: &mut TestAppContext) {
    let (f, cx) = open_vault(&[("A/x.md", b"x")], cx);
    f.ws.update(cx, |w, cx| {
        let before = w.sidebar.expanded.clone();
        let folder = w.tree.as_ref().unwrap().folders[0].path.clone();
        w.sidebar.query = "x".into();
        w.toggle_folder(&folder, cx);
        assert_eq!(
            w.sidebar.expanded, before,
            "the normal open folders are not touched"
        );
        assert!(w.sidebar.search_collapsed.contains(&folder));
        w.sidebar.query.clear();
        w.toggle_folder(&folder, cx);
        assert_ne!(
            w.sidebar.expanded, before,
            "without a search the normal list changes"
        );
    });
}

#[test]
fn the_active_heading_is_the_last_one_above_the_top_of_the_view() {
    let heading = |line| Heading {
        level: 1,
        text: String::new(),
        line,
    };
    let heads = [heading(0), heading(10), heading(20)];
    assert_eq!(active_heading(&heads, None), 0);
    assert_eq!(active_heading(&heads, Some(0)), 0);
    assert_eq!(active_heading(&heads, Some(9)), 0);
    assert_eq!(active_heading(&heads, Some(10)), 1);
    assert_eq!(active_heading(&heads, Some(500)), 2);
    assert_eq!(
        active_heading(&[heading(5)], Some(2)),
        0,
        "above the first one"
    );
    assert_eq!(active_heading(&[], Some(2)), 0);
}

#[gpui::test]
fn jumping_to_a_heading_puts_it_at_the_top_of_the_view(cx: &mut TestAppContext) {
    let mut text = String::from("# One\n\n");
    for i in 0..300 {
        text.push_str(&format!("paragraph {i}\n\n"));
    }
    text.push_str("# Two\n\n");
    for i in 0..100 {
        text.push_str(&format!("tail {i}\n\n"));
    }
    let (f, cx) = open_vault(&[("a.md", text.as_bytes())], cx);
    open_note(&f, "a.md", cx);
    let editor =
        f.ws.read_with(cx, |w, _| w.session.editor().cloned())
            .unwrap();
    let line = 2 + 300 * 2;
    editor.update(cx, |e, cx| e.go_to_line(line, cx));
    for _ in 0..12 {
        cx.run_until_parked();
    }
    let top = editor.read_with(cx, |e, _| e.top_line()).unwrap();
    assert!(
        top.abs_diff(line) <= 1,
        "top line {top}, wanted about {line}"
    );
    let heads = f.ws.read_with(cx, |w, _| w.outline_and_words_for_test());
    assert_eq!(active_heading(&heads, Some(top)), 1);
}

#[gpui::test]
fn switching_vault_replaces_the_tree_and_closes_the_note(cx: &mut TestAppContext) {
    let (f, cx) = open_vault(&[("a.md", b"a")], cx);
    open_note(&f, "a.md", cx);
    f.ws.update(cx, |workspace, _| {
        workspace.sidebar.tab = SidebarTab::Tags;
        workspace.sidebar.selected_tag = Some("review".into());
        workspace
            .sidebar
            .search_collapsed
            .insert(f.dir.path().join("Work"));
    });
    let other = tempfile::tempdir().unwrap();
    fs::write(other.path().join("b.md"), b"b").unwrap();
    let switched =
        f.ws.update(cx, |w, cx| w.switch_vault(other.path().to_path_buf(), cx));
    cx.run_until_parked();
    assert!(switched);
    f.ws.read_with(cx, |w, _| {
        assert!(w.session.selected().is_none() && w.session.editor().is_none());
        assert!(w.sidebar.tab == SidebarTab::Notes);
        assert!(w.sidebar.selected_tag.is_none());
        assert!(w.sidebar.search_collapsed.is_empty());
        let tree = w.tree.as_ref().expect("the new vault is scanned");
        assert_eq!(tree.notes.len(), 1);
        assert_eq!(tree.notes[0].title, "b");
    });
}

#[gpui::test]
fn the_remembered_note_is_reopened_and_only_its_folders_unfolded(cx: &mut TestAppContext) {
    let (f, cx) = open_vault(
        &[
            ("Work/Deep/x.md", b"x"),
            ("Other/z.md", b"z"),
            ("y.md", b"y"),
        ],
        cx,
    );
    let path = f.dir.path().join("Work").join("Deep").join("x.md");
    let work = f.dir.path().join("Work");
    let deep = work.join("Deep");
    let other = f.dir.path().join("Other");
    f.ws.update(cx, |w, cx| {
        assert!(w.sidebar.expanded.is_empty());
        w.restore = Some(path.clone());
        w.reload(cx);
    });
    cx.run_until_parked();
    f.ws.read_with(cx, |w, _| {
        assert_eq!(w.session.selected().map(|n| n.title.as_str()), Some("x"));
        assert_eq!(w.sidebar.expanded, HashSet::from([work, deep]));
        assert!(!w.sidebar.expanded.contains(&other));
        assert!(w.restore.is_none());
    });
}

#[gpui::test]
fn a_remembered_note_that_is_gone_is_ignored(cx: &mut TestAppContext) {
    let (f, cx) = open_vault(&[("y.md", b"y")], cx);
    f.ws.update(cx, |w, cx| {
        w.restore = Some(f.dir.path().join("gone.md"));
        w.reload(cx);
    });
    cx.run_until_parked();
    f.ws.read_with(cx, |w, _| {
        assert!(w.session.selected().is_none() && w.restore.is_none())
    });
}

#[gpui::test]
fn switching_to_a_missing_folder_changes_nothing(cx: &mut TestAppContext) {
    let (f, cx) = open_vault(&[("a.md", b"a")], cx);
    let gone = f.dir.path().join("nope");
    let switched = f.ws.update(cx, |w, cx| w.switch_vault(gone, cx));
    assert!(!switched);
    f.ws.read_with(cx, |w, _| {
        assert!(w.tree.is_some() && w.status.is_some());
    });
}

#[gpui::test]
fn toolbar_bold_wraps_the_selection(cx: &mut TestAppContext) {
    let (f, cx) = open_vault(&[("a.md", b"a word b")], cx);
    open_note(&f, "a.md", cx);
    let editor =
        f.ws.read_with(cx, |w, _| w.session.editor().cloned())
            .unwrap();
    editor.update(cx, |e, _| {
        e.doc_mut()
            .set_selection(diana_core::Selection { anchor: 2, head: 6 });
    });
    f.ws.update_in(cx, |w, window, cx| {
        w.apply_format(diana_core::Format::Bold, window, cx)
    });
    let text = editor.read_with(cx, |e, _| e.doc().text().to_owned());
    assert_eq!(text, "a **word** b");
    assert_eq!(save_state(&f, cx), SaveState::Dirty);
}

#[gpui::test]
fn format_buttons_do_nothing_without_a_note(cx: &mut TestAppContext) {
    let (f, cx) = open_vault(&[("a.md", b"x")], cx);
    f.ws.update_in(cx, |w, window, cx| {
        w.apply_format(diana_core::Format::Bold, window, cx)
    });
    assert!(f.ws.read_with(cx, |w, _| w.session.editor().is_none()
        && w.status.is_none()));
}

#[gpui::test]
fn only_the_last_load_can_attach_an_editor(cx: &mut TestAppContext) {
    let (fixture, cx) = open_vault(&[("a.md", b"A"), ("b.md", b"B")], cx);
    fixture.ws.update(cx, |workspace, cx| {
        for name in ["a.md", "b.md", "a.md"] {
            workspace.select_note(note(&fixture, name), cx);
            assert_eq!(workspace.session.selected(), Some(&note(&fixture, name)));
            assert!(workspace.session.loaded().is_none());
        }
    });
    cx.run_until_parked();
    let old_editor = fixture.ws.read_with(cx, |workspace, cx| {
        let (current, editor) = workspace.session.loaded().unwrap();
        assert_eq!(current, &note(&fixture, "a.md"));
        assert_eq!(editor.read(cx).doc().text(), "A");
        editor.clone()
    });
    open_note(&fixture, "b.md", cx);
    old_editor.update(cx, |editor, cx| {
        editor.edit(cx, |doc, now| doc.insert("old", now))
    });
    cx.run_until_parked();
    assert_eq!(save_state(&fixture, cx), SaveState::Saved);
    fixture.ws.update(cx, |workspace, cx| {
        workspace.select_note(note(&fixture, "a.md"), cx);
        workspace.close_note(cx);
    });
    cx.run_until_parked();
    fixture.ws.read_with(cx, |workspace, _| {
        assert!(workspace.session.selected().is_none())
    });
}

#[gpui::test]
fn a_failed_load_keeps_the_selection_and_allows_retry(cx: &mut TestAppContext) {
    let (fixture, cx) = open_vault(&[("a.md", b"\xff")], cx);
    open_note(&fixture, "a.md", cx);
    fixture.ws.read_with(cx, |workspace, _| {
        assert_eq!(workspace.session.selected(), Some(&note(&fixture, "a.md")));
        assert!(workspace.session.loaded().is_none());
        assert!(workspace.status.is_some());
    });
    fs::write(fixture.dir.path().join("a.md"), b"valid").unwrap();
    open_note(&fixture, "a.md", cx);
    fixture.ws.read_with(cx, |workspace, cx| {
        let (_, editor) = workspace.session.loaded().unwrap();
        assert_eq!(editor.read(cx).doc().text(), "valid");
        assert!(workspace.status.is_none());
    });
}

#[gpui::test]
fn edits_during_a_write_are_saved_before_the_last_requested_switch(cx: &mut TestAppContext) {
    let (fixture, cx) = open_vault(&[("a.md", b"A"), ("b.md", b"B"), ("c.md", b"C")], cx);
    let other = tempfile::tempdir().unwrap();
    open_note(&fixture, "a.md", cx);
    type_text(&fixture, "X", cx);
    fixture
        .ws
        .update(cx, |workspace, cx| workspace.flush_save(cx));
    type_text(&fixture, "Y", cx);
    fixture.ws.update(cx, |workspace, cx| {
        assert_eq!(workspace.session.save, SaveState::Saving);
        assert!(!workspace.can_close(cx));
        assert!(!workspace.switch_vault(other.path().to_path_buf(), cx));
        workspace.select_note(note(&fixture, "b.md"), cx);
        workspace.select_note(note(&fixture, "c.md"), cx);
        assert_eq!(workspace.session.note(), Some(&note(&fixture, "a.md")));
    });
    cx.run_until_parked();
    assert_eq!(fs::read(fixture.dir.path().join("a.md")).unwrap(), b"XYA");
    fixture.ws.read_with(cx, |workspace, _| {
        assert_eq!(workspace.session.note(), Some(&note(&fixture, "c.md")));
        assert_eq!(workspace.session.save, SaveState::Saved);
        assert!(workspace.session.pending_select.is_none());
    });
}

#[gpui::test]
fn switching_notes_saves_the_edit_to_the_old_note(cx: &mut TestAppContext) {
    let (f, cx) = open_vault(&[("a.md", b"A\n"), ("b.md", b"B\n")], cx);
    open_note(&f, "a.md", cx);
    type_text(&f, "X", cx);
    // switch within the autosave delay
    open_note(&f, "b.md", cx);
    assert_eq!(fs::read(f.dir.path().join("a.md")).unwrap(), b"XA\n");
    assert_eq!(fs::read(f.dir.path().join("b.md")).unwrap(), b"B\n");
    let editor =
        f.ws.read_with(cx, |w, _| w.session.editor().cloned())
            .unwrap();
    assert_eq!(
        editor.read_with(cx, |e, _| e.doc().text().to_owned()),
        "B\n"
    );
}

#[gpui::test]
fn autosave_writes_after_the_delay(cx: &mut TestAppContext) {
    let (f, cx) = open_vault(&[("a.md", b"A\n")], cx);
    open_note(&f, "a.md", cx);
    type_text(&f, "X", cx);
    assert_eq!(save_state(&f, cx), SaveState::Dirty);
    assert_eq!(fs::read(f.dir.path().join("a.md")).unwrap(), b"A\n");
    cx.executor()
        .advance_clock(AUTOSAVE_DELAY + Duration::from_millis(50));
    cx.run_until_parked();
    assert_eq!(fs::read(f.dir.path().join("a.md")).unwrap(), b"XA\n");
    assert_eq!(save_state(&f, cx), SaveState::Saved);
}

#[gpui::test]
fn edits_during_a_save_are_saved_on_the_next_tick(cx: &mut TestAppContext) {
    let (fixture, cx) = open_vault(&[("a.md", b"A")], cx);
    open_note(&fixture, "a.md", cx);
    type_text(&fixture, "X", cx);
    fixture
        .ws
        .update(cx, |workspace, cx| workspace.flush_save(cx));
    assert_eq!(save_state(&fixture, cx), SaveState::Saving);
    type_text(&fixture, "Y", cx);
    cx.run_until_parked();

    let path = fixture.dir.path().join("a.md");
    assert_eq!(fs::read(&path).unwrap(), b"XA");
    assert_eq!(save_state(&fixture, cx), SaveState::Dirty);
    cx.executor()
        .advance_clock(AUTOSAVE_DELAY + Duration::from_millis(50));
    cx.run_until_parked();
    assert_eq!(fs::read(path).unwrap(), b"XYA");
    assert_eq!(save_state(&fixture, cx), SaveState::Saved);
}

#[gpui::test]
fn failed_save_cancels_the_pending_note_switch(cx: &mut TestAppContext) {
    let (fixture, cx) = open_vault(&[("a.md", b"A"), ("b.md", b"B")], cx);
    open_note(&fixture, "a.md", cx);
    type_text(&fixture, "X", cx);
    let original = note(&fixture, "a.md");
    fs::rename(&original.path, fixture.dir.path().join("backup.md")).unwrap();
    fs::create_dir(&original.path).unwrap();
    open_note(&fixture, "b.md", cx);

    assert!(matches!(save_state(&fixture, cx), SaveState::Failed(_)));
    fixture.ws.read_with(cx, |workspace, cx| {
        assert!(workspace.session.pending_select.is_none());
        assert_eq!(workspace.session.note(), Some(&original));
        let editor = workspace.session.editor().unwrap().read(cx);
        assert_eq!(editor.doc().text(), "XA");
        assert!(editor.doc().is_modified());
    });
}

#[gpui::test]
fn bom_and_crlf_survive_a_save(cx: &mut TestAppContext) {
    let original = [BOM, b"a\r\nb\r\n"].concat();
    let (f, cx) = open_vault(&[("n.md", &original)], cx);
    open_note(&f, "n.md", cx);
    type_text(&f, "X", cx);
    f.ws.update(cx, |w, cx| w.flush_save(cx));
    cx.run_until_parked();
    let expected = [BOM, b"Xa\r\nb\r\n"].concat();
    assert_eq!(fs::read(f.dir.path().join("n.md")).unwrap(), expected);
}

#[gpui::test]
fn an_unmodified_note_is_never_written(cx: &mut TestAppContext) {
    let (f, cx) = open_vault(&[("n.md", b"a\r\nb\nc")], cx);
    let path = f.dir.path().join("n.md");
    let before = fs::metadata(&path).unwrap().modified().unwrap();
    open_note(&f, "n.md", cx);
    f.ws.update(cx, |w, cx| w.flush_save(cx));
    cx.run_until_parked();
    assert_eq!(fs::read(&path).unwrap(), b"a\r\nb\nc");
    assert_eq!(fs::metadata(&path).unwrap().modified().unwrap(), before);
    assert_eq!(save_state(&f, cx), SaveState::Saved);
}

#[gpui::test]
fn a_save_never_overwrites_an_outside_change(cx: &mut TestAppContext) {
    let (f, cx) = open_vault(&[("n.md", b"mine\n")], cx);
    open_note(&f, "n.md", cx);
    type_text(&f, "X", cx);
    fs::write(f.dir.path().join("n.md"), b"theirs\n").unwrap();
    f.ws.update(cx, |w, cx| w.flush_save(cx));
    cx.run_until_parked();
    assert_eq!(fs::read(f.dir.path().join("n.md")).unwrap(), b"theirs\n");
    assert_eq!(save_state(&f, cx), SaveState::Conflict);
    assert!(f.ws.read_with(cx, |w, _| w.overlays.dialog.is_some()));
    // the edit is still in the editor, and autosave stays paused
    type_text(&f, "Y", cx);
    cx.executor()
        .advance_clock(AUTOSAVE_DELAY + Duration::from_millis(50));
    cx.run_until_parked();
    assert_eq!(fs::read(f.dir.path().join("n.md")).unwrap(), b"theirs\n");
    assert_eq!(save_state(&f, cx), SaveState::Conflict);
    let _ = &f.vault;
}

/// What the watcher would report for these paths (all of them created or renamed).
fn watched(paths: &[PathBuf], structural: bool) -> Changes {
    let set: std::collections::BTreeSet<PathBuf> = paths.iter().cloned().collect();
    Changes {
        changed: set.clone(),
        structural: if structural { set } else { Default::default() },
    }
}

#[gpui::test]
fn watched_changes_reload_the_open_note_or_raise_the_conflict(cx: &mut TestAppContext) {
    let (f, cx) = open_vault(&[("n.md", b"old\n"), ("other.md", b"o\n")], cx);
    open_note(&f, "n.md", cx);
    let path = f.dir.path().join("n.md");
    let text = |f: &Fixture, cx: &VisualTestContext| {
        let editor =
            f.ws.read_with(cx, |w, _| w.session.editor().cloned())
                .unwrap();
        editor.read_with(cx, |e, _| e.doc().text().to_owned())
    };
    // another editor saved it, and we have no edits: it just shows the new text
    fs::write(&path, b"new\n").unwrap();
    f.ws.update(cx, |w, cx| {
        w.apply_changes(watched(std::slice::from_ref(&path), false), cx)
    });
    cx.run_until_parked();
    assert_eq!(text(&f, cx), "new\n");
    assert!(f.ws.read_with(cx, |w, _| w.overlays.dialog.is_none()));
    // a change to another note does not touch the open one
    fs::write(f.dir.path().join("other.md"), b"changed\n").unwrap();
    f.ws.update(cx, |w, cx| {
        w.apply_changes(watched(&[f.dir.path().join("other.md")], false), cx)
    });
    cx.run_until_parked();
    assert_eq!(text(&f, cx), "new\n");
    // with unsaved edits the same change is a conflict, and nothing is overwritten
    type_text(&f, "X", cx);
    fs::write(&path, b"theirs\n").unwrap();
    f.ws.update(cx, |w, cx| {
        w.apply_changes(watched(std::slice::from_ref(&path), false), cx)
    });
    cx.run_until_parked();
    assert_eq!(save_state(&f, cx), SaveState::Conflict);
    assert!(f.ws.read_with(cx, |w, _| w.overlays.dialog.is_some()));
    assert_eq!(fs::read(&path).unwrap(), b"theirs\n");
}

#[gpui::test]
fn watched_new_and_removed_notes_update_the_tree(cx: &mut TestAppContext) {
    let (f, cx) = open_vault(&[("a.md", b"a\n")], cx);
    let count = |f: &Fixture, cx: &VisualTestContext| {
        f.ws.read_with(cx, |w, _| w.tree.as_ref().unwrap().note_count())
    };
    assert_eq!(count(&f, cx), 1);
    // our own save of a listed note is not a reason to scan again
    let a = f.dir.path().join("a.md");
    f.ws.update(cx, |w, cx| {
        w.tree = None;
        w.apply_changes(watched(std::slice::from_ref(&a), true), cx)
    });
    cx.run_until_parked();
    assert!(f.ws.read_with(cx, |w, _| w.tree.is_none()));
    f.ws.update(cx, |w, cx| w.reload(cx));
    cx.run_until_parked();
    // a note made by something else shows up, one deleted by something else goes
    let b = f.dir.path().join("b.md");
    fs::write(&b, b"b\n").unwrap();
    f.ws.update(cx, |w, cx| {
        w.apply_changes(watched(std::slice::from_ref(&b), true), cx)
    });
    cx.run_until_parked();
    assert_eq!(count(&f, cx), 2);
    fs::remove_file(&a).unwrap();
    f.ws.update(cx, |w, cx| {
        w.apply_changes(watched(std::slice::from_ref(&a), true), cx)
    });
    cx.run_until_parked();
    assert_eq!(count(&f, cx), 1);
}

#[gpui::test]
fn an_outside_change_without_edits_reloads_silently(cx: &mut TestAppContext) {
    let (f, cx) = open_vault(&[("n.md", b"old\n")], cx);
    open_note(&f, "n.md", cx);
    fs::write(f.dir.path().join("n.md"), b"new\n").unwrap();
    f.ws.update(cx, |w, cx| w.check_external(cx));
    cx.run_until_parked();
    let editor =
        f.ws.read_with(cx, |w, _| w.session.editor().cloned())
            .unwrap();
    assert_eq!(
        editor.read_with(cx, |e, _| e.doc().text().to_owned()),
        "new\n"
    );
    assert!(f.ws.read_with(cx, |w, _| w.overlays.dialog.is_none()));
    assert_eq!(save_state(&f, cx), SaveState::Saved);
}

#[gpui::test]
fn find_in_note_highlights_steps_and_closes(cx: &mut TestAppContext) {
    let (f, cx) = open_vault(&[("a.md", b"alpha beta\nAlpha gamma\ndelta")], cx);
    open_note(&f, "a.md", cx);
    let editor =
        f.ws.read_with(cx, |w, _| w.session.editor().cloned())
            .unwrap();
    cx.update(|window, cx| editor.read(cx).focus_handle(cx).focus(window, cx));
    cx.dispatch_action(FindInNote);
    cx.run_until_parked();
    let fb =
        f.ws.read_with(cx, |w, _| w.find_bar.as_ref().map(|b| b.view.clone()))
            .expect("find bar opened");

    let input = fb.read_with(cx, |b, _| b.input.clone());
    cx.update(|window, cx| {
        input.update(cx, |s, cx| s.set_value("alpha", window, cx));
    });
    fb.update(cx, |b, cx| b.refresh(true, cx));
    cx.run_until_parked();
    fb.read_with(cx, |b, _| {
        assert_eq!(b.matches, vec![0..5, 11..16]);
        assert_eq!(b.current, Some(0));
    });
    assert_eq!(selection_text(&f, cx), "alpha");

    fb.update(cx, |b, cx| b.next(cx));
    cx.run_until_parked();
    fb.read_with(cx, |b, _| assert_eq!(b.current, Some(1)));
    assert_eq!(selection_text(&f, cx), "Alpha");

    fb.update(cx, |b, cx| b.next(cx));
    cx.run_until_parked();
    fb.read_with(cx, |b, _| assert_eq!(b.current, Some(0)));

    fb.update(cx, |b, cx| b.prev(cx));
    cx.run_until_parked();
    fb.read_with(cx, |b, _| assert_eq!(b.current, Some(1)));

    cx.simulate_keystrokes("escape");
    cx.run_until_parked();
    assert!(f.ws.read_with(cx, |w, _| w.find_bar.is_none()));
}

#[gpui::test]
fn opening_find_in_note_prefills_selection(cx: &mut TestAppContext) {
    let (f, cx) = open_vault(&[("a.md", b"hello world hello")], cx);
    open_note(&f, "a.md", cx);
    let editor =
        f.ws.read_with(cx, |w, _| w.session.editor().cloned())
            .unwrap();
    editor.update(cx, |e, cx| e.select_range(0..5, cx));
    cx.update(|window, cx| editor.read(cx).focus_handle(cx).focus(window, cx));
    cx.run_until_parked();

    cx.dispatch_action(FindInNote);
    cx.run_until_parked();
    let fb =
        f.ws.read_with(cx, |w, _| w.find_bar.as_ref().map(|b| b.view.clone()))
            .expect("find bar opened");
    fb.read_with(cx, |b, cx| {
        assert_eq!(b.input.read(cx).value(), "hello");
        assert_eq!(b.matches, vec![0..5, 12..17]);
    });
}

#[gpui::test]
fn toggle_git_panel_opens_and_closes(cx: &mut TestAppContext) {
    let (f, cx) = open_vault(&[("a.md", b"hello")], cx);
    cx.update(|window, cx| f.ws.update(cx, |w, cx| w.toggle_git_panel(window, cx)));
    cx.run_until_parked();
    assert!(f.ws.read_with(cx, |w, _| w.git_open && w.git_panel.is_some()));

    cx.update(|window, cx| f.ws.update(cx, |w, cx| w.toggle_git_panel(window, cx)));
    cx.run_until_parked();
    assert!(f.ws.read_with(cx, |w, _| !w.git_open));
}

/// Opens `a.md` with `text`, puts the caret at its end and types `typed`.
fn open_and_type<'a>(
    text: &str,
    typed: &str,
    cx: &'a mut TestAppContext,
) -> (Fixture, Entity<Editor>, &'a mut VisualTestContext) {
    let (f, cx) = open_vault(&[("a.md", text.as_bytes())], cx);
    open_note(&f, "a.md", cx);
    let editor =
        f.ws.read_with(cx, |w, _| w.session.editor().cloned())
            .unwrap();
    cx.update(|window, cx| editor.read(cx).focus_handle(cx).focus(window, cx));
    editor.update(cx, |e, cx| {
        let end = e.doc().text().len();
        e.select_range(end..end, cx);
    });
    cx.simulate_input(typed);
    cx.run_until_parked();
    (f, editor, cx)
}

fn editor_text(editor: &Entity<Editor>, cx: &VisualTestContext) -> String {
    editor.read_with(cx, |e, _| e.doc().text().to_owned())
}

fn slash_open(f: &Fixture, cx: &VisualTestContext) -> bool {
    f.ws.read_with(cx, |w, _| w.overlays.slash_menu.is_some())
}

#[gpui::test]
fn typing_a_slash_shows_the_menu_and_enter_runs_the_command(cx: &mut TestAppContext) {
    let (f, editor, cx) = open_and_type("x\n\n", "/tab", cx);
    assert!(slash_open(&f, cx));
    f.ws.read_with(cx, |workspace, _| {
        assert!(!workspace.overlays.is_covering())
    });
    cx.simulate_keystrokes("enter");
    cx.run_until_parked();
    assert!(editor_text(&editor, cx).starts_with("x\n\n| Column 1 |"));
    assert!(!slash_open(&f, cx));
}

#[gpui::test]
fn down_moves_the_selection_and_tab_accepts(cx: &mut TestAppContext) {
    let (f, editor, cx) = open_and_type("x\n\n", "/", cx);
    assert!(slash_open(&f, cx));
    cx.simulate_keystrokes("down");
    cx.simulate_keystrokes("tab");
    cx.run_until_parked();
    // the first row is Heading 1, the second Heading 2
    assert_eq!(editor_text(&editor, cx), "x\n\n## ");
    assert!(!slash_open(&f, cx));
}

#[gpui::test]
fn up_wraps_to_the_last_command(cx: &mut TestAppContext) {
    let (_f, editor, cx) = open_and_type("x ", "/", cx);
    let expected = format!(
        "x {}",
        editor.read_with(cx, |e, cx| e.quick_insert_context(cx).format_datetime())
    );
    // inline-only after text ends with Date & time; Up from the first wraps to the last
    cx.simulate_keystrokes("up");
    cx.simulate_keystrokes("enter");
    cx.run_until_parked();
    assert_eq!(editor_text(&editor, cx), expected);
}

#[gpui::test]
fn quick_insert_popover_opens_filters_and_inserts(cx: &mut TestAppContext) {
    let (f, editor, cx) = open_and_type("Plan ", "{date+1d", cx);
    let expected_date = editor.read_with(cx, |e, cx| {
        let qctx = e.quick_insert_context(cx);
        diana_core::quick_insert::resolve_token("date+1d", &qctx).unwrap()
    });
    assert!(f.ws.read_with(cx, |w, _| {
        w.overlays
            .quick_insert_menu
            .as_ref()
            .is_some_and(|m| m.matches.len() == 1 && m.matches[0].value == expected_date)
    }));
    cx.simulate_keystrokes("enter");
    cx.run_until_parked();
    assert_eq!(editor_text(&editor, cx), format!("Plan {expected_date}"));
    assert!(f.ws.read_with(cx, |w, _| w.overlays.quick_insert_menu.is_none()));

    // Unknown query auto-hides the popover without intercepting Enter.
    for ch in " {unknown".chars() {
        let mut buf = [0u8; 4];
        let part = ch.encode_utf8(&mut buf);
        cx.update(|window, cx| {
            editor.update(cx, |e, cx| {
                gpui::EntityInputHandler::replace_text_in_range(e, None, part, window, cx)
            });
        });
    }
    cx.run_until_parked();
    assert!(f.ws.read_with(cx, |w, _| w.overlays.quick_insert_menu.is_none()));
}

#[gpui::test]
fn the_emoji_command_opens_the_picker(cx: &mut TestAppContext) {
    let (f, editor, cx) = open_and_type("x ", "/emo", cx);
    cx.simulate_keystrokes("enter");
    cx.run_until_parked();
    assert_eq!(editor_text(&editor, cx), "x ");
    assert!(f.ws.read_with(cx, |w, _| w.overlays.emoji_picker.is_some()));
    assert!(!slash_open(&f, cx));
}

#[gpui::test]
fn escape_closes_the_menu_and_leaves_the_text(cx: &mut TestAppContext) {
    let (f, editor, cx) = open_and_type("x\n\n", "/ta", cx);
    cx.simulate_keystrokes("escape");
    cx.run_until_parked();
    assert!(!slash_open(&f, cx));
    assert_eq!(editor_text(&editor, cx), "x\n\n/ta");
}

#[gpui::test]
fn switching_notes_closes_the_menu(cx: &mut TestAppContext) {
    let (f, _editor, cx) = open_and_type("x\n\n", "/", cx);
    assert!(slash_open(&f, cx));
    let other = Note {
        path: f.dir.path().join("b.md"),
        title: "b".into(),
    };
    fs::write(&other.path, "y").unwrap();
    f.ws.update(cx, |w, cx| w.select_note(other, cx));
    cx.run_until_parked();
    assert!(!slash_open(&f, cx));
}

#[test]
fn block_menu_anchors_bottom_flush_above_block_when_narrow_and_low() {
    let view = gpui::size(px(900.0), px(700.0));
    let width = px(252.0);
    // Narrow left margin (e.g. minimal mode) and block near bottom of viewport.
    let p = place_block_menu(
        gpui::point(px(40.0), px(540.0)),
        Some((px(500.0), px(640.0))),
        view,
        width,
    );
    // Bottom edge sits 6px above block_top (500 - 6 = 494 => bottom offset 700 - 494 = 206).
    assert_eq!(p.x, px(40.0));
    assert_eq!(p.y, BlockMenuY::Bottom(px(206.0)));
    assert_eq!(p.max_height, px(486.0));
}

#[test]
fn block_menu_anchors_top_below_block_when_room_below() {
    let view = gpui::size(px(900.0), px(700.0));
    let width = px(252.0);
    let p = place_block_menu(
        gpui::point(px(40.0), px(120.0)),
        Some((px(100.0), px(200.0))),
        view,
        width,
    );
    assert_eq!(p.x, px(40.0));
    assert_eq!(p.y, BlockMenuY::Top(px(206.0)));
    assert_eq!(p.max_height, px(486.0));
}

#[test]
fn block_menu_pops_left_and_anchors_bottom_near_viewport_floor() {
    let view = gpui::size(px(1200.0), px(700.0));
    let width = px(252.0);
    let p = place_block_menu(
        gpui::point(px(360.0), px(620.0)),
        Some((px(600.0), px(680.0))),
        view,
        width,
    );
    assert_eq!(p.x, px(360.0 - 252.0 - 16.0));
    assert_eq!(p.y, BlockMenuY::Bottom(px(8.0)));
}

#[gpui::test]
fn newline_at_end_scrolls_into_comfort_zone_with_overscroll(cx: &mut TestAppContext) {
    let long = "paragraph line\n".repeat(60);
    let (f, cx) = open_vault(&[("a.md", long.as_bytes())], cx);
    open_note(&f, "a.md", cx);
    let editor =
        f.ws.read_with(cx, |w, _| w.session.editor().cloned().unwrap());

    // Jump to the end of the note and let layout settle.
    let end = editor.read_with(cx, |e, _| e.doc().text().len());
    cx.update(|window, cx| {
        editor.read(cx).focus_handle(cx).focus(window, cx);
        editor.update(cx, |e, cx| {
            e.doc.set_selection(diana_core::Selection::caret(end));
            e.on_manual_scroll();
            cx.notify();
        });
    });
    cx.run_until_parked();

    // Scroll so the last line sits right at the bottom edge of the viewport (above the
    // bottom overscroll padding), then press Enter.
    let before_y = f.ws.update(cx, |w, _| {
        let max_y = w.session.scroll.max_offset().y;
        let view_h = w.session.scroll.bounds().size.height;
        let overscroll = crate::editor::bottom_overscroll(view_h, false);
        assert!(
            max_y > overscroll,
            "note should be scrollable beyond bottom overscroll"
        );
        // Offset where the end of text is ~10px above the viewport's bottom edge.
        let start_y = -(max_y - overscroll + px(10.0)).max(Pixels::ZERO);
        w.session.scroll.set_offset(gpui::point(px(0.0), start_y));
        start_y
    });
    cx.run_until_parked();

    cx.dispatch_action(crate::editor::Enter);
    cx.run_until_parked();

    let after_y = f.ws.read_with(cx, |w, _| w.session.scroll.offset().y);
    assert!(
        after_y < before_y,
        "pressing Enter near the bottom should scroll down into the comfort zone: before={before_y:?}, after={after_y:?}"
    );
}

#[gpui::test]
fn typewriter_mode_scrolls_and_yields_to_manual_scroll(cx: &mut TestAppContext) {
    let long = "typewriter line\n".repeat(120);
    let (f, cx) = open_vault(&[("a.md", long.as_bytes())], cx);
    open_note(&f, "a.md", cx);
    let editor =
        f.ws.read_with(cx, |w, _| w.session.editor().cloned().unwrap());

    cx.update(|window, cx| {
        cx.set_global(crate::editor::TypewriterMode(true));
        editor.read(cx).focus_handle(cx).focus(window, cx);
        cx.refresh_windows();
    });
    cx.run_until_parked();

    // Move to a middle line and press Enter: typewriter mode should scroll toward the center.
    let mid = long.len() / 2;
    cx.update(|_, cx| {
        editor.update(cx, |e, cx| {
            e.doc.set_selection(diana_core::Selection::caret(mid));
            cx.notify();
        });
    });
    cx.dispatch_action(crate::editor::Enter);
    cx.run_until_parked();

    let scrolled_y = f.ws.read_with(cx, |w, _| w.session.scroll.offset().y);
    assert!(
        scrolled_y < px(-100.0),
        "typewriter mode should scroll to keep the edited middle line centered, got {scrolled_y:?}"
    );

    // Manual wheel scroll immediately cancels any active caret scroll and yields the
    // typewriter focus veil; resuming editing wakes the veil back up.
    cx.update(|window, cx| {
        f.ws.update(cx, |w, cx| w.smooth_scroll(px(60.0), window, cx));
    });
    assert!(!editor.read_with(cx, |e, _| e.is_caret_scrolling()));
    assert!(editor.read_with(cx, |e, _| e.anim.borrow().focus_dim.is_yielded()));

    cx.dispatch_action(crate::editor::Enter);
    cx.run_until_parked();
    assert!(!editor.read_with(cx, |e, _| e.anim.borrow().focus_dim.is_yielded()));
}

#[gpui::test]
fn smooth_outline_jump_flashes_target_and_respects_typewriter_mode(cx: &mut TestAppContext) {
    let mut text = String::from("# One\n\n");
    for i in 0..80 {
        text.push_str(&format!("paragraph {i}\n\n"));
    }
    text.push_str("# Two\n\n");
    for i in 0..80 {
        text.push_str(&format!("tail {i}\n\n"));
    }
    let (f, cx) = open_vault(&[("a.md", text.as_bytes())], cx);
    open_note(&f, "a.md", cx);
    let editor =
        f.ws.read_with(cx, |w, _| w.session.editor().cloned().unwrap());
    let heading_line = 2 + 80 * 2;

    // Smart outline jump scrolls downward and arms the destination flash.
    cx.update(|_, cx| {
        cx.set_global(crate::editor::OutlineScroll(
            crate::editor::OutlineScrollStyle::Smart,
        ));
        cx.set_global(crate::editor::TypewriterMode(false));
    });
    editor.update(cx, |e, cx| e.go_to_line_smooth(heading_line, cx));
    assert!(
        editor.read_with(cx, |e, _| e
            .anim
            .borrow()
            .jump_flash
            .is_some_and(|fl| fl.line == heading_line)),
        "outline jump should arm destination heading flash"
    );
    cx.run_until_parked();
    let smart_pre_y = f.ws.read_with(cx, |w, _| w.session.scroll.offset().y);
    assert!(
        smart_pre_y < px(-200.0),
        "smart outline jump should scroll toward heading, got {smart_pre_y:?}"
    );

    // Compare settled top alignment vs typewriter centered alignment on the same heading.
    cx.update(|_, cx| {
        cx.set_global(crate::editor::OutlineScroll(
            crate::editor::OutlineScrollStyle::Instant,
        ));
        cx.set_global(crate::editor::TypewriterMode(false));
    });
    editor.update(cx, |e, cx| e.go_to_line_smooth(heading_line, cx));
    for _ in 0..4 {
        cx.run_until_parked();
    }
    let top_aligned_y = f.ws.read_with(cx, |w, _| w.session.scroll.offset().y);

    // In typewriter mode, jumping to the same heading lands closer to the viewport center
    // (i.e. less negative scroll offset than aligning the heading to the top edge).
    cx.update(|_, cx| {
        cx.set_global(crate::editor::TypewriterMode(true));
    });
    editor.update(cx, |e, cx| e.go_to_line_smooth(heading_line, cx));
    cx.run_until_parked();
    let centered_y = f.ws.read_with(cx, |w, _| w.session.scroll.offset().y);
    assert!(
        centered_y > top_aligned_y + px(80.0),
        "typewriter mode should center the heading lower in the viewport: top={top_aligned_y:?}, centered={centered_y:?}"
    );
}

#[gpui::test]
fn block_menu_supports_arrow_navigation_and_enter_confirm(cx: &mut TestAppContext) {
    let (f, cx) = open_vault(&[("Note.md", b"First paragraph\n\nSecond paragraph\n")], cx);
    open_note(&f, "Note.md", cx);
    let editor =
        f.ws.read_with(cx, |w, _| w.session.editor().cloned().unwrap());
    // Focus the editor (the real state when opening the menu via double-Ctrl) and open the menu.
    cx.update(|window, cx| {
        let focus = editor.read(cx).focus_handle(cx);
        window.focus(&focus, cx);
    });
    f.ws.update(cx, |w, cx| {
        w.overlays.block_menu = Some((0, gpui::point(px(40.0), px(80.0))));
        w.overlays.block_menu_page = BlockMenuPage::Actions;
        w.overlays.block_menu_selected = 0;
        cx.notify();
    });
    cx.run_until_parked();
    let caret_before = editor.read_with(cx, |e, _| e.doc().selection().head);

    // Down/Up navigate the menu without moving the editor caret.
    cx.simulate_keystrokes("down up");
    assert_eq!(
        editor.read_with(cx, |e, _| e.doc().selection().head),
        caret_before,
        "arrow keys must not move the editor caret while block menu is open"
    );

    // First row on a convertible block is "Turn into": Right/Enter opens the Convert submenu.
    cx.simulate_keystrokes("right");
    assert!(f.ws.read_with(cx, |w, _| {
        w.overlays.block_menu_page == BlockMenuPage::Convert && w.overlays.block_menu_selected == 1
    }));

    // Left returns to Actions.
    cx.simulate_keystrokes("left");
    assert!(f.ws.read_with(cx, |w, _| {
        w.overlays.block_menu_page == BlockMenuPage::Actions && w.overlays.block_menu_selected == 0
    }));

    // Enter opens Convert (selected = 1 = Paragraph), Down moves to Heading 1, Enter converts
    // without also inserting a newline into the editor.
    cx.simulate_keystrokes("enter down enter");
    cx.run_until_parked();
    assert!(f.ws.read_with(cx, |w, _| w.overlays.block_menu.is_none()));
    let text = editor.read_with(cx, |e, _| e.doc().text().to_owned());
    assert_eq!(text, "# First paragraph\n\nSecond paragraph\n");
}

#[test]
fn top_bar_left_pad_clears_macos_traffic_lights() {
    // macOS windowed: sidebar and minimal peek sit at x = 0 and reserve space for traffic lights.
    assert_eq!(
        top_bar_left_pad(true, false, 0.0),
        MACOS_TRAFFIC_LIGHTS_WIDTH
    );
    // Note header in normal mode starts after the sidebar, already clear of the traffic lights.
    assert_eq!(top_bar_left_pad(true, false, SIDEBAR_WIDTH), HEADER_PAD_X);
    // During minimal transition, pad keeps the header content at MACOS_TRAFFIC_LIGHTS_WIDTH.
    assert_eq!(
        top_bar_left_pad(true, false, 40.0),
        MACOS_TRAFFIC_LIGHTS_WIDTH - 40.0
    );
    // macOS native fullscreen hides the traffic lights.
    assert_eq!(top_bar_left_pad(true, true, 0.0), HEADER_PAD_X);
    // Windows and Linux put window buttons on the right.
    assert_eq!(top_bar_left_pad(false, false, 0.0), HEADER_PAD_X);
}

#[gpui::test]
fn folder_toggle_animates_smoothly_and_reverses_mid_flight(cx: &mut TestAppContext) {
    let (f, cx) = open_vault(&[("Work/a.md", b"a"), ("Work/b.md", b"b")], cx);
    let work = f.dir.path().join("Work");
    f.ws.update(cx, |w, cx| {
        assert!(!w.sidebar.expanded.contains(&work));
        assert!(w.sidebar.folder_anims.is_empty());

        // Expand starts an animation from 0 -> 1.
        w.toggle_folder(&work, cx);
        assert!(w.sidebar.expanded.contains(&work));
        assert!(w.sidebar.folder_anims.contains_key(&work));
        assert!(w.sidebar.advance_animations(0.09));
        let mid = w.sidebar.folder_anims[&work].eased();
        assert!(mid > 0.0 && mid < 1.0, "mid={mid}");

        // Collapsing mid-flight reverses smoothly from current progress.
        w.toggle_folder(&work, cx);
        assert!(!w.sidebar.expanded.contains(&work));
        assert!(w.sidebar.advance_animations(0.05));
        let reversed = w.sidebar.folder_anims[&work].eased();
        assert!(
            reversed < mid,
            "reversed={reversed} should be less than mid={mid}"
        );

        // Settling removes the completed animation entry.
        assert!(!w.sidebar.advance_animations(0.5));
        assert!(w.sidebar.folder_anims.is_empty());
    });
}

#[gpui::test]
fn sidebar_notes_support_ctrl_and_shift_multiselect_and_multi_drag_move(cx: &mut TestAppContext) {
    let (f, cx) = open_vault(
        &[
            ("a.md", b"[C](c.md)"),
            ("b.md", b"B"),
            ("c.md", b"C"),
            ("d.md", b"D"),
            ("dest/existing.md", b"E"),
        ],
        cx,
    );
    open_note(&f, "a.md", cx);

    let ctrl_mod = gpui::Modifiers {
        control: true,
        ..Default::default()
    };
    let shift_mod = gpui::Modifiers {
        shift: true,
        ..Default::default()
    };
    let ctrl_shift = gpui::Modifiers {
        control: true,
        shift: true,
        ..Default::default()
    };

    // Ctrl+click on c.md selects both currently open a.md and c.md without navigating away.
    f.ws.update(cx, |w, cx| {
        w.click_tree_note(note(&f, "c.md"), ctrl_mod, cx);
        assert_eq!(w.session.selected(), Some(&note(&f, "a.md")));
        assert_eq!(
            w.sidebar.selected_notes,
            HashSet::from([note(&f, "a.md").path, note(&f, "c.md").path])
        );

        // Ctrl+click again on c.md toggles it back off.
        w.click_tree_note(note(&f, "c.md"), ctrl_mod, cx);
        assert_eq!(
            w.sidebar.selected_notes,
            HashSet::from([note(&f, "a.md").path])
        );

        // Plain click selects b.md as anchor and clears multi-select.
        w.click_tree_note(note(&f, "b.md"), gpui::Modifiers::default(), cx);
        assert!(w.sidebar.selected_notes.is_empty());
    });
    cx.run_until_parked();

    // Shift+click on d.md selects b.md, c.md, d.md (in visible display order).
    f.ws.update(cx, |w, cx| {
        w.click_tree_note(note(&f, "d.md"), shift_mod, cx);
        let selected: Vec<String> = w
            .selected_tree_notes()
            .into_iter()
            .map(|n| n.title)
            .collect();
        assert_eq!(selected, vec!["b", "c", "d"]);

        // Ctrl+Shift+click on a.md keeps the range and adds a.md..=b.md.
        w.click_tree_note(note(&f, "a.md"), ctrl_shift, cx);
        assert_eq!(w.sidebar.selected_notes.len(), 4);
    });

    // Drag-move selected notes [a.md, c.md] into dest/ in one batch.
    let dest = f.dir.path().join("dest");
    let dragged = DraggedTreeItem::Notes(vec![note(&f, "a.md"), note(&f, "c.md")]);
    assert!(dragged.can_move_to(&dest));
    f.ws.update(cx, |w, cx| {
        w.sidebar.selected_notes = HashSet::from([note(&f, "a.md").path, note(&f, "c.md").path]);
        w.perform_move_tree_item(dragged, dest.clone(), cx);
    });
    cx.run_until_parked();

    assert!(dest.join("a.md").exists());
    assert!(dest.join("c.md").exists());
    assert!(!f.dir.path().join("a.md").exists());
    assert!(!f.dir.path().join("c.md").exists());
    // Link `[C](c.md)` stays valid because both moved into dest/.
    assert_eq!(fs::read_to_string(dest.join("a.md")).unwrap(), "[C](c.md)");
    // Multi-selection follows the moved paths.
    f.ws.read_with(cx, |w, _| {
        assert_eq!(
            w.sidebar.selected_notes,
            HashSet::from([dest.join("a.md"), dest.join("c.md")])
        );
    });

    // Batch-trashing multiple selected notes removes them all cleanly.
    f.ws.update(cx, |w, cx| {
        let notes = w.selected_tree_notes();
        assert_eq!(notes.len(), 2);
        w.overlays.delete_notes = Some(notes);
        w.commit_delete_notes(cx);
    });
    cx.run_until_parked();
    assert!(!dest.join("a.md").exists());
    assert!(!dest.join("c.md").exists());
    f.ws.read_with(cx, |w, _| {
        assert!(w.sidebar.selected_notes.is_empty());
    });
}

#[gpui::test]
fn expand_all_and_collapse_all_folders_animate_and_respect_search_mode(cx: &mut TestAppContext) {
    let (f, cx) = open_vault(&[("Work/Deep/a.md", b"a"), ("Personal/b.md", b"b")], cx);
    let work = f.dir.path().join("Work");
    let deep = work.join("Deep");
    let personal = f.dir.path().join("Personal");

    f.ws.update(cx, |w, cx| {
        // Initial state keeps all folders collapsed until a note is restored or expanded.
        assert!(w.sidebar.expanded.is_empty());

        // Expand all opens every folder (including nested ones) and schedules animations.
        w.expand_all_folders(cx);
        assert_eq!(
            w.sidebar.expanded,
            HashSet::from([work.clone(), deep.clone(), personal.clone()])
        );
        assert_eq!(w.sidebar.folder_anims.len(), 3);
        assert!(!w.sidebar.advance_animations(0.5));
        assert!(w.sidebar.folder_anims.is_empty());

        // Collapse all closes every folder and animates them smoothly.
        w.collapse_all_folders(cx);
        assert!(w.sidebar.expanded.is_empty());
        assert_eq!(w.sidebar.folder_anims.len(), 3);
        assert!(w.sidebar.advance_animations(0.09));
        assert!(!w.sidebar.advance_animations(0.5));
        assert!(w.sidebar.folder_anims.is_empty());

        // In search mode, collapse-all and expand-all only touch `search_collapsed`.
        w.sidebar.query = "a".into();
        w.collapse_all_folders(cx);
        assert!(w.sidebar.expanded.is_empty());
        assert!(w.sidebar.search_collapsed.contains(&work));
        assert!(w.sidebar.search_collapsed.contains(&deep));
        w.expand_all_folders(cx);
        assert!(w.sidebar.search_collapsed.is_empty());
    });
}

#[gpui::test]
fn folder_view_opens_scans_toggles_scope_and_persists_preferences(cx: &mut TestAppContext) {
    let (f, cx) = open_vault(
        &[
            ("Work/README.md", b"# Work Hub\nOverview summary line.\n"),
            ("Work/Deep/Spec.md", b"Design notes #rust #work/spec\n"),
            ("Root.md", b"Top level note"),
        ],
        cx,
    );
    let root = f.dir.path().to_path_buf();
    let work = root.join("Work");

    // Open Work folder overview page.
    f.ws.update(cx, |w, cx| w.select_folder(work.clone(), cx));
    cx.run_until_parked();

    let view = f.ws.read_with(cx, |w, _| {
        assert!(w.session.is_folder());
        assert_eq!(w.session.folder_path(), Some(work.as_path()));
        w.session.folder_view().cloned().unwrap()
    });

    view.read_with(cx, |v, _| {
        let snap = v.snapshot();
        assert!(snap.loaded_meta);
        assert_eq!(snap.breadcrumbs.len(), 2);
        assert_eq!(snap.subfolders.len(), 1);
        assert_eq!(snap.notes.len(), 1);
        assert_eq!(snap.readme.as_ref().unwrap().note.title, "README");
        assert!(snap.readme.as_ref().unwrap().preview.contains("Overview"));
        assert_eq!(v.layout(), diana_core::folder_view::FolderLayout::Grid);
        assert_eq!(v.sort(), diana_core::folder_view::FolderSort::NameAsc);
    });

    // Toggle recursive scope -> includes Deep/Spec.md and aggregates its tags.
    view.update(cx, |v, cx| v.toggle_scope(cx));
    cx.run_until_parked();
    view.read_with(cx, |v, _| {
        let snap = v.snapshot();
        assert_eq!(snap.scope, diana_core::folder_view::FolderScope::Recursive);
        assert_eq!(snap.notes.len(), 2);
        assert!(snap.tags.iter().any(|t| t.tag == "rust"));
    });

    // Changing layout and sort updates workspace preferences.
    view.update(cx, |v, cx| {
        v.set_layout(diana_core::folder_view::FolderLayout::List, cx);
        v.set_sort(diana_core::folder_view::FolderSort::ModifiedDesc, cx);
    });
    cx.run_until_parked();
    f.ws.read_with(cx, |w, _| {
        assert_eq!(w.folder_layout, diana_core::folder_view::FolderLayout::List);
        assert_eq!(
            w.folder_sort,
            diana_core::folder_view::FolderSort::ModifiedDesc
        );
    });

    // Opening the vault root reuses the same FolderView with persisted layout & sort.
    f.ws.update(cx, |w, cx| w.select_folder(root.clone(), cx));
    cx.run_until_parked();
    f.ws.read_with(cx, |w, cx| {
        let root_view = w.session.folder_view().unwrap().read(cx);
        assert!(root_view.is_root());
        assert_eq!(
            root_view.layout(),
            diana_core::folder_view::FolderLayout::List
        );
        assert_eq!(
            root_view.sort(),
            diana_core::folder_view::FolderSort::ModifiedDesc
        );
    });
}

#[gpui::test]
fn folder_view_flushes_dirty_note_and_follows_rename_and_delete(cx: &mut TestAppContext) {
    let (f, cx) = open_vault(&[("Work/a.md", b"initial")], cx);
    let root = f.dir.path().to_path_buf();
    let work = root.join("Work");
    let note = Note {
        path: work.join("a.md"),
        title: "a".into(),
    };

    // Open note and edit without saving yet.
    f.ws.update(cx, |w, cx| w.select_note(note.clone(), cx));
    cx.run_until_parked();
    let editor =
        f.ws.read_with(cx, |w, _| w.session.editor().cloned().unwrap());
    editor.update(cx, |e, cx| e.insert_text(" edited", cx));
    assert!(editor.read_with(cx, |e, _| e.doc().is_modified()));

    // Switching to Folder View flushes the dirty note first, then opens the folder page.
    f.ws.update(cx, |w, cx| w.select_folder(work.clone(), cx));
    cx.run_until_parked();
    assert_eq!(
        fs::read_to_string(work.join("a.md")).unwrap(),
        " editedinitial"
    );
    assert_eq!(
        f.ws.read_with(cx, |w, _| w.session.folder_path().map(Path::to_path_buf)),
        Some(work.clone())
    );

    // Renaming the open folder relocates Folder View in place.
    f.ws.update(cx, |w, cx| {
        w.perform_rename_folder(work.clone(), "Projects".into(), cx)
    });
    cx.run_until_parked();
    let projects = root.join("Projects");
    assert_eq!(
        f.ws.read_with(cx, |w, _| w.session.folder_path().map(Path::to_path_buf)),
        Some(projects.clone())
    );

    // Trashing the open folder falls back safely to the surviving vault root.
    f.ws.update(cx, |w, cx| {
        w.overlays.delete_folder = Some(projects.clone());
        w.commit_delete_folder(cx);
    });
    cx.run_until_parked();
    assert_eq!(
        f.ws.read_with(cx, |w, _| w.session.folder_path().map(Path::to_path_buf)),
        Some(root)
    );
}
