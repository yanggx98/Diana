use super::*;

#[gpui::test]
fn repeated_vault_switches_never_discard_a_conflicted_edit(cx: &mut TestAppContext) {
    let (f, cx) = open_vault(&[("a.md", b"A")], cx);
    open_note(&f, "a.md", cx);
    type_text(&f, "X", cx);
    cx.run_until_parked();
    fs::write(note(&f, "a.md").path, b"external").unwrap();
    let other = tempfile::tempdir().unwrap();
    assert!(
        !f.ws
            .update(cx, |w, cx| w.switch_vault(other.path().into(), cx))
    );
    assert!(
        !f.ws
            .update(cx, |w, cx| w.switch_vault(other.path().into(), cx))
    );
    assert!(!f.ws.update(cx, |w, cx| w.can_close(cx)));
    assert!(
        !f.ws
            .update(cx, |w, cx| w.switch_vault(other.path().into(), cx))
    );
    assert_eq!(fs::read(note(&f, "a.md").path).unwrap(), b"external");
    f.ws.read_with(cx, |w, cx| {
        assert_eq!(w.session.editor().unwrap().read(cx).doc().text(), "XA")
    });
    assert!(f.ws.update(cx, |w, cx| w.can_close(cx)));
}

#[gpui::test]
fn failed_vault_switch_keeps_the_new_disk_hash(cx: &mut TestAppContext) {
    let (f, cx) = open_vault(&[("a.md", b"A")], cx);
    open_note(&f, "a.md", cx);
    type_text(&f, "X", cx);
    cx.run_until_parked();
    assert!(
        !f.ws
            .update(cx, |w, cx| w.switch_vault(f.dir.path().join("missing"), cx))
    );
    assert_eq!(fs::read(note(&f, "a.md").path).unwrap(), b"XA");
    f.ws.update(cx, |w, cx| w.flush_save(cx));
    cx.run_until_parked();
    assert_eq!(save_state(&f, cx), SaveState::Saved);
}

#[gpui::test]
fn renaming_another_note_preserves_autosave(cx: &mut TestAppContext) {
    let (f, cx) = open_vault(&[("a.md", b"A"), ("b.md", b"B")], cx);
    open_note(&f, "a.md", cx);
    type_text(&f, "X", cx);
    cx.run_until_parked();
    assert!(f.ws.read_with(cx, |w, _| w.session.save_timer.is_some()));
    f.ws.update(cx, |w, cx| {
        w.perform_rename(note(&f, "b.md"), "c".into(), cx)
    });
    cx.run_until_parked();
    cx.executor().advance_clock(Duration::from_secs(2));
    cx.run_until_parked();
    assert!(f.dir.path().join("c.md").exists());
    assert_eq!(fs::read(note(&f, "a.md").path).unwrap(), b"XA");
}

#[gpui::test]
fn renaming_keeps_edits_made_while_the_disk_operation_runs(cx: &mut TestAppContext) {
    let (f, cx) = open_vault(&[("a.md", b"A")], cx);
    open_note(&f, "a.md", cx);
    f.ws.update(cx, |w, cx| {
        w.perform_rename(note(&f, "a.md"), "c".into(), cx)
    });
    type_text(&f, "X", cx);
    cx.run_until_parked();
    assert_eq!(fs::read(f.dir.path().join("c.md")).unwrap(), b"XA");
    assert_eq!(
        f.ws.read_with(cx, |w, cx| w
            .session
            .editor()
            .unwrap()
            .read(cx)
            .doc()
            .text()
            .to_owned()),
        "XA"
    );
}

#[gpui::test]
fn failed_rename_resumes_pending_edits_at_the_old_path(cx: &mut TestAppContext) {
    let (f, cx) = open_vault(&[("a.md", b"A"), ("b.md", b"B")], cx);
    open_note(&f, "a.md", cx);
    type_text(&f, "X", cx);
    f.ws.update(cx, |w, cx| {
        w.perform_rename(note(&f, "a.md"), "b".into(), cx)
    });
    type_text(&f, "Y", cx);
    cx.run_until_parked();
    assert_eq!(fs::read(note(&f, "a.md").path).unwrap(), b"XYA");
    assert_eq!(fs::read(note(&f, "b.md").path).unwrap(), b"B");
    assert_eq!(save_state(&f, cx), SaveState::Saved);
}

