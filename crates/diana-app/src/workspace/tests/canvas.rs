use super::*;

use std::sync::Arc;

use diana_core::canvas::{
    CanvasColor, CanvasDoc, CornerRadius, ElementKind, ElementStyle, FillStyle, StrokeFeel,
    StrokeStyle, StrokeWidth, Vec2, from_svg, is_canvas_svg, to_svg,
};

fn sample_rect_doc() -> CanvasDoc {
    let mut doc = CanvasDoc::new(StrokeFeel::Crisp);
    doc.push(
        ElementKind::Rect {
            origin: Vec2::new(10.0, 20.0),
            size: Vec2::new(140.0, 90.0),
            radius: CornerRadius::Medium,
        },
        ElementStyle {
            stroke: CanvasColor::Blue,
            fill: FillStyle::Tint,
            stroke_width: StrokeWidth::Medium,
            stroke_style: StrokeStyle::Solid,
            opacity: 1.0,
        },
    );
    doc
}

fn settle_workspace(cx: &mut VisualTestContext) {
    for _ in 0..4 {
        cx.run_until_parked();
        cx.update(|window, _| window.refresh());
    }
    cx.run_until_parked();
}

#[gpui::test]
fn slash_draw_opens_canvas_and_saving_inserts_markdown_and_writes_roundtrip_svg(
    cx: &mut TestAppContext,
) {
    let (f, cx) = open_vault(&[("note.md", b"Hello ")], cx);
    open_note(&f, "note.md", cx);

    let editor =
        f.ws.read_with(cx, |w, _| w.session.editor().cloned())
            .unwrap();
    // Move caret to end and type `/draw`
    editor.update(cx, |e, cx| {
        let end = e.doc().text().len();
        e.doc_mut().set_selection(diana_core::Selection::caret(end));
        e.edit(cx, |d, now| d.insert("/draw", now));
    });
    cx.run_until_parked();

    let trigger = editor.read_with(cx, |e, _| e.slash().cloned()).unwrap();
    assert_eq!(trigger.query, "draw");
    assert_eq!(
        diana_core::slash::filter_for(&trigger)[0].action,
        SlashAction::Drawing
    );

    // Pick Drawing from the slash menu: strips `/draw` and schedules canvas open on next frame.
    f.ws.update(cx, |w, cx| w.on_slash_picked(SlashAction::Drawing, cx));
    assert_eq!(
        editor.read_with(cx, |e, _| e.doc().text().to_owned()),
        "Hello "
    );

    settle_workspace(cx);
    let canvas_view = f.ws.read_with(cx, |w, _| {
        assert!(w.overlays.is_covering());
        w.overlays
            .canvas
            .as_ref()
            .expect("canvas overlay should be open")
            .view
            .clone()
    });

    // Draw a rectangle and trigger save.
    canvas_view.update(cx, |view, cx| {
        view.doc.push(
            ElementKind::Rect {
                origin: Vec2::new(0.0, 0.0),
                size: Vec2::new(120.0, 80.0),
                radius: CornerRadius::Small,
            },
            ElementStyle::default(),
        );
        view.trigger_save(cx);
    });
    settle_workspace(cx);

    // Overlay closes and Markdown image link is inserted into the open note.
    assert!(f.ws.read_with(cx, |w, _| w.overlays.canvas.is_none()));
    let text = editor.read_with(cx, |e, _| e.doc().text().to_owned());
    assert!(
        text.contains("![](assets/Drawing%20") && text.contains(".svg)"),
        "expected inserted drawing link, got: {text:?}"
    );

    // Extract link and verify valid round-trip SVG on disk.
    let link_start = text.find("assets/Drawing%20").unwrap();
    let link_end = text[link_start..].find(')').unwrap() + link_start;
    let rel = diana_core::link::percent_decode(&text[link_start..link_end]);
    let disk_path = f.dir.path().join(&rel);
    assert!(
        disk_path.is_file(),
        "drawing SVG should exist at {disk_path:?}"
    );
    let svg_text = fs::read_to_string(&disk_path).unwrap();
    assert!(is_canvas_svg(&svg_text));
    let roundtrip = from_svg(&svg_text).expect("saved SVG must round-trip cleanly");
    assert_eq!(roundtrip.elements.len(), 1);
    assert!(matches!(
        roundtrip.elements[0].kind,
        ElementKind::Rect { .. }
    ));
}

