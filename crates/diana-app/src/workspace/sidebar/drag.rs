use super::*;

/// An item being dragged in the sidebar file tree to move into another folder.
#[derive(Clone, Debug)]
pub(in crate::workspace) enum DraggedTreeItem {
    Note(Note),
    Folder { path: PathBuf, name: String },
}

impl DraggedTreeItem {
    pub(in crate::workspace) fn can_move_to(&self, dest_folder: &Path) -> bool {
        match self {
            Self::Note(note) => note.path.parent() != Some(dest_folder),
            Self::Folder { path, .. } => {
                path.parent() != Some(dest_folder)
                    && path != dest_folder
                    && !dest_folder.starts_with(path)
            }
        }
    }

    pub(super) fn label(&self) -> &str {
        match self {
            Self::Note(note) => &note.title,
            Self::Folder { name, .. } => name,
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
    }
}
