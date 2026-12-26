use std::cell::Cell;

use diana_core::display::CodeLine;
use gpui::{
    ClipboardEntry, ClipboardItem, EntityInputHandler, ExternalPaths, Modifiers, MouseButton,
    TestAppContext, VisualTestContext,
};

use super::*;

fn setup<'a>(
    text: &str,
    cx: &'a mut TestAppContext,
) -> (gpui::Entity<Editor>, &'a mut VisualTestContext) {
    cx.update(init);
    let doc = Document::from_bytes(text.as_bytes()).unwrap();
    let (editor, cx) = cx.add_window_view(|_, cx| Editor::new(doc, cx));
    cx.update(|window, cx| editor.read(cx).focus_handle(cx).focus(window, cx));
    (editor, cx)
}

fn text(editor: &gpui::Entity<Editor>, cx: &VisualTestContext) -> String {
    editor.read_with(cx, |e, _| e.doc().text().to_owned())
}

fn text_of(editor: &gpui::Entity<Editor>, cx: &VisualTestContext) -> String {
    editor.read_with(cx, |e, _| e.doc().text().to_owned())
}

fn redraw(cx: &mut VisualTestContext) {
    cx.update(|window, _| window.refresh());
    cx.run_until_parked();
}

#[gpui::test]
fn live_block_actions_and_handle_click(cx: &mut TestAppContext) {
    let (editor, cx) = setup_live("# First\n\n# Second\n", cx);
    cx.simulate_keystrokes("alt-down");
    assert_eq!(text(&editor, cx), "# Second\n# First\n");
    cx.simulate_keystrokes("alt-up");
    assert_eq!(text(&editor, cx), "# First\n# Second\n");
    editor.update(cx, |e, cx| e.delete_block(1, cx));
    assert_eq!(text(&editor, cx), "# First\n");
    editor.update(cx, |e, _| assert!(e.doc.undo()));
    assert_eq!(text(&editor, cx), "# First\n# Second\n");
    redraw(cx);
    let position = editor.read_with(cx, |e, _| {
        e.last_bounds.unwrap().origin + point(px(-10.0), px(5.0))
    });
    let head = editor.read_with(cx, |e, _| e.doc.selection().head);
    let clicked = Rc::new(Cell::new(false));
    let seen = clicked.clone();
    let _subscription = cx.update(|_, cx| {
        cx.subscribe(&editor, move |_, event, _| {
            if matches!(event, EditorEvent::BlockMenu) {
                seen.set(true);
            }
        })
    });
    cx.simulate_mouse_down(position, MouseButton::Left, gpui::Modifiers::none());
    cx.simulate_mouse_up(position, MouseButton::Left, gpui::Modifiers::none());
    assert!(clicked.get());
    assert_eq!(
        editor.update(cx, |e, _| e.take_block_menu()),
        Some((0, position))
    );
    assert_eq!(editor.read_with(cx, |e, _| e.doc.selection().head), head);
}

#[gpui::test]
fn double_ctrl_toggles_block_menu_and_ignores_chords(cx: &mut TestAppContext) {
    // State machine unit checks: solo double-tap triggers; chords, holds, and timeouts do not.
    let t0 = Instant::now();
    let ctrl = Modifiers::control();
    let none = Modifiers::none();
    let mut tap = CtrlDoubleTap::default();
    assert!(!tap.on_modifiers(ctrl, t0));
    assert!(!tap.on_modifiers(none, t0 + Duration::from_millis(60)));
    assert!(!tap.on_modifiers(ctrl, t0 + Duration::from_millis(140)));
    assert!(tap.on_modifiers(none, t0 + Duration::from_millis(200)));

    // Ctrl+C chord taints the press and never triggers double-Ctrl.
    let mut chord = CtrlDoubleTap::default();
    assert!(!chord.on_modifiers(ctrl, t0));
    chord.cancel(true);
    assert!(!chord.on_modifiers(none, t0 + Duration::from_millis(60)));
    assert!(!chord.on_modifiers(ctrl, t0 + Duration::from_millis(140)));
    assert!(!chord.on_modifiers(none, t0 + Duration::from_millis(200)));

    // Too slow between taps does not trigger.
    let mut slow = CtrlDoubleTap::default();
    assert!(!slow.on_modifiers(ctrl, t0));
    assert!(!slow.on_modifiers(none, t0 + Duration::from_millis(50)));
    assert!(!slow.on_modifiers(ctrl, t0 + Duration::from_millis(500)));
    assert!(!slow.on_modifiers(none, t0 + Duration::from_millis(560)));

    // End-to-end Editor test: double-tap Ctrl selects the block under the caret and toggles off.
    let (editor, cx) = setup_live("# First\n\nSecond paragraph\n", cx);
    cx.simulate_keystrokes("down down");
    redraw(cx);
    let events = Rc::new(Cell::new(0usize));
    let seen = events.clone();
    let _subscription = cx.update(|_, cx| {
        cx.subscribe(&editor, move |_, event, _| {
            if matches!(event, EditorEvent::BlockMenu) {
                seen.set(seen.get() + 1);
            }
        })
    });
    cx.simulate_modifiers_change(ctrl);
    cx.simulate_modifiers_change(none);
    cx.simulate_modifiers_change(ctrl);
    cx.simulate_modifiers_change(none);
    assert_eq!(events.get(), 1);
    let opened = editor.update(cx, |e, _| e.take_block_menu());
    assert_eq!(opened.map(|(index, _)| index), Some(1));

    editor.update(cx, |e, cx| e.set_highlighted_block(Some(1), cx));
    cx.simulate_modifiers_change(ctrl);
    cx.simulate_modifiers_change(none);
    cx.simulate_modifiers_change(ctrl);
    cx.simulate_modifiers_change(none);
    assert_eq!(events.get(), 2);
    assert_eq!(editor.update(cx, |e, _| e.take_block_menu()), None);
}

#[gpui::test]
fn block_drag_commits_once_and_escape_and_reload_cancel(cx: &mut TestAppContext) {
    let original = "# First\n\n# Second\n\n# Third\n";
    let (editor, cx) = setup_live(original, cx);
    let (start, end) = editor.read_with(cx, |e, _| {
        let bounds = e.last_bounds.unwrap();
        let layout = e.layout.as_ref().unwrap();
        (
            bounds.origin + point(px(-10.0), px(5.0)),
            bounds.origin + point(px(30.0), layout.total_height),
        )
    });
    let settled = || Instant::now() + Duration::from_secs(1);
    editor.update(cx, |e, cx| {
        e.block_drag = Some(BlockDrag {
            source: Handle::Block(0),
            slot: 0,
            target: None,
            start,
            grab: Point::default(),
            active: false,
        });
        e.update_block_slot(end, cx);
        assert_eq!(
            e.block_drag.unwrap().target,
            Some(block_edit::DropTarget::TopLevel { before: 3 })
        );
    });
    cx.simulate_keystrokes("escape");
    editor.read_with(cx, |e, _| {
        assert!(e.block_drag.is_none());
        assert_eq!(e.drag_motion.offset(1, settled()), Pixels::ZERO);
    });
    editor.update(cx, |e, cx| {
        e.block_drag = Some(BlockDrag {
            source: Handle::Block(0),
            slot: 3,
            target: None,
            start,
            grab: Point::default(),
            active: true,
        });
        e.update_block_slot(end, cx);
        assert_eq!(
            e.block_drag.unwrap().target,
            Some(block_edit::DropTarget::TopLevel { before: 3 })
        );
        e.set_document(Document::from_bytes(original.as_bytes()).unwrap(), cx);
        assert!(e.block_drag.is_none());
        assert_eq!(e.drag_motion.offset(1, settled()), Pixels::ZERO);
    });
    redraw(cx);
    editor.update(cx, |e, cx| {
        e.block_drag = Some(BlockDrag {
            source: Handle::Block(0),
            slot: 0,
            target: None,
            start,
            grab: Point::default(),
            active: false,
        });
        e.update_block_slot(end, cx);
        assert_eq!(
            e.block_drag.unwrap().target,
            Some(block_edit::DropTarget::TopLevel { before: 3 })
        );
        e.finish_block_drag(end, cx);
        assert!(e.block_drag.is_none());
        assert_eq!(e.drag_motion.offset(1, settled()), Pixels::ZERO);
    });
    assert_eq!(text(&editor, cx), "# Second\n\n# Third\n# First\n");
    cx.dispatch_action(Undo);
    assert_eq!(text(&editor, cx), original);
}

#[gpui::test]
fn list_paragraph_has_its_own_handle_and_can_be_dragged_out(cx: &mut TestAppContext) {
    let original = "- B\n\n  A\n- C\n\n# D\n";
    let (editor, cx) = setup_live(original, cx);
    settle(cx);
    editor.update(cx, |e, cx| {
        let layout = e.layout.as_ref().unwrap();
        let (top, bottom) = layout.handle_band(&layout.block_boxes[1]);
        let pos = e.last_bounds.unwrap().origin + point(px(-10.), (top + bottom) * 0.5);
        assert!(matches!(
            e.handle_under_pointer(pos),
            Some(Handle::Block(1))
        ));
        e.move_block_to(1, block_edit::DropTarget::TopLevel { before: 4 }, cx);
    });
    assert_eq!(text(&editor, cx), "- B\n- C\n\n# D\nA\n");
    cx.dispatch_action(Undo);
    assert_eq!(text(&editor, cx), original);
}

#[gpui::test]
fn copy_block_puts_the_blocks_markdown_on_the_clipboard(cx: &mut TestAppContext) {
    let (editor, cx) = setup_live("# Title\n\nfirst line\nsecond line\n\n- a\n- b\n", cx);
    settle(cx);
    assert!(editor.update(cx, |e, cx| e.copy_block(1, cx)));
    assert_eq!(
        cx.read_from_clipboard().and_then(|c| c.text()).as_deref(),
        Some("first line\nsecond line")
    );
    assert!(editor.update(cx, |e, cx| e.copy_block(2, cx)));
    assert_eq!(
        cx.read_from_clipboard().and_then(|c| c.text()).as_deref(),
        Some("- a")
    );
    assert!(editor.update(cx, |e, cx| e.copy_block(3, cx)));
    assert_eq!(
        cx.read_from_clipboard().and_then(|c| c.text()).as_deref(),
        Some("- b")
    );
    assert!(!editor.update(cx, |e, cx| e.copy_block(9, cx)));
    // the note itself is untouched
    assert!(editor.read_with(cx, |e, _| !e.doc.is_modified()));
}

fn setup_live<'a>(
    text: &str,
    cx: &'a mut TestAppContext,
) -> (gpui::Entity<Editor>, &'a mut VisualTestContext) {
    let (editor, cx) = setup(text, cx);
    editor.update(cx, |e, cx| e.set_live(true, cx));
    redraw(cx);
    (editor, cx)
}

#[gpui::test]
fn conflict_review_preserves_source_and_undo(cx: &mut TestAppContext) {
    use diana_core::conflict::{Choice, Operation};
    let raw = "before\n<<<<<<< HEAD\nupstream\n=======\nlocal\n>>>>>>> commit\nafter";
    let (editor, cx) = setup_live(raw, cx);
    editor.update(cx, |e, cx| {
        e.set_conflict_operation(Some(Operation::Rebase), cx)
    });
    redraw(cx);
    editor.update(cx, |e, cx| {
        e.set_live(false, cx);
        e.resolve_section(0, e.version(), Choice::Local, cx);
        assert_eq!(e.doc.text(), raw);
        e.set_live(true, cx);
        e.resolve_section(0, e.version(), Choice::Both, cx);
    });
    assert_eq!(text(&editor, cx), "before\nlocal\nupstream\nafter");
    cx.dispatch_action(Undo);
    assert_eq!(text(&editor, cx), raw);
}

/// What each line shows: its display text, or the source line when it is plain.
fn shown(editor: &gpui::Entity<Editor>, cx: &VisualTestContext) -> Vec<String> {
    editor.read_with(cx, |e, _| {
        let text = e.doc().text();
        let layout = e.layout.as_ref().unwrap();
        layout
            .lines
            .iter()
            .map(|l| {
                l.display.as_ref().map_or_else(
                    || text[l.start..l.start + l.len].to_owned(),
                    |d| d.text.clone(),
                )
            })
            .collect()
    })
}

fn caret_to(editor: &gpui::Entity<Editor>, at: usize, cx: &mut VisualTestContext) {
    editor.update(cx, |e, cx| {
        e.doc_mut().set_selection(Selection::caret(at));
        e.moved(cx);
    });
    redraw(cx);
}

fn selection_of(editor: &gpui::Entity<Editor>, cx: &VisualTestContext) -> Selection {
    editor.read_with(cx, |e, _| e.doc.selection())
}

#[gpui::test]
fn mermaid_preview_stays_rendered_on_focus_and_switches_modes(cx: &mut TestAppContext) {
    let original = "Before\n\n```mermaid\nflowchart LR\nA --> B\n```\n\nAfter";
    let (editor, cx) = setup_live(original, cx);
    settle(cx);
    redraw(cx);
    let (target, block_start) = editor.read_with(cx, |editor, _| {
        let layout = editor.layout.as_ref().unwrap();
        let line = &layout.lines[2];
        assert!(line.image.is_some());
        assert_eq!(layout.lines[3].height, Pixels::ZERO);
        assert_eq!(layout.lines[5].height, Pixels::ZERO);
        (
            layout.index_for_position(point(line.x + px(10.0), line.y + px(10.0))),
            line.start,
        )
    });
    // Focusing/placing caret on the diagram selects it as a whole (ring, no caret) instead of
    // jumping to source.
    caret_to(&editor, target, cx);
    editor.read_with(cx, |editor, _| {
        let layout = editor.layout.as_ref().unwrap();
        assert!(layout.lines[2].image.is_some());
        assert_eq!(layout.picture_line_index(target), Some(2));
        assert!(!editor.doc.is_modified());
    });
    // Right steps cleanly past the whole rendered diagram block onto the next line.
    cx.dispatch_action(Right);
    assert_eq!(
        selection_of(&editor, cx).head,
        original.find("\n\nAfter").unwrap() + 1
    );
    caret_to(&editor, target, cx);
    // Switching to Source reveals editable lines with no preview image and normal caret.
    editor.update(cx, |e, cx| {
        e.set_diagram_view(block_start, DiagramView::Source, cx)
    });
    redraw(cx);
    editor.read_with(cx, |editor, _| {
        assert_eq!(
            editor.layout.as_ref().unwrap().picture_line_index(target),
            None
        );
    });
    redraw(cx);
    assert_eq!(shown(&editor, cx)[3], "flowchart LR");
    editor.read_with(cx, |editor, _| {
        let layout = editor.layout.as_ref().unwrap();
        assert!(layout.lines[2].image.is_none());
        assert!(layout.lines[5].diagram_preview.is_none());
    });
    // Switching to Both shows editable source and the rendered preview beneath the closing line.
    editor.update(cx, |e, cx| {
        e.set_diagram_view(block_start, DiagramView::Both, cx)
    });
    redraw(cx);
    assert_eq!(shown(&editor, cx)[3], "flowchart LR");
    editor.read_with(cx, |editor, _| {
        let layout = editor.layout.as_ref().unwrap();
        assert!(layout.lines[2].image.is_none());
        assert!(layout.lines[5].diagram_preview.is_some());
    });
    // Switching back to Rendered hides source lines again.
    editor.update(cx, |e, cx| {
        e.set_diagram_view(block_start, DiagramView::Rendered, cx)
    });
    redraw(cx);
    editor.read_with(cx, |editor, _| {
        let layout = editor.layout.as_ref().unwrap();
        assert!(layout.lines[2].image.is_some());
        assert_eq!(layout.lines[3].height, Pixels::ZERO);
    });
    caret_to(&editor, 0, cx);
    editor.update(cx, |editor, cx| editor.set_live(false, cx));
    redraw(cx);
    assert_eq!(shown(&editor, cx)[2], "```mermaid");
    assert_eq!(text(&editor, cx), original);
}

#[gpui::test]
fn plantuml_preview_stays_rendered_on_focus_and_enlarges(cx: &mut TestAppContext) {
    let original = "Before\n\n```plantuml\nAlice -> Bob: Hi\n```\n\nAfter";
    let (editor, cx) = setup_live(original, cx);
    settle(cx);
    redraw(cx);
    let (target, block_start, inside) = editor.read_with(cx, |editor, _| {
        let layout = editor.layout.as_ref().unwrap();
        let line = &layout.lines[2];
        assert!(line.image.is_some());
        assert_eq!(layout.lines[3].height, Pixels::ZERO);
        assert_eq!(layout.lines[4].height, Pixels::ZERO);
        let inside = point(
            line.x + px(image::INSET) + px(10.0),
            line.y + line.pad_top + px(10.0),
        );
        (
            layout.index_for_position(point(line.x + px(10.0), line.y + px(10.0))),
            line.start,
            inside,
        )
    });
    assert!(editor.update(cx, |e, cx| e.enlarge_picture_at_local(inside, cx)));
    let enlarged = editor.update(cx, |e, _| e.take_enlarged()).unwrap();
    assert!(enlarged.surface);
    caret_to(&editor, target, cx);
    editor.read_with(cx, |editor, _| {
        assert!(editor.layout.as_ref().unwrap().lines[2].image.is_some());
        assert!(!editor.doc.is_modified());
    });
    editor.update(cx, |e, cx| {
        e.set_diagram_view(block_start, DiagramView::Source, cx)
    });
    redraw(cx);
    assert_eq!(shown(&editor, cx)[3], "Alice -> Bob: Hi");
    editor.read_with(cx, |editor, _| {
        assert!(editor.layout.as_ref().unwrap().lines[2].image.is_none());
        assert!(!editor.doc.is_modified());
    });
    caret_to(&editor, 0, cx);
    editor.update(cx, |editor, cx| editor.set_live(false, cx));
    redraw(cx);
    assert_eq!(shown(&editor, cx)[2], "```plantuml");
    assert_eq!(text(&editor, cx), original);
}

#[gpui::test]
fn live_hides_front_matter_source_and_protects_it_from_editing(cx: &mut TestAppContext) {
    let original = "---\ntags: test\nauthor: pulis\n---\nHello";
    let body_start = "---\ntags: test\nauthor: pulis\n---\n".len();
    let (editor, cx) = setup_live(original, cx);
    editor.read_with(cx, |editor, _| {
        let layout = editor.layout.as_ref().unwrap();
        assert!(layout.lines[0].front_matter_hidden);
        assert!(layout.lines[3].front_matter_hidden);
        assert!(!layout.lines[4].front_matter_hidden);
        assert_eq!(layout.lines[0].height, Pixels::ZERO);
        assert_eq!(layout.lines[3].height, Pixels::ZERO);
        assert_eq!(layout.lines[4].y, Pixels::ZERO);
        assert_eq!(editor.doc.selection().head, body_start);
        assert_eq!(
            layout.index_for_position(point(px(0.0), px(0.0))),
            body_start
        );
    });
    cx.dispatch_action(Left);
    cx.dispatch_action(Up);
    cx.dispatch_action(Backspace);
    cx.run_until_parked();
    assert_eq!(text(&editor, cx), original);
    assert_eq!(
        editor.read_with(cx, |e, _| e.doc.selection().head),
        body_start
    );
    // Source mode reveals the front matter lines again.
    editor.update(cx, |editor, cx| editor.set_live(false, cx));
    redraw(cx);
    editor.read_with(cx, |editor, _| {
        let layout = editor.layout.as_ref().unwrap();
        assert!(!layout.lines[0].front_matter_hidden);
        assert!(layout.lines[0].height > Pixels::ZERO);
    });
}

