//! The vault search panel: a search box over the matches found in every note. It only reports
//! which match was chosen; the code that opens it decides what to do.

use crate::i18n::{self, message, tr};
use std::{
    collections::HashMap,
    ops::Range,
    path::PathBuf,
    rc::Rc,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    time::Duration,
};

use diana_core::{
    Note, Vault,
    search::{Match, SearchError, SearchOptions, SearchResults, search_vault_with},
};
use gpui::{
    Context, Entity, EventEmitter, FocusHandle, Focusable, HighlightStyle, IntoElement,
    SharedString, StyledText, Subscription, Task, Window, div, prelude::*, px, uniform_list,
};
use gpui_kit::component::{
    ActiveTheme, Selectable, Sizable, StyledExt,
    button::{Button, ButtonVariants},
    h_flex,
    input::{Input, InputEvent, InputState},
    v_flex,
};

/// Width and height of the panel.
pub const WIDTH: f32 = 640.0;
pub const HEIGHT: f32 = 460.0;
const ROW_HEIGHT: f32 = 28.0;
/// How long to wait after a keystroke before searching.
const DEBOUNCE: Duration = Duration::from_millis(200);

/// What the panel reports.
pub enum SearchEvent {
    /// A match was chosen: open the note and select `range` in it.
    Open { note: Note, range: Range<usize> },
    /// The panel asked to be closed (Escape).
    Closed,
}

/// One row of the result list.
#[derive(Clone)]
pub(crate) enum Row {
    Note {
        title: SharedString,
        /// The note's folder inside the vault, empty at the top level.
        folder: SharedString,
        total: usize,
    },
    Hit {
        note: Note,
        found: Match,
    },
}

/// Where the search stands.
enum Status {
    /// Nothing typed.
    Idle,
    Searching,
    Done {
        total: usize,
        notes: usize,
        truncated: bool,
        skipped: usize,
    },
    Failed(SearchError),
}

pub struct SearchPanel {
    vault: Vault,
    /// Text of open notes with edits not yet on disk, searched in place of their files.
    unsaved: Arc<HashMap<PathBuf, String>>,
    pub(crate) options: SearchOptions,
    pub(crate) input: Entity<InputState>,
    pub(crate) rows: Rc<Vec<Row>>,
    status: Status,
    /// Bumped by every keystroke, so a slow search never replaces a newer one.
    generation: u64,
    /// Set to stop the search in flight.
    cancel: Arc<AtomicBool>,
    _pending: Option<Task<()>>,
    focus: FocusHandle,
    _sub: Subscription,
}

impl EventEmitter<SearchEvent> for SearchPanel {}

impl Focusable for SearchPanel {
    fn focus_handle(&self, _: &gpui::App) -> FocusHandle {
        self.focus.clone()
    }
}

fn rows_for(vault: &Vault, results: &SearchResults) -> Vec<Row> {
    let mut rows = Vec::new();
    for entry in &results.notes {
        let folder = vault
            .relative_path(&entry.note)
            .parent()
            .map(|p| p.to_string_lossy().replace('\\', "/"))
            .unwrap_or_default();
        rows.push(Row::Note {
            title: entry.note.title.clone().into(),
            folder: folder.into(),
            total: entry.total,
        });
        rows.extend(entry.matches.iter().map(|m| Row::Hit {
            note: entry.note.clone(),
            found: m.clone(),
        }));
    }
    rows
}

impl SearchPanel {
    /// `unsaved` is the text of notes that are open with changes not saved yet.
    pub fn new(
        vault: Vault,
        unsaved: HashMap<PathBuf, String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let input = i18n::input("vault_search", window, cx);
        input.update(cx, |s, cx| s.focus(window, cx));
        let sub = cx.subscribe(&input, |this, _, event: &InputEvent, cx| match event {
            InputEvent::Change => this.query_changed(cx),
            InputEvent::PressEnter { .. } => this.open_first(cx),
            _ => {}
        });
        Self {
            vault,
            unsaved: Arc::new(unsaved),
            options: SearchOptions::default(),
            input,
            rows: Rc::new(Vec::new()),
            status: Status::Idle,
            generation: 0,
            cancel: Arc::new(AtomicBool::new(false)),
            _pending: None,
            focus: cx.focus_handle(),
            _sub: sub,
        }
    }