#[gpui::test]
fn move_rewrites_live_links_and_saves_before_queued_navigation(cx: &mut TestAppContext) {
    let (f, cx) = open_vault(
        &[("a.md", b"[B](b.md)"), ("b.md", b"B"), ("sub/c.md", b"C")],
        cx,
    );
    open_note(&f, "a.md", cx);
    f.ws.update(cx, |w, cx| {
        w.perform_move_tree_item(
            DraggedTreeItem::Note(note(&f, "a.md")),
            f.dir.path().join("sub"),
            cx,
        )
    });
    type_text(&f, "X", cx);
    f.ws.update(cx, |w, cx| {
        w.flush_save(cx);
        assert!(!w.can_close(cx));
        assert!(!w.switch_vault(f.dir.path().into(), cx));
        w.select_note(note(&f, "b.md"), cx);
        w.select_note(note(&f, "sub/c.md"), cx);
    });
    cx.run_until_parked();
    assert_eq!(
        fs::read_to_string(f.dir.path().join("sub/a.md")).unwrap(),
        "X[B](../b.md)"
    );
    assert!(!f.dir.path().join("a.md").exists());
    f.ws.read_with(cx, |w, _| {
        assert_eq!(w.session.note(), Some(&note(&f, "sub/c.md")))
    });
}

#[gpui::test]
fn folder_rename_keeps_the_editor_and_its_new_input(cx: &mut TestAppContext) {
    let (f, cx) = open_vault(&[("old/a.md", b"A")], cx);
    open_note(&f, "old/a.md", cx);
    let editor =
        f.ws.read_with(cx, |w, _| w.session.editor().cloned().unwrap());
    f.ws.update(cx, |w, cx| {
        w.perform_rename_folder(f.dir.path().join("old"), "new".into(), cx)
    });
    type_text(&f, "X", cx);
    cx.run_until_parked();
    f.ws.read_with(cx, |w, _| assert_eq!(w.session.editor(), Some(&editor)));
    assert_eq!(fs::read(f.dir.path().join("new/a.md")).unwrap(), b"XA");
}

#[gpui::test]
fn moving_and_trashing_other_notes_do_not_cancel_autosave(cx: &mut TestAppContext) {
    let (f, cx) = open_vault(&[("a.md", b"A"), ("b.md", b"B"), ("sub/c.md", b"C")], cx);
    open_note(&f, "a.md", cx);
    type_text(&f, "X", cx);
    cx.run_until_parked();
    f.ws.update(cx, |w, cx| {
        w.perform_move_tree_item(
            DraggedTreeItem::Note(note(&f, "b.md")),
            f.dir.path().join("sub"),
            cx,
        );
    });
    cx.run_until_parked();
    assert!(f.dir.path().join("sub/b.md").exists());
    assert!(f.ws.read_with(cx, |w, _| w.session.save_timer.is_some()));
    f.ws.update(cx, |w, cx| {
        w.overlays.delete = Some(note(&f, "sub/c.md"));
        w.commit_delete(cx);
    });
    cx.run_until_parked();
    assert!(!f.dir.path().join("sub/c.md").exists());
    cx.executor()
        .advance_clock(AUTOSAVE_DELAY + Duration::from_millis(50));
    cx.run_until_parked();
    assert_eq!(fs::read(note(&f, "a.md").path).unwrap(), b"XA");
}