#[gpui::test]
fn opening_existing_canvas_overwrites_svg_invalidates_cache_and_leaves_md_untouched(
    cx: &mut TestAppContext,
) {
    let doc_v1 = sample_rect_doc();
    let svg_v1 = to_svg(&doc_v1, false).unwrap();
    let md = "![](assets/Diagram%201.svg)\n\nbelow";

    let (f, cx) = open_vault(
        &[
            ("note.md", md.as_bytes()),
            ("assets/Diagram 1.svg", svg_v1.as_bytes()),
        ],
        cx,
    );
    open_note(&f, "note.md", cx);
    let editor =
        f.ws.read_with(cx, |w, _| w.session.editor().cloned())
            .unwrap();
    // Move caret off line 0 so the image renders in Live mode.
    editor.update(cx, |e, cx| {
        let end = e.doc().text().len();
        e.select_range(end..end, cx);
    });
    settle_workspace(cx);

    let svg_path = f.dir.path().join("assets/Diagram 1.svg");
    let before_img = editor.read_with(cx, |e, _| {
        assert_eq!(
            e.editable_canvas_for_block(0).as_deref(),
            Some(svg_path.as_path())
        );
        let enlarged = e.enlarged_gallery();
        assert_eq!(enlarged.len(), 1, "SVG should be decoded in Live mode");
        enlarged[0].data.clone()
    });
    assert!(!editor.read_with(cx, |e, _| e.doc().is_modified()));

    // Trigger edit via EditorEvent::EditDrawing -> Workspace opens existing canvas on next frame.
    editor.update(cx, |e, cx| e.request_edit_drawing(svg_path.clone(), cx));
    settle_workspace(cx);

    let canvas_view = f.ws.read_with(cx, |w, _| {
        w.overlays
            .canvas
            .as_ref()
            .expect("existing canvas should open")
            .view
            .clone()
    });
    assert_eq!(canvas_view.read_with(cx, |v, _| v.doc().elements.len()), 1);

    // Add a second shape and save in place.
    canvas_view.update(cx, |view, cx| {
        view.doc.push(
            ElementKind::Ellipse {
                origin: Vec2::new(180.0, 40.0),
                size: Vec2::new(70.0, 70.0),
            },
            ElementStyle::default(),
        );
        view.trigger_save(cx);
    });
    settle_workspace(cx);

    assert!(f.ws.read_with(cx, |w, _| w.overlays.canvas.is_none()));
    // `.md` note is completely untouched (both in memory and on disk).
    assert!(!editor.read_with(cx, |e, _| e.doc().is_modified()));
    assert_eq!(editor.read_with(cx, |e, _| e.doc().text().to_owned()), md);
    assert_eq!(
        fs::read_to_string(f.dir.path().join("note.md")).unwrap(),
        md
    );

    // SVG on disk has both elements.
    let updated_svg = fs::read_to_string(&svg_path).unwrap();
    let parsed = from_svg(&updated_svg).unwrap();
    assert_eq!(parsed.elements.len(), 2);

    // Editor image cache was invalidated and re-decoded a fresh RenderImage.
    let after_img = editor.read_with(cx, |e, _| {
        let enlarged = e.enlarged_gallery();
        assert_eq!(enlarged.len(), 1);
        enlarged[0].data.clone()
    });
    assert!(
        !Arc::ptr_eq(&before_img, &after_img),
        "editor must re-render the overwritten SVG instead of keeping the old RenderImage"
    );
}

