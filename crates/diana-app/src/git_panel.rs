//! Right-side Git synchronization panel: repository status, commit/pull/push/sync actions,
//! changed files list, conflict resolution, and recent commit history.

use crate::i18n::{self, message, tr};
use std::path::PathBuf;

use diana_core::git::{
    self, ChangedFile, ConflictChoice, FileStatusKind, RepoState, RepoStatus, SyncOutcome,
};
use gpui::{
    Context, Entity, EventEmitter, FocusHandle, Focusable, IntoElement, SharedString, Window, div,
    prelude::*, px,
};
use gpui_kit::assets::IconName;
use gpui_kit::component::{
    ActiveTheme, Disableable, Icon, Sizable, StyledExt,
    button::{Button, ButtonVariants},
    h_flex,
    input::{Input, InputEvent, InputState},
    v_flex,
};

pub const WIDTH: f32 = 276.0;

fn git_error(error: git::GitError) -> SharedString {
    match error {
        git::GitError::NotInstalled => tr("git_missing").into(),
        error => error.to_string().into(),
    }
}

/// Events emitted by [`GitPanel`] to [`Workspace`].
pub enum GitPanelEvent {
    /// Flush any unsaved editor buffer to disk before Git reads/commits it.
    FlushSave,
    /// The working tree may have changed (pull/sync/discard/abort); rescan vault & reload open note.
    VaultChanged,
    /// Open the note at this path (relative to vault root) in the editor.
    OpenFile(PathBuf),
    /// The panel asked to be closed.
    Closed,
}

type AfterSave = Box<dyn FnOnce(&mut GitPanel, &mut Context<GitPanel>)>;

pub struct GitPanel {
    after_save: Option<AfterSave>,
    advanced: bool,
    repo: PathBuf,
    pub(crate) state: Option<RepoState>,
    busy: bool,
    error: Option<SharedString>,
    notice: Option<SharedString>,
    editing_remote: bool,
    commit_input: Entity<InputState>,
    remote_input: Entity<InputState>,
    focus: FocusHandle,
    _commit_sub: gpui::Subscription,
}

impl EventEmitter<GitPanelEvent> for GitPanel {}

impl Focusable for GitPanel {
    fn focus_handle(&self, _: &gpui::App) -> FocusHandle {
        self.focus.clone()
    }
}

