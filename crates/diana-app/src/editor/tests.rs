use super::*;

/// The editor must stay independent of the UI component library: colors come in through
/// `Palette`, set by the code that hosts the editor.
#[test]
fn the_editor_does_not_depend_on_the_ui_component_library() {
    let needles = [
        concat!("gpui", "_kit"),
        concat!("gpui", "_component"),
        concat!("material", "_for_gpui"),
    ];
    let mut directories = vec![std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/editor")];
    while let Some(directory) = directories.pop() {
        for entry in std::fs::read_dir(directory).unwrap() {
            let entry = entry.unwrap();
            let path = entry.path();
            let kind = entry.file_type().unwrap();
            if kind.is_dir() {
                directories.push(path);
            } else if kind.is_file() && path.extension().is_some_and(|ext| ext == "rs") {
                let source = std::fs::read_to_string(&path).unwrap();
                for needle in needles {
                    assert!(
                        !source.contains(needle),
                        "{} uses the UI component library",
                        path.display()
                    );
                }
            }
        }
    }
}

#[test]
fn hit_span_finds_checkboxes_and_links() {
    let text = "- [ ] a **[x](u)** b";
    let spans = markdown::parse(text);
    // the checkbox, including its far edge
    assert!(matches!(
        hit_span(&spans, 3).map(|s| s.kind),
        Some(markdown::SpanKind::Task { .. })
    ));
    assert!(hit_span(&spans, 5).is_some());
    assert!(hit_span(&spans, 6).is_none());
    // a link nested in bold: the link, not the bold
    let inside = text.find("x]").unwrap();
    assert_eq!(
        hit_span(&spans, inside).map(|s| s.kind),
        Some(markdown::SpanKind::Link)
    );
    // the end of a link is not part of it
    let end = spans
        .iter()
        .find(|s| s.kind == markdown::SpanKind::Link)
        .unwrap()
        .range
        .end;
    assert!(hit_span(&spans, end).is_none());
}

#[test]
fn link_destination_reads_the_url() {
    let dest = |text: &str| {
        let spans = markdown::parse(text);
        let link = spans.iter().find(|s| s.kind == markdown::SpanKind::Link)?;
        link_destination(text, link)
    };
    assert_eq!(
        dest("[a](https://x.y \"t\")").as_deref(),
        Some("https://x.y")
    );
    assert_eq!(dest("[a](<https://x.y>)").as_deref(), Some("https://x.y"));
    assert_eq!(dest("<https://x.y>").as_deref(), Some("https://x.y"));
    assert_eq!(
        dest(
            "[a][ref]

[ref]: https://x.y"
        ),
        None
    );
}

#[test]
fn single_click_places_caret_and_shift_click_extends() {
    assert_eq!(click_selection("abc", 2, 1, None), Selection::caret(2));
    let old = Selection { anchor: 1, head: 1 };
    assert_eq!(
        click_selection("abcdef", 4, 1, Some(old)),
        Selection { anchor: 1, head: 4 }
    );
}

#[test]
fn double_click_selects_word() {
    assert_eq!(
        click_selection("foo bar", 5, 2, None),
        Selection { anchor: 4, head: 7 }
    );
}

#[test]
fn triple_click_selects_line_with_newline() {
    assert_eq!(
        click_selection("ab\ncd\nef", 4, 3, None),
        Selection { anchor: 3, head: 6 }
    );
    // the last line has no newline to include
    assert_eq!(
        click_selection("ab\ncd", 4, 3, None),
        Selection { anchor: 3, head: 5 }
    );
}

#[test]
fn drag_after_single_click_keeps_the_anchor() {
    let origin = Selection::caret(2);
    assert_eq!(
        drag_selection("abcdef", origin, 1, 5),
        Selection { anchor: 2, head: 5 }
    );
    assert_eq!(
        drag_selection("abcdef", origin, 1, 0),
        Selection { anchor: 2, head: 0 }
    );
}

#[test]
fn drag_after_double_click_extends_by_words() {
    let text = "one two three";
    let origin = click_selection(text, 5, 2, None); // "two" = 4..7
    assert_eq!(origin, Selection { anchor: 4, head: 7 });
    assert_eq!(
        drag_selection(text, origin, 2, 10),
        Selection {
            anchor: 4,
            head: 13
        }
    );
    assert_eq!(
        drag_selection(text, origin, 2, 1),
        Selection { anchor: 7, head: 0 }
    );
}

#[test]
fn drag_after_triple_click_extends_by_lines() {
    let text = "ab\ncd\nef";
    let origin = click_selection(text, 4, 3, None); // "cd\n" = 3..6
    assert_eq!(
        drag_selection(text, origin, 3, 7),
        Selection { anchor: 3, head: 8 }
    );
    assert_eq!(
        drag_selection(text, origin, 3, 0),
        Selection { anchor: 6, head: 0 }
    );
}

#[test]
fn outline_scroll_spy_tracks_reading_line_visible_range_and_bottom() {
    use super::selection::{OutlineScrollState, compute_outline_scroll};
    // Empty or invalid viewport
    assert_eq!(
        compute_outline_scroll(&[], px(0.0), px(600.0), false),
        OutlineScrollState::default()
    );
    assert_eq!(
        compute_outline_scroll(&[Some((px(0.0), px(30.0)))], px(100.0), px(100.0), false),
        OutlineScrollState::default()
    );

    // 5 headings like the screenshot: heading 3 is right at the top (~28px below vis_top=1000)
    // and heading 4 is lower in the viewport (~320px below vis_top=1000).
    let spans = [
        Some((px(0.0), px(32.0))),
        Some((px(200.0), px(230.0))),
        Some((px(500.0), px(530.0))),
        Some((px(1028.0), px(1058.0))),
        Some((px(1320.0), px(1350.0))),
    ];
    let state = compute_outline_scroll(&spans, px(1000.0), px(1600.0), false);
    assert_eq!(state.active, 3, "heading near top must be active");
    assert_eq!(state.visible, Some((3, 4)));

    // Scrolled all the way to the bottom with the last heading visible: snaps active to last.
    let bottom = compute_outline_scroll(&spans, px(1000.0), px(1600.0), true);
    assert_eq!(bottom.active, 4);
    assert_eq!(bottom.visible, Some((3, 4)));

    // Short non-scrolling note: stays on the first heading while reporting all visible headings.
    let short = [
        Some((px(20.0), px(50.0))),
        Some((px(180.0), px(210.0))),
        Some((px(320.0), px(350.0))),
    ];
    let short_state = compute_outline_scroll(&short, px(0.0), px(800.0), false);
    assert_eq!(short_state.active, 0);
    assert_eq!(short_state.visible, Some((0, 2)));

    // Out-of-range (None) heading entries are skipped without shifting indices.
    let gapped = [Some((px(0.0), px(30.0))), None, Some((px(50.0), px(80.0)))];
    let gapped_state = compute_outline_scroll(&gapped, px(0.0), px(600.0), false);
    assert_eq!(gapped_state.active, 2);
    assert_eq!(gapped_state.visible, Some((0, 2)));
}
