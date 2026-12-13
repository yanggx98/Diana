use super::*;

/// The composition range inside the line that starts at `start`, relative to the line.
pub(super) fn local_marked(
    marked: Option<&Range<usize>>,
    start: usize,
    len: usize,
) -> Option<Range<usize>> {
    marked
        .filter(|m| m.start < m.end && m.start <= start + len && m.end >= start)
        .map(|m| m.start.saturating_sub(start).min(len)..m.end.saturating_sub(start).min(len))
}

/// A guess at a line's height before it is shaped: how many rows its characters would fill at
/// an average character width.
pub(super) fn estimate_height(
    raw: &str,
    display: Option<&LineDisplay>,
    wrap_width: Pixels,
    setup: &TextSetup,
) -> Pixels {
    let (font_size, line_height) = setup.metrics(display);
    let shown = display.map_or(raw, |d| d.text.as_str());
    let char_width = (f32::from(font_size) * 0.6).max(1.0);
    let per_row = ((f32::from(wrap_width) / char_width) as usize).max(1);
    let rows = shown.chars().count().div_ceil(per_row).max(1);
    line_height * rows as f32
}

/// Maps nested unordered list bullets (`•`) to distinct glyphs by indentation level.
pub(crate) fn list_gutter_text(gutter: &str, indent: u8) -> &str {
    if gutter == "•" {
        match indent {
            0 | 1 => "•",
            2 => "◦",
            _ => "▪",
        }
    } else {
        gutter
    }
}

/// Shapes the bullet or number of a list item.
pub(super) fn shape_gutter(text: &str, setup: &TextSetup, window: &mut Window) -> Shaped {
    let run = run_for(
        RunStyle {
            marker: true,
            ..RunStyle::default()
        },
        text.len(),
        &setup.font,
        &setup.mono_font,
        setup.color,
        &setup.palette,
    );
    window
        .text_system()
        .shape_text(
            SharedString::from(text.to_owned()),
            setup.font_size,
            &[run],
            None,
            None,
        )
        .ok()
        .and_then(|lines| lines.into_iter().next())
        .map(Rc::new)
        .unwrap_or_default()
}

/// Shapes the alt text shown in place of an image that is not loaded.
pub(super) fn shape_placeholder(
    text: &str,
    wrap_width: Pixels,
    setup: &TextSetup,
    window: &mut Window,
) -> Shaped {
    let run = TextRun {
        len: text.len(),
        font: setup.font.clone(),
        color: setup.palette.image_placeholder,
        background_color: None,
        underline: None,
        strikethrough: None,
    };
    window
        .text_system()
        .shape_text(
            SharedString::from(text.to_owned()),
            setup.font_size,
            &[run],
            Some(wrap_width),
            None,
        )
        .ok()
        .and_then(|lines| lines.into_iter().next())
        .map(Rc::new)
        .unwrap_or_default()
}

/// Shapes one line. `display` is what Live mode shows (its runs give the styles); `marked` is
/// an input-method composition range to underline in the source text.
pub(super) fn shape(
    raw: &str,
    display: Option<&LineDisplay>,
    marked: Option<Range<usize>>,
    wrap_width: Pixels,
    setup: &TextSetup,
    window: &mut Window,
    cx: &gpui::App,
) -> Shaped {
    let (font_size, _) = setup.metrics(display);
    // Checked (`☑`, U+2611) and unchecked (`☐`, U+2610) resolve to different fallback fonts on
    // Windows (Segoe UI Emoji vs. Segoe UI Symbol) with different advance widths. Shape every
    // checkbox run with the same 3-byte 1em placeholder (`\u{3000}`) so byte offsets are
    // unchanged and checked/unchecked task items align to the pixel.
    let shown_owned: String = match display {
        Some(d) if d.runs.iter().any(|r| r.style.checkbox.is_some()) => {
            let mut out = d.text.clone();
            for r in d.runs.iter().filter(|r| r.style.checkbox.is_some()) {
                if r.range.len() == '\u{3000}'.len_utf8() {
                    out.replace_range(r.range.clone(), "\u{3000}");
                }
            }
            out
        }
        Some(d) => d.text.clone(),
        None => raw.to_owned(),
    };
    let plain = |len: usize| {
        run_for(
            RunStyle::default(),
            len,
            &setup.font,
            &setup.mono_font,
            setup.color,
            &setup.palette,
        )
    };
    let completed_task =
        display.is_some_and(|d| d.runs.iter().any(|r| r.style.checkbox == Some(true)));
    let runs: Vec<TextRun> = match (display, marked) {
        (Some(d), marked)
            if let Some(header) = d.block.callout.as_ref().filter(|callout| callout.header) =>
        {
            let accent = crate::editor::style::callout_colors(header.color, setup.palette.dark).0;
            let mut run = plain(d.text.len());
            run.font.weight = gpui::FontWeight::SEMIBOLD;
            run.color = if d.runs.first().is_some_and(|run| run.style.marker) {
                setup.palette.marker
            } else {
                accent
            };
            if let Some(marked) = marked {
                let start = d.display_from_source(marked.start);
                let end = d.display_from_source(marked.end);
                [
                    TextRun {
                        len: start,
                        ..run.clone()
                    },
                    TextRun {
                        len: end - start,
                        underline: Some(UnderlineStyle {
                            color: Some(accent),
                            thickness: px(1.0),
                            wavy: false,
                        }),
                        ..run.clone()
                    },
                    TextRun {
                        len: d.text.len() - end,
                        ..run
                    },
                ]
                .into_iter()
                .filter(|run| run.len > 0)
                .collect()
            } else {
                vec![run]
            }
        }
        (Some(d), marked) => {
            let runs: Vec<TextRun> = d
                .runs
                .iter()
                .map(|r| {
                    let mut style = r.style;
                    if completed_task && style.checkbox.is_none() && !style.marker {
                        style.strike = true;
                    }
                    run_for(
                        style,
                        r.range.len(),
                        &setup.font,
                        &setup.mono_font,
                        setup.color,
                        &setup.palette,
                    )
                })
                .collect();
            if let Some(m) = marked {
                let start = d.display_from_source(m.start);
                let end = d.display_from_source(m.end);
                apply_marked_underline(runs, start..end)
            } else {
                runs
            }
        }
        (None, Some(m)) => [
            plain(m.start),
            TextRun {
                underline: Some(UnderlineStyle {
                    color: Some(setup.color),
                    thickness: px(1.0),
                    wavy: false,
                }),
                ..plain(m.end - m.start)
            },
            plain(raw.len() - m.end),
        ]
        .into_iter()
        .filter(|r| r.len > 0)
        .collect(),
        (None, None) => vec![plain(raw.len())],
    };
    let is_code_line = display.is_some_and(|d| d.block.code != CodeLine::None);
    let runs = if setup.emoji_pack_key != 0 && !is_code_line && !shown_owned.is_ascii() {
        hide_pack_emoji_runs(&shown_owned, runs, cx)
    } else {
        runs
    };
    window
        .text_system()
        .shape_text(
            SharedString::from(shown_owned),
            font_size,
            &runs,
            Some(wrap_width),
            None,
        )
        .ok()
        .and_then(|lines| lines.into_iter().next())
        .map(Rc::new)
        .unwrap_or_default()
}