#[gpui::test]
fn existing_canvas_save_rejects_external_modification_conflict(cx: &mut TestAppContext) {
    let doc_v1 = sample_rect_doc();
    let svg_v1 = to_svg(&doc_v1, false).unwrap();
    let md = "![](assets/Conflict.svg)\n";

    let (f, cx) = open_vault(
        &[
            ("note.md", md.as_bytes()),
            ("assets/Conflict.svg", svg_v1.as_bytes()),
        ],
        cx,
    );
    open_note(&f, "note.md", cx);
    let svg_path = f.dir.path().join("assets/Conflict.svg");

    cx.update(|window, cx| {
        f.ws.update(cx, |w, cx| {
            w.open_existing_canvas(svg_path.clone(), window, cx)
        })
    });
    settle_workspace(cx);

    let canvas_view = f.ws.read_with(cx, |w, _| {
        w.overlays
            .canvas
            .as_ref()
            .expect("canvas should open")
            .view
            .clone()
    });

    // External modification on disk while canvas is open.
    let mut external_doc = CanvasDoc::new(StrokeFeel::Sketch);
    external_doc.push(
        ElementKind::Diamond {
            origin: Vec2::new(5.0, 5.0),
            size: Vec2::new(80.0, 80.0),
        },
        ElementStyle::default(),
    );
    let external_svg = to_svg(&external_doc, false).unwrap();
    fs::write(&svg_path, &external_svg).unwrap();

    // Attempt to save local canvas edits -> must fail with conflict and preserve disk file + overlay.
    canvas_view.update(cx, |view, cx| {
        view.doc.push(
            ElementKind::Ellipse {
                origin: Vec2::new(50.0, 50.0),
                size: Vec2::new(60.0, 60.0),
            },
            ElementStyle::default(),
        );
        view.trigger_save(cx);
    });
    settle_workspace(cx);

    assert_eq!(
        fs::read_to_string(&svg_path).unwrap(),
        external_svg,
        "external SVG edits must never be silently overwritten"
    );
    f.ws.read_with(cx, |w, _| {
        let open = w
            .overlays
            .canvas
            .as_ref()
            .expect("canvas should remain open on conflict so edits are not lost");
        assert!(
            open.error.is_some(),
            "canvas error banner should be populated"
        );
        assert!(
            w.status.is_some(),
            "workspace status should report the conflict"
        );
    });
    // Failed save must restore dirty state so closing prompts instead of discarding edits.
    canvas_view.update(cx, |v, cx| {
        assert!(v.is_dirty(), "canvas must stay dirty after save failure");
        v.request_close(cx);
        assert!(v.confirm_close, "closing after failed save must prompt");
    });
}

#[gpui::test]
fn open_new_canvas_requires_open_note_and_switching_notes_closes_canvas(cx: &mut TestAppContext) {
    let (f, cx) = open_vault(&[("a.md", b"A"), ("b.md", b"B")], cx);
    // Without an open note, opening a new canvas sets a status message instead of opening.
    cx.update(|window, cx| f.ws.update(cx, |w, cx| w.open_new_canvas(window, cx)));
    f.ws.read_with(cx, |w, _| {
        assert!(w.overlays.canvas.is_none());
        assert!(w.status.is_some());
    });

    // With note `a.md` open, opening succeeds; switching to `b.md` closes the canvas cleanly.
    open_note(&f, "a.md", cx);
    cx.update(|window, cx| f.ws.update(cx, |w, cx| w.open_new_canvas(window, cx)));
    assert!(f.ws.read_with(cx, |w, _| w.overlays.canvas.is_some()));

    open_note(&f, "b.md", cx);
    assert!(f.ws.read_with(cx, |w, _| w.overlays.canvas.is_none()));
}