#[gpui::test]
fn edits_during_trash_stay_available_without_recreating_the_file(cx: &mut TestAppContext) {
    let (f, cx) = open_vault(&[("a.md", b"A")], cx);
    open_note(&f, "a.md", cx);
    f.ws.update(cx, |w, cx| {
        w.overlays.delete = Some(note(&f, "a.md"));
        w.commit_delete(cx);
    });
    type_text(&f, "X", cx);
    cx.run_until_parked();
    cx.executor().advance_clock(Duration::from_secs(2));
    cx.run_until_parked();
    assert!(!f.dir.path().join("a.md").exists());
    assert_eq!(save_state(&f, cx), SaveState::Conflict);
    f.ws.read_with(cx, |w, cx| {
        assert!(matches!(w.overlays.dialog, Some(ConflictDialog::Removed)));
        assert_eq!(w.session.editor().unwrap().read(cx).doc().text(), "XA");
    });
}

fn request_git_read(
    f: &Fixture,
    cx: &mut VisualTestContext,
) -> (Entity<GitPanel>, std::sync::mpsc::Receiver<Vec<u8>>) {
    f.ws.update_in(cx, |w, window, cx| w.toggle_git_panel(window, cx));
    let panel =
        f.ws.read_with(cx, |w, _| w.git_panel.as_ref().unwrap().view.clone());
    let (tx, rx) = std::sync::mpsc::channel();
    panel.update(cx, |p, cx| {
        p.test_after_save(
            move |root| {
                tx.send(fs::read(root.join("a.md")).unwrap()).unwrap();
            },
            cx,
        )
    });
    assert_eq!(save_state(f, cx), SaveState::Saving);
    assert!(rx.try_recv().is_err());
    (panel, rx)
}

#[gpui::test]
fn git_reads_the_saved_file_once(cx: &mut TestAppContext) {
    let (f, cx) = open_vault(&[("a.md", b"A")], cx);
    open_note(&f, "a.md", cx);
    type_text(&f, "X", cx);
    let (panel, rx) = request_git_read(&f, cx);
    cx.run_until_parked();
    f.ws.update(cx, |w, cx| w.resume_git(cx));
    cx.run_until_parked();
    assert_eq!(rx.try_iter().collect::<Vec<_>>(), vec![b"XA".to_vec()]);
    assert_ne!(
        panel.read_with(cx, |p, _| p.status_label()),
        tr("git_syncing")
    );
}

#[gpui::test]
fn git_does_not_start_when_the_file_cannot_be_written(cx: &mut TestAppContext) {
    let (f, cx) = open_vault(&[("a.md", b"A")], cx);
    open_note(&f, "a.md", cx);
    type_text(&f, "X", cx);
    let path = note(&f, "a.md").path;
    fs::rename(&path, f.dir.path().join("backup.md")).unwrap();
    fs::create_dir(path).unwrap();
    let (panel, rx) = request_git_read(&f, cx);
    cx.run_until_parked();
    assert!(matches!(save_state(&f, cx), SaveState::Failed(_)));
    assert_eq!(
        panel.read_with(cx, |p, _| p.status_label()),
        tr("git_failed")
    );
    assert!(matches!(
        rx.try_recv(),
        Err(std::sync::mpsc::TryRecvError::Disconnected)
    ));
}

#[gpui::test]
fn git_unblocks_without_running_after_conflict_or_new_edits(cx: &mut TestAppContext) {
    for conflict in [true, false] {
        let (f, cx) = open_vault(&[("a.md", b"A")], cx);
        open_note(&f, "a.md", cx);
        type_text(&f, "X", cx);
        if conflict {
            fs::write(note(&f, "a.md").path, b"outside").unwrap();
        }
        let (panel, rx) = request_git_read(&f, cx);
        if !conflict {
            type_text(&f, "Y", cx);
        }
        cx.run_until_parked();
        assert_eq!(
            save_state(&f, cx),
            if conflict {
                SaveState::Conflict
            } else {
                SaveState::Dirty
            }
        );
        assert_eq!(
            panel.read_with(cx, |p, _| p.status_label()),
            tr("git_failed")
        );
        assert!(matches!(
            rx.try_recv(),
            Err(std::sync::mpsc::TryRecvError::Disconnected)
        ));
    }
}
