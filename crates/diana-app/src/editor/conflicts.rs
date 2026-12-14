//! Live review uses source ranges. Source keeps the ordinary editable document.
use super::{CONTEXT, Editor, block_controls::Tooltip};
use crate::i18n::{message, tr};
use diana_core::conflict::{self, Choice, Operation};
use gpui::{
    AnyElement, Context, FontWeight, HighlightStyle, Hsla, StyledText, div, prelude::*, px, rgb,
    svg,
};

impl Editor {
    pub(crate) fn set_conflict_operation(
        &mut self,
        operation: Option<Operation>,
        cx: &mut Context<Self>,
    ) {
        self.conflict_operation = operation;
        self.refresh_conflicts();
        cx.notify();
    }

    pub(super) fn refresh_conflicts(&mut self) {
        self.conflicts = self
            .conflict_operation
            .map(|op| conflict::parse(self.doc.text(), op))
            .unwrap_or_default();
    }

    pub(super) fn resolve_section(
        &mut self,
        index: usize,
        version: u64,
        choice: Choice,
        cx: &mut Context<Self>,
    ) {
        if !self.live || version != self.version {
            return;
        }
        let Some(block) = self.conflicts.get(index) else {
            return;
        };
        let replacement = block.replacement(self.doc.text(), choice);
        let range = block.range.clone();
        self.marked_range = None;
        self.doc.replace(
            range,
            &replacement,
            diana_core::EditKind::Other,
            std::time::Instant::now(),
        );
        self.changed(cx);
    }

    pub(super) fn review(&self, cx: &mut Context<Self>) -> AnyElement {
        let text = self.doc.text();
        let mut view = div()
            .w_full()
            .flex()
            .flex_col()
            .key_context(CONTEXT)
            .track_focus(&self.focus)
            .on_action(cx.listener(Self::undo))
            .on_action(cx.listener(Self::redo));
        let palette = self.palette;
        let color = |light, dark| Hsla::from(rgb(if palette.dark { dark } else { light }));
        let amber = color(0xa44609, 0xffc27a);
        let blue = color(0x225fc3, 0x8abaff);
        let green = color(0x097459, 0x6bd9b6);
        let icon = |path: &'static str| svg().path(path).size(px(14.));
        let mut offset = 0;
        for (index, block) in self.conflicts.iter().enumerate() {
            if offset < block.range.start {
                view = view.child(
                    div().flex_none().child(
                        text[offset..block.range.start]
                            .trim_end_matches('\n')
                            .to_owned(),
                    ),
                );
            }
            let mut panel = div().flex_none().my_2().child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .bg(amber.opacity(0.12))
                    .text_color(amber)
                    .px_4()
                    .py_2()
                    .text_sm()
                    .font_weight(FontWeight::SEMIBOLD)
                    .child(tr("git_hunk"))
                    .child(message("git_pending", &[("count", &self.conflicts.len())])),
            );
            let local = text[block.local.clone()]
                .strip_suffix('\n')
                .unwrap_or(&text[block.local.clone()]);
            let remote = text[block.remote.clone()]
                .strip_suffix('\n')
                .unwrap_or(&text[block.remote.clone()]);
            let [left, right] = conflict::differences(local, remote);
            for (body, ranges, tone, label, path) in [
                (local, left, blue, "git_local_side", "icons/laptop.svg"),
                (remote, right, green, "git_remote_side", "icons/cloud.svg"),
            ] {
                let highlight = HighlightStyle {
                    background_color: Some(tone.opacity(0.21)),
                    font_weight: Some(FontWeight::SEMIBOLD),
                    ..Default::default()
                };
                panel = panel.child(
                    div()
                        .bg(tone.opacity(if palette.dark { 0.09 } else { 0.045 }))
                        .px_4()
                        .py_3()
                        .child(
                            div()
                                .flex()
                                .gap_2()
                                .items_center()
                                .text_color(tone)
                                .text_sm()
                                .mb_1()
                                .child(icon(path))
                                .child(tr(label)),
                        )
                        .child(
                            StyledText::new(if body.is_empty() {
                                tr("git_empty_side").to_owned()
                            } else {
                                body.to_owned()
                            })
                            .with_highlights(ranges.into_iter().map(|range| (range, highlight))),
                        ),
                );
            }
            let mut tools = div()
                .flex()
                .items_center()
                .p(px(2.))
                .rounded(px(6.))
                .border_1()
                .border_color(palette.marker.opacity(0.2))
                .bg(palette.block_control_background)
                .text_color(palette.marker);
            let version = self.version;
            for (choice, key, path) in [
                (Choice::Local, "git_keep_local", "icons/laptop.svg"),
                (Choice::Remote, "git_keep_remote", "icons/cloud.svg"),
                (Choice::Both, "git_keep_both", "icons/layers.svg"),
            ] {
                tools = tools.child(
                    div()
                        .id((key, index))
                        .flex()
                        .items_center()
                        .justify_center()
                        .size(px(22.))
                        .rounded(px(4.))
                        .cursor_pointer()
                        .hover(move |s| s.bg(palette.marker.opacity(0.15)))
                        .child(icon(path))
                        .tooltip(move |_, cx| {
                            cx.new(|_| Tooltip {
                                label: tr(key).into(),
                                palette,
                            })
                            .into()
                        })
                        .on_click(cx.listener(move |this, _, window, cx| {
                            this.focus.focus(window, cx);
                            this.resolve_section(index, version, choice, cx)
                        })),
                );
            }
            view = view.child(panel.child(div().flex().justify_end().py_1().px_2().child(tools)));
            offset = block.range.end;
        }
        if offset < text.len() {
            view = view.child(div().flex_none().child(text[offset..].to_owned()));
        }
        view.into_any_element()
    }
}