#[gpui::test]
fn workspace_zoom_and_save_actions_route_to_open_canvas(cx: &mut TestAppContext) {
    let (f, cx) = open_vault(&[("note.md", b"Hi")], cx);
    open_note(&f, "note.md", cx);
    cx.update(|window, cx| f.ws.update(cx, |w, cx| w.open_new_canvas(window, cx)));
    settle_workspace(cx);

    let canvas_view = f.ws.read_with(cx, |w, _| {
        w.overlays
            .canvas
            .as_ref()
            .expect("canvas open")
            .view
            .clone()
    });
    let initial_zoom = canvas_view.read_with(cx, |v, _| v.zoom);
    canvas_view.update(cx, |v, cx| v.step_zoom(1.15, cx));
    let zoomed_in = canvas_view.read_with(cx, |v, _| v.zoom);
    assert!(zoomed_in > initial_zoom);
    canvas_view.update(cx, |v, cx| v.reset_or_fit_zoom(cx));
    assert!((canvas_view.read_with(cx, |v, _| v.zoom) - 1.0).abs() < 1e-4);

    // Dispatching the workspace Save action while the canvas is open saves the canvas rather than
    // being swallowed as a no-op.
    cx.dispatch_action(Save);
    settle_workspace(cx);
    assert!(f.ws.read_with(cx, |w, _| w.overlays.canvas.is_none()));
    let text = f.ws.read_with(cx, |w, cx| {
        w.session.editor().unwrap().read(cx).doc().text().to_owned()
    });
    assert!(text.contains("![](assets/Drawing%20"));
}

#[gpui::test]
fn phase3_standalone_board_create_cards_autosave_and_jump_to_note(cx: &mut TestAppContext) {
    let (f, cx) = open_vault(&[("guide.md", b"# Guide\n- [x] Ready\nHello world")], cx);

    // Create a standalone board in the vault root via workspace action.
    f.ws.update(cx, |w, cx| w.new_board(cx));
    settle_workspace(cx);

    let board_path = f.dir.path().join("Board.svg");
    assert!(board_path.exists(), "Board.svg should be created on disk");
    let board_view = f.ws.read_with(cx, |w, _| {
        assert!(w.session.is_board());
        assert_eq!(w.session.selected().map(|n| &n.path), Some(&board_path));
        w.session.board().cloned().expect("embedded board open")
    });

    // Drop guide.md onto the open board as a NoteCard and add a TextCard with title/body.
    let guide_path = f.dir.path().join("guide.md");
    f.ws.update(cx, |w, cx| {
        w.drop_note_on_board(
            Note {
                path: guide_path.clone(),
                title: "guide".into(),
            },
            gpui::point(px(200.0), px(150.0)),
            cx,
        );
    });
    settle_workspace(cx);

    board_view.update_in(cx, |v, window, cx| {
        let tc_id = v.doc.push(
            ElementKind::TextCard {
                origin: Vec2::new(360.0, 40.0),
                size: Vec2::new(240.0, 150.0),
                title: String::new(),
                body: String::new(),
            },
            ElementStyle::default(),
        );
        v.open_card_editor(tc_id, window, cx);
        let edit = v.card_edit.as_ref().expect("card editor open");
        let ti = edit.title_input.clone();
        let bi = edit.body_input.clone();
        ti.update(cx, |s, cx| s.set_value("Plan", window, cx));
        bi.update(cx, |s, cx| s.set_value("Step 1\nStep 2", window, cx));
        v.commit_card_edit(cx);
    });

    // Save the standalone board and jump to guide.md via OpenNote event.
    f.ws.update(cx, |w, cx| w.flush_save(cx));
    settle_workspace(cx);

    let saved_svg = std::fs::read_to_string(&board_path).expect("read saved Board.svg");
    let parsed = diana_core::canvas::from_svg(&saved_svg).expect("Board.svg round-trips");
    assert_eq!(parsed.elements.len(), 2);
    assert!(parsed.elements.iter().any(|e| matches!(
        &e.kind,
        ElementKind::NoteCard { note_path, excerpt, .. }
            if note_path == "guide.md" && excerpt.contains("☑ Ready")
    )));
    assert!(parsed.elements.iter().any(|e| matches!(
        &e.kind,
        ElementKind::TextCard { title, body, .. }
            if title == "Plan" && body == "Step 1\nStep 2"
    )));

    // Clicking / opening the NoteCard jumps directly to guide.md in the editor.
    f.ws.update(cx, |w, cx| w.restore_note(&guide_path, cx));
    settle_workspace(cx);
    f.ws.read_with(cx, |w, _| {
        assert!(!w.session.is_board());
        assert_eq!(w.session.note().map(|n| &n.path), Some(&guide_path));
    });
}