    /// Starts a search for what is typed, after a short pause.
    pub(crate) fn query_changed(&mut self, cx: &mut Context<Self>) {
        self.cancel.store(true, Ordering::Relaxed);
        self.generation += 1;
        let generation = self.generation;
        let query = self.input.read(cx).value().to_string();
        if query.trim().is_empty() {
            self.rows = Rc::new(Vec::new());
            self.status = Status::Idle;
            self._pending = None;
            cx.notify();
            return;
        }
        self.status = Status::Searching;
        let cancel = Arc::new(AtomicBool::new(false));
        self.cancel = cancel.clone();
        let vault = self.vault.clone();
        let (options, unsaved) = (self.options, self.unsaved.clone());
        self._pending = Some(cx.spawn(async move |this, cx| {
            cx.background_executor().timer(DEBOUNCE).await;
            let run_vault = vault.clone();
            let result =
                cx.background_executor()
                    .spawn(async move {
                        search_vault_with(&run_vault, &query, options, &unsaved, &cancel)
                    })
                    .await;
            this.update(cx, |this, cx| {
                if this.generation != generation {
                    return;
                }
                match result {
                    Ok(results) => {
                        this.rows = Rc::new(rows_for(&vault, &results));
                        this.status = Status::Done {
                            total: results.total,
                            notes: results.notes.len(),
                            truncated: results.truncated,
                            skipped: results.skipped,
                        };
                    }
                    Err(e) => {
                        this.rows = Rc::new(Vec::new());
                        this.status = Status::Failed(e);
                    }
                }
                cx.notify();
            })
            .ok();
        }));
        cx.notify();
    }

    /// A toggle button of the search box ("Aa" for case, ".*" for regular expressions).
    fn option_button(
        &self,
        id: &'static str,
        label: &'static str,
        tip: &'static str,
        on: bool,
        flip: fn(&mut SearchOptions),
        cx: &mut Context<Self>,
    ) -> impl IntoElement + use<> {
        Button::new(id)
            .ghost()
            .small()
            .selected(on)
            .label(label)
            .tooltip(tip)
            .on_click(cx.listener(move |this, _, _, cx| {
                flip(&mut this.options);
                this.query_changed(cx);
            }))
    }

    fn open(&mut self, note: Note, range: Range<usize>, cx: &mut Context<Self>) {
        cx.emit(SearchEvent::Open { note, range });
    }

    fn open_first(&mut self, cx: &mut Context<Self>) {
        let first = self.rows.iter().find_map(|r| match r {
            Row::Hit { note, found } => Some((note.clone(), found.range.clone())),
            Row::Note { .. } => None,
        });
        if let Some((note, range)) = first {
            self.open(note, range, cx);
        }
    }

    fn render_row(&self, ix: usize, row: &Row, cx: &mut Context<Self>) -> gpui::AnyElement {
        let t = cx.theme();
        let (muted, hover, accent) = (t.muted_foreground, t.list_hover, t.selection);
        match row {
            Row::Note {
                title,
                folder,
                total,
            } => h_flex()
                .h(px(ROW_HEIGHT))
                .px_2()
                .gap_2()
                .items_center()
                .child(div().font_medium().truncate().child(title.clone()))
                .when(!folder.is_empty(), |d| {
                    d.child(
                        div()
                            .text_xs()
                            .text_color(muted)
                            .truncate()
                            .child(folder.clone()),
                    )
                })
                .child(div().text_xs().text_color(muted).child(format!("{total}")))
                .into_any_element(),
            Row::Hit { note, found } => {
                let (note, range) = (note.clone(), found.range.clone());
                let highlight = HighlightStyle {
                    background_color: Some(accent),
                    font_weight: Some(gpui::FontWeight::BOLD),
                    ..HighlightStyle::default()
                };
                h_flex()
                    .id(("search-hit", ix))
                    .h(px(ROW_HEIGHT))
                    .pl_6()
                    .pr_2()
                    .gap_2()
                    .items_center()
                    .rounded(t.radius)
                    .cursor_pointer()
                    .text_sm()
                    .hover(move |d| d.bg(hover))
                    .on_click(
                        cx.listener(move |this, _, _, cx| {
                            this.open(note.clone(), range.clone(), cx)
                        }),
                    )
                    .child(
                        div()
                            .w(px(34.0))
                            .flex_none()
                            .text_xs()
                            .text_color(muted)
                            .child(format!("{}", found.line)),
                    )
                    .child(
                        div().min_w(px(0.0)).truncate().child(
                            StyledText::new(found.snippet.clone())
                                .with_highlights([(found.highlight.clone(), highlight)]),
                        ),
                    )
                    .into_any_element()
            }
        }
    }

