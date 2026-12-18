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