#[gpui::test]
fn phase3_renaming_note_rewrites_note_card_links_in_standalone_boards(cx: &mut TestAppContext) {
    let (f, cx) = open_vault(&[("alpha.md", b"# Alpha\nDetails")], cx);

    // Write a standalone board referencing alpha.md.
    let board_path = f.dir.path().join("Map.svg");
    let mut doc = diana_core::canvas::CanvasDoc::new(StrokeFeel::Crisp);
    doc.push(
        ElementKind::NoteCard {
            origin: Vec2::new(20.0, 20.0),
            size: Vec2::new(260.0, 180.0),
            note_path: "alpha.md".into(),
            title: "alpha".into(),
            excerpt: "Details".into(),
        },
        ElementStyle::default(),
    );
    let svg = diana_core::canvas::to_svg(&doc, false).expect("serialize board");
    std::fs::write(&board_path, svg).expect("write Map.svg");

    // Reload vault so Map.svg is in the tree, then rename alpha.md -> beta.md.
    f.ws.update(cx, |w, cx| w.reload(cx));
    settle_workspace(cx);

    let alpha_note = Note {
        path: f.dir.path().join("alpha.md"),
        title: "alpha".into(),
    };
    cx.update(|window, cx| {
        f.ws.update(cx, |w, cx| {
            w.start_rename(alpha_note, window, cx);
            let input = w.rename.as_ref().expect("rename active").input.clone();
            input.update(cx, |s, cx| s.set_value("beta", window, cx));
            w.commit_rename(cx);
        });
    });
    settle_workspace(cx);

    let updated_svg = std::fs::read_to_string(&board_path).expect("read updated Map.svg");
    let parsed = diana_core::canvas::from_svg(&updated_svg).expect("parse updated Map.svg");
    assert!(parsed.elements.iter().any(|e| matches!(
        &e.kind,
        ElementKind::NoteCard { note_path, title, .. }
            if note_path == "beta.md" && title == "beta"
    )));
}