impl GitPanel {
    #[cfg(test)]
    pub fn status_label(&self) -> &'static str {
        if self.busy {
            return tr("git_syncing");
        }
        if self.error.is_some() {
            return tr("git_failed");
        }
        if matches!(&self.state,Some(RepoState::Ready(st)) if st.rebasing || st.changes.iter().any(|f|f.kind==FileStatusKind::Conflicted))
        {
            return tr("git_attention");
        }
        tr("git_panel")
    }

    pub fn new(repo: PathBuf, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let commit_input = i18n::input("commit_message", window, cx);
        let remote_input = i18n::input("remote_url_placeholder", window, cx);
        let _commit_sub = cx.subscribe(&commit_input, |this, _, event: &InputEvent, cx| {
            if matches!(event, InputEvent::PressEnter { .. }) {
                this.sync(cx);
            }
        });
        let mut panel = Self {
            after_save: None,
            advanced: false,
            repo,
            state: None,
            busy: false,
            error: None,
            notice: None,
            editing_remote: false,
            commit_input,
            remote_input,
            focus: cx.focus_handle(),
            _commit_sub,
        };
        panel.refresh(cx);
        panel
    }

    /// Reloads repository status in the background.
    pub fn refresh(&mut self, cx: &mut Context<Self>) {
        self.error = None;
        self.reload_status(cx);
    }

    fn reload_status(&mut self, cx: &mut Context<Self>) {
        let repo = self.repo.clone();
        cx.spawn(async move |this, cx| {
            let res = cx
                .background_executor()
                .spawn(async move { git::status(&repo) })
                .await;
            this.update(cx, |this, cx| {
                match res {
                    Ok(state) => {
                        this.state = Some(state);
                    }
                    Err(e) => {
                        this.error = Some(git_error(e));
                    }
                }
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    fn default_message() -> String {
        "sync: notes update".to_owned()
    }

    fn commit_message(&self, cx: &gpui::App) -> String {
        let msg = self.commit_input.read(cx).value().trim().to_owned();
        if msg.is_empty() {
            Self::default_message()
        } else {
            msg
        }
    }

    pub fn saved(&mut self, ok: bool, cx: &mut Context<Self>) {
        if let Some(next) = self.after_save.take() {
            self.busy = false;
            if ok {
                next(self, cx)
            } else {
                self.error = Some(tr("git_save_blocked").into());
                cx.notify();
            }
        }
    }

    #[cfg(test)]
    pub(crate) fn test_after_save(
        &mut self,
        read: impl FnOnce(PathBuf) + Send + 'static,
        cx: &mut Context<Self>,
    ) {
        self.run_task(
            true,
            move |root| {
                read(root);
                Ok((None, false))
            },
            |_, _| {},
            cx,
        );
    }

    fn run_task<F, T>(&mut self, flush: bool, work: F, done: T, cx: &mut Context<Self>)
    where
        F: FnOnce(PathBuf) -> Result<(Option<SharedString>, bool), git::GitError> + Send + 'static,
        T: FnOnce(&mut Self, &mut Context<Self>) + Send + 'static,
    {
        if self.busy {
            return;
        }
        if flush {
            self.busy = true;
            self.after_save = Some(Box::new(move |panel, cx| {
                panel.run_task(false, work, done, cx)
            }));
            cx.emit(GitPanelEvent::FlushSave);
            cx.notify();
            return;
        }
        self.busy = true;
        self.error = None;
        self.notice = None;
        let repo = self.repo.clone();
        cx.notify();

        cx.spawn(async move |this, cx| {
            let res = cx
                .background_executor()
                .spawn(async move {
                    let result = work(repo.clone())?;
                    let state = git::status(&repo)?;
                    Ok::<_, git::GitError>((result, state))
                })
                .await;
            this.update(cx, |this, cx| {
                this.busy = false;
                match res {
                    Ok(((notice, vault_changed), state)) => {
                        this.state = Some(state);
                        this.notice = notice;
                        done(this, cx);
                        if vault_changed {
                            cx.emit(GitPanelEvent::VaultChanged);
                        }
                    }
                    Err(e) => {
                        this.error = Some(git_error(e));
                        this.reload_status(cx);
                        cx.emit(GitPanelEvent::VaultChanged);
                    }
                }
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    fn init_repo(&mut self, cx: &mut Context<Self>) {
        let remote = self.remote_input.read(cx).value().trim().to_owned();
        self.run_task(
            false,
            move |repo| {
                let r = (!remote.is_empty()).then_some(remote.as_str());
                git::init_repo(&repo, r)?;
                Ok((Some(tr("repo_initialized").into()), true))
            },
            |_, _| {},
            cx,
        );
    }

    fn save_remote(&mut self, cx: &mut Context<Self>) {
        let remote = self.remote_input.read(cx).value().trim().to_owned();
        if remote.is_empty() {
            self.error = Some(tr("remote_empty").into());
            cx.notify();
            return;
        }
        self.run_task(
            false,
            move |repo| {
                git::set_remote(&repo, &remote)?;
                Ok((Some(tr("remote_updated").into()), false))
            },
            |this, _| this.editing_remote = false,
            cx,
        );
    }

    fn commit(&mut self, cx: &mut Context<Self>) {
        let msg = self.commit_message(cx);
        self.run_task(
            true,
            move |repo| {
                let committed = git::commit_all(&repo, &msg)?;
                let notice = if committed {
                    Some(tr("committed").into())
                } else {
                    Some(tr("nothing_to_commit").into())
                };
                Ok((notice, false))
            },
            |this, cx| {
                this.commit_input.update(cx, |s, cx| {
                    // InputState::set_value requires a Window; keep or clear on next edit.
                    let _ = (s, cx);
                });
            },
            cx,
        );
    }

    fn pull(&mut self, cx: &mut Context<Self>) {
        self.run_task(
            true,
            |repo| match git::pull(&repo)? {
                SyncOutcome::Synced { pulled, .. } => Ok((
                    Some(
                        if pulled {
                            tr("pulled")
                        } else {
                            tr("up_to_date")
                        }
                        .into(),
                    ),
                    pulled,
                )),
                SyncOutcome::Conflicts(files) => Ok((
                    Some(message("git_conflict_count", &[("count", &files.len())]).into()),
                    true,
                )),
            },
            |_, _| {},
            cx,
        );
    }

    fn push(&mut self, cx: &mut Context<Self>) {
        self.run_task(
            false,
            |repo| {
                let pushed = git::push(&repo)?;
                Ok((
                    Some(
                        if pushed {
                            tr("pushed")
                        } else {
                            tr("no_remote")
                        }
                        .into(),
                    ),
                    false,
                ))
            },
            |_, _| {},
            cx,
        );
    }

    pub fn sync(&mut self, cx: &mut Context<Self>) {
        let msg = self.commit_message(cx);
        self.run_task(
            true,
            move |repo| match git::sync(&repo, &msg)? {
                SyncOutcome::Synced {
                    committed,
                    pulled,
                    pushed,
                } => {
                    let msg = match (committed, pulled, pushed) {
                        (false, false, false) => tr("up_to_date"),
                        (_, _, true) => tr("synced"),
                        (true, _, false) => tr("committed_local"),
                        (false, true, false) => tr("pulled"),
                    };
                    Ok((Some(msg.into()), pulled))
                }
                SyncOutcome::Conflicts(files) => Ok((
                    Some(message("git_conflict_count", &[("count", &files.len())]).into()),
                    true,
                )),
            },
            |_, _| {},
            cx,
        );
    }

    fn discard(&mut self, file: ChangedFile, cx: &mut Context<Self>) {
        let untracked = file.kind == FileStatusKind::Untracked;
        self.run_task(
            false,
            move |repo| {
                git::discard_file(&repo, &file.path, untracked)?;
                Ok((Some(tr("discarded").into()), true))
            },
            |_, _| {},
            cx,
        );
    }

    fn resolve(&mut self, path: String, choice: ConflictChoice, cx: &mut Context<Self>) {
        self.run_task(
            false,
            move |repo| {
                git::resolve_conflict(&repo, &path, choice)?;
                Ok((Some(tr("conflict_resolved").into()), true))
            },
            |_, _| {},
            cx,
        );
    }

    fn continue_rebase(&mut self, cx: &mut Context<Self>) {
        self.run_task(
            true,
            |repo| match git::continue_rebase(&repo)? {
                SyncOutcome::Synced { .. } => Ok((Some(tr("rebase_synced").into()), true)),
                SyncOutcome::Conflicts(files) => Ok((
                    Some(message("git_remaining_conflicts", &[("count", &files.len())]).into()),
                    true,
                )),
            },
            |_, _| {},
            cx,
        );
    }

    fn abort_rebase(&mut self, cx: &mut Context<Self>) {
        self.run_task(
            false,
            |repo| {
                git::abort_rebase(&repo)?;
                Ok((Some(tr("sync_aborted").into()), true))
            },
            |_, _| {},
            cx,
        );
    }

    fn render_not_repo(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let t = cx.theme();
        v_flex()
            .p_3()
            .gap_3()
            .child(
                div()
                    .text_sm()
                    .text_color(t.muted_foreground)
                    .child(tr("not_repo")),
            )
            .child(
                v_flex()
                    .gap_1p5()
                    .child(
                        div()
                            .text_xs()
                            .text_color(t.muted_foreground)
                            .child(tr("remote_url_optional")),
                    )
                    .child(Input::new(&self.remote_input).small()),
            )
            .child(
                Button::new("git-init")
                    .primary()
                    .small()
                    .label(tr("init_repo"))
                    .disabled(self.busy)
                    .on_click(cx.listener(|this, _, _, cx| this.init_repo(cx))),
            )
    }

    fn render_ready(&self, st: &RepoStatus, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let t = cx.theme();
        let (muted, hover, border, danger, green, yellow) = (
            t.muted_foreground,
            t.list_hover,
            t.border,
            t.danger,
            t.green,
            t.yellow,
        );

        let sync_counts = match (st.ahead, st.behind) {
            (0, 0) => None,
            (a, b) => Some(format!("↑{a} ↓{b}")),
        };

        let remote_label = st
            .remote
            .as_deref()
            .unwrap_or(tr("git_no_remote"))
            .to_owned();

        let show_remote_editor = self.editing_remote || st.remote.is_none();

        let change_rows = st.changes.iter().enumerate().map(|(i, file)| {
            let badge_color = match file.kind {
                FileStatusKind::Added | FileStatusKind::Untracked => green,
                FileStatusKind::Deleted | FileStatusKind::Conflicted => danger,
                FileStatusKind::Modified | FileStatusKind::Renamed => yellow,
            };
            let open_path = PathBuf::from(&file.path);
            let is_md = file.path.to_ascii_lowercase().ends_with(".md");
            let (mine, theirs) = if st.rebasing {
                (ConflictChoice::Theirs, ConflictChoice::Ours)
            } else {
                (ConflictChoice::Ours, ConflictChoice::Theirs)
            };
            let file_for_discard = file.clone();
            let path_for_ours = file.path.clone();
            let path_for_theirs = file.path.clone();
            let is_conflict = file.kind == FileStatusKind::Conflicted;

            h_flex()
                .id(("git-change", i))
                .h(px(26.0))
                .px_1p5()
                .gap_1p5()
                .items_center()
                .rounded(t.radius)
                .hover(move |d| d.bg(hover))
                .child(
                    div()
                        .w(px(14.0))
                        .flex_none()
                        .text_xs()
                        .font_semibold()
                        .text_color(badge_color)
                        .child(file.kind.badge()),
                )
                .child(
                    div()
                        .id(("git-open", i))
                        .flex_1()
                        .min_w(px(0.0))
                        .text_xs()
                        .truncate()
                        .when(is_md, |d| {
                            d.cursor_pointer().on_click(cx.listener(move |_, _, _, cx| {
                                cx.emit(GitPanelEvent::OpenFile(open_path.clone()));
                            }))
                        })
                        .child(file.path.clone()),
                )
                .when(
                    is_conflict
                        && !(is_md && st.rebasing && st.text_conflicts.contains(&file.path)),
                    |d| {
                        d.child(
                            Button::new(("git-ours", i))
                                .ghost()
                                .xsmall()
                                .label(tr("mine"))
                                .disabled(self.busy)
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    this.resolve(path_for_ours.clone(), mine, cx)
                                })),
                        )
                        .child(
                            Button::new(("git-theirs", i))
                                .ghost()
                                .xsmall()
                                .label(tr("theirs"))
                                .disabled(self.busy)
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    this.resolve(path_for_theirs.clone(), theirs, cx)
                                })),
                        )
                    },
                )
                .when(!is_conflict, |d| {
                    d.child(
                        Button::new(("git-discard", i))
                            .ghost()
                            .xsmall()
                            .w(px(20.0))
                            .h(px(20.0))
                            .px_0()
                            .tooltip(tr("discard_changes"))
                            .disabled(self.busy)
                            .child(Icon::new(IconName::Undo).size_3())
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.discard(file_for_discard.clone(), cx)
                            })),
                    )
                })
        });

        let history_rows = st.history.iter().enumerate().map(|(i, c)| {
            h_flex()
                .id(("git-commit", i))
                .py_1()
                .px_1p5()
                .gap_1p5()
                .items_baseline()
                .child(
                    div()
                        .flex_none()
                        .text_xs()
                        .font_family("Consolas")
                        .text_color(muted)
                        .child(c.hash.clone()),
                )
                .child(
                    div()
                        .flex_1()
                        .min_w(px(0.0))
                        .text_xs()
                        .truncate()
                        .child(c.summary.clone()),
                )
                .child(
                    div()
                        .flex_none()
                        .text_xs()
                        .text_color(muted)
                        .child(c.relative_time.clone()),
                )
        });

        v_flex()
            .flex_1()
            .min_h(px(0.0))
            .child(
                // Branch & remote header
                v_flex()
                    .p_3()
                    .gap_2()
                    .border_b_1()
                    .border_color(border)
                    .child(
                        h_flex()
                            .gap_1p5()
                            .items_center()
                            .justify_between()
                            .child(
                                h_flex()
                                    .gap_1p5()
                                    .items_center()
                                    .min_w(px(0.0))
                                    .child(Icon::new(IconName::GitBranch).size_3p5())
                                    .child(
                                        div()
                                            .text_xs()
                                            .font_semibold()
                                            .truncate()
                                            .child(st.branch.clone()),
                                    )
                                    .child(
                                        div()
                                            .text_xs()
                                            .text_color(muted)
                                            .truncate()
                                            .child(format!("· {remote_label}")),
                                    ),
                            )
                            .child(
                                h_flex()
                                    .gap_1()
                                    .items_center()
                                    .when_some(sync_counts, |d, counts| {
                                        d.child(div().text_xs().text_color(muted).child(counts))
                                    })
                                    .child(
                                        Button::new("git-edit-remote")
                                            .ghost()
                                            .xsmall()
                                            .w(px(20.0))
                                            .h(px(20.0))
                                            .px_0()
                                            .tooltip(tr("set_remote"))
                                            .child(Icon::new(IconName::Link).size_3())
                                            .on_click(cx.listener(|this, _, window, cx| {
                                                this.editing_remote = !this.editing_remote;
                                                if this.editing_remote
                                                    && let Some(RepoState::Ready(st)) = &this.state
                                                    && let Some(url) = &st.remote_url
                                                {
                                                    let url = url.clone();
                                                    this.remote_input.update(cx, |s, cx| {
                                                        s.set_value(url, window, cx)
                                                    });
                                                }
                                                cx.notify();
                                            })),
                                    ),
                            ),
                    )
                    .when(show_remote_editor, |d| {
                        d.child(
                            h_flex()
                                .gap_1()
                                .child(
                                    div()
                                        .flex_1()
                                        .min_w(px(0.0))
                                        .child(Input::new(&self.remote_input).small()),
                                )
                                .child(
                                    Button::new("git-save-remote")
                                        .small()
                                        .label(tr("set"))
                                        .disabled(self.busy)
                                        .on_click(
                                            cx.listener(|this, _, _, cx| this.save_remote(cx)),
                                        ),
                                ),
                        )
                    })
                    .when(st.rebasing, |d| {
                        d.child(
                            v_flex()
                                .p_2()
                                .gap_1p5()
                                .rounded(t.radius)
                                .border_1()
                                .border_color(danger)
                                .child(
                                    div()
                                        .text_xs()
                                        .text_color(danger)
                                        .child(tr("rebase_conflict")),
                                )
                                .child(
                                    h_flex()
                                        .gap_1p5()
                                        .child(
                                            Button::new("git-abort")
                                                .small()
                                                .flex_1()
                                                .label(tr("abort"))
                                                .disabled(self.busy)
                                                .on_click(cx.listener(|this, _, _, cx| {
                                                    this.abort_rebase(cx)
                                                })),
                                        )
                                        .child(
                                            Button::new("git-continue")
                                                .primary()
                                                .small()
                                                .flex_1()
                                                .label(tr("continue"))
                                                .disabled(self.busy)
                                                .on_click(cx.listener(|this, _, _, cx| {
                                                    this.continue_rebase(cx)
                                                })),
                                        ),
                                ),
                        )
                    })
                    .when(!st.rebasing, |d| {
                        d.child(
                            Button::new("git-sync")
                                .primary()
                                .small()
                                .label(if self.busy {
                                    tr("git_syncing")
                                } else {
                                    tr("git_sync")
                                })
                                .disabled(self.busy)
                                .on_click(cx.listener(|this, _, _, cx| this.sync(cx))),
                        )
                        .child(
                            Button::new("git-more")
                                .ghost()
                                .xsmall()
                                .label(tr("git_advanced"))
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.advanced = !this.advanced;
                                    cx.notify()
                                })),
                        )
                    })
                    .when(!st.rebasing && self.advanced, |d| {
                        d.child(Input::new(&self.commit_input).small())
                            .child(
                                h_flex().gap_1().child(
                                    Button::new("git-commit")
                                        .small()
                                        .flex_1()
                                        .label(tr("commit"))
                                        .disabled(self.busy || st.changes.is_empty())
                                        .on_click(cx.listener(|this, _, _, cx| this.commit(cx))),
                                ),
                            )
                            .child(
                                h_flex()
                                    .gap_1()
                                    .child(
                                        Button::new("git-pull")
                                            .ghost()
                                            .xsmall()
                                            .flex_1()
                                            .label(tr("pull"))
                                            .disabled(self.busy || st.remote.is_none())
                                            .on_click(cx.listener(|this, _, _, cx| this.pull(cx))),
                                    )
                                    .child(
                                        Button::new("git-push")
                                            .ghost()
                                            .xsmall()
                                            .flex_1()
                                            .label(tr("push"))
                                            .disabled(self.busy || st.remote.is_none())
                                            .on_click(cx.listener(|this, _, _, cx| this.push(cx))),
                                    ),
                            )
                    }),
            )
            .child(
                // Scrollable Changes + History
                v_flex()
                    .id("git-panel-scroll")
                    .flex_1()
                    .min_h(px(0.0))
                    .overflow_y_scroll()
                    .p_2()
                    .gap_3()
                    .child(
                        v_flex()
                            .gap_0p5()
                            .child(
                                div()
                                    .px_1p5()
                                    .pb_1()
                                    .text_xs()
                                    .font_medium()
                                    .text_color(muted)
                                    .child(message(
                                        "changes_count",
                                        &[("count", &st.changes.len())],
                                    )),
                            )
                            .when(st.changes.is_empty(), |d| {
                                d.child(
                                    div()
                                        .px_1p5()
                                        .text_xs()
                                        .text_color(muted)
                                        .child(tr("working_tree_clean")),
                                )
                            })
                            .children(change_rows),
                    )
                    .when(!st.history.is_empty(), |d| {
                        d.child(
                            v_flex()
                                .gap_0p5()
                                .child(
                                    div()
                                        .px_1p5()
                                        .pb_1()
                                        .text_xs()
                                        .font_medium()
                                        .text_color(muted)
                                        .child(tr("history")),
                                )
                                .children(history_rows),
                        )
                    }),
            )
    }
}