#[gpui::test]
fn typing_with_only_hidden_front_matter_starts_a_new_body_line(cx: &mut TestAppContext) {
    let original = "---\ntags: test\n---";
    let (editor, cx) = setup_live(original, cx);
    editor.update(cx, |e, cx| e.edit(cx, |d, now| d.insert("Hello", now)));
    assert_eq!(text(&editor, cx), "---\ntags: test\n---\nHello");
}

#[gpui::test]
fn live_hides_markers_until_the_caret_touches(cx: &mut TestAppContext) {
    let (editor, cx) = setup_live(
        "x
**b** y",
        cx,
    );
    assert_eq!(shown(&editor, cx), ["x", "b y"]);
    caret_to(&editor, 4, cx);
    assert_eq!(shown(&editor, cx), ["x", "**b** y"]);
    caret_to(&editor, 0, cx);
    assert_eq!(shown(&editor, cx), ["x", "b y"]);
}

#[gpui::test]
fn source_mode_shows_everything(cx: &mut TestAppContext) {
    let (editor, cx) = setup(
        "x
**b** y
# H",
        cx,
    );
    assert_eq!(shown(&editor, cx), ["x", "**b** y", "# H"]);
    editor.read_with(cx, |e, _| {
        assert!(
            e.layout
                .as_ref()
                .unwrap()
                .lines
                .iter()
                .all(|l| l.display.is_none())
        );
    });
}

#[gpui::test]
fn typing_a_closing_marker_keeps_the_caret(cx: &mut TestAppContext) {
    let (editor, cx) = setup_live("**bold*", cx);
    cx.dispatch_action(DocEnd);
    cx.simulate_input("*");
    redraw(cx);
    assert_eq!(text(&editor, cx), "**bold**");
    let head = editor.read_with(cx, |e, _| e.doc().selection().head);
    assert_eq!(head, 8);
    // the caret touches the element, so its markers are showing
    assert_eq!(shown(&editor, cx), ["**bold**"]);
    caret_to(&editor, 0, cx);
    caret_to(&editor, 8, cx);
    assert_eq!(shown(&editor, cx), ["**bold**"]);
}

#[gpui::test]
fn go_to_line_puts_the_caret_at_the_start_of_the_line(cx: &mut TestAppContext) {
    let (editor, cx) = setup_live("# T\n\nbody\nline4", cx);
    editor.update(cx, |e, cx| e.go_to_line(3, cx));
    editor.read_with(cx, |e, _| assert_eq!(e.doc().selection().head, 10));
    editor.update(cx, |e, cx| e.go_to_line(99, cx));
    editor.read_with(cx, |e, _| assert_eq!(e.doc().selection().head, 15));
}

#[gpui::test]
fn heading_line_is_taller(cx: &mut TestAppContext) {
    let (editor, cx) = setup_live(
        "# T
body", cx,
    );
    editor.read_with(cx, |e, _| {
        let lines = &e.layout.as_ref().unwrap().lines;
        let base = lines[1].line_height;
        assert!(lines[0].line_height > base);
        assert!(lines[0].line_height <= base * 1.75);
        let total = e.layout.as_ref().unwrap().total_height;
        assert_eq!(total, lines[0].height + lines[1].height);
    });
}

#[gpui::test]
fn typography_spacing_applies_to_paragraphs_and_lists(cx: &mut TestAppContext) {
    let (editor, cx) = setup_live("para one\npara two\n- item 1\n- item 2", cx);
    editor.read_with(cx, |e, _| {
        let lines = &e.layout.as_ref().unwrap().lines;
        let t = Typography::default();
        assert_eq!(
            lines[0].pad_bottom + lines[1].pad_top,
            px(t.paragraph_spacing)
        );
        assert_eq!(
            lines[1].pad_bottom + lines[2].pad_top,
            px(t.block_margin) * 0.5
        );
        assert_eq!(
            lines[2].pad_bottom + lines[3].pad_top,
            px(t.list_item_spacing)
        );
    });
}

#[gpui::test]
fn rhythm_keeps_headings_close_to_body_and_respects_blank_lines(cx: &mut TestAppContext) {
    let (editor, cx) = setup_live("intro\n## Title\nbody\n\n## Next\ntext", cx);
    editor.read_with(cx, |editor, _| {
        let lines = &editor.layout.as_ref().unwrap().lines;
        assert_eq!(lines[0].pad_bottom, Pixels::ZERO);
        assert!(lines[1].pad_top > lines[2].pad_top);
        assert!(lines[2].pad_top > Pixels::ZERO);
        assert_eq!(lines[2].pad_bottom, Pixels::ZERO);
        assert_eq!(lines[3].height, lines[3].line_height);
        assert_eq!(lines[4].pad_top, Pixels::ZERO);
    });
}

#[gpui::test]
fn adjacent_code_boxes_share_one_margin(cx: &mut TestAppContext) {
    let (editor, cx) = setup_live("intro\n```\na\n```\n```\nb\n```\nend", cx);
    editor.read_with(cx, |editor, _| {
        let layout = editor.layout.as_ref().unwrap();
        let boxes = &layout.code_boxes;
        assert_eq!(boxes.len(), 2);
        let margin = px(Typography::default().block_margin);
        assert_eq!(boxes[1].top - boxes[0].bottom, margin);
        assert_eq!(
            layout.lines[7].y + layout.lines[7].pad_top - boxes[1].bottom,
            margin
        );
    });
}

#[gpui::test]
fn select_all_copy_gives_the_source_text(cx: &mut TestAppContext) {
    let source = "**b** y
# H
[a](b)";
    let (editor, cx) = setup_live(source, cx);
    cx.dispatch_action(SelectAll);
    cx.dispatch_action(Copy);
    assert_eq!(
        cx.read_from_clipboard().and_then(|c| c.text()).as_deref(),
        Some(source)
    );
    cx.dispatch_action(Cut);
    assert_eq!(text(&editor, cx), "");
}

#[gpui::test]
fn moving_between_modes_never_modifies_the_note(cx: &mut TestAppContext) {
    let original = [
        &[0xEF, 0xBB, 0xBF][..],
        b"# T
**b** x
",
    ]
    .concat();
    cx.update(init);
    let doc = Document::from_bytes(&original).unwrap();
    let (editor, cx) = cx.add_window_view(|_, cx| Editor::new(doc, cx));
    cx.update(|window, cx| editor.read(cx).focus_handle(cx).focus(window, cx));
    for live in [true, false, true] {
        editor.update(cx, |e, cx| e.set_live(live, cx));
        redraw(cx);
        cx.dispatch_action(DocEnd);
        cx.dispatch_action(Left);
        cx.dispatch_action(SelectAll);
        cx.dispatch_action(DocStart);
    }
    editor.read_with(cx, |e, _| {
        assert!(!e.doc().is_modified());
        assert_eq!(e.doc().to_bytes(), original);
    });
}

#[gpui::test]
fn chinese_and_emoji_inside_bold(cx: &mut TestAppContext) {
    let (editor, cx) = setup_live("**你好😀** t", cx);
    cx.dispatch_action(DocStart);
    let mut offsets = Vec::new();
    for _ in 0..4 {
        cx.dispatch_action(Right);
        offsets.push(editor.read_with(cx, |e, _| e.doc().selection().head));
    }
    assert_eq!(offsets, [1, 2, 5, 8]);
    cx.simulate_input("x");
    assert_eq!(text(&editor, cx), "**你好x😀** t");
    redraw(cx);
    assert_eq!(shown(&editor, cx), ["**你好x😀** t"]);
    caret_to(&editor, "**你好x😀** t".len(), cx);
    assert_eq!(shown(&editor, cx), ["你好x😀 t"]);
}

#[gpui::test]
fn ime_commit_waits_for_a_real_line_break(cx: &mut TestAppContext) {
    let (editor, cx) = setup_live("Rust", cx);
    caret_to(&editor, 4, cx);
    editor.update_in(cx, |e, window, cx| {
        e.replace_and_mark_text_in_range(None, "yu", None, window, cx);
        e.replace_text_in_range(None, "语言2", window, cx);
    });
    assert_eq!(text(&editor, cx), "Rust语言2");
    cx.dispatch_action(Enter);
    assert_eq!(text(&editor, cx), "Rust 语言 2\n");
    cx.dispatch_action(Undo);
    assert_eq!(text(&editor, cx), "Rust语言2");
    cx.dispatch_action(Undo);
    assert_eq!(text(&editor, cx), "Rust");
}

#[gpui::test]
fn enter_at_line_start_does_not_format_the_note(cx: &mut TestAppContext) {
    let (editor, cx) = setup_live("第1章", cx);
    caret_to(&editor, 0, cx);
    cx.dispatch_action(Enter);
    assert_eq!(text(&editor, cx), "\n第1章");
}

#[gpui::test]
fn auto_space_only_on_enter(cx: &mut TestAppContext) {
    let (editor, cx) = setup_live("第1章\n- 使用语言2", cx);
    caret_to(&editor, "第1章\n- 使用".len(), cx);
    cx.simulate_input("Rust");
    assert_eq!(text(&editor, cx), "第1章\n- 使用Rust语言2");
    cx.dispatch_action(Enter);
    assert_eq!(text(&editor, cx), "第1章\n- 使用 Rust\n- 语言2");
    cx.dispatch_action(Undo);
    assert_eq!(text(&editor, cx), "第1章\n- 使用Rust语言2");

    cx.update(|_, app| app.set_global(AutoSpace(false)));
    cx.dispatch_action(Enter);
    assert_eq!(text(&editor, cx), "第1章\n- 使用Rust\n- 语言2");
}

#[gpui::test]
fn auto_space_triggers_when_leaving_edited_line_or_table_cell(cx: &mut TestAppContext) {
    // Merely navigating across an unedited line must not modify it.
    let (editor, cx) = setup_live("第1章\n第2章", cx);
    caret_to(&editor, 0, cx);
    cx.dispatch_action(Down);
    redraw(cx);
    assert_eq!(text(&editor, cx), "第1章\n第2章");

    // Editing a line and moving away with Up formats the edited line without touching others.
    caret_to(&editor, "第1章\n第2".len(), cx);
    cx.simulate_input("章Rust");
    assert_eq!(text(&editor, cx), "第1章\n第2章Rust章");
    cx.dispatch_action(Up);
    redraw(cx);
    assert_eq!(text(&editor, cx), "第1章\n第 2 章 Rust 章");

    // Editing a table cell and pressing Tab formats the cell we just left.
    let (editor, cx) = setup_live("| a | b |\n| --- | --- |\n| 使用 | 第1 |", cx);
    let after_use = text(&editor, cx).find("使用").unwrap() + "使用".len();
    caret_to(&editor, after_use, cx);
    cx.simulate_input("Rust");
    assert_eq!(
        text(&editor, cx),
        "| a | b |\n| --- | --- |\n| 使用Rust | 第1 |"
    );
    cx.dispatch_action(Tab);
    redraw(cx);
    assert_eq!(
        text(&editor, cx),
        "| a | b |\n| --- | --- |\n| 使用 Rust | 第1 |"
    );
}

#[gpui::test]
fn format_spacing_action_and_single_undo(cx: &mut TestAppContext) {
    let (editor, cx) = setup_live("用Rust写第1个程序，跳过`msvc-build-tools`。", cx);
    cx.dispatch_action(FormatSpacing);
    assert_eq!(
        text(&editor, cx),
        "用 Rust 写第 1 个程序，跳过 `msvc-build-tools`。"
    );
    cx.dispatch_action(Undo);
    assert_eq!(
        text(&editor, cx),
        "用Rust写第1个程序，跳过`msvc-build-tools`。"
    );

    // Slash typing does not expose FormatSpacing; right-click context menu does.
    let spans = markdown::parse("hello");
    let typed = slash::trigger("/space", 6, &spans).unwrap();
    assert!(
        !slash::filter_for(&typed)
            .iter()
            .any(|c| c.action == SlashAction::FormatSpacing)
    );
    let ctx_menu = slash::trigger_at("hello", 0, &spans).unwrap();
    assert!(
        slash::filter_for(&ctx_menu)
            .iter()
            .any(|c| c.action == SlashAction::FormatSpacing)
    );
}

#[gpui::test]
fn a_long_note_in_live_mode_still_shapes_only_the_screen(cx: &mut TestAppContext) {
    let long: String = (0..3000)
        .map(|i| {
            format!(
                "line **{i}**
"
            )
        })
        .collect();
    let (editor, cx) = setup_live(&long, cx);
    let (shaped, total) = editor.read_with(cx, |e, _| {
        let lines = &e.layout.as_ref().unwrap().lines;
        (
            lines.iter().filter(|l| l.shaped.is_some()).count(),
            lines.len(),
        )
    });
    assert_eq!(total, 3001);
    assert!(
        shaped > 0 && shaped < total / 4,
        "shaped {shaped} of {total}"
    );
}

#[gpui::test]
fn smart_delete_skips_source_composition_and_selection(cx: &mut TestAppContext) {
    let (editor, cx) = setup("（）尾", cx);
    caret_to(&editor, 3, cx);
    cx.dispatch_action(Backspace);
    assert_eq!(text(&editor, cx), "）尾");
    cx.dispatch_action(Undo);
    editor.update(cx, |e, cx| {
        e.set_live(true, cx);
        e.marked_range = Some(0..3);
        assert!(e.delete_pair(true, cx).is_none());
        e.unmark();
        e.doc_mut().set_selection(Selection { anchor: 0, head: 3 });
        assert!(e.delete_pair(true, cx).is_none());
    });
    caret_to(&editor, 3, cx);
    editor.read_with(cx, |e, _| {
        let line = &e.layout.as_ref().unwrap().lines[0];
        let runs = &line.display.as_ref().unwrap().runs;
        assert!(runs[0].style.delete_hint);
        assert_eq!(runs[0].range, 0..6);
        assert!(!runs[1].style.delete_hint);
    });
    cx.dispatch_action(Delete);
    assert_eq!(text(&editor, cx), "尾");
}

#[gpui::test]
fn smart_delete_preview_tracks_caret_and_undo(cx: &mut TestAppContext) {
    let (editor, cx) = setup_live("**你好**", cx);
    let hints = |cx: &VisualTestContext| {
        editor.read_with(cx, |e, _| {
            let display = e.layout.as_ref().unwrap().lines[0]
                .display
                .as_ref()
                .unwrap();
            display
                .runs
                .iter()
                .filter(|r| r.style.delete_hint)
                .map(|r| r.range.clone())
                .collect::<Vec<_>>()
        })
    };
    caret_to(&editor, 2, cx);
    assert_eq!(hints(cx), [0..2, 8..10]);
    caret_to(&editor, 5, cx);
    assert!(hints(cx).is_empty());
    caret_to(&editor, 2, cx);
    cx.dispatch_action(Backspace);
    assert_eq!(text(&editor, cx), "你好");
    cx.dispatch_action(Undo);
    assert_eq!(text(&editor, cx), "**你好**");
    assert_eq!(
        editor.read_with(cx, |e, _| e.doc.selection()),
        Selection::caret(2)
    );
    caret_to(&editor, 8, cx);
    cx.dispatch_action(Delete);
    assert_eq!(text(&editor, cx), "你好");
    cx.dispatch_action(Undo);
    cx.update(|_, app| app.set_global(SmartDelete(false)));
    caret_to(&editor, 2, cx);
    assert!(hints(cx).is_empty());
    cx.dispatch_action(Backspace);
    assert_eq!(text(&editor, cx), "*你好**");
}

#[gpui::test]
fn layout_is_reused_while_the_caret_stays_in_one_span(cx: &mut TestAppContext) {
    let (editor, cx) = setup_live(
        "a **b** c
**d**",
        cx,
    );
    caret_to(&editor, 4, cx);
    let first = editor.read_with(cx, |e, _| e.layout.clone().unwrap());
    caret_to(&editor, 5, cx);
    let second = editor.read_with(cx, |e, _| e.layout.clone().unwrap());
    assert!(Rc::ptr_eq(&first, &second));
    caret_to(&editor, 0, cx);
    let third = editor.read_with(cx, |e, _| e.layout.clone().unwrap());
    assert!(!Rc::ptr_eq(&second, &third));
}

#[gpui::test]
fn clicking_a_checkbox_toggles_it(cx: &mut TestAppContext) {
    let (editor, cx) = setup_live("- [ ] a", cx);
    let press = editor.update(cx, |e, cx| e.press(3, 1, false, false, cx));
    assert_eq!(press, Press::Toggled);
    assert_eq!(text(&editor, cx), "- [x] a");
    let (modified, sel) = editor.read_with(cx, |e, _| (e.doc().is_modified(), e.doc().selection()));
    assert!(modified);
    assert_eq!(sel, Selection::caret(0), "the caret stays where it was");
    assert!(
        !editor.read_with(cx, |e, _| e.reveal_caret),
        "the view must not scroll back to the caret"
    );
    cx.dispatch_action(Undo);
    assert_eq!(text(&editor, cx), "- [ ] a");
}

#[gpui::test]
fn shift_click_on_a_checkbox_only_selects(cx: &mut TestAppContext) {
    let (editor, cx) = setup_live("- [ ] a", cx);
    let press = editor.update(cx, |e, cx| e.press(3, 1, true, false, cx));
    assert_eq!(press, Press::Placed);
    assert_eq!(text(&editor, cx), "- [ ] a");
    assert_eq!(editor.read_with(cx, |e, _| e.doc().selection().head), 3);
}

#[gpui::test]
fn ctrl_click_on_a_link_returns_its_url(cx: &mut TestAppContext) {
    let (editor, cx) = setup_live("[a](https://x.y) b", cx);
    let plain = editor.update(cx, |e, cx| e.press(1, 1, false, false, cx));
    assert_eq!(plain, Press::Placed);
    assert_eq!(
        editor.read_with(cx, |e, _| e.doc().selection()),
        Selection::caret(1)
    );
    let ctrl = editor.update(cx, |e, cx| e.press(1, 1, false, true, cx));
    assert_eq!(ctrl, Press::Link("https://x.y".to_owned()));
    // a local address is a note link; other schemes are left alone
    let (editor, cx) = setup_live("[a](notes/b.md)", cx);
    let local = editor.update(cx, |e, cx| e.press(1, 1, false, true, cx));
    assert_eq!(local, Press::NoteLink("notes/b.md".to_owned()));
    let (editor, cx) = setup_live("[a](mailto:x@y.z)", cx);
    let mail = editor.update(cx, |e, cx| e.press(1, 1, false, true, cx));
    assert_eq!(mail, Press::Placed);
}

#[gpui::test]
fn ctrl_click_on_a_tag_returns_its_name(cx: &mut TestAppContext) {
    let (editor, cx) = setup_live("text #rust/async more `#code`", cx);
    let plain = editor.update(cx, |e, cx| e.press(8, 1, false, false, cx));
    assert_eq!(plain, Press::Placed);
    let ctrl = editor.update(cx, |e, cx| e.press(8, 1, false, true, cx));
    assert_eq!(ctrl, Press::Tag("rust/async".to_owned()));
    // the end of the tag is not part of it, and a `#` in code is no tag
    let after = editor.update(cx, |e, cx| e.press(16, 1, false, true, cx));
    assert_eq!(after, Press::Placed);
    let code = editor.update(cx, |e, cx| e.press(26, 1, false, true, cx));
    assert_eq!(code, Press::Placed);
}

#[gpui::test]
fn checkboxes_do_not_toggle_in_source_mode(cx: &mut TestAppContext) {
    let (editor, cx) = setup("- [ ] a", cx);
    let press = editor.update(cx, |e, cx| e.press(3, 1, false, false, cx));
    assert_eq!(press, Press::Placed);
    assert_eq!(text(&editor, cx), "- [ ] a");
}

