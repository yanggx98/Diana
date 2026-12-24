use super::*;

/// An item (or selection of notes) being dragged in the sidebar file tree.
#[derive(Clone, Debug)]
pub(in crate::workspace) enum DraggedTreeItem {
    Note(Note),
    Notes(Vec<Note>),
    Folder { path: PathBuf, name: String },
}

impl DraggedTreeItem {
    pub(in crate::workspace) fn can_move_to(&self, dest_folder: &Path) -> bool {
        match self {
            Self::Note(note) => note.path.parent() != Some(dest_folder),
            Self::Notes(notes) => notes
                .iter()
                .any(|note| note.path.parent() != Some(dest_folder)),
            Self::Folder { path, .. } => {
                path.parent() != Some(dest_folder)
                    && path != dest_folder
                    && !dest_folder.starts_with(path)
            }
        }
    }

    pub(in crate::workspace) fn has_droppable_board_notes(&self) -> bool {
        match self {
            Self::Note(note) => !note.is_board(),
            Self::Notes(notes) => notes.iter().any(|note| !note.is_board()),
            Self::Folder { .. } => false,
        }
    }

    pub(in crate::workspace) fn droppable_board_notes(&self) -> Vec<Note> {
        match self {
            Self::Note(note) if !note.is_board() => vec![note.clone()],
            Self::Notes(notes) => notes.iter().filter(|n| !n.is_board()).cloned().collect(),
            _ => Vec::new(),
        }
    }

    pub(super) fn label(&self) -> &str {
        match self {
            Self::Note(note) => &note.title,
            Self::Notes(notes) => notes.first().map_or("", |n| n.title.as_str()),
            Self::Folder { name, .. } => name,
        }
    }

    pub(super) fn count(&self) -> usize {
        match self {
            Self::Notes(notes) => notes.len().max(1),
            Self::Note(_) | Self::Folder { .. } => 1,
        }
    }

    pub(super) fn is_folder(&self) -> bool {
        matches!(self, Self::Folder { .. })
    }
}

/// Floating preview pill rendered under the cursor while dragging a sidebar tree item.
pub(super) struct TreeDragPreview {
    pub(super) label: String,
    pub(super) is_folder: bool,
    pub(super) count: usize,
}

impl Render for TreeDragPreview {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let t = cx.theme();
        h_flex()
            .px_2p5()
            .py_1()
            .gap_1p5()
            .items_center()
            .rounded(t.radius)
            .bg(t.popover)
            .border_1()
            .border_color(t.primary)
            .text_xs()
            .text_color(t.foreground)
            .opacity(0.92)
            .child(
                Icon::new(if self.is_folder {
                    IconName::Folder
                } else {
                    IconName::FileText
                })
                .xsmall()
                .text_color(t.primary),
            )
            .child(self.label.clone())
            .when(self.count > 1, |d| {
                d.child(
                    div()
                        .px_1p5()
                        .py(px(1.0))
                        .rounded(px(999.0))
                        .bg(t.primary)
                        .text_xs()
                        .font_semibold()
                        .text_color(t.primary_foreground)
                        .child(self.count.to_string()),
                )
            })
    }
}