/// Splits `runs` at `marked` boundaries and adds an IME composition underline to the overlapping
/// segments without altering their fonts or syntax colors.
fn apply_marked_underline(runs: Vec<TextRun>, marked: Range<usize>) -> Vec<TextRun> {
    if marked.is_empty() {
        return runs;
    }
    let mut out = Vec::with_capacity(runs.len() + 2);
    let mut pos = 0usize;
    for run in runs {
        let r_start = pos;
        let r_end = pos + run.len;
        pos = r_end;
        if r_end <= marked.start || r_start >= marked.end {
            out.push(run);
            continue;
        }
        let pre = marked.start.saturating_sub(r_start);
        if pre > 0 {
            out.push(TextRun {
                len: pre,
                ..run.clone()
            });
        }
        let mid_start = r_start.max(marked.start);
        let mid_end = r_end.min(marked.end);
        if mid_end > mid_start {
            out.push(TextRun {
                len: mid_end - mid_start,
                underline: Some(UnderlineStyle {
                    color: Some(run.color),
                    thickness: px(1.0),
                    wavy: false,
                }),
                ..run.clone()
            });
        }
        let post = r_end.saturating_sub(marked.end);
        if post > 0 {
            out.push(TextRun { len: post, ..run });
        }
    }
    out
}

/// Splits `runs` so any emoji grapheme covered by the active emoji pack is shaped with a
/// transparent foreground color. The text system preserves its advance width, wrapping, and caret
/// geometry, while [`crate::editor::element`] paints the pack's high-resolution image in its place.
fn hide_pack_emoji_runs(text: &str, runs: Vec<TextRun>, cx: &gpui::App) -> Vec<TextRun> {
    let mut emoji_ranges: Vec<Range<usize>> = Vec::new();
    let mut pos = 0;
    while pos < text.len() {
        let end = diana_core::motion::next_grapheme(text, pos);
        if end <= pos {
            break;
        }
        let g = &text[pos..end];
        if !g.is_ascii() && crate::emoji_packs::pack_contains(g, cx) {
            emoji_ranges.push(pos..end);
        }
        pos = end;
    }
    if emoji_ranges.is_empty() {
        return runs;
    }
    let mut out = Vec::with_capacity(runs.len() + emoji_ranges.len() * 2);
    let mut run_start = 0;
    let mut emoji_idx = 0;
    for run in runs {
        let run_end = run_start + run.len;
        let mut cursor = run_start;
        while emoji_idx < emoji_ranges.len() && emoji_ranges[emoji_idx].end <= run_start {
            emoji_idx += 1;
        }
        let mut i = emoji_idx;
        while i < emoji_ranges.len() && emoji_ranges[i].start < run_end {
            let er = &emoji_ranges[i];
            let seg_start = er.start.max(cursor);
            let seg_end = er.end.min(run_end);
            if seg_start > cursor {
                out.push(TextRun {
                    len: seg_start - cursor,
                    ..run.clone()
                });
            }
            if seg_end > seg_start {
                out.push(TextRun {
                    len: seg_end - seg_start,
                    color: gpui::transparent_black(),
                    ..run.clone()
                });
            }
            cursor = seg_end;
            if er.end <= run_end {
                i += 1;
            } else {
                break;
            }
        }
        if cursor < run_end {
            out.push(TextRun {
                len: run_end - cursor,
                ..run
            });
        }
        run_start = run_end;
        emoji_idx = i;
    }
    out
}