#[gpui::test]
fn list_lines_are_indented_and_get_a_gutter(cx: &mut TestAppContext) {
    let (editor, cx) = setup_live("- a\n  - b\n\nplain", cx);
    caret_to(&editor, 11, cx);
    editor.read_with(cx, |e, _| {
        let lines = &e.layout.as_ref().unwrap().lines;
        assert!(lines[0].x > Pixels::ZERO);
        assert!(lines[1].x > lines[0].x, "nested items sit further right");
        assert_eq!(lines[3].x, Pixels::ZERO);
        assert!(lines[0].gutter.is_some() && lines[1].gutter.is_some());
        assert!(lines[3].gutter.is_none());
    });
    assert_eq!(shown(&editor, cx), ["a", "b", "", "plain"]);
    // the line the caret is in shows its source and loses the indent
    caret_to(&editor, 0, cx);
    editor.read_with(cx, |e, _| {
        let line = &e.layout.as_ref().unwrap().lines[0];
        assert_eq!(line.x, Pixels::ZERO);
        assert!(line.gutter.is_none());
    });
    assert_eq!(shown(&editor, cx)[0], "- a");
}

#[gpui::test]
fn list_guides_reach_the_next_sibling_or_last_child(cx: &mut TestAppContext) {
    let source = "- parent\n  - child\n    - grandchild\n\n- sibling\n\nplain";
    let (editor, cx) = setup_live(source, cx);
    caret_to(&editor, source.len(), cx);
    editor.read_with(cx, |e, _| {
        assert!(e.layout.as_ref().unwrap().list_guides.is_empty());
    });

    editor.update(cx, |e, cx| {
        e.set_typography(
            Typography {
                list_style: ListStyle::DiamondGuides,
                ..Typography::default()
            },
            cx,
        );
    });
    cx.run_until_parked();
    editor.read_with(cx, |e, _| {
        let layout = e.layout.as_ref().unwrap();
        let guides: Vec<_> = layout
            .list_guides
            .iter()
            .map(|g| (g.first, g.last, g.ends_at_marker))
            .collect();
        assert_eq!(guides, [(0, 4, true), (1, 2, false)]);
    });
    assert_eq!(text(&editor, cx), source);
}

#[gpui::test]
fn quote_code_and_rule_decorations(cx: &mut TestAppContext) {
    let (editor, cx) = setup_live("> q\n\n```\nc\n```\n\n---", cx);
    caret_to(&editor, 15, cx);
    editor.read_with(cx, |e, _| {
        let lines = &e.layout.as_ref().unwrap().lines;
        assert_eq!(lines[0].quote, 1);
        assert!(lines[0].x > Pixels::ZERO);
        for line in &lines[2..=4] {
            assert_ne!(line.code, CodeLine::None);
        }
        assert_eq!(lines[5].code, CodeLine::None);
        assert!(lines[2].pad_top > Pixels::ZERO && lines[3].pad_top == Pixels::ZERO);
        assert!(lines[4].pad_bottom > Pixels::ZERO && lines[3].pad_bottom == Pixels::ZERO);
        assert!(lines[6].rule);
    });
}

#[gpui::test]
fn code_and_diagram_source_controls_share_the_opening_row(cx: &mut TestAppContext) {
    let source = concat!(
        "Before\n\n",
        "```rust\nlet x = 1;\n```\n\n",
        "```math\nE = mc^2\n```\n\n",
        "```mermaid\nflowchart LR\nA --> B\n```"
    );
    let (editor, cx) = setup_live(source, cx);
    let math = source.find("```math").unwrap();
    let mermaid = source.find("```mermaid").unwrap();
    editor.update(cx, |e, cx| {
        e.set_diagram_view(math, DiagramView::Source, cx);
        e.set_diagram_view(mermaid, DiagramView::Both, cx);
    });
    let rust = source.find("```rust").unwrap();
    for start in [rust, math, mermaid] {
        caret_to(&editor, start + 4, cx);
        editor.read_with(cx, |e, _| {
            let layout = e.layout.as_ref().unwrap();
            let width = e.last_bounds.unwrap().size.width;
            let code = layout
                .code_boxes
                .iter()
                .find(|code| layout.lines[code.first].start == start)
                .unwrap();
            let line = &layout.lines[code.first];
            let copy = layout.copy_button_bounds(code, width);
            assert_eq!(line.code, CodeLine::Fence);
            assert!(line.y + line.pad_top < copy.bottom());
            assert!(line.x + line.wrap_width <= copy.left());
            if start != rust {
                let diagram = layout
                    .diagram_boxes
                    .iter()
                    .find(|diagram| diagram.start == start)
                    .unwrap();
                let switcher = diagram.switcher_bounds(width);
                assert_eq!(switcher.top(), copy.top());
                assert!(copy.right() < switcher.left());
            }
        });
    }
}

#[gpui::test]
fn fences_take_no_room_until_the_caret_enters_the_block(cx: &mut TestAppContext) {
    let (editor, cx) = setup_live("a\n\n```rust\nlet x = 1;\n```\n\nb", cx);
    caret_to(&editor, 0, cx);
    editor.read_with(cx, |e, _| {
        let lines = &e.layout.as_ref().unwrap().lines;
        for i in [2, 4] {
            assert_eq!(lines[i].code, CodeLine::HiddenFence);
            // only the block's padding is left of a hidden fence
            assert_eq!(lines[i].height, lines[i].pad_top + lines[i].pad_bottom);
        }
        assert_eq!(lines[3].code, CodeLine::Content);
        assert!(lines[3].height > Pixels::ZERO);
        let label = lines[2].display.as_ref().unwrap().block.code_label.clone();
        assert_eq!(label.as_deref(), Some("rust"));
    });
    // the caret in the code brings the fences back as source
    caret_to(&editor, 14, cx);
    editor.read_with(cx, |e, _| {
        let lines = &e.layout.as_ref().unwrap().lines;
        assert_eq!(lines[2].code, CodeLine::Fence);
        assert!(lines[2].height > lines[2].pad_top + lines[2].pad_bottom);
    });
    assert_eq!(shown(&editor, cx)[2], "```rust");
}

#[gpui::test]
fn up_and_down_leave_a_code_block_across_its_padding(cx: &mut TestAppContext) {
    let src = "before\n```rust\nlet x = 1;\n```\nafter";
    let (editor, cx) = setup_live(src, cx);
    let code_pos = src.find("let").unwrap();
    let close_fence = src.rfind("```").unwrap();
    let after_pos = src.find("after").unwrap();
    let open_fence = src.find("```rust").unwrap();

    // Down from code -> closing fence -> line after the code block
    caret_to(&editor, code_pos, cx);
    cx.dispatch_action(Down);
    cx.run_until_parked();
    let head = editor.read_with(cx, |e, _| e.doc.selection().head);
    assert!(
        head >= close_fence && head < after_pos,
        "expected caret on closing fence, got {head}"
    );
    cx.dispatch_action(Down);
    cx.run_until_parked();
    let head = editor.read_with(cx, |e, _| e.doc.selection().head);
    assert!(
        head >= after_pos,
        "expected caret to leave code block onto 'after', got {head}"
    );

    // Up from code -> opening fence -> line before the code block
    caret_to(&editor, code_pos, cx);
    cx.dispatch_action(Up);
    cx.run_until_parked();
    let head = editor.read_with(cx, |e, _| e.doc.selection().head);
    assert!(
        head >= open_fence && head < code_pos,
        "expected caret on opening fence, got {head}"
    );
    cx.dispatch_action(Up);
    cx.run_until_parked();
    let head = editor.read_with(cx, |e, _| e.doc.selection().head);
    assert!(
        head < open_fence,
        "expected caret to leave code block onto 'before', got {head}"
    );

    // A code block that starts at 0 and ends at EOF reaches both ends
    let only = "```rust\nlet x = 1;\n```";
    let (editor, cx) = setup_live(only, cx);
    caret_to(&editor, only.rfind("```").unwrap(), cx);
    cx.dispatch_action(Down);
    cx.run_until_parked();
    assert_eq!(
        editor.read_with(cx, |e, _| e.doc.selection().head),
        only.len()
    );

    caret_to(&editor, 3, cx);
    cx.dispatch_action(Up);
    cx.run_until_parked();
    assert_eq!(editor.read_with(cx, |e, _| e.doc.selection().head), 0);
}

#[gpui::test]
fn focusing_callout_keeps_rendered_title_and_controls_in_place(cx: &mut TestAppContext) {
    let source = "intro\n\n> [!tip]+ A tip\n> Body";
    let (editor, cx) = setup_live(source, cx);
    caret_to(&editor, 0, cx);
    let geometry = |e: &Editor| {
        let bounds = e.last_bounds.unwrap();
        let layout = e.layout.as_ref().unwrap();
        let card = &layout.callout_boxes[0];
        let header = &layout.lines[card.first];
        let fold = card.fold_button(bounds.size.width).unwrap();
        assert!(header.x + header.wrap_width <= fold.left());
        (fold, card.header_top, layout.lines[card.last].y)
    };
    let rendered = editor.read_with(cx, |e, _| geometry(e));
    caret_to(&editor, source.find("A tip").unwrap(), cx);
    editor.read_with(cx, |e, _| {
        assert_eq!(
            e.layout.as_ref().unwrap().lines[2]
                .display
                .as_ref()
                .unwrap()
                .text,
            "A tip"
        );
        assert_eq!(geometry(e), rendered);
    });
}

#[gpui::test]
fn callout_title_accepts_ime_and_protects_its_marker(cx: &mut TestAppContext) {
    let source = "Before\n\n> [!tip|c=blue]-\n> Body";
    let (editor, cx) = setup_live(source, cx);
    let line_start = source.find('>').unwrap();
    let title_start = source.find("\n> Body").unwrap();
    caret_to(&editor, line_start, cx);
    assert_eq!(selection_of(&editor, cx).head, title_start);
    assert_eq!(shown(&editor, cx)[2], "Tip");
    cx.dispatch_action(Backspace);
    cx.dispatch_action(DeleteWordBackward);
    assert_eq!(text(&editor, cx), source);

    cx.update(|window, cx| {
        editor.update(cx, |editor, cx| {
            editor.replace_and_mark_text_in_range(None, "\u{4e2d}", Some(1..1), window, cx);
            assert_eq!(editor.marked_range, Some(title_start + 1..title_start + 4));
            editor.replace_text_in_range(None, "\u{4e2d}\u{6587}", window, cx);
        });
    });
    redraw(cx);
    assert_eq!(shown(&editor, cx)[2], "\u{4e2d}\u{6587}");
    assert_eq!(
        text(&editor, cx),
        "Before\n\n> [!tip|c=blue]- \u{4e2d}\u{6587}\n> Body"
    );
    let text_before_enter = text(&editor, cx);
    cx.dispatch_action(Enter);
    redraw(cx);
    assert_eq!(text(&editor, cx), text_before_enter);
    assert_eq!(
        selection_of(&editor, cx).head,
        text_before_enter.find("Body").unwrap()
    );
    editor.read_with(cx, |e, _| {
        assert!(!e.layout.as_ref().unwrap().callout_boxes[0].folded)
    });
    cx.dispatch_action(Undo);
    redraw(cx);
    assert_eq!(text(&editor, cx), source);
    assert_eq!(shown(&editor, cx)[2], "Tip");
}

#[gpui::test]
fn callout_title_can_be_selected_in_place_and_enter_adds_a_body(cx: &mut TestAppContext) {
    let source = "> [!note|unknown=keep] Existing";
    let (editor, cx) = setup_live(source, cx);
    let title = source.find("Existing").unwrap();
    let caret_target = editor.read_with(cx, |e, _| {
        let bounds = e.last_bounds.unwrap();
        bounds.origin
            + e.layout.as_ref().unwrap().position_for_index(title)
            + point(px(0.0), px(2.0))
    });
    cx.simulate_mouse_down(caret_target, MouseButton::Left, gpui::Modifiers::none());
    cx.simulate_mouse_up(caret_target, MouseButton::Left, gpui::Modifiers::none());
    assert_eq!(selection_of(&editor, cx).head, title);
    editor.update(cx, |e, cx| e.select_range(title..source.len(), cx));
    cx.dispatch_action(Backspace);
    redraw(cx);
    assert_eq!(shown(&editor, cx)[0], "Note");
    editor.update(cx, |e, cx| {
        e.insert_text("New\r\n title", cx);
    });
    assert_eq!(text(&editor, cx), "> [!note|unknown=keep] New  title");
    cx.dispatch_action(Enter);
    assert_eq!(text(&editor, cx), "> [!note|unknown=keep] New  title\n> ");
}

#[gpui::test]
fn blockquote_stays_rendered_and_backspace_peels_quote_level(cx: &mut TestAppContext) {
    let source = "top\n> > nested";
    let (editor, cx) = setup_live(source, cx);
    let nested = source.find("nested").unwrap();
    // Moving into the quote clamps past `> > ` and keeps it rendered (no raw `> ` shown).
    caret_to(&editor, 4, cx);
    assert_eq!(selection_of(&editor, cx).head, nested);
    assert_eq!(shown(&editor, cx)[1], "nested");
    // Left from the start of quote content jumps to the end of the previous line.
    cx.dispatch_action(Left);
    assert_eq!(selection_of(&editor, cx).head, 3);
    // Back to the quote: first Backspace peels one level, second turns it into plain text.
    caret_to(&editor, nested, cx);
    cx.dispatch_action(Backspace);
    assert_eq!(text(&editor, cx), "top\n> nested");
    assert_eq!(shown(&editor, cx)[1], "nested");
    cx.dispatch_action(Backspace);
    assert_eq!(text(&editor, cx), "top\nnested");
}

#[gpui::test]
fn callout_renders_card_folds_and_updates_color_and_icon(cx: &mut TestAppContext) {
    use diana_core::callout::{CalloutColor, CalloutFold, CalloutUpdate};
    let src = "intro\n\n> [!tip|color=blue icon=🚀]- Title\n> body line\n\nafter";
    let (editor, cx) = setup_live(src, cx);
    caret_to(&editor, 0, cx);
    editor.read_with(cx, |e, _| {
        let layout = e.layout.as_ref().unwrap();
        assert_eq!(layout.callout_boxes.len(), 1);
        let card = &layout.callout_boxes[0];
        assert_eq!(card.color, CalloutColor::Blue);
        assert_eq!(card.icon, "🚀");
        assert_eq!(card.title, "Title");
        assert!(card.folded);
        // folded body line takes zero height
        assert_eq!(layout.lines[card.first + 1].height, Pixels::ZERO);
    });

    // Toggle fold expands the body line
    let callout_start = src.find("> [!tip").unwrap();
    editor.update(cx, |e, cx| e.toggle_callout_fold(callout_start, cx));
    cx.run_until_parked();
    cx.update(|window, _| window.refresh());
    editor.read_with(cx, |e, _| {
        let layout = e.layout.as_ref().unwrap();
        let card = &layout.callout_boxes[0];
        assert!(!card.folded);
        assert!(layout.lines[card.first + 1].height > Pixels::ZERO);
    });

    // In-card editing: caret inside body keeps the card rendered
    let body_pos = src.find("body line").unwrap();
    caret_to(&editor, body_pos, cx);
    editor.read_with(cx, |e, _| {
        let layout = e.layout.as_ref().unwrap();
        assert_eq!(layout.callout_boxes.len(), 1);
    });

    // Updating color and icon rewrites the header with canonical `color=` / `icon=`
    assert!(editor.update(cx, |e, cx| {
        e.update_callout(
            callout_start,
            CalloutUpdate {
                color: Some(Some(CalloutColor::Purple)),
                icon: Some(Some("✨".to_owned())),
                fold: Some(CalloutFold::Expanded),
                ..Default::default()
            },
            cx,
        )
    }));
    assert!(
        text(&editor, cx).contains("> [!tip|color=purple icon=✨]+ Title"),
        "{}",
        text(&editor, cx)
    );

    // IME composition on either the header or a body line keeps all lines inside one card
    let cur = text(&editor, cx);
    let title_at = cur.find("Title").unwrap();
    editor.update(cx, |e, cx| {
        e.marked_range = Some(title_at..title_at + 2);
        e.version += 1;
        cx.notify();
    });
    cx.run_until_parked();
    cx.update(|window, _| window.refresh());
    editor.read_with(cx, |e, _| {
        let layout = e.layout.as_ref().unwrap();
        assert_eq!(layout.callout_boxes.len(), 1);
        let card = &layout.callout_boxes[0];
        assert_eq!(card.last, card.first + 1);
        assert!(
            layout.lines[card.first]
                .display
                .as_ref()
                .unwrap()
                .block
                .callout
                .is_some()
        );
        assert!(layout.lines[card.first].x > Pixels::ZERO);
    });
}

#[gpui::test]
fn format_shortcuts_wrap_the_selection(cx: &mut TestAppContext) {
    for (action, expected) in [
        (0, "**hello** world"),
        (1, "*hello* world"),
        (2, "~~hello~~ world"),
        (3, "`hello` world"),
        (4, "[hello](url) world"),
    ] {
        let (editor, cx) = setup("hello world", cx);
        editor.update(cx, |e, cx| e.select_range(0..5, cx));
        match action {
            0 => cx.dispatch_action(FormatBold),
            1 => cx.dispatch_action(FormatItalic),
            2 => cx.dispatch_action(FormatStrike),
            3 => cx.dispatch_action(FormatCode),
            _ => cx.dispatch_action(FormatLink),
        }
        assert_eq!(text(&editor, cx), expected);
        // one undo step
        cx.dispatch_action(Undo);
        assert_eq!(text(&editor, cx), "hello world");
    }
}

#[gpui::test]
fn block_control_click_requires_a_visible_target_and_release_over_it(cx: &mut TestAppContext) {
    let (editor, cx) = setup_live("Before\n\n```rust\nlet x = 1;\n```\n", cx);
    caret_to(&editor, 0, cx);
    redraw(cx);
    let (button, outside) = editor.read_with(cx, |e, _| {
        let bounds = e.last_bounds.unwrap();
        let layout = e.layout.as_ref().unwrap();
        let copy = layout.copy_button_bounds(&layout.code_boxes[0], bounds.size.width);
        (
            bounds.origin + copy.center(),
            bounds.origin + point(px(8.0), px(5.0)),
        )
    });
    let modifiers = gpui::Modifiers::none();

    cx.simulate_mouse_down(button, MouseButton::Left, modifiers);
    cx.simulate_mouse_up(button, MouseButton::Left, modifiers);
    assert!(cx.read_from_clipboard().is_none());

    cx.simulate_mouse_move(button, None, modifiers);
    redraw(cx);
    let selection = editor.read_with(cx, |e, _| e.doc.selection());
    assert!(editor.read_with(cx, |e, _| matches!(
        e.hovered_control,
        Some(BlockAction::Copy(_))
    )));

    cx.simulate_mouse_down(button, MouseButton::Left, modifiers);
    assert!(cx.read_from_clipboard().is_none());
    cx.simulate_mouse_move(outside, MouseButton::Left, modifiers);
    cx.simulate_mouse_up(outside, MouseButton::Left, modifiers);
    assert!(cx.read_from_clipboard().is_none());

    cx.simulate_mouse_move(button, None, modifiers);
    redraw(cx);
    cx.simulate_mouse_down(button, MouseButton::Left, modifiers);
    cx.simulate_mouse_up(button, MouseButton::Left, modifiers);
    assert_eq!(
        cx.read_from_clipboard()
            .and_then(|item| item.text())
            .as_deref(),
        Some("let x = 1;")
    );
    assert_eq!(editor.read_with(cx, |e, _| e.doc.selection()), selection);
}