    fn status_text(&self) -> Option<String> {
        match &self.status {
            Status::Idle => None,
            Status::Searching => Some(tr("searching").to_owned()),
            Status::Failed(SearchError::Regex(error)) => {
                Some(message("search_regex_failed", &[("error", error)]))
            }
            Status::Failed(SearchError::Vault(error)) => {
                Some(message("search_vault_failed", &[("error", error)]))
            }
            Status::Done {
                total: 0, skipped, ..
            } => Some(if *skipped == 0 {
                tr("no_matches").to_owned()
            } else {
                message("no_matches_skipped", &[("skipped", skipped)])
            }),
            Status::Done {
                total,
                notes,
                truncated,
                skipped,
            } => {
                let total = if *truncated {
                    format!("{total}+")
                } else {
                    total.to_string()
                };
                let key = if *skipped == 0 {
                    "search_matches"
                } else {
                    "search_matches_skipped"
                };
                Some(message(
                    key,
                    &[("count", &total), ("notes", notes), ("skipped", skipped)],
                ))
            }
        }
    }
}

impl Render for SearchPanel {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let rows = self.rows.clone();
        let count = rows.len();
        let status = self.status_text();
        let t = cx.theme();
        let (border, bg, fg, muted, radius) = (
            t.border,
            t.popover,
            t.popover_foreground,
            t.muted_foreground,
            t.radius,
        );
        // just the search box until there is something to list
        let expanded = count > 0;
        v_flex()
            .w(px(WIDTH))
            .when(expanded, |d| d.h(px(HEIGHT)))
            .p_2()
            .gap_2()
            .rounded(radius)
            .border_1()
            .border_color(border)
            .bg(bg)
            .text_color(fg)
            .track_focus(&self.focus)
            .on_key_down(cx.listener(|_, e: &gpui::KeyDownEvent, _, cx| {
                if e.keystroke.key == "escape" {
                    cx.emit(SearchEvent::Closed);
                }
            }))
            .child(
                h_flex()
                    .gap_1()
                    .items_center()
                    .child(div().flex_1().child(Input::new(&self.input).small()))
                    .child(self.option_button(
                        "search-case",
                        "Aa",
                        tr("match_case"),
                        self.options.case_sensitive,
                        |o| o.case_sensitive = !o.case_sensitive,
                        cx,
                    ))
                    .child(self.option_button(
                        "search-regex",
                        ".*",
                        tr("regular_expression"),
                        self.options.regex,
                        |o| o.regex = !o.regex,
                        cx,
                    )),
            )
            .when(expanded, |d| {
                d.child(
                    uniform_list(
                        "search-results",
                        count,
                        cx.processor(move |this, range: Range<usize>, _, cx| {
                            range
                                .filter_map(|i| rows.get(i).map(|r| (i, r)))
                                .map(|(i, row)| this.render_row(i, row, cx))
                                .collect::<Vec<_>>()
                        }),
                    )
                    .flex_1()
                    .min_h(px(0.0)),
                )
            })
            .when_some(status, |d, text| {
                d.child(div().px_1().text_xs().text_color(muted).child(text))
            })
    }
}