#[gpui::test]
fn right_click_shape_opens_style_context_menu_and_edge_drag_connects(cx: &mut TestAppContext) {
    use crate::canvas::{CanvasTool, CanvasView};
    use diana_core::canvas::{CanvasColor, CornerRadius, FillStyle};
    use gpui::{
        Bounds, MouseButton, MouseDownEvent, MouseMoveEvent, MouseUpEvent, point, px, size,
    };

    cx.update(gpui_kit::init);

    let mut doc = diana_core::canvas::CanvasDoc::new(StrokeFeel::Crisp);
    let left_id = doc.push(
        ElementKind::Rect {
            origin: Vec2::new(-180.0, -40.0),
            size: Vec2::new(100.0, 80.0),
            radius: CornerRadius::default(),
        },
        ElementStyle::default(),
    );
    let right_id = doc.push(
        ElementKind::Rect {
            origin: Vec2::new(80.0, -40.0),
            size: Vec2::new(100.0, 80.0),
            radius: CornerRadius::default(),
        },
        ElementStyle::default(),
    );

    let (view, cx) = cx.add_window_view(|_, cx| {
        CanvasView::open_board(
            std::path::PathBuf::from("test.svg"),
            std::path::PathBuf::from("."),
            doc,
            cx,
        )
    });
    cx.run_until_parked();
    let bounds = view.read_with(cx, |v, _| {
        v.canvas_bounds
            .get()
            .unwrap_or_else(|| Bounds::new(point(px(0.0), px(0.0)), size(px(800.0), px(600.0))))
    });
    view.update(cx, |v, _| {
        v.canvas_bounds.set(Some(bounds));
        v.pan = (0.0, 0.0);
        v.zoom = 1.0;
        v.tool = CanvasTool::Select;
    });

    let world_to_screen = |w: Vec2| {
        point(
            bounds.origin.x + px(f32::from(bounds.size.width) * 0.5 + w.x),
            bounds.origin.y + px(f32::from(bounds.size.height) * 0.5 + w.y),
        )
    };

    // 1. Right-click inside left_id selects it and opens the shape style context menu.
    let inside_left = world_to_screen(Vec2::new(-130.0, 0.0));
    cx.update(|window, cx| {
        view.update(cx, |v, cx| {
            v.on_right_mouse_down(
                &MouseDownEvent {
                    button: MouseButton::Right,
                    position: inside_left,
                    ..Default::default()
                },
                window,
                cx,
            );
        });
    });
    view.read_with(cx, |v, _| {
        assert_eq!(v.selected, vec![left_id]);
        assert!(v.context_menu_pos.is_some());
    });

    // Applying a style change updates the right-clicked shape.
    view.update(cx, |v, cx| {
        v.apply_color(CanvasColor::Blue, cx);
        v.apply_fill(FillStyle::Hatch, cx);
    });
    view.read_with(cx, |v, _| {
        let el = v.doc.get(left_id).expect("left rect exists");
        assert_eq!(el.style.stroke, CanvasColor::Blue);
        assert_eq!(el.style.fill, FillStyle::Hatch);
    });

    // Right-clicking empty canvas dismisses the context menu.
    let empty_pt = world_to_screen(Vec2::new(0.0, 220.0));
    cx.update(|window, cx| {
        view.update(cx, |v, cx| {
            v.on_right_mouse_down(
                &MouseDownEvent {
                    button: MouseButton::Right,
                    position: empty_pt,
                    ..Default::default()
                },
                window,
                cx,
            );
        });
    });
    view.read_with(cx, |v, _| {
        assert!(v.context_menu_pos.is_none());
    });

    // 2. Hovering the right edge of left_id in Select mode highlights an edge anchor point.
    let left_right_edge = world_to_screen(Vec2::new(-80.0, 0.0));
    let right_left_edge = world_to_screen(Vec2::new(80.0, 0.0));
    cx.update(|window, cx| {
        view.update(cx, |v, cx| {
            v.selected.clear();
            v.on_mouse_move(
                &MouseMoveEvent {
                    position: left_right_edge,
                    ..Default::default()
                },
                window,
                cx,
            );
        });
    });
    view.read_with(cx, |v, _| {
        let snap = v
            .snap_preview
            .expect("edge snap preview shown in Select mode");
        assert_eq!(snap.binding.element_id, left_id);
        assert_eq!(v.active_cursor(), gpui::CursorStyle::Crosshair);
    });

    // Dragging from left_id's edge to right_id's edge creates a bound connector.
    cx.update(|window, cx| {
        view.update(cx, |v, cx| {
            v.on_left_mouse_down(
                &MouseDownEvent {
                    button: MouseButton::Left,
                    position: left_right_edge,
                    click_count: 1,
                    ..Default::default()
                },
                window,
                cx,
            );
            v.on_mouse_move(
                &MouseMoveEvent {
                    position: right_left_edge,
                    pressed_button: Some(MouseButton::Left),
                    ..Default::default()
                },
                window,
                cx,
            );
            v.on_mouse_up(
                &MouseUpEvent {
                    button: MouseButton::Left,
                    position: right_left_edge,
                    click_count: 1,
                    ..Default::default()
                },
                window,
                cx,
            );
        });
    });
    view.read_with(cx, |v, _| {
        assert_eq!(v.tool, CanvasTool::Select);
        let conn = v
            .doc
            .elements
            .iter()
            .find(|el| matches!(el.kind, ElementKind::Connector { .. }))
            .expect("connector created from edge drag");
        match conn.kind {
            ElementKind::Connector {
                start_binding,
                end_binding,
                ..
            } => {
                assert_eq!(start_binding.map(|b| b.element_id), Some(left_id));
                assert_eq!(end_binding.map(|b| b.element_id), Some(right_id));
            }
            _ => unreachable!(),
        }
    });
}