#[gpui::test]
fn copy_control_stays_visible_when_clicking_into_code(cx: &mut TestAppContext) {
    let source = "Before\n\n```rust\nlet x = 1;\n```";
    let (editor, cx) = setup_live(source, cx);
    caret_to(&editor, 0, cx);
    let mouse = editor.read_with(cx, |e, _| {
        e.last_bounds.unwrap().origin
            + e.layout
                .as_ref()
                .unwrap()
                .position_for_index(source.find("let x").unwrap())
            + point(px(3.0), px(4.0))
    });
    let modifiers = gpui::Modifiers::none();
    cx.simulate_mouse_move(mouse, None, modifiers);
    redraw(cx);
    let copy_bounds = |e: &Editor| {
        e.block_controls
            .iter()
            .find(|button| matches!(button.action, BlockAction::Copy(_)))
            .map(|button| button.bounds)
    };
    let before = editor.read_with(cx, |e, _| copy_bounds(e)).unwrap();
    cx.simulate_mouse_down(mouse, MouseButton::Left, modifiers);
    redraw(cx);
    assert_eq!(editor.read_with(cx, |e, _| copy_bounds(e)), Some(before));
    cx.simulate_mouse_up(mouse, MouseButton::Left, modifiers);
    redraw(cx);
    assert_eq!(editor.read_with(cx, |e, _| copy_bounds(e)), Some(before));
}

#[gpui::test]
fn the_copy_button_copies_the_code_without_its_fences(cx: &mut TestAppContext) {
    let (editor, cx) = setup_live("a\n\n```rust\nlet x = 1;\n\n  y\n```\n\n~~~\n~~~\n\nb", cx);
    caret_to(&editor, 0, cx);
    let width = px(600.0);
    let (button, boxes) = editor.read_with(cx, |e, _| {
        let layout = e.layout.as_ref().unwrap();
        // the empty block `~~~ ~~~` has a box too, but nothing to copy
        (
            layout.code_boxes[0].copy_button(width),
            layout.code_boxes.len(),
        )
    });
    assert_eq!(boxes, 2);
    // a click beside the button, or outside any box, copies nothing
    let outside = point(button.origin.x - px(40.0), button.origin.y + px(2.0));
    assert!(!editor.update(cx, |e, cx| e.copy_code_at(outside, width, cx)));
    assert!(!editor.update(cx, |e, cx| e.copy_code_at(
        point(px(5.0), px(0.0)),
        width,
        cx
    )));
    assert!(cx.read_from_clipboard().is_none());
    // on the button: the code lines only, as written
    let inside = button.center();
    assert!(editor.update(cx, |e, cx| e.copy_code_at(inside, width, cx)));
    assert_eq!(
        cx.read_from_clipboard().and_then(|c| c.text()).as_deref(),
        Some("let x = 1;\n\n  y")
    );
    // the tick shows, then goes by itself
    editor.read_with(cx, |e, _| assert!(e.copied_code.is_some()));
    cx.executor().advance_clock(COPIED_TICK * 2);
    cx.run_until_parked();
    editor.read_with(cx, |e, _| assert!(e.copied_code.is_none()));
    // the empty block has nothing to copy
    let empty = editor.read_with(cx, |e, _| {
        e.layout.as_ref().unwrap().code_boxes[1].copy_button(width)
    });
    assert!(!editor.update(cx, |e, cx| e.copy_code_at(empty.center(), width, cx)));
}

#[gpui::test]
fn code_blocks_with_nothing_between_them_are_two_boxes(cx: &mut TestAppContext) {
    let (editor, cx) = setup_live(
        "a\n\n```rust\nfn main\n```\n```c++\nvoid main(void)\n```\n\nb",
        cx,
    );
    caret_to(&editor, 0, cx);
    settle(cx);
    editor.read_with(cx, |e, _| {
        let layout = e.layout.as_ref().unwrap();
        assert_eq!(layout.code_boxes.len(), 2);
        assert!(layout.code_boxes[0].bottom <= layout.code_boxes[1].top);
    });
}

#[gpui::test]
fn code_boxes_follow_the_blocks_and_their_margins(cx: &mut TestAppContext) {
    let (editor, cx) = setup_live("a\n\n```\nx\n```\n\nb", cx);
    caret_to(&editor, 0, cx);
    editor.read_with(cx, |e, _| {
        let layout = e.layout.as_ref().unwrap();
        assert_eq!(layout.code_boxes.len(), 1);
        let b = &layout.code_boxes[0];
        assert_eq!((b.first, b.last), (2, 4));
        // the box is inset by the margin the block's first and last line carry
        let (first, last) = (&layout.lines[2], &layout.lines[4]);
        assert!(b.top > first.y && b.bottom < last.y + last.height);
        assert_eq!(b.label, None);
        assert!(
            layout
                .code_box_at(point(px(10.0), b.top + px(1.0)), px(600.0))
                .is_some()
        );
        assert!(
            layout
                .code_box_at(point(px(10.0), b.top - px(1.0)), px(600.0))
                .is_none()
        );
    });
}

#[gpui::test]
fn unlabeled_code_blocks_have_symmetric_top_and_bottom_padding(cx: &mut TestAppContext) {
    let (editor, cx) = setup_live(
        "a\n\n```\nline 1\nline 2\n```\n\n```rust\nlet x = 1;\n```\n\nb",
        cx,
    );
    caret_to(&editor, 0, cx);
    editor.read_with(cx, |e, _| {
        let layout = e.layout.as_ref().unwrap();
        assert_eq!(layout.code_boxes.len(), 2);

        let plain = &layout.code_boxes[0];
        assert_eq!(plain.label, None);
        let first_content = &layout.lines[plain.first + 1];
        let last_content = &layout.lines[plain.last - 1];
        let top_inset = first_content.y + first_content.pad_top - plain.top;
        let bottom_inset = plain.bottom - (last_content.y + last_content.height);
        assert!(
            (top_inset - bottom_inset).abs() < px(0.5),
            "expected symmetric top/bottom padding for unlabeled code block, got top={top_inset:?} bottom={bottom_inset:?}"
        );

        let labeled = &layout.code_boxes[1];
        assert_eq!(labeled.label.as_deref(), Some("rust"));
        let labeled_first = &layout.lines[labeled.first + 1];
        let labeled_top_inset = labeled_first.y + labeled_first.pad_top - labeled.top;
        assert!(
            labeled_top_inset > top_inset + px(4.0),
            "expected labeled code block to keep header room for its language tag"
        );
    });
}

#[gpui::test]
fn code_block_text_is_never_hidden_or_restyled(cx: &mut TestAppContext) {
    let (editor, cx) = setup_live("```\n**x**\n```", cx);
    assert_eq!(shown(&editor, cx), ["```", "**x**", "```"]);
    caret_to(&editor, 6, cx);
    assert_eq!(shown(&editor, cx), ["```", "**x**", "```"]);
}

#[gpui::test]
fn hit_testing_uses_the_line_offset(cx: &mut TestAppContext) {
    let (editor, cx) = setup_live("- a\n  - b\n\nplain", cx);
    caret_to(&editor, 11, cx);
    editor.read_with(cx, |e, _| {
        let layout = e.layout.as_ref().unwrap();
        let line = &layout.lines[1];
        let at = gpui::point(line.x, line.y + line.line_height * 0.5);
        let index = layout.index_for_position(at);
        assert!(index >= line.start && index <= line.start + line.len);
        assert!(layout.position_for_index(line.start + 4).x >= line.x);
    });
}

#[gpui::test]
fn enter_continues_a_list_through_the_action(cx: &mut TestAppContext) {
    let (editor, cx) = setup("- a", cx);
    cx.dispatch_action(DocEnd);
    cx.dispatch_action(Enter);
    assert_eq!(text(&editor, cx), "- a\n- ");
    cx.dispatch_action(Enter);
    assert_eq!(text(&editor, cx), "- a\n");
    cx.dispatch_action(Undo);
    assert_eq!(text(&editor, cx), "- a\n- ");
}

#[gpui::test]
fn tab_and_shift_tab_on_a_list_line(cx: &mut TestAppContext) {
    let (editor, cx) = setup("- a", cx);
    cx.dispatch_action(Tab);
    assert_eq!(text(&editor, cx), "    - a");
    cx.dispatch_action(OutdentLine);
    assert_eq!(text(&editor, cx), "- a");
    cx.dispatch_action(OutdentLine);
    assert_eq!(text(&editor, cx), "- a", "nothing left to outdent");
}

#[gpui::test]
fn tab_on_a_plain_line_inserts_spaces_and_shift_tab_does_nothing(cx: &mut TestAppContext) {
    let (editor, cx) = setup("x", cx);
    cx.dispatch_action(Tab);
    assert_eq!(text(&editor, cx), "    x");
    cx.dispatch_action(OutdentLine);
    assert_eq!(text(&editor, cx), "    x");
}

#[gpui::test]
fn tab_over_several_list_lines(cx: &mut TestAppContext) {
    let (editor, cx) = setup("- a\n- b\n- c", cx);
    cx.dispatch_action(SelectAll);
    cx.dispatch_action(Tab);
    assert_eq!(text(&editor, cx), "    - a\n    - b\n    - c");
}

#[gpui::test]
fn source_mode_selection_tab_and_shift_tab_indent_lines(cx: &mut TestAppContext) {
    let (editor, cx) = setup("alpha\nbeta", cx);
    cx.dispatch_action(SelectAll);
    cx.dispatch_action(Tab);
    assert_eq!(text(&editor, cx), "    alpha\n    beta");
    cx.dispatch_action(OutdentLine);
    assert_eq!(text(&editor, cx), "alpha\nbeta");
}

#[gpui::test]
fn block_rendering_never_modifies_the_note(cx: &mut TestAppContext) {
    let original = [
        &[0xEF, 0xBB, 0xBF][..],
        b"- a\r\n> q\r\n\r\n```\r\nc\r\n```\r\n\r\n---\r\n",
    ]
    .concat();
    cx.update(init);
    let doc = Document::from_bytes(&original).unwrap();
    let (editor, cx) = cx.add_window_view(|_, cx| Editor::new(doc, cx));
    cx.update(|window, cx| editor.read(cx).focus_handle(cx).focus(window, cx));
    for live in [true, false, true] {
        editor.update(cx, |e, cx| e.set_live(live, cx));
        redraw(cx);
        for _ in 0..8 {
            cx.dispatch_action(Down);
        }
        cx.dispatch_action(SelectAll);
        cx.dispatch_action(DocStart);
        for _ in 0..8 {
            cx.dispatch_action(Right);
        }
    }
    editor.read_with(cx, |e, _| {
        assert!(!e.doc().is_modified());
        assert_eq!(e.doc().to_bytes(), original);
    });
}

#[gpui::test]
fn a_long_note_with_blocks_still_shapes_only_the_screen(cx: &mut TestAppContext) {
    let long: String = (0..3000).map(|i| format!("- item **{i}**\n")).collect();
    let (editor, cx) = setup_live(&long, cx);
    let (shaped, total) = editor.read_with(cx, |e, _| {
        let lines = &e.layout.as_ref().unwrap().lines;
        (
            lines.iter().filter(|l| l.shaped.is_some()).count(),
            lines.len(),
        )
    });
    assert_eq!(total, 3001);
    assert!(
        shaped > 0 && shaped < total / 4,
        "shaped {shaped} of {total}"
    );
}

const TABLE: &str = "intro\n\n| a | b |\n|---|---|\n| 1 | 2 |";

#[gpui::test]
fn table_rows_stay_cells_while_the_caret_is_in_them(cx: &mut TestAppContext) {
    let (editor, cx) = setup_live(TABLE, cx);
    caret_to(&editor, 0, cx);
    editor.read_with(cx, |e, _| {
        let lines = &e.layout.as_ref().unwrap().lines;
        assert_eq!(lines[2].cells.len(), 2);
        assert_eq!(lines[4].cells.len(), 2);
        assert!(lines[3].cells.is_empty() && lines[3].table.is_some());
    });
    // the row holding the caret is edited in place: it keeps its cells
    caret_to(&editor, 30, cx);
    editor.read_with(cx, |e, _| {
        let lines = &e.layout.as_ref().unwrap().lines;
        assert_eq!(lines[4].cells.len(), 2);
        assert_eq!(lines[2].cells.len(), 2);
    });
}

#[gpui::test]
fn the_caret_sits_inside_its_cell(cx: &mut TestAppContext) {
    let (editor, cx) = setup_live(TABLE, cx);
    // before and after the `2` (33..34) in the last row
    caret_to(&editor, 33, cx);
    let (a, b) = editor.read_with(cx, |e, _| {
        let l = e.layout.as_ref().unwrap();
        (l.position_for_index(33), l.position_for_index(34))
    });
    assert!(b.x > a.x && a.y == b.y);
    let columns = editor.read_with(cx, |e, _| {
        e.layout.as_ref().unwrap().lines[4]
            .table
            .as_ref()
            .unwrap()
            .columns
            .clone()
    });
    assert!(a.x >= columns[0], "caret is in the second column");
}

#[gpui::test]
fn left_and_right_jump_between_cells(cx: &mut TestAppContext) {
    let (editor, cx) = setup_live(TABLE, cx);
    caret_to(&editor, 9, cx); // in the header: cells are 9..10 and 13..14
    cx.dispatch_action(Right);
    redraw(cx);
    assert_eq!(selection_of(&editor, cx).head, 10);
    cx.dispatch_action(Right);
    redraw(cx);
    assert_eq!(
        selection_of(&editor, cx).head,
        13,
        "over ` | ` to the next cell"
    );
    cx.dispatch_action(Left);
    redraw(cx);
    assert_eq!(selection_of(&editor, cx).head, 10);
}

#[gpui::test]
fn arrows_move_between_table_rows_and_skip_the_delimiter(cx: &mut TestAppContext) {
    let (editor, cx) = setup_live(TABLE, cx);
    caret_to(&editor, 9, cx); // in the header cell `a`
    editor.read_with(cx, |e, _| {
        let l = e.layout.as_ref().unwrap();
        let x = l.position_for_index(9).x;
        let below = l.index_below(9, x, TABLE.len());
        // the last row starts at 27; the delimiter row (14..23) is skipped
        assert!(below >= 27, "got {below}");
        let back = l.index_above(below, l.position_for_index(below).x);
        assert!((8..=11).contains(&back), "got {back}");
    });
}

#[gpui::test]
fn selecting_across_cells_highlights_them(cx: &mut TestAppContext) {
    let (editor, cx) = setup_live(TABLE, cx);
    caret_to(&editor, 0, cx);
    editor.read_with(cx, |e, _| {
        let l = e.layout.as_ref().unwrap();
        assert!(l.selection_rects(8, TABLE.len(), gpui::px(500.0)).len() >= 3);
    });
}

#[gpui::test]
fn delimiter_row_takes_no_space(cx: &mut TestAppContext) {
    let (editor, cx) = setup_live(TABLE, cx);
    caret_to(&editor, 0, cx);
    editor.read_with(cx, |e, _| {
        let lines = &e.layout.as_ref().unwrap().lines;
        assert_eq!(lines[3].height, gpui::px(0.0));
        assert_eq!(lines[3].y, lines[4].y);
    });
}

#[gpui::test]
fn table_handles_drag_and_target_their_own_table(cx: &mut TestAppContext) {
    let original = "Intro\n\n| A | B |\n| --- | ---: |\n| 1 | 2 |\n| 3 | 4 |";
    let (editor, cx) = setup_live(original, cx);
    let (row, row_end, column, column_end) = editor.read_with(cx, |e, _| {
        let bounds = e.last_bounds.unwrap();
        let table = &e.layout.as_ref().unwrap().table_boxes[0];
        let (top, bottom) = table.rows[1];
        assert_eq!(
            table.handle_at(point(px(-10.0), table.top() + px(1.0))),
            None
        );
        (
            bounds.origin + point(px(-10.0), (top + bottom) / 2.0),
            bounds.origin + point(px(-10.0), table.bottom() - px(1.0)),
            bounds.origin + point(table.columns[0].1 / 2.0, table.band_top + px(5.0)),
            bounds.origin + point(table.right() - px(1.0), table.band_top + px(5.0)),
        )
    });
    let modifiers = gpui::Modifiers::none();
    cx.simulate_mouse_down(row, MouseButton::Left, modifiers);
    cx.simulate_mouse_move(row_end, MouseButton::Left, modifiers);
    cx.simulate_mouse_up(row_end, MouseButton::Left, modifiers);
    assert_eq!(
        text(&editor, cx),
        "Intro\n\n| A | B |\n| --- | ---: |\n| 3 | 4 |\n| 1 | 2 |"
    );
    cx.dispatch_action(Undo);
    redraw(cx);
    cx.simulate_mouse_down(column, MouseButton::Left, modifiers);
    cx.simulate_mouse_move(column_end, MouseButton::Left, modifiers);
    cx.simulate_mouse_up(column_end, MouseButton::Left, modifiers);
    assert_eq!(
        text(&editor, cx),
        "Intro\n\n| B | A |\n| ---: | --- |\n| 2 | 1 |\n| 4 | 3 |"
    );
    cx.dispatch_action(Undo);
    redraw(cx);
    cx.simulate_click(column, modifiers);
    let (start, handle, at) = editor
        .update(cx, |e, _| e.take_table_handle_menu())
        .unwrap();
    assert_eq!((start, handle, at), (7, TableHandle::Column(0), column));
    assert_eq!(editor.read_with(cx, |e, _| e.doc.selection().head), 0);
    editor.update(cx, |e, cx| {
        e.table_handle_op(start, handle, TableOp::DeleteColumn, cx)
    });
    assert_eq!(text(&editor, cx), "Intro\n\n| B |\n| ---: |\n| 2 |\n| 4 |");
    cx.dispatch_action(Undo);
    assert_eq!(text(&editor, cx), original);
}

#[gpui::test]
fn a_table_fills_the_editor_width(cx: &mut TestAppContext) {
    let (editor, cx) = setup_live(TABLE, cx);
    caret_to(&editor, 0, cx);
    editor.read_with(cx, |e, _| {
        let layout = e.layout.as_ref().unwrap();
        let columns = &layout.lines[2].table.as_ref().unwrap().columns;
        let total = columns.iter().fold(gpui::px(0.0), |a, w| a + *w);
        let width = e.last_bounds.unwrap().size.width;
        assert!(
            (f32::from(total) - f32::from(width)).abs() < 1.0,
            "{total:?} vs {width:?}"
        );
    });
}

#[gpui::test]
fn a_wide_table_wraps_to_fit_the_editor_width(cx: &mut TestAppContext) {
    let long_cell = "word ".repeat(40);
    let wide = format!(
        "| OnCommissioningSessionEstablishmentError() | {long_cell} |\n|---|---|\n| MarkCommissioningComplete() | kIdle |"
    );
    let (editor, cx) = setup_live(&wide, cx);
    caret_to(&editor, 0, cx);
    editor.read_with(cx, |e, _| {
        let layout = e.layout.as_ref().unwrap();
        let header = &layout.lines[0];
        let columns = &header.table.as_ref().unwrap().columns;
        let total = columns.iter().fold(gpui::px(0.0), |a, w| a + *w);
        let width = e.last_bounds.unwrap().size.width;
        assert!(
            (f32::from(total) - f32::from(width)).abs() < 1.0,
            "{total:?} vs {width:?}"
        );
        assert!(
            header.height > header.line_height * 1.5,
            "expected wrapped header row to grow vertically, got {:?}",
            header.height
        );
    });
}