impl Render for GitPanel {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let t = cx.theme();
        let (border, bg, fg, muted, danger) = (
            t.sidebar_border,
            t.sidebar,
            t.sidebar_foreground,
            t.muted_foreground,
            t.danger,
        );

        let controls_pad = if cfg!(target_os = "macos") {
            px(12.0)
        } else {
            px(112.0)
        };

        v_flex()
            .w(px(WIDTH))
            .h_full()
            .flex_none()
            .border_l_1()
            .border_color(border)
            .bg(bg)
            .text_color(fg)
            .track_focus(&self.focus)
            .child(
                h_flex()
                    .h(px(34.0))
                    .flex_none()
                    .pl_3()
                    .pr(controls_pad)
                    .items_center()
                    .justify_between()
                    .border_b_1()
                    .border_color(border)
                    .child(div().text_xs().font_semibold().child(tr("git_panel")))
                    .child(
                        h_flex()
                            .gap_0p5()
                            .child(
                                Button::new("git-refresh")
                                    .ghost()
                                    .small()
                                    .w(px(24.0))
                                    .h(px(24.0))
                                    .px_0()
                                    .tooltip(tr("refresh"))
                                    .disabled(self.busy)
                                    .child(Icon::new(IconName::RefreshCw).size_3p5())
                                    .on_click(cx.listener(|this, _, _, cx| this.refresh(cx))),
                            )
                            .child(
                                Button::new("git-close")
                                    .ghost()
                                    .small()
                                    .w(px(24.0))
                                    .h(px(24.0))
                                    .px_0()
                                    .tooltip(tr("close"))
                                    .child(Icon::new(IconName::Close).size_3p5())
                                    .on_click(
                                        cx.listener(|_, _, _, cx| cx.emit(GitPanelEvent::Closed)),
                                    ),
                            ),
                    ),
            )
            .when_some(self.error.clone(), |d, err| {
                d.child(
                    div()
                        .px_3()
                        .py_1p5()
                        .border_b_1()
                        .border_color(border)
                        .text_xs()
                        .text_color(danger)
                        .child(err),
                )
            })
            .when_some(self.notice.clone(), |d, msg| {
                d.child(
                    div()
                        .px_3()
                        .py_1p5()
                        .border_b_1()
                        .border_color(border)
                        .text_xs()
                        .text_color(muted)
                        .child(msg),
                )
            })
            .child(match &self.state {
                None => div()
                    .p_3()
                    .text_xs()
                    .text_color(muted)
                    .child(tr("checking_repo"))
                    .into_any_element(),
                Some(RepoState::NotRepo) => self.render_not_repo(cx).into_any_element(),
                Some(RepoState::Ready(st)) => self.render_ready(st, cx).into_any_element(),
            })
    }
}
