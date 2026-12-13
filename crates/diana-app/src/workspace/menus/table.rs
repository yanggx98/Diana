use super::*;

impl Workspace {
    /// A table cell was right-clicked in the open note: the table menu opens there.
    pub(in crate::workspace) fn on_table_menu(&mut self, cx: &mut Context<Self>) {
        let Some(editor) = self.editor.clone() else {
            return;
        };
        if let Some(at) = editor.update(cx, |e, _| e.take_table_menu()) {
            self.table_menu = Some(at);
            cx.notify();
        }
    }

    pub(in crate::workspace) fn render_table_menu(
        &self,
        cx: &mut Context<Self>,
    ) -> Option<impl IntoElement + use<>> {
        self.render_table_menu_at(self.table_menu?, None, cx)
    }

    pub(in crate::workspace) fn render_table_handle_menu(
        &self,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Option<impl IntoElement + use<>> {
        let (start, handle, mut at) = self.table_handle_menu?;
        let view = window.viewport_size();
        let height = match handle {
            TableHandle::Row(_) => px(104.0),
            TableHandle::Column(_) => px(224.0),
        };
        at.x = at.x.min((view.width - px(200.0)).max(px(0.0)));
        at.y = at.y.min((view.height - height).max(px(0.0)));
        self.render_table_menu_at(at, Some((start, handle)), cx)
    }

    fn render_table_menu_at(
        &self,
        at: Point<Pixels>,
        target: Option<(usize, TableHandle)>,
        cx: &mut Context<Self>,
    ) -> Option<impl IntoElement + use<>> {
        let t = cx.theme();
        let (hover, border) = (t.list_hover, t.border);
        let entries: [(&'static str, IconName, &'static str, TableOp); 11] = [
            (
                "tm-above",
                IconName::ArrowUp,
                tr("insert_row_above"),
                TableOp::InsertRowAbove,
            ),
            (
                "tm-below",
                IconName::ArrowDown,
                tr("insert_row_below"),
                TableOp::InsertRowBelow,
            ),
            (
                "tm-left",
                IconName::ArrowLeft,
                tr("insert_col_left"),
                TableOp::InsertColumnLeft,
            ),
            (
                "tm-right",
                IconName::ArrowRight,
                tr("insert_col_right"),
                TableOp::InsertColumnRight,
            ),
            (
                "tm-del-row",
                IconName::Minus,
                tr("delete_row"),
                TableOp::DeleteRow,
            ),
            (
                "tm-del-col",
                IconName::Minus,
                tr("delete_col"),
                TableOp::DeleteColumn,
            ),
            (
                "tm-align-left",
                IconName::TextAlignStart,
                tr("align_left"),
                TableOp::Align(ColumnAlign::Left),
            ),
            (
                "tm-align-center",
                IconName::TextAlignCenter,
                tr("align_center"),
                TableOp::Align(ColumnAlign::Center),
            ),
            (
                "tm-align-right",
                IconName::TextAlignEnd,
                tr("align_right"),
                TableOp::Align(ColumnAlign::Right),
            ),
            (
                "tm-align-none",
                IconName::X,
                tr("no_alignment"),
                TableOp::Align(ColumnAlign::None),
            ),
            (
                "tm-del-table",
                IconName::Trash,
                tr("delete_table"),
                TableOp::DeleteTable,
            ),
        ];
        // a line between the groups: insert, delete, align, delete table
        let separated = |index: usize| matches!(index, 4 | 6 | 10);
        let items = entries
            .into_iter()
            .enumerate()
            .filter(|(_, (_, _, _, op))| match target {
                None => true,
                Some((_, TableHandle::Row(_))) => matches!(
                    op,
                    TableOp::InsertRowAbove | TableOp::InsertRowBelow | TableOp::DeleteRow
                ),
                Some((_, TableHandle::Column(_))) => matches!(
                    op,
                    TableOp::InsertColumnLeft
                        | TableOp::InsertColumnRight
                        | TableOp::DeleteColumn
                        | TableOp::Align(_)
                ),
            })
            .map(|(index, (id, icon_name, label, op))| {
                v_flex()
                    .when(separated(index), |d| {
                        d.child(div().h(px(1.0)).my_1().bg(border))
                    })
                    .child(
                        h_flex()
                            .id(id)
                            .h(px(28.0))
                            .px_2()
                            .gap_2()
                            .items_center()
                            .rounded(t.radius)
                            .cursor_pointer()
                            .text_sm()
                            .hover(move |d| d.bg(hover))
                            .child(icon(icon_name))
                            .child(label)
                            .on_click(cx.listener(move |this, _, window, cx| {
                                this.table_menu = None;
                                this.table_handle_menu = None;
                                if let Some(editor) = this.editor.clone() {
                                    editor.update(cx, |e, cx| {
                                        if let Some((start, handle)) = target {
                                            e.table_handle_op(start, handle, op, cx);
                                        } else {
                                            e.table_op(op, cx);
                                        }
                                    });
                                }
                                this.focus_editor_or_root(window, cx);
                                cx.notify();
                            })),
                    )
            });
        let close =
            |this: &mut Self, _: &MouseDownEvent, _: &mut Window, cx: &mut Context<Self>| {
                this.table_menu = None;
                this.table_handle_menu = None;
                cx.notify();
            };
        Some(
            div()
                .absolute()
                .inset_0()
                .occlude()
                .on_mouse_down(MouseButton::Left, cx.listener(close))
                .on_mouse_down(MouseButton::Right, cx.listener(close))
                .child(crate::popover::pop_in_at(
                    crate::popover::surface(
                        v_flex().absolute().left(at.x).top(at.y).w(px(200.0)).p_1(),
                        cx,
                    )
                    // a click inside the menu must not reach the backdrop
                    .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                    .children(items),
                    "table-menu-pop",
                    at.x,
                    at.y,
                    px(0.0),
                    px(-5.0),
                )),
        )
    }
}