#[gpui::test]
fn tab_jumps_between_cells_and_never_inserts_text(cx: &mut TestAppContext) {
    let (editor, cx) = setup_live(TABLE, cx);
    caret_to(&editor, 9, cx); // header cell `a`
    for expected in [13, 29, 33] {
        // header `b`, then the next row (skipping the delimiter), then its second cell
        cx.dispatch_action(Tab);
        redraw(cx);
        assert_eq!(selection_of(&editor, cx).head, expected);
    }
    // at the last cell Tab adds a row (the table is written out in full, as after any
    // structural edit) and the caret goes to its first cell
    assert_eq!(text_of(&editor, cx), TABLE);
    cx.dispatch_action(Tab);
    redraw(cx);
    assert_eq!(
        text_of(&editor, cx),
        "intro\n\n| a | b |\n| --- | --- |\n| 1 | 2 |\n|  |  |"
    );
    assert_eq!(selection_of(&editor, cx).head, 42);
    // Shift+Tab goes back through the cells
    cx.dispatch_action(OutdentLine);
    redraw(cx);
    assert_eq!(selection_of(&editor, cx).head, 37);
    cx.dispatch_action(OutdentLine);
    redraw(cx);
    assert_eq!(selection_of(&editor, cx).head, 33);
    // one undo takes the new row (and the tidying of the table) back
    cx.dispatch_action(Undo);
    assert_eq!(text_of(&editor, cx), TABLE);
}

#[gpui::test]
fn clicking_a_cell_places_the_caret_in_its_source(cx: &mut TestAppContext) {
    let (editor, cx) = setup_live(TABLE, cx);
    caret_to(&editor, 0, cx);
    editor.read_with(cx, |e, _| {
        let layout = e.layout.as_ref().unwrap();
        let line = &layout.lines[4];
        let columns = &line.table.as_ref().unwrap().columns;
        // a point inside the second column of the last row: the `2` is at 33..34
        let at = gpui::point(
            columns[0] + gpui::px(1.0),
            line.y + line.pad_top + gpui::px(1.0),
        );
        let index = layout.index_for_position(at);
        assert!((33..=34).contains(&index), "got {index}");
        // a point far to the right snaps into the last cell
        let far = gpui::point(gpui::px(5000.0), at.y);
        assert!((33..=34).contains(&layout.index_for_position(far)));
    });
}

#[gpui::test]
fn enter_in_a_table_goes_down_a_row_and_adds_one_at_the_end(cx: &mut TestAppContext) {
    let (editor, cx) = setup_live(TABLE, cx);
    caret_to(&editor, 9, cx); // header cell `a`
    // the first body row, same column: nothing typed
    cx.dispatch_action(Enter);
    redraw(cx);
    assert_eq!(selection_of(&editor, cx).head, 29);
    assert_eq!(text_of(&editor, cx), TABLE);
    // in the last row a new row is added below, the caret in the same column
    cx.dispatch_action(Enter);
    redraw(cx);
    assert_eq!(
        text_of(&editor, cx),
        "intro\n\n| a | b |\n| --- | --- |\n| 1 | 2 |\n|  |  |"
    );
    assert_eq!(selection_of(&editor, cx).head, 42);
    // Undo takes the row (and the tidying) back in one step
    cx.dispatch_action(Undo);
    assert_eq!(text_of(&editor, cx), TABLE);
    // outside a table Enter is still a line break
    let (editor, cx) = setup_live("a\n\n| x |\n|---|", cx);
    caret_to(&editor, 1, cx);
    cx.dispatch_action(Enter);
    assert_eq!(text_of(&editor, cx), "a\n\n\n| x |\n|---|");
}

#[gpui::test]
fn enter_in_last_table_cell_exits_table(cx: &mut TestAppContext) {
    let (editor, cx) = setup_live(TABLE, cx);
    // Caret at end of last cell `2` (33..34).
    caret_to(&editor, 34, cx);
    cx.dispatch_action(Enter);
    redraw(cx);
    assert_eq!(text_of(&editor, cx), format!("{TABLE}\n\n"));
    assert_eq!(selection_of(&editor, cx).head, TABLE.len() + 2);
    assert!(editor.read_with(cx, |e, _| !e.in_table_cell()));
}

#[gpui::test]
fn backspace_in_empty_table_row_deletes_row_and_returns_to_previous_cell(cx: &mut TestAppContext) {
    let text = "| a | b |\n| --- | --- |\n| 1 | 2 |\n|  |  |";
    let (editor, cx) = setup_live(text, cx);
    let empty_cell = text.rfind("|  |").unwrap() + 1;
    caret_to(&editor, empty_cell, cx);
    cx.dispatch_action(Backspace);
    redraw(cx);
    assert_eq!(text_of(&editor, cx), "| a | b |\n| --- | --- |\n| 1 | 2 |");
    let after_two = text_of(&editor, cx).find('2').unwrap() + 1;
    assert_eq!(selection_of(&editor, cx).head, after_two);
    // Undo restores the empty row in one step.
    cx.dispatch_action(Undo);
    redraw(cx);
    assert_eq!(text_of(&editor, cx), text);
}

#[gpui::test]
fn table_stays_rendered_during_ime_composition(cx: &mut TestAppContext) {
    let (editor, cx) = setup_live(TABLE, cx);
    caret_to(&editor, 30, cx); // right after `1` in body row
    editor.update(cx, |e, cx| {
        e.marked_range = Some(29..30);
        e.version += 1;
        cx.notify();
    });
    redraw(cx);
    editor.read_with(cx, |e, _| {
        let layout = e.layout.as_ref().unwrap();
        assert!(
            layout.lines[4].table.is_some() && layout.lines[4].cells.len() == 2,
            "table row must stay rendered as cells during IME composition"
        );
        assert!(
            layout.lines[2].table.is_some() && layout.lines[2].cells.len() == 2,
            "header row must remain part of the rendered table"
        );
    });
}

#[gpui::test]
fn a_pipe_typed_in_a_cell_is_escaped_and_elsewhere_it_is_not(cx: &mut TestAppContext) {
    let (editor, cx) = setup_live(TABLE, cx);
    caret_to(&editor, 29, cx); // before the `1`
    cx.simulate_input("|");
    assert_eq!(
        text_of(&editor, cx),
        "intro\n\n| a | b |\n|---|---|\n| \\|1 | 2 |"
    );
    // in plain text it is just a pipe
    caret_to(&editor, 0, cx);
    cx.simulate_input("|");
    assert!(text_of(&editor, cx).starts_with("|intro"));
}

#[gpui::test]
fn a_table_edit_is_one_undo_step(cx: &mut TestAppContext) {
    let (editor, cx) = setup_live(TABLE, cx);
    caret_to(&editor, 29, cx);
    assert!(editor.update(cx, |e, cx| e.table_op(TableOp::InsertColumnRight, cx)));
    assert_eq!(
        text_of(&editor, cx),
        "intro\n\n| a |  | b |\n| --- | --- | --- |\n| 1 |  | 2 |"
    );
    // no table, no edit
    caret_to(&editor, 0, cx);
    assert!(!editor.update(cx, |e, cx| e.table_op(TableOp::InsertRowBelow, cx)));
    caret_to(&editor, 30, cx);
    cx.dispatch_action(Undo);
    assert_eq!(text_of(&editor, cx), TABLE);
}

#[gpui::test]
fn a_right_click_in_a_cell_puts_the_caret_there_and_asks_for_the_menu(cx: &mut TestAppContext) {
    let (editor, cx) = setup_live(TABLE, cx);
    caret_to(&editor, 0, cx);
    let (inside, outside) = editor.read_with(cx, |e, _| {
        let layout = e.layout.as_ref().unwrap();
        let line = &layout.lines[4];
        let columns = &line.table.as_ref().unwrap().columns;
        let origin = e.last_bounds.unwrap().origin;
        (
            origin + point(columns[0] + px(1.0), line.y + line.pad_top + px(1.0)),
            origin + point(px(5.0), px(1.0)),
        )
    });
    let right = |position| gpui::MouseDownEvent {
        button: MouseButton::Right,
        position,
        modifiers: gpui::Modifiers::default(),
        click_count: 1,
        first_mouse: false,
    };
    // on the intro text: no menu
    cx.update(|window, cx| {
        editor.update(cx, |e, cx| {
            e.on_right_mouse_down(&right(outside), window, cx)
        })
    });
    assert!(editor.update(cx, |e, _| e.take_table_menu()).is_none());
    // in the second column of the last row: the caret goes into that cell
    cx.update(|window, cx| {
        editor.update(cx, |e, cx| {
            e.on_right_mouse_down(&right(inside), window, cx)
        })
    });
    assert_eq!(editor.update(cx, |e, _| e.take_table_menu()), Some(inside));
    assert!((33..=34).contains(&selection_of(&editor, cx).head));
    assert!(editor.update(cx, |e, _| e.take_table_menu()).is_none());
}

#[gpui::test]
fn ragged_and_cjk_tables_do_not_panic(cx: &mut TestAppContext) {
    let text = "x\n\n| a |\n|---|\n| 你好 | 😀 | extra |\n\n| b | c |\n|---|---|\n| 1 |\n\n| d\\|e | f |\n|---|---|\n|||";
    let (editor, cx) = setup_live(text, cx);
    caret_to(&editor, 0, cx);
    editor.read_with(cx, |e, _| {
        assert!(
            e.layout
                .as_ref()
                .unwrap()
                .lines
                .iter()
                .any(|l| l.table.is_some())
        );
    });
    for at in [5, 20, 40, text.len()] {
        caret_to(&editor, at.min(text.len()), cx);
    }
    assert_eq!(text_of(&editor, cx), text);
}

#[gpui::test]
fn table_edits_change_only_typed_bytes(cx: &mut TestAppContext) {
    let (editor, cx) = setup_live(TABLE, cx);
    caret_to(&editor, 30, cx);
    cx.simulate_input("x");
    // the row is still shown as cells after the edit
    editor.read_with(cx, |e, _| {
        assert_eq!(e.layout.as_ref().unwrap().lines[4].cells.len(), 2);
    });
    let edited = text(&editor, cx);
    assert_eq!(edited.replacen('x', "", 1), TABLE);
    assert_eq!(edited.len(), TABLE.len() + 1);
}

#[gpui::test]
fn a_huge_table_falls_back_to_source(cx: &mut TestAppContext) {
    let mut text = String::from("| a |\n|---|\n");
    text.push_str(&"| 1 |\n".repeat(300));
    let (editor, cx) = setup_live(&text, cx);
    editor.read_with(cx, |e, _| {
        let lines = &e.layout.as_ref().unwrap().lines;
        assert!(
            lines
                .iter()
                .all(|l| l.cells.is_empty() && l.table.is_none())
        );
    });
    assert_eq!(shown(&editor, cx), text.split('\n').collect::<Vec<_>>());
}

/// A 1x1 PNG.
const PNG: &[u8] = &[
    0x89, 0x50, 0x4E, 0x47, 0x0D, 0x0A, 0x1A, 0x0A, 0x00, 0x00, 0x00, 0x0D, 0x49, 0x48, 0x44, 0x52,
    0x00, 0x00, 0x00, 0x01, 0x00, 0x00, 0x00, 0x01, 0x08, 0x06, 0x00, 0x00, 0x00, 0x1F, 0x15, 0xC4,
    0x89, 0x00, 0x00, 0x00, 0x0D, 0x49, 0x44, 0x41, 0x54, 0x78, 0xDA, 0x63, 0x64, 0x60, 0xF8, 0x5F,
    0x0F, 0x00, 0x02, 0x87, 0x01, 0x80, 0xEB, 0x47, 0xBA, 0x92, 0x00, 0x00, 0x00, 0x00, 0x49, 0x45,
    0x4E, 0x44, 0xAE, 0x42, 0x60, 0x82,
];

fn image_state(
    editor: &gpui::Entity<Editor>,
    source: &str,
    cx: &VisualTestContext,
) -> &'static str {
    editor.read_with(cx, |e, _| match e.images.borrow().get(source) {
        None => "none",
        Some(image::ImageState::Loading) => "loading",
        Some(image::ImageState::Ready { .. }) => "ready",
        Some(image::ImageState::Failed) => "failed",
    })
}

fn settle(cx: &mut VisualTestContext) {
    for _ in 0..3 {
        cx.run_until_parked();
        redraw(cx);
    }
}

#[gpui::test]
fn a_missing_image_shows_the_alt_text_placeholder(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let (editor, cx) = setup_live("![diagram](missing.png)\n\nbelow", cx);
    editor.update(cx, |e, cx| {
        e.set_base_dir(Some(dir.path().to_path_buf()), cx)
    });
    caret_to(&editor, 25, cx);
    settle(cx);
    assert_eq!(image_state(&editor, "missing.png", cx), "failed");
    editor.read_with(cx, |e, _| {
        let line = &e.layout.as_ref().unwrap().lines[0];
        assert!(line.image.is_none());
        assert!(
            line.shaped.is_some(),
            "the alt text is shown as a placeholder"
        );
        assert_eq!(
            line.display
                .as_ref()
                .unwrap()
                .block
                .image
                .as_ref()
                .unwrap()
                .alt,
            "diagram"
        );
        assert!(line.height < line.line_height * 2.0);
    });
}

#[gpui::test]
fn a_web_image_is_never_loaded(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let (editor, cx) = setup_live("![x](http://example.com/a.png)\n\nbelow", cx);
    editor.update(cx, |e, cx| {
        e.set_base_dir(Some(dir.path().to_path_buf()), cx)
    });
    caret_to(&editor, 32, cx);
    // it fails at once, without waiting for any load
    assert_eq!(
        image_state(&editor, "http://example.com/a.png", cx),
        "failed"
    );
    editor.read_with(cx, |e, _| {
        assert!(e.layout.as_ref().unwrap().lines[0].image.is_none());
    });
}

#[gpui::test]
fn a_real_png_gets_drawn_at_a_fitted_size(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(dir.path().join("p.png"), PNG).unwrap();
    let (editor, cx) = setup_live("![p](p.png)\n\nbelow", cx);
    editor.update(cx, |e, cx| {
        e.set_base_dir(Some(dir.path().to_path_buf()), cx)
    });
    caret_to(&editor, 13, cx);
    settle(cx);
    assert_eq!(image_state(&editor, "p.png", cx), "ready");
    editor.read_with(cx, |e, _| {
        let line = &e.layout.as_ref().unwrap().lines[0];
        let slot = line.image.as_ref().expect("the image is laid out");
        assert!(slot.width > Pixels::ZERO && slot.height > Pixels::ZERO);
        assert!(slot.height <= line.height);
    });
}

#[gpui::test]
fn a_double_click_on_a_drawn_picture_asks_to_show_it_larger(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(dir.path().join("p.png"), PNG).unwrap();
    let (editor, cx) = setup_live("![a picture](p.png)\n\nbelow", cx);
    editor.update(cx, |e, cx| {
        e.set_base_dir(Some(dir.path().to_path_buf()), cx)
    });
    caret_to(&editor, 22, cx);
    settle(cx);
    let inside = editor.read_with(cx, |e, _| {
        let layout = e.layout.as_ref().unwrap();
        let line = &layout.lines[0];
        let slot = line.image.as_ref().expect("the picture is drawn");
        let top = line.y + line.pad_top;
        let middle = point(
            line.x + px(image::INSET) + slot.width * 0.5,
            top + slot.height * 0.5,
        );
        assert_eq!(layout.image_at(middle), Some(0));
        // the inset is empty space, not the picture
        assert_eq!(layout.image_at(point(line.x, top)), None);
        // beside it, or below it, is not the picture
        assert_eq!(
            layout.image_at(point(line.x + px(image::INSET) + slot.width + px(5.0), top)),
            None
        );
        assert_eq!(
            layout.image_at(point(line.x, top + slot.height + px(5.0))),
            None
        );
        middle
    });
    // the caret on the picture's line does not turn it back into Markdown
    caret_to(&editor, 3, cx);
    settle(cx);
    assert!(editor.read_with(cx, |e, _| {
        e.layout.as_ref().unwrap().lines[0].image.is_some()
    }));
    assert!(editor.update(cx, |e, cx| e.enlarge_picture_at_local(inside, cx)));
    let shown = editor
        .update(cx, |e, _| e.take_enlarged())
        .expect("a picture to show");
    // its natural size in logical pixels (the test window scales), and its alt text
    assert!(shown.size.0 > 0.0 && shown.size.0 == shown.size.1);
    assert_eq!(shown.alt, "a picture");
    assert!(editor.update(cx, |e, _| e.take_enlarged()).is_none());
    // nowhere near a picture: nothing to show
    assert!(!editor.update(cx, |e, cx| {
        e.enlarge_picture_at_local(point(px(500.0), px(500.0)), cx)
    }));
}

#[gpui::test]
fn a_picture_stays_a_picture_when_selected_and_the_keys_act_on_it_whole(cx: &mut TestAppContext) {
    let (editor, cx) = setup_live("![p](p.png)\n\nbelow", cx);
    // a click can land anywhere in the hidden Markdown: the caret stands at the line's start
    caret_to(&editor, 5, cx);
    editor.update(cx, |e, _| e.snap_to_picture());
    assert_eq!(selection_of(&editor, cx).head, 0);
    assert_eq!(shown(&editor, cx)[0], "");
    assert!(editor.read_with(cx, |e, _| e.picture_line()).is_some());
    // Right goes to the next line, and Left comes back to the end of the one before
    cx.dispatch_action(Right);
    assert_eq!(selection_of(&editor, cx).head, 12);
    assert!(editor.read_with(cx, |e, _| e.picture_line()).is_none());
    // Enter opens the next line and nothing else
    caret_to(&editor, 0, cx);
    cx.dispatch_action(Enter);
    assert_eq!(text(&editor, cx), "![p](p.png)\n\n\nbelow");
    assert_eq!(selection_of(&editor, cx).head, 12);
    cx.dispatch_action(Undo);
    assert_eq!(text(&editor, cx), "![p](p.png)\n\nbelow");
    // typing starts on a new line below the picture
    caret_to(&editor, 0, cx);
    cx.simulate_input("x");
    assert_eq!(text(&editor, cx), "![p](p.png)\nx\n\nbelow");
    // Backspace removes the whole picture and keeps the (empty) line
    caret_to(&editor, 0, cx);
    cx.dispatch_action(Backspace);
    assert_eq!(text(&editor, cx), "\nx\n\nbelow");
    assert_eq!(selection_of(&editor, cx).head, 0);
    cx.dispatch_action(Undo);
    assert_eq!(text(&editor, cx), "![p](p.png)\nx\n\nbelow");
    // Delete does the same, and with a selection nothing special happens
    caret_to(&editor, 0, cx);
    cx.dispatch_action(Delete);
    assert_eq!(text(&editor, cx), "\nx\n\nbelow");
}

#[gpui::test]
fn an_image_inside_text_stays_text(cx: &mut TestAppContext) {
    let (editor, cx) = setup_live("see ![a](b.png)\n\nx", cx);
    caret_to(&editor, 17, cx);
    assert_eq!(shown(&editor, cx)[0], "see a");
    assert_eq!(image_state(&editor, "b.png", cx), "none");
    editor.read_with(cx, |e, _| {
        assert!(e.layout.as_ref().unwrap().lines[0].image.is_none());
    });
}

#[gpui::test]
fn the_image_line_with_the_caret_stays_a_picture_and_no_caret_is_drawn(cx: &mut TestAppContext) {
    let (editor, cx) = setup_live("![a](b.png)\n\nx", cx);
    caret_to(&editor, 3, cx);
    // no Markdown: the line shows nothing as text (the picture, or its alt text while it
    // is not there, is drawn by the layout), and the picture is the selected thing
    assert_eq!(shown(&editor, cx)[0], "");
    editor.read_with(cx, |e, _| {
        let layout = e.layout.as_ref().unwrap();
        assert_eq!(layout.picture_line_index(3), Some(0));
        assert!(
            layout.lines[0]
                .display
                .as_ref()
                .unwrap()
                .block
                .image
                .is_some()
        );
    });
    // the line below is not a picture
    caret_to(&editor, 14, cx);
    editor.read_with(cx, |e, _| {
        assert_eq!(e.layout.as_ref().unwrap().picture_line_index(14), None);
    });
}

#[gpui::test]
fn typing_backspace_and_undo(cx: &mut TestAppContext) {
    let (editor, cx) = setup("", cx);
    cx.simulate_input("ab");
    assert_eq!(text(&editor, cx), "ab");
    cx.dispatch_action(Backspace);
    assert_eq!(text(&editor, cx), "a");
    cx.dispatch_action(Undo);
    assert_eq!(text(&editor, cx), "ab");
    cx.dispatch_action(Redo);
    assert_eq!(text(&editor, cx), "a");
}

#[gpui::test]
fn changed_is_emitted_for_edits_not_moves(cx: &mut TestAppContext) {
    let (editor, cx) = setup("abc", cx);
    let changes = Rc::new(Cell::new(0));
    let seen = changes.clone();
    cx.update(|_, cx| {
        cx.subscribe(&editor, move |_, event: &EditorEvent, _| {
            if matches!(event, EditorEvent::Changed { .. }) {
                seen.set(seen.get() + 1);
            }
        })
        .detach();
    });
    cx.dispatch_action(DocEnd);
    cx.dispatch_action(Left);
    cx.dispatch_action(SelectAll);
    assert_eq!(changes.get(), 0);
    cx.dispatch_action(Backspace);
    assert_eq!(changes.get(), 1);
    assert_eq!(text(&editor, cx), "");
}

#[gpui::test]
fn copy_cut_and_paste(cx: &mut TestAppContext) {
    let (editor, cx) = setup("hello", cx);
    cx.dispatch_action(SelectAll);
    cx.dispatch_action(Copy);
    cx.dispatch_action(DocEnd);
    cx.dispatch_action(Paste);
    assert_eq!(text(&editor, cx), "hellohello");
    cx.dispatch_action(SelectAll);
    cx.dispatch_action(Cut);
    assert_eq!(text(&editor, cx), "");
    cx.dispatch_action(Paste);
    assert_eq!(text(&editor, cx), "hellohello");
}

#[gpui::test]
fn a_pasted_picture_is_handed_to_the_owner_but_text_wins(cx: &mut TestAppContext) {
    use diana_core::attachment::ImageSource;
    let (editor, cx) = setup("x", cx);
    let picture = gpui::Image::from_bytes(gpui::ImageFormat::Jpeg, vec![1, 2, 3]);
    cx.write_to_clipboard(ClipboardItem::new_image(&picture));
    cx.dispatch_action(Paste);
    let taken = editor.update(cx, |e, _| e.take_images());
    assert_eq!(
        taken,
        [ImageSource::Bytes {
            extension: "jpg".to_owned(),
            bytes: vec![1, 2, 3]
        }]
    );
    assert_eq!(text(&editor, cx), "x", "nothing was typed");
    assert!(editor.update(cx, |e, _| e.take_images()).is_empty());
    // words and a picture together: the words are pasted, the picture is not asked for
    cx.write_to_clipboard(ClipboardItem {
        entries: vec![
            ClipboardEntry::String(gpui::ClipboardString::new("words".to_owned())),
            ClipboardEntry::Image(picture),
        ],
    });
    cx.dispatch_action(Paste);
    assert_eq!(text(&editor, cx), "wordsx");
    assert!(editor.update(cx, |e, _| e.take_images()).is_empty());
}

#[gpui::test]
fn dropped_files_ask_for_storing_and_directories_are_ignored(cx: &mut TestAppContext) {
    use diana_core::attachment::ImageSource;
    let (editor, cx) = setup("abc", cx);
    let dir = tempfile::tempdir().unwrap();
    let files = ExternalPaths(
        [
            std::path::PathBuf::from("a.png"),
            std::path::PathBuf::from("notes.txt"),
            dir.path().to_path_buf(),
            std::path::PathBuf::from("b.JPG"),
        ]
        .into_iter()
        .collect(),
    );
    cx.update(|window, cx| editor.update(cx, |e, cx| e.drop_files(&files, window, cx)));
    let taken = editor.update(cx, |e, _| e.take_images());
    assert_eq!(
        taken,
        [
            ImageSource::File("a.png".into()),
            ImageSource::File("notes.txt".into()),
            ImageSource::File("b.JPG".into())
        ]
    );
    let only_dir = ExternalPaths([dir.path().to_path_buf()].into_iter().collect());
    cx.update(|window, cx| editor.update(cx, |e, cx| e.drop_files(&only_dir, window, cx)));
    assert!(editor.update(cx, |e, _| e.take_images()).is_empty());
}

#[gpui::test]
fn pasted_crlf_is_normalized(cx: &mut TestAppContext) {
    let (editor, cx) = setup("", cx);
    cx.write_to_clipboard(ClipboardItem::new_string(
        "a
b"
        .to_owned(),
    ));
    cx.dispatch_action(Paste);
    assert_eq!(
        text(&editor, cx),
        "a
b"
    );
}

#[gpui::test]
fn ime_composition_is_one_undo_step(cx: &mut TestAppContext) {
    let (editor, cx) = setup("", cx);
    editor.update_in(cx, |e, window, cx| {
        e.replace_and_mark_text_in_range(None, "n", None, window, cx);
        e.replace_and_mark_text_in_range(None, "ni", None, window, cx);
        assert!(e.marked_text_range(window, cx).is_some());
        e.replace_text_in_range(None, "你", window, cx);
        assert!(e.marked_text_range(window, cx).is_none());
    });
    assert_eq!(text(&editor, cx), "你");
    cx.dispatch_action(Undo);
    assert_eq!(text(&editor, cx), "");
}

#[gpui::test]
fn a_long_note_shapes_only_the_lines_near_the_screen(cx: &mut TestAppContext) {
    let long: String = (0..3000)
        .map(|i| {
            format!(
                "line {i}
"
            )
        })
        .collect();
    let (editor, cx) = setup(&long, cx);
    let (shaped, total) = editor.read_with(cx, |e, _| {
        let lines = &e.layout.as_ref().unwrap().lines;
        (
            lines.iter().filter(|l| l.shaped.is_some()).count(),
            lines.len(),
        )
    });
    assert_eq!(total, 3001);
    assert!(
        shaped > 0,
        "the caret line and the top of the note are shaped"
    );
    assert!(shaped < total / 4, "shaped {shaped} of {total} lines");
}

#[gpui::test]
fn utf16_ranges_cover_emoji(cx: &mut TestAppContext) {
    let (editor, cx) = setup("a😀b", cx);
    editor.update_in(cx, |e, window, cx| {
        let mut actual = None;
        // UTF-16 units 1..3 are the emoji
        let got = e.text_for_range(1..3, &mut actual, window, cx);
        assert_eq!(got.as_deref(), Some("😀"));
        assert_eq!(actual, Some(1..3));
    });
}

fn record_events(
    editor: &gpui::Entity<Editor>,
    cx: &mut VisualTestContext,
) -> Rc<RefCell<Vec<EditorEvent>>> {
    let seen = Rc::new(RefCell::new(Vec::new()));
    let sink = seen.clone();
    cx.update(|_, cx| {
        cx.subscribe(editor, move |_, e: &EditorEvent, _| {
            sink.borrow_mut().push(*e)
        })
        .detach();
    });
    seen
}

fn slash_query(editor: &gpui::Entity<Editor>, cx: &VisualTestContext) -> Option<String> {
    editor.read_with(cx, |e, _| e.slash().map(|t| t.query.clone()))
}

fn slash_events(seen: &Rc<RefCell<Vec<EditorEvent>>>) -> usize {
    seen.borrow()
        .iter()
        .filter(|e| **e == EditorEvent::Slash)
        .count()
}

#[gpui::test]
fn typing_a_slash_opens_the_menu_and_more_typing_filters_it(cx: &mut TestAppContext) {
    let (editor, cx) = setup_live("intro\n\n", cx);
    cx.dispatch_action(DocEnd);
    let seen = record_events(&editor, cx);
    cx.simulate_input("/");
    assert_eq!(slash_query(&editor, cx).as_deref(), Some(""));
    cx.simulate_input("ta");
    assert_eq!(slash_query(&editor, cx).as_deref(), Some("ta"));
    assert_eq!(slash_events(&seen), 3);
    // a query nothing matches closes it, and Enter is a plain newline again
    cx.simulate_input("zz");
    assert_eq!(slash_query(&editor, cx), None);
    cx.dispatch_action(Enter);
    assert_eq!(text(&editor, cx), "intro\n\n/tazz\n");
}

#[gpui::test]
fn moving_the_caret_away_or_deleting_the_slash_closes_the_menu(cx: &mut TestAppContext) {
    let (editor, cx) = setup_live("a\n", cx);
    cx.dispatch_action(DocEnd);
    cx.simulate_input("/h");
    assert!(slash_query(&editor, cx).is_some());
    cx.dispatch_action(Left);
    cx.dispatch_action(Left);
    assert_eq!(slash_query(&editor, cx), None);
    cx.dispatch_action(DocEnd);
    assert!(slash_query(&editor, cx).is_some());
    cx.dispatch_action(Backspace);
    cx.dispatch_action(Backspace);
    assert_eq!(slash_query(&editor, cx), None);
}

#[gpui::test]
fn no_menu_in_source_mode_in_code_or_with_a_selection(cx: &mut TestAppContext) {
    let (editor, cx) = setup("", cx);
    cx.simulate_input("/");
    assert_eq!(slash_query(&editor, cx), None, "source mode");

    let (editor, cx) = setup_live("```\n\n```", cx);
    caret_to(&editor, 4, cx);
    cx.simulate_input("/");
    assert_eq!(slash_query(&editor, cx), None, "inside a code block");

    let (editor, cx) = setup_live("/ab", cx);
    cx.dispatch_action(SelectAll);
    assert_eq!(slash_query(&editor, cx), None, "with a selection");
}

#[gpui::test]
fn an_open_menu_takes_up_down_enter_and_tab(cx: &mut TestAppContext) {
    let (editor, cx) = setup_live("a\nb\n", cx);
    cx.dispatch_action(DocEnd);
    cx.simulate_input("/");
    let seen = record_events(&editor, cx);
    let before = selection_of(&editor, cx);
    cx.dispatch_action(Up);
    cx.dispatch_action(Down);
    cx.dispatch_action(Enter);
    cx.dispatch_action(Tab);
    assert_eq!(
        *seen.borrow(),
        [
            EditorEvent::SlashKey(SlashKey::Up),
            EditorEvent::SlashKey(SlashKey::Down),
            EditorEvent::SlashKey(SlashKey::Accept),
            EditorEvent::SlashKey(SlashKey::Accept),
        ]
    );
    // nothing moved, nothing was typed
    assert_eq!(selection_of(&editor, cx), before);
    assert_eq!(text(&editor, cx), "a\nb\n/");
}

#[gpui::test]
fn without_a_menu_those_keys_act_normally(cx: &mut TestAppContext) {
    let (editor, cx) = setup_live("a\nb", cx);
    cx.dispatch_action(DocEnd);
    let seen = record_events(&editor, cx);
    cx.dispatch_action(Up);
    assert_eq!(selection_of(&editor, cx).head, 1);
    cx.dispatch_action(Tab);
    assert_eq!(text(&editor, cx), "a    \nb");
    assert!(
        seen.borrow()
            .iter()
            .all(|e| !matches!(e, EditorEvent::SlashKey(_)))
    );
}

#[gpui::test]
fn escape_closes_the_menu_for_this_slash_only(cx: &mut TestAppContext) {
    let (editor, cx) = setup_live("a\n", cx);
    cx.dispatch_action(DocEnd);
    cx.simulate_input("/h");
    cx.dispatch_action(Escape);
    assert_eq!(slash_query(&editor, cx), None);
    // more typing on the same slash does not bring it back
    cx.simulate_input("1");
    assert_eq!(slash_query(&editor, cx), None);
    // a new slash does
    cx.simulate_input(" /");
    assert_eq!(slash_query(&editor, cx).as_deref(), Some(""));
}

#[gpui::test]
fn running_a_command_replaces_the_query_in_one_undo_step(cx: &mut TestAppContext) {
    let (editor, cx) = setup_live("a\n\n", cx);
    cx.dispatch_action(DocEnd);
    cx.simulate_input("/h2");
    assert!(editor.update(cx, |e, cx| e.run_slash(SlashAction::Heading(2), cx)));
    assert_eq!(text(&editor, cx), "a\n\n## ");
    assert_eq!(slash_query(&editor, cx), None);
    assert_eq!(selection_of(&editor, cx), Selection::caret(6));
    cx.dispatch_action(Undo);
    assert_eq!(text(&editor, cx), "a\n\n/h2");
}

#[gpui::test]
fn the_table_command_selects_the_first_header(cx: &mut TestAppContext) {
    let (editor, cx) = setup_live("", cx);
    cx.simulate_input("/ta");
    assert!(editor.update(cx, |e, cx| e.run_slash(SlashAction::Table, cx)));
    assert!(text(&editor, cx).starts_with("| Column 1 |"));
    assert_eq!(
        selection_of(&editor, cx),
        Selection {
            anchor: 2,
            head: 10
        }
    );
}

#[gpui::test]
fn the_emoji_command_only_removes_the_query(cx: &mut TestAppContext) {
    let (editor, cx) = setup_live("x ", cx);
    cx.dispatch_action(DocEnd);
    cx.simulate_input("/emo");
    assert!(editor.update(cx, |e, cx| e.run_slash(SlashAction::Emoji, cx)));
    assert_eq!(text(&editor, cx), "x ");
    assert_eq!(selection_of(&editor, cx), Selection::caret(2));
    // with no menu open, running a command does nothing
    assert!(!editor.update(cx, |e, cx| e.run_slash(SlashAction::Emoji, cx)));
}

#[gpui::test]
fn the_menu_has_an_anchor_once_painted(cx: &mut TestAppContext) {
    let (editor, cx) = setup_live("line\n", cx);
    cx.dispatch_action(DocEnd);
    cx.simulate_input("/");
    redraw(cx);
    editor.read_with(cx, |e, _| {
        let anchor = e.slash_anchor().expect("an anchor");
        assert!(anchor.size.height > Pixels::ZERO);
        // below the first line
        assert!(anchor.origin.y > e.last_bounds.unwrap().origin.y);
    });
}

#[gpui::test]
fn block_creation_animates_across_all_styles_and_clears_on_undo_or_off(cx: &mut TestAppContext) {
    let (editor, cx) = setup_live("above\n\nbelow", cx);
    redraw(cx);

    // Plain typing and Enter do not arm block creation animations.
    caret_to(&editor, 6, cx);
    cx.simulate_input("plain");
    cx.dispatch_action(Enter);
    assert!(editor.read_with(cx, |e, _| e.anim.borrow().block_spawn.is_none()));
    cx.dispatch_action(Undo);
    cx.dispatch_action(Undo);

    // Every active style arms and paints cleanly across container, rule, and inline blocks.
    let actions = [
        SlashAction::CodeBlock,
        SlashAction::Table,
        SlashAction::Callout,
        SlashAction::Divider,
        SlashAction::Heading(2),
    ];
    for (i, &style) in [
        BlockAnimStyle::Clip,
        BlockAnimStyle::Spring,
        BlockAnimStyle::Wipe,
        BlockAnimStyle::Stagger,
        BlockAnimStyle::Pulse,
    ]
    .iter()
    .enumerate()
    {
        cx.update(|_, cx| cx.set_global(BlockAnim(style)));
        caret_to(&editor, 6, cx);
        cx.simulate_input("/");
        let action = actions[i % actions.len()];
        assert!(editor.update(cx, |e, cx| e.run_slash(action, cx)));
        assert_eq!(
            editor.read_with(cx, |e, _| e.anim.borrow().block_spawn.map(|s| s.style)),
            Some(style)
        );
        // First paint renders t = 0.0, subsequent paints step smoothly without panicking.
        redraw(cx);
        redraw(cx);
        // Undo immediately cancels any in-flight creation animation.
        cx.dispatch_action(Undo);
        assert!(editor.read_with(cx, |e, _| e.anim.borrow().block_spawn.is_none()));
        cx.dispatch_action(Undo);
    }

    // `Off` disables block creation animations completely.
    cx.update(|_, cx| cx.set_global(BlockAnim(BlockAnimStyle::Off)));
    caret_to(&editor, 6, cx);
    cx.simulate_input("/");
    assert!(editor.update(cx, |e, cx| e.run_slash(SlashAction::CodeBlock, cx)));
    assert!(editor.read_with(cx, |e, _| e.anim.borrow().block_spawn.is_none()));
    cx.dispatch_action(Undo);
    cx.dispatch_action(Undo);

    // Standalone image attachments arm an Image spawn, while non-image file links do not.
    cx.update(|_, cx| cx.set_global(BlockAnim(BlockAnimStyle::Clip)));
    caret_to(&editor, 6, cx);
    assert!(editor.update(cx, |e, cx| {
        e.insert_attachments(&["[spec.pdf](assets/spec.pdf)".to_owned()], cx)
    }));
    assert!(editor.read_with(cx, |e, _| e.anim.borrow().block_spawn.is_none()));
    cx.dispatch_action(Undo);

    caret_to(&editor, 6, cx);
    assert!(editor.update(cx, |e, cx| {
        e.insert_attachments(&["![diagram](assets/diagram.png)".to_owned()], cx)
    }));
    assert!(editor.read_with(cx, |e, _| {
        matches!(
            e.anim.borrow().block_spawn.map(|s| s.kind),
            Some(block_anim::SpawnKind::Image { line_count: 1, .. })
        )
    }));
    redraw(cx);
}

#[gpui::test]
fn block_delete_animates_with_clip_and_spring_and_respects_off(cx: &mut TestAppContext) {
    let (editor, cx) = setup_live("# Top\n\nMiddle block\n\nBottom block", cx);
    redraw(cx);

    // Clip style arms a Clip delete animation and paints cleanly.
    cx.update(|_, cx| cx.set_global(BlockAnim(BlockAnimStyle::Clip)));
    editor.update(cx, |e, cx| e.delete_block(1, cx));
    assert!(editor.read_with(cx, |e, _| {
        e.anim
            .borrow()
            .block_delete
            .as_ref()
            .is_some_and(|d| d.style == block_anim::DeleteStyle::Clip)
    }));
    redraw(cx);
    cx.dispatch_action(Undo);
    assert!(editor.read_with(cx, |e, _| e.anim.borrow().block_delete.is_none()));
    redraw(cx);

    // Spring style arms a Spring delete animation.
    cx.update(|_, cx| cx.set_global(BlockAnim(BlockAnimStyle::Spring)));
    editor.update(cx, |e, cx| e.delete_block(1, cx));
    assert!(editor.read_with(cx, |e, _| {
        e.anim
            .borrow()
            .block_delete
            .as_ref()
            .is_some_and(|d| d.style == block_anim::DeleteStyle::Spring)
    }));
    redraw(cx);
    cx.dispatch_action(Undo);
    redraw(cx);

    // Off disables block deletion animations.
    cx.update(|_, cx| cx.set_global(BlockAnim(BlockAnimStyle::Off)));
    editor.update(cx, |e, cx| e.delete_block(1, cx));
    assert!(editor.read_with(cx, |e, _| e.anim.borrow().block_delete.is_none()));
}

#[gpui::test]
fn backspace_deletes_empty_code_block_fences_with_animation(cx: &mut TestAppContext) {
    let (editor, cx) = setup_live("Before\n\n```rust\n\n```\n\nAfter", cx);
    cx.update(|_, cx| cx.set_global(BlockAnim(BlockAnimStyle::Clip)));
    redraw(cx);

    // Backspace on the empty body line deletes both opening and closing fences together.
    let body_pos = "Before\n\n```rust\n".len();
    caret_to(&editor, body_pos, cx);
    cx.dispatch_action(Backspace);
    assert_eq!(text_of(&editor, cx), "Before\n\n\n\nAfter");
    assert!(editor.read_with(cx, |e, _| e.anim.borrow().block_delete.is_some()));
    redraw(cx);

    // Undo restores the block; Backspace on the language tag only edits the tag.
    cx.dispatch_action(Undo);
    assert_eq!(text_of(&editor, cx), "Before\n\n```rust\n\n```\n\nAfter");
    let lang_end = "Before\n\n```rust".len();
    caret_to(&editor, lang_end, cx);
    cx.dispatch_action(Backspace);
    assert_eq!(text_of(&editor, cx), "Before\n\n```rus\n\n```\n\nAfter");

    // Non-empty code block keeps its fences on Backspace.
    let (editor2, cx2) = setup_live("```\nabc\n```", cx);
    redraw(cx2);
    caret_to(&editor2, "```\na".len(), cx2);
    cx2.dispatch_action(Backspace);
    assert_eq!(text_of(&editor2, cx2), "```\nbc\n```");
}

#[gpui::test]
fn code_block_keeps_its_box_during_ime_composition(cx: &mut TestAppContext) {
    let (editor, cx) = setup_live("```\nhello\n```", cx);
    // Composing on the opening fence (```c) keeps all 3 lines inside one CodeBox.
    caret_to(&editor, 3, cx);
    cx.update(|window, cx| {
        editor.update(cx, |editor, cx| {
            editor.replace_and_mark_text_in_range(None, "c", Some(1..1), window, cx);
        });
    });
    redraw(cx);
    editor.read_with(cx, |e, _| {
        let layout = e.layout.as_ref().expect("laid out");
        assert_eq!(layout.code_boxes.len(), 1);
        assert_eq!(
            (layout.code_boxes[0].first, layout.code_boxes[0].last),
            (0, 2)
        );
        assert_eq!(layout.lines[0].code, diana_core::display::CodeLine::Fence);
        assert_eq!(layout.lines[1].code, diana_core::display::CodeLine::Content);
        assert_eq!(layout.lines[2].code, diana_core::display::CodeLine::Fence);
    });

    // Composing on a content line inside the code block also keeps one unbroken CodeBox.
    cx.update(|window, cx| {
        editor.update(cx, |editor, cx| {
            editor.replace_text_in_range(None, "rust", window, cx);
        });
    });
    let content_end = text(&editor, cx).find("\n```").unwrap();
    caret_to(&editor, content_end, cx);
    cx.update(|window, cx| {
        editor.update(cx, |editor, cx| {
            editor.replace_and_mark_text_in_range(None, "z", Some(1..1), window, cx);
        });
    });
    redraw(cx);
    editor.read_with(cx, |e, _| {
        let layout = e.layout.as_ref().expect("laid out");
        assert_eq!(layout.code_boxes.len(), 1);
        assert_eq!(
            (layout.code_boxes[0].first, layout.code_boxes[0].last),
            (0, 2)
        );
        assert_eq!(layout.lines[1].code, diana_core::display::CodeLine::Content);
    });
}

#[gpui::test]
fn heading_keeps_font_size_during_ime_composition(cx: &mut TestAppContext) {
    let (editor, cx) = setup_live("# \nbody", cx);
    caret_to(&editor, 2, cx);
    redraw(cx);
    let (heading_lh, body_lh) = editor.read_with(cx, |e, _| {
        let layout = e.layout.as_ref().expect("laid out");
        assert_eq!(
            layout.lines[0].display.as_deref().map(|d| d.heading),
            Some(1)
        );
        (layout.lines[0].line_height, layout.lines[1].line_height)
    });
    assert!(heading_lh > body_lh, "heading should be taller than body");

    // Start IME composition right after `# `: heading level and font metrics must stay stable.
    cx.update(|window, cx| {
        editor.update(cx, |editor, cx| {
            editor.replace_and_mark_text_in_range(None, "ni", Some(2..2), window, cx);
        });
    });
    redraw(cx);
    editor.read_with(cx, |e, _| {
        let layout = e.layout.as_ref().expect("laid out");
        assert_eq!(
            layout.lines[0].display.as_deref().map(|d| d.heading),
            Some(1),
            "heading level must remain 1 during IME composition"
        );
        assert_eq!(
            layout.lines[0].line_height, heading_lh,
            "heading line height must not shrink to body size during IME composition"
        );
    });
}

#[gpui::test]
fn backspace_deletes_empty_callout_all_the_way(cx: &mut TestAppContext) {
    // Fresh `/callout` (`> [!tip] \n> `) is removed on a single Backspace at the empty title.
    let (editor, cx) = setup_live("Before\n\n", cx);
    cx.dispatch_action(DocEnd);
    cx.simulate_input("/callout");
    assert!(editor.update(cx, |e, cx| e.run_slash(SlashAction::Callout, cx)));
    assert_eq!(text(&editor, cx), "Before\n\n> [!tip] \n> ");
    cx.dispatch_action(Backspace);
    assert_eq!(text(&editor, cx), "Before\n\n");

    // Holding Backspace from the end of a populated callout clears body -> title -> callout.
    let (editor, cx) = setup_live("Top\n> [!tip] Hi\n> A", cx);
    cx.dispatch_action(DocEnd);
    for _ in 0..7 {
        cx.dispatch_action(Backspace);
    }
    assert_eq!(text(&editor, cx), "Top");
}

#[gpui::test]
fn callout_fold_and_unfold_animate_smoothly(cx: &mut TestAppContext) {
    let (editor, cx) = setup_live("> [!tip]+ Title\n> Body line 1\n> Body line 2\n\nAfter", cx);
    redraw(cx);
    // Fold
    editor.update(cx, |e, cx| e.toggle_callout_fold(0, cx));
    assert!(editor.read_with(cx, |e, _| {
        e.anim
            .borrow()
            .callout_fold
            .as_ref()
            .is_some_and(|a| a.folding)
    }));
    redraw(cx);
    redraw(cx);
    assert!(editor.read_with(cx, |e, _| {
        e.layout.as_ref().unwrap().callout_boxes[0].folded
    }));

    // Unfold
    editor.update(cx, |e, cx| e.toggle_callout_fold(0, cx));
    assert!(editor.read_with(cx, |e, _| {
        e.anim
            .borrow()
            .callout_fold
            .as_ref()
            .is_some_and(|a| !a.folding)
    }));
    redraw(cx);
    redraw(cx);
    assert!(editor.read_with(cx, |e, _| {
        !e.layout.as_ref().unwrap().callout_boxes[0].folded
    }));
}

#[gpui::test]
fn typing_sound_events_match_keystrokes_and_stay_silent_on_non_typing(cx: &mut TestAppContext) {
    let (editor, cx) = setup_live("", cx);
    let sounds = Rc::new(RefCell::new(Vec::<TypeSoundKind>::new()));
    let recorded = Rc::clone(&sounds);
    let _sub = cx.update(|_, cx| {
        cx.subscribe(&editor, move |_, event: &EditorEvent, _| {
            if let EditorEvent::TypeSound(kind) = *event {
                recorded.borrow_mut().push(kind);
            }
        })
    });

    cx.simulate_input("a");
    cx.simulate_input(" ");
    cx.dispatch_action(Enter);
    cx.dispatch_action(Tab);
    cx.dispatch_action(Backspace);
    assert_eq!(
        *sounds.borrow(),
        vec![
            TypeSoundKind::Key,
            TypeSoundKind::Space,
            TypeSoundKind::Enter,
            TypeSoundKind::Space,
            TypeSoundKind::Backspace,
        ]
    );

    // Non-typing actions stay silent.
    sounds.borrow_mut().clear();
    cx.dispatch_action(Left);
    cx.dispatch_action(Right);
    cx.dispatch_action(Undo);
    cx.dispatch_action(Redo);
    cx.dispatch_action(FormatBold);
    assert!(sounds.borrow().is_empty());

    // IME composition: growing -> Key, shrinking -> Backspace, committing -> Space.
    sounds.borrow_mut().clear();
    cx.update(|window, cx| {
        editor.update(cx, |e, cx| {
            use gpui::EntityInputHandler as _;
            e.replace_and_mark_text_in_range(None, "n", None, window, cx);
            e.replace_and_mark_text_in_range(None, "ni", None, window, cx);
            e.replace_and_mark_text_in_range(None, "n", None, window, cx);
            e.replace_text_in_range(None, "你", window, cx);
        });
    });
    assert_eq!(
        *sounds.borrow(),
        vec![
            TypeSoundKind::Key,
            TypeSoundKind::Key,
            TypeSoundKind::Backspace,
            TypeSoundKind::Space,
        ]
    );
}

#[gpui::test]
fn callout_visual_span_and_nested_code_selection_bounds(cx: &mut TestAppContext) {
    let md = concat!(
        "> [!tip]+\n",
        "> body paragraph\n",
        ">\n",
        "> ```rust\n",
        "> fn main() {\n",
        ">     println!(\"hi\");\n",
        "> }\n",
        "> ```\n",
        "\n",
        "## Next\n",
    );
    let (editor, cx) = setup_live(md, cx);
    editor.read_with(cx, |e, _| {
        let layout = e.layout.as_ref().unwrap();
        let callout = &layout.callout_boxes[0];
        assert!(callout.last > callout.first);

        // Header block (index 0) expands to cover the whole callout card.
        let (first, last, top, bottom) = layout.block_visual_span(0).unwrap();
        assert_eq!(first, callout.first);
        assert_eq!(last, callout.last);
        assert!(bottom >= callout.bottom);
        assert!(bottom > layout.block_boxes[0].bottom);
        assert!(layout.enclosing_callout(&layout.block_boxes[0]).is_none());

        // Child blocks inside the callout keep their own span and report their enclosing callout.
        let child = &layout.block_boxes[1];
        let (c_first, c_last, _, _) = layout.block_visual_span(child.index).unwrap();
        assert_eq!((c_first, c_last), (child.first, child.last));
        assert_eq!(
            layout.enclosing_callout(child).map(|c| c.start),
            Some(callout.start)
        );

        // Selection inside the nested code block stays within its inner text column.
        let fn_start = md.find("fn main").unwrap();
        let print_end = md.find("println").unwrap() + 7;
        let editor_w = e.last_bounds.unwrap().size.width;
        let rects = layout.selection_rects(fn_start, print_end, editor_w);
        assert!(!rects.is_empty());
        for rect in &rects {
            assert!(
                rect.origin.x + rect.size.width < editor_w,
                "nested code selection rect should stay inside callout/code box"
            );
        }

        // block_vertical_bounds matches the expanded callout span.
        let (win_top, win_bottom) = e.block_vertical_bounds(0).unwrap();
        let origin_y = e.last_bounds.unwrap().origin.y;
        assert_eq!(win_top, origin_y + top);
        assert_eq!(win_bottom, origin_y + bottom);
    });

    // When folded, the callout visual span shrinks to the header height.
    editor.update(cx, |e, cx| e.toggle_callout_fold(0, cx));
    redraw(cx);
    redraw(cx);
    editor.read_with(cx, |e, _| {
        let layout = e.layout.as_ref().unwrap();
        let callout = &layout.callout_boxes[0];
        assert!(callout.folded);
        let (_, _, _, bottom) = layout.block_visual_span(0).unwrap();
        let header = &layout.lines[callout.first];
        assert_eq!(bottom, header.y + header.height);
        // Folded callouts do not accept drop-into targets.
        assert!(matches!(
            layout.hit_drop_target(callout.bottom, 3, false),
            Some(block_edit::DropTarget::TopLevel { .. })
        ));
    });

    // Unfold and verify hit_drop_target + drop_indicator distinguish inside-bottom vs outside-below.
    editor.update(cx, |e, cx| e.toggle_callout_fold(0, cx));
    redraw(cx);
    redraw(cx);
    editor.read_with(cx, |e, _| {
        let layout = e.layout.as_ref().unwrap();
        let callout = &layout.callout_boxes[0];
        assert!(!callout.folded);
        let metrics = BlockMetrics::new(px(15.0));
        let editor_w = e.last_bounds.unwrap().size.width;

        // Inside bottom of callout -> InsideCallout at end, indented indicator + callout highlight.
        let target_in = layout.hit_drop_target(callout.bottom - px(2.0), 3, false);
        assert_eq!(
            target_in,
            Some(block_edit::DropTarget::InsideCallout {
                callout: 0,
                before: 3,
            })
        );
        assert_eq!(
            layout.callout_expand_anchor(target_in.unwrap()),
            Some((callout.start, callout.last + 1))
        );
        let ind_in = layout
            .drop_indicator(target_in.unwrap(), editor_w, &metrics, Pixels::ZERO)
            .unwrap();
        assert_eq!(ind_in.highlight_callout, Some(callout.start));
        assert!(ind_in.left > Pixels::ZERO);
        assert!(ind_in.y < callout.bottom);

        // Expanded callout shifts the bottom indicator down cleanly inside the expanded pocket.
        let ind_expanded = layout
            .drop_indicator(target_in.unwrap(), editor_w, &metrics, px(24.0))
            .unwrap();
        assert!(ind_expanded.y > ind_in.y);
        assert!(ind_expanded.y < callout.bottom + px(24.0));

        // Just below callout.bottom -> TopLevel after callout, full-width indicator + no highlight.
        let target_out = layout.hit_drop_target(callout.bottom + px(4.0), 3, false);
        assert_eq!(
            target_out,
            Some(block_edit::DropTarget::TopLevel { before: 3 })
        );
        assert_eq!(layout.callout_expand_anchor(target_out.unwrap()), None);
        let ind_out = layout
            .drop_indicator(target_out.unwrap(), editor_w, &metrics, Pixels::ZERO)
            .unwrap();
        assert_eq!(ind_out.highlight_callout, None);
        assert_eq!(ind_out.left, Pixels::ZERO);
        assert!(ind_out.y > callout.bottom);

        // Dragging another callout (block 0) never targets InsideCallout.
        assert!(matches!(
            layout.hit_drop_target(callout.bottom - px(2.0), 0, false),
            Some(block_edit::DropTarget::TopLevel { .. })
        ));
    });
}

#[gpui::test]
fn editable_canvas_svg_shows_hover_edit_button_while_plain_svg_does_not(cx: &mut TestAppContext) {
    use diana_core::canvas::{
        CanvasDoc, CornerRadius, ElementKind, ElementStyle, StrokeFeel, Vec2, to_svg,
    };

    let dir = tempfile::tempdir().unwrap();
    let mut doc = CanvasDoc::new(StrokeFeel::Crisp);
    doc.push(
        ElementKind::Rect {
            origin: Vec2::new(0.0, 0.0),
            size: Vec2::new(120.0, 80.0),
            radius: CornerRadius::Medium,
        },
        ElementStyle::default(),
    );
    let canvas_svg = to_svg(&doc, false).unwrap();
    let plain_svg = r#"<svg xmlns="http://www.w3.org/2000/svg" width="120" height="80"><rect width="120" height="80" fill="red"/></svg>"#;

    let canvas_path = dir.path().join("drawing.svg");
    let plain_path = dir.path().join("plain.svg");
    std::fs::write(&canvas_path, &canvas_svg).unwrap();
    std::fs::write(&plain_path, plain_svg).unwrap();

    let (editor, cx) = setup_live("![](drawing.svg)\n\n![](plain.svg)\n\nbelow", cx);
    let edited_events = std::rc::Rc::new(std::cell::Cell::new(0usize));
    let seen = edited_events.clone();
    cx.update(|_, cx| {
        cx.subscribe(&editor, move |_, event: &EditorEvent, _| {
            if *event == EditorEvent::EditDrawing {
                seen.set(seen.get() + 1);
            }
        })
        .detach();
    });
    editor.update(cx, |e, cx| {
        e.set_base_dir(Some(dir.path().to_path_buf()), cx)
    });
    let end = editor.read_with(cx, |e, _| e.doc().text().len());
    caret_to(&editor, end, cx);
    settle(cx);

    // Verify metadata detection differentiates Diana canvas SVGs from ordinary SVGs.
    editor.read_with(cx, |e, _| {
        let store = e.images.borrow();
        assert!(store.editable_canvas("drawing.svg"));
        assert!(!store.editable_canvas("plain.svg"));
    });

    // Hovering the plain SVG produces no EditDrawing control.
    let plain_center = editor.read_with(cx, |e, _| {
        let bounds = e.last_bounds.unwrap();
        let line = &e.layout.as_ref().unwrap().lines[2];
        let slot = line.image.as_ref().unwrap();
        bounds.origin
            + point(
                line.x + px(image::INSET) + slot.width * 0.5,
                line.y + line.pad_top + slot.height * 0.5,
            )
    });
    cx.simulate_mouse_move(plain_center, None, gpui::Modifiers::default());
    redraw(cx);
    editor.read_with(cx, |e, _| {
        assert!(
            !e.block_controls
                .iter()
                .any(|b| matches!(b.action, BlockAction::EditDrawing(_))),
            "plain SVGs must not show an Edit drawing button"
        );
    });

    // Hovering the Diana canvas SVG shows the EditDrawing button at its top-right corner;
    // clicking it emits EditorEvent::EditDrawing without moving the caret.
    let canvas_center = editor.read_with(cx, |e, _| {
        let bounds = e.last_bounds.unwrap();
        let line = &e.layout.as_ref().unwrap().lines[0];
        let slot = line.image.as_ref().unwrap();
        bounds.origin
            + point(
                line.x + px(image::INSET) + slot.width * 0.5,
                line.y + line.pad_top + slot.height * 0.5,
            )
    });
    cx.simulate_mouse_move(canvas_center, None, gpui::Modifiers::default());
    redraw(cx);
    let btn_center = editor.read_with(cx, |e, _| {
        e.block_controls
            .iter()
            .find(|b| matches!(b.action, BlockAction::EditDrawing(0)))
            .expect("canvas SVG must show an Edit drawing button on hover")
            .bounds
            .center()
    });
    cx.simulate_mouse_move(btn_center, None, gpui::Modifiers::default());
    redraw(cx);
    cx.simulate_mouse_down(
        btn_center,
        gpui::MouseButton::Left,
        gpui::Modifiers::default(),
    );
    cx.simulate_mouse_up(
        btn_center,
        gpui::MouseButton::Left,
        gpui::Modifiers::default(),
    );
    cx.run_until_parked();

    assert_eq!(edited_events.get(), 1);
    assert_eq!(
        editor.update(cx, |e, _| e.take_edit_drawing()),
        Some(canvas_path.clone())
    );
    assert_eq!(
        editor.read_with(cx, |e, _| e.doc().selection().head),
        end,
        "clicking Edit drawing must not move the caret"
    );

    // Double-clicking the canvas SVG (away from the Edit button) still opens the lightbox.
    let dbl = gpui::MouseDownEvent {
        button: gpui::MouseButton::Left,
        position: canvas_center,
        modifiers: gpui::Modifiers::default(),
        click_count: 2,
        first_mouse: false,
    };
    cx.update(|window, cx| editor.update(cx, |e, cx| e.on_mouse_down(&dbl, window, cx)));
    cx.run_until_parked();
    assert!(
        editor.update(cx, |e, _| e.take_enlarged()).is_some(),
        "double-click on a canvas picture must still open the lightbox"
    );
}

#[gpui::test]
fn pasting_tsv_converts_to_gfm_table_in_live_and_source_and_paste_plain_stays_raw(
    cx: &mut TestAppContext,
) {
    let tsv = "ID\t字段\t类型\n0\tScheduleHandle\toctstr\n1\tBuiltIn\tbool\n";
    let expected = "| ID | 字段 | 类型 |\n| --- | --- | --- |\n| 0 | ScheduleHandle | octstr |\n| 1 | BuiltIn | bool |";

    // Live mode: Ctrl+V converts TSV into a rendered GFM table in one undo step.
    let (editor, cx) = setup_live("", cx);
    cx.write_to_clipboard(ClipboardItem::new_string(tsv.to_owned()));
    cx.dispatch_action(Paste);
    settle(cx);
    assert_eq!(text_of(&editor, cx), expected);
    assert_eq!(
        editor.read_with(cx, |e, _| e.layout.as_ref().unwrap().table_boxes.len()),
        1
    );
    cx.dispatch_action(Undo);
    assert_eq!(text_of(&editor, cx), "");

    // Ctrl+Shift+V (PastePlain) keeps the raw TSV verbatim.
    cx.dispatch_action(PastePlain);
    assert_eq!(text_of(&editor, cx), tsv);

    // Source mode: Ctrl+V also converts TSV outside code blocks, but keeps code blocks verbatim.
    let (src_editor, src_cx) = setup("", cx);
    src_cx.write_to_clipboard(ClipboardItem::new_string(tsv.to_owned()));
    src_cx.dispatch_action(Paste);
    assert_eq!(text_of(&src_editor, src_cx), expected);

    let (code_editor, code_cx) = setup("```\n\n```", cx);
    code_editor.update(code_cx, |e, _| {
        e.doc_mut().set_selection(diana_core::Selection::caret(4));
    });
    code_cx.write_to_clipboard(ClipboardItem::new_string(tsv.to_owned()));
    code_cx.dispatch_action(Paste);
    assert_eq!(text_of(&code_editor, code_cx), format!("```\n{tsv}\n```"));
}

#[gpui::test]
fn adjacent_callouts_render_as_two_separate_cards_and_blocks_drag_into_list_items(
    cx: &mut TestAppContext,
) {
    // Adjacent callouts without a blank line must render as two distinct callout boxes.
    let callouts = "> [!tip] First\n> body 1\n> [!note] Second\n> body 2\n";
    let (editor, cx) = setup_live(callouts, cx);
    let end = editor.read_with(cx, |e, _| e.doc().text().len());
    caret_to(&editor, end, cx);
    settle(cx);
    editor.read_with(cx, |e, _| {
        let layout = e.layout.as_ref().unwrap();
        assert_eq!(layout.callout_boxes.len(), 2);
        assert_eq!(layout.callout_boxes[0].title, "First");
        assert_eq!(layout.callout_boxes[1].title, "Second");
        assert!(layout.callout_boxes[1].top > layout.callout_boxes[0].bottom);
    });

    // Dragging a block horizontally into a list item's text column targets InsideList with an
    // indented drop indicator and nests the block inside the list item on drop.
    let list_doc = "- Item 1\n- Item 2\n```rust\nfn main() {}\n```\n";
    let (editor, cx) = setup_live(list_doc, cx);
    settle(cx);
    let (target_nested, target_top) = editor.read_with(cx, |e, _| {
        let layout = e.layout.as_ref().unwrap();
        let metrics = BlockMetrics::new(px(15.0));
        let editor_w = e.last_bounds.unwrap().size.width;
        let item1 = &layout.block_boxes[0];
        let item2 = &layout.block_boxes[1];
        let mid_y = (item1.bottom + item2.top) * 0.5;
        let item1_x = item1.list_text_x;
        assert!(item1_x > Pixels::ZERO);

        let nested = layout
            .hit_drop_target_at(gpui::point(item1_x + px(12.0), mid_y), 2, false)
            .unwrap();
        assert_eq!(
            nested,
            block_edit::DropTarget::InsideList {
                list_item: 0,
                before: 1,
            }
        );
        let ind = layout
            .drop_indicator(nested, editor_w, &metrics, Pixels::ZERO)
            .unwrap();
        assert_eq!(ind.left, item1_x);

        let top = layout
            .hit_drop_target_at(gpui::point(px(2.0), mid_y), 2, false)
            .unwrap();
        assert_eq!(top, block_edit::DropTarget::TopLevel { before: 1 });
        (nested, top)
    });
    let _ = target_top;
    editor.update(cx, |e, cx| e.move_block_to(2, target_nested, cx));
    assert_eq!(
        text_of(&editor, cx),
        "- Item 1\n  ```rust\n  fn main() {}\n  ```\n- Item 2\n"
    );
}

#[gpui::test]
fn mouse_drag_after_stale_layout_edit_never_panics_on_cjk_char_boundary(cx: &mut TestAppContext) {
    // Reproduce the crash where auto-spacing inserts a space on line 0 during `on_mouse_down`
    // (leaving `self.layout` one version behind while shifting `'。'` by +1 byte) and a mouse
    // move fires before the next paint frame.
    let (editor, cx) = setup_live("第1\n测试中文句号。", cx);
    caret_to(&editor, "第1".len(), cx);
    cx.simulate_input("章");
    redraw(cx);

    let (line1_mid, line1_end) = editor.read_with(cx, |e, _| {
        let bounds = e.last_bounds.unwrap();
        let layout = e.layout.as_ref().unwrap();
        let line1 = &layout.lines[1];
        let y = bounds.origin.y + line1.y + line1.line_height * 0.5;
        (
            point(bounds.origin.x + px(12.0), y),
            point(bounds.origin.x + px(400.0), y),
        )
    });

    // Trigger `on_mouse_down` on line 1 (which runs auto-space on line 0 -> `"第 1 章\n测试中文句号。"`,
    // bumping `version` ahead of `layout_version`) and immediately drag to the end of line 1
    // before GPUI has repainted the layout.
    editor.update_in(cx, |e, window, cx| {
        let down = gpui::MouseDownEvent {
            button: MouseButton::Left,
            position: line1_mid,
            modifiers: Modifiers::none(),
            click_count: 1,
            first_mouse: false,
        };
        e.on_mouse_down(&down, window, cx);
        assert_ne!(e.layout_version, e.version);
        // Verify the stale layout's raw offset actually falls inside the multi-byte `'。'`.
        let raw_stale = e
            .layout
            .as_ref()
            .unwrap()
            .index_for_position(line1_end - e.last_bounds.unwrap().origin);
        assert!(
            !e.doc.text().is_char_boundary(raw_stale),
            "expected stale raw offset {raw_stale} to land inside a multi-byte char in {:?}",
            e.doc.text()
        );
        let drag = e.drag.expect("drag started");
        e.last_mouse = line1_end;
        e.extend_drag(drag, cx);
        // Even direct hit-testing against a stale layout always returns a valid char boundary.
        let idx = e.index_for_mouse(line1_end);
        assert!(e.doc.text().is_char_boundary(idx));
        let sel = e.doc.selection();
        assert!(e.doc.text().is_char_boundary(sel.anchor));
        assert!(e.doc.text().is_char_boundary(sel.head));
    });
    assert_eq!(text_of(&editor, cx), "第 1 章\n测试中文句号。");
}

#[gpui::test]
fn deleting_blank_line_above_table_keeps_table_rendered(cx: &mut TestAppContext) {
    let original = concat!(
        "ScheduleTypeFeatures 定义了 Schedule 支持哪些配置方式。\n",
        "\n",
        "| Bit | Mask | 名称 | 含义 |\n",
        "| --- | --- | --- | --- |\n",
        "| 0 | 0x01 | SupportsPresets | 支持切换到指定预设 |\n",
    );
    let (editor, cx) = setup_live(original, cx);
    let blank_pos = "ScheduleTypeFeatures 定义了 Schedule 支持哪些配置方式。\n".len();
    caret_to(&editor, blank_pos, cx);
    cx.dispatch_action(Backspace);
    redraw(cx);
    editor.read_with(cx, |e, _| {
        let layout = e.layout.as_ref().unwrap();
        assert!(layout.lines[0].table.is_none());
        assert!(layout.lines[1].table.is_some());
        assert_eq!(layout.lines[1].cells.len(), 4);
        assert!(layout.lines[2].table.as_ref().is_some_and(|t| t.delimiter));
        assert!(layout.lines[3].table.is_some());
        assert_eq!(layout.lines[3].cells.len(), 4);
        assert_eq!(layout.table_boxes.len(), 1);
    });

    // A table immediately following a blockquote without a blank line must stay outside the
    // blockquote, keep its own top handle band spacing, and get its own table box and block box.
    let quote_then_table = concat!(
        "引子：\n",
        "> 《刻度》\n",
        "> 七岁和八岁之间，刚好放得下三本漫画。\n",
        "| 观察项 | 结果 |\n",
        "| --- | --- |\n",
        "| 是否获得新的用户输入 | 否 |\n",
    );
    let (editor, cx) = setup_live(quote_then_table, cx);
    editor.read_with(cx, |e, _| {
        let layout = e.layout.as_ref().unwrap();
        assert_eq!(layout.lines[1].quote, 1);
        assert_eq!(layout.lines[2].quote, 1);
        assert_eq!(layout.lines[3].quote, 0);
        assert!(layout.lines[3].table.is_some());
        assert!(layout.lines[3].table_handle_band > Pixels::ZERO);
        assert_eq!(layout.table_boxes.len(), 1);
        assert_eq!(layout.block_boxes.len(), 3);
    });
}

#[gpui::test]
fn smart_expand_and_shrink_selection_round_trip_and_reset(cx: &mut TestAppContext) {
    let body = concat!(
        "---\n",
        "title: Spec\n",
        "---\n",
        "# Guide\n\n",
        "今天看了**[Diana 设计文档](https://example.com)**，感觉很不错。明天继续写代码。\n\n",
        "Outro\n",
    );
    let (editor, cx) = setup_live(body, cx);
    let caret = body.find("Diana").unwrap() + 2;
    caret_to(&editor, caret, cx);

    let selected = |editor: &gpui::Entity<Editor>, cx: &VisualTestContext| {
        editor.read_with(cx, |e, _| e.selected_text().map(str::to_owned))
    };

    // Expand step-by-step via keyboard shortcut all the way to the visible document body.
    let expected = [
        "Diana",
        "Diana 设计文档",
        "[Diana 设计文档](https://example.com)",
        "**[Diana 设计文档](https://example.com)**",
        "今天看了**[Diana 设计文档](https://example.com)**，感觉很不错。",
        "今天看了**[Diana 设计文档](https://example.com)**，感觉很不错。明天继续写代码。",
        "# Guide\n\n今天看了**[Diana 设计文档](https://example.com)**，感觉很不错。明天继续写代码。\n\nOutro",
        "# Guide\n\n今天看了**[Diana 设计文档](https://example.com)**，感觉很不错。明天继续写代码。\n\nOutro\n",
    ];
    for want in expected {
        cx.simulate_keystrokes("alt-shift-right");
        assert_eq!(selected(&editor, cx).as_deref(), Some(want));
    }

    // Expanding past the visible document body is a no-op (hidden front matter stays untouched).
    cx.simulate_keystrokes("alt-shift-right");
    assert_eq!(
        selected(&editor, cx).as_deref(),
        Some(expected[expected.len() - 1])
    );

    // Shrink step-by-step back down to the exact original caret.
    for want in expected[..expected.len() - 1].iter().rev() {
        cx.simulate_keystrokes("alt-shift-left");
        assert_eq!(selected(&editor, cx).as_deref(), Some(*want));
    }
    cx.simulate_keystrokes("alt-shift-left");
    assert_eq!(
        editor.read_with(cx, |e, _| e.doc().selection()),
        Selection::caret(caret)
    );

    // Manual caret movement clears the shrink history stack.
    cx.simulate_keystrokes("alt-shift-right");
    assert_eq!(selected(&editor, cx).as_deref(), Some("Diana"));
    cx.simulate_keystrokes("right");
    let after_right = editor.read_with(cx, |e, _| e.doc().selection());
    cx.simulate_keystrokes("alt-shift-left");
    assert_eq!(
        editor.read_with(cx, |e, _| e.doc().selection()),
        after_right
    );

    // Source mode also expands structurally and reaches byte 0 (including front matter).
    editor.update(cx, |e, cx| e.set_live(false, cx));
    caret_to(&editor, caret, cx);
    for _ in 0..16 {
        cx.simulate_keystrokes("alt-shift-right");
    }
    assert_eq!(selected(&editor, cx).as_deref(), Some(body));
}

#[gpui::test]
fn smart_expand_selection_in_callout_does_not_stall(cx: &mut TestAppContext) {
    let body = "> [!tip] Custom Title\n> First line\n> Second line\n\nAfter\n";
    let (editor, cx) = setup_live(body, cx);
    let caret = body.find("Title").unwrap() + 1;
    caret_to(&editor, caret, cx);

    let selected = |editor: &gpui::Entity<Editor>, cx: &VisualTestContext| {
        editor.read_with(cx, |e, _| e.selected_text().map(str::to_owned))
    };

    cx.simulate_keystrokes("alt-shift-right");
    assert_eq!(selected(&editor, cx).as_deref(), Some("Title"));
    cx.simulate_keystrokes("alt-shift-right");
    assert_eq!(selected(&editor, cx).as_deref(), Some("Custom Title"));
    cx.simulate_keystrokes("alt-shift-right");
    assert_eq!(
        selected(&editor, cx).as_deref(),
        Some("> [!tip] Custom Title\n> First line\n> Second line")
    );
    cx.simulate_keystrokes("alt-shift-right");
    assert_eq!(selected(&editor, cx).as_deref(), Some(body));
}

#[gpui::test]
fn quick_insert_auto_expands_with_two_step_undo_and_source_mode(cx: &mut TestAppContext) {
    let (editor, cx) = setup_live("", cx);
    editor.update(cx, |e, _| {
        e.set_note_meta(Some("Weekly Plan".into()), Some("📅 Weekly Plan".into()));
    });

    let type_chars = |editor: &gpui::Entity<Editor>, s: &str, cx: &mut VisualTestContext| {
        for ch in s.chars() {
            let mut buf = [0u8; 4];
            let part = ch.encode_utf8(&mut buf);
            cx.update(|window, cx| {
                editor.update(cx, |e, cx| e.replace_text_in_range(None, part, window, cx));
            });
        }
    };

    // Typing `{title}` expands immediately on `}`, and one Undo restores `{title}`.
    type_chars(&editor, "{title}", cx);
    assert_eq!(text(&editor, cx), "Weekly Plan");
    cx.dispatch_action(Undo);
    assert_eq!(text(&editor, cx), "{title}");
    cx.dispatch_action(Undo);
    assert_eq!(text(&editor, cx), "");

    // Full-width CJK braces expand identically.
    type_chars(&editor, "｛filename｝", cx);
    assert_eq!(text(&editor, cx), "📅 Weekly Plan");

    // Date and date-offset tokens expand using the active format settings.
    let expected_date = editor.read_with(cx, |e, cx| {
        let qctx = e.quick_insert_context(cx);
        diana_core::quick_insert::resolve_token("date+1d", &qctx).unwrap()
    });
    editor.update(cx, |e, cx| {
        e.set_document(Document::from_bytes(b"").unwrap(), cx);
    });
    type_chars(&editor, "{date+1d}", cx);
    assert_eq!(text(&editor, cx), expected_date);

    // Source mode allows expanding tokens inside YAML front matter.
    let fm = "---\ntitle: \n---\nBody\n";
    editor.update(cx, |e, cx| {
        e.set_document(Document::from_bytes(fm.as_bytes()).unwrap(), cx);
        e.set_live(false, cx);
    });
    let caret = fm.find("title: ").unwrap() + "title: ".len();
    caret_to(&editor, caret, cx);
    type_chars(&editor, "{title}", cx);
    assert_eq!(text(&editor, cx), "---\ntitle: Weekly Plan\n---\nBody\n");

    // Code blocks never auto-expand.
    let code = "```\n\n```\n";
    editor.update(cx, |e, cx| {
        e.set_document(Document::from_bytes(code.as_bytes()).unwrap(), cx);
        e.set_live(true, cx);
    });
    caret_to(&editor, 4, cx);
    type_chars(&editor, "{title}", cx);
    assert_eq!(text(&editor, cx), "```\n{title}\n```\n");

    // Disabling QuickInsert suppresses both auto-expansion and `{` triggers.
    cx.update(|_, cx| {
        cx.set_global(QuickInsert(diana_core::quick_insert::QuickInsertConfig {
            enabled: false,
            ..Default::default()
        }));
    });
    editor.update(cx, |e, cx| {
        e.set_document(Document::from_bytes(b"").unwrap(), cx);
    });
    type_chars(&editor, "{title", cx);
    assert!(editor.read_with(cx, |e, _| e.quick_insert_trigger().is_none()));
    type_chars(&editor, "}", cx);
    assert_eq!(text(&editor, cx), "{title}");
}

#[gpui::test]
fn quick_insert_live_trigger_escape_and_slash_date(cx: &mut TestAppContext) {
    let (editor, cx) = setup_live("", cx);
    editor.update(cx, |e, _| {
        e.set_note_meta(Some("Daily Note".into()), Some("Daily Note".into()));
    });

    let type_chars = |editor: &gpui::Entity<Editor>, s: &str, cx: &mut VisualTestContext| {
        for ch in s.chars() {
            let mut buf = [0u8; 4];
            let part = ch.encode_utf8(&mut buf);
            cx.update(|window, cx| {
                editor.update(cx, |e, cx| e.replace_text_in_range(None, part, window, cx));
            });
        }
    };

    // Typing `{da` activates the quick-insert trigger.
    type_chars(&editor, "{da", cx);
    assert_eq!(
        editor
            .read_with(cx, |e, _| e.quick_insert_trigger().map(|t| t.query.clone()))
            .as_deref(),
        Some("da")
    );

    // Escape dismisses the popup for that `{` while leaving the text intact.
    editor.update(cx, |e, _| e.set_quick_insert_active(true));
    cx.simulate_keystrokes("escape");
    assert!(editor.read_with(cx, |e, _| e.quick_insert_trigger().is_none()));
    assert_eq!(text(&editor, cx), "{da");

    // Applying a candidate replaces `{ti` in one undo step.
    type_chars(&editor, " {ti", cx);
    assert_eq!(
        editor
            .read_with(cx, |e, _| e.quick_insert_trigger().map(|t| t.query.clone()))
            .as_deref(),
        Some("ti")
    );
    editor.update(cx, |e, cx| assert!(e.apply_quick_insert("Daily Note", cx)));
    assert_eq!(text(&editor, cx), "{da Daily Note");

    // `/date` slash command inserts the formatted current date in one undo step.
    let expected_date = editor.read_with(cx, |e, cx| e.quick_insert_context(cx).format_date());
    editor.update(cx, |e, cx| {
        e.set_document(Document::from_bytes(b"").unwrap(), cx);
    });
    type_chars(&editor, "/date", cx);
    assert!(editor.read_with(cx, |e, _| e.slash().is_some()));
    editor.update(cx, |e, cx| assert!(e.run_slash(SlashAction::Date, cx)));
    assert_eq!(text(&editor, cx), expected_date);
}
