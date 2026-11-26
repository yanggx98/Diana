//! Shared interaction plumbing: keyboard focus ring + Tab navigation.
//!
//! GPUI already lets an element with an id become a tab stop (`tab_index`) and turns
//! Enter / Space on a focused element into a click. What it lacks is a *focus-visible*
//! notion, so we track the last input modality ourselves: the ring is drawn only after
//! the user navigated with the keyboard, never after a mouse click.

use gpui::{
    App, BoxShadow, Div, Global, Hsla, KeyBinding, MouseButton, Stateful, actions, point,
    prelude::*, px,
};

use crate::theme::ActiveTheme;

actions!(material_focus, [FocusNext, FocusPrev]);

struct Modality {
    keyboard: bool,
}

impl Global for Modality {}

pub(crate) fn set_keyboard(cx: &mut App, keyboard: bool) {
    if cx.try_global::<Modality>().map(|m| m.keyboard) != Some(keyboard) {
        cx.set_global(Modality { keyboard });
    }
}

fn keyboard_modality(cx: &App) -> bool {
    cx.try_global::<Modality>().is_some_and(|m| m.keyboard)
}

/// Installs Tab / Shift-Tab navigation. Called by [`crate::init`].
pub(crate) fn init(cx: &mut App) {
    cx.set_global(Modality { keyboard: false });
    cx.bind_keys([
        KeyBinding::new("tab", FocusNext, None),
        KeyBinding::new("shift-tab", FocusPrev, None),
    ]);
    cx.on_action(|_: &FocusNext, cx| move_focus(cx, true));
    cx.on_action(|_: &FocusPrev, cx| move_focus(cx, false));
}

fn move_focus(cx: &mut App, forward: bool) {
    set_keyboard(cx, true);
    if let Some(window) = cx.active_window() {
        window
            .update(cx, |_, window, _| {
                if forward {
                    window.focus_next()
                } else {
                    window.focus_prev()
                }
            })
            .ok();
    }
}

/// The M3 focus indicator: a 3px ring in the `secondary` color hugging the element.
pub(crate) fn focus_ring(color: Hsla) -> BoxShadow {
    BoxShadow {
        color,
        offset: point(px(0.), px(0.)),
        blur_radius: px(0.),
        spread_radius: px(3.),
    }
}

/// Makes a stateful div keyboard-reachable (tab stop), shows the focus ring when focus
/// was reached via the keyboard, and records mouse use so the ring hides again.
///
/// `base_shadows` are the element's own shadows (e.g. elevation); the ring is appended,
/// because a focus style replaces the whole shadow list.
pub(crate) fn focusable(
    el: Stateful<Div>,
    base_shadows: Vec<BoxShadow>,
    cx: &App,
) -> Stateful<Div> {
    let ring = focus_ring(cx.theme().colors.secondary);
    el.tab_index(0)
        .on_mouse_down(MouseButton::Left, |_, _, cx| set_keyboard(cx, false))
        .when(keyboard_modality(cx), move |d| {
            let mut shadows = base_shadows;
            shadows.push(ring);
            d.focus(move |s| s.shadow(shadows))
        })
}

/// Record that the pointer was used, so focus indicators hide until the next Tab press.
pub(crate) fn pointer_used(cx: &mut App) {
    set_keyboard(cx, false);
}

/// True when focus indicators should currently be visible.
pub(crate) fn show_focus_ring(cx: &App) -> bool {
    keyboard_modality(cx)
}

// ---------------------------------------------------------------------------------------
// Modal overlay focus scope: autofocus on open, Esc to dismiss, optional Tab trap.
// ---------------------------------------------------------------------------------------

use std::rc::Rc;

use gpui::{ElementId, FocusHandle, KeyDownEvent, Window};

struct OverlayFocus {
    handle: FocusHandle,
    claimed: bool,
}

/// Focus handle for an overlay. The first frame the overlay is `open`, focus moves into it
/// (so Esc / arrow keys / Tab work immediately); it releases the claim when closed.
pub(crate) fn overlay_focus(
    key: impl Into<ElementId>,
    open: bool,
    window: &mut Window,
    cx: &mut App,
) -> FocusHandle {
    let state = window.use_keyed_state(key, cx, |_, cx| OverlayFocus {
        handle: cx.focus_handle().tab_stop(true),
        claimed: false,
    });
    let (handle, claimed) = {
        let s = state.read(cx);
        (s.handle.clone(), s.claimed)
    };
    if open && !claimed {
        state.update(cx, |s, _| s.claimed = true);
        let h = handle.clone();
        window.on_next_frame(move |window, _| h.focus(window));
    } else if !open && claimed {
        state.update(cx, |s, _| s.claimed = false);
    }
    handle
}

/// Makes `el` the keyboard scope of an overlay:
/// - it tracks `handle`, so key events inside reach it;
/// - `Esc` calls `on_escape`;
/// - with `trap`, Tab / Shift-Tab wrap around inside the overlay instead of leaving it.
pub(crate) fn overlay_scope(
    el: Div,
    handle: &FocusHandle,
    trap: bool,
    on_escape: Option<Rc<dyn Fn(&mut Window, &mut App)>>,
) -> Div {
    let mut el = el
        .track_focus(handle)
        .on_key_down(move |ev: &KeyDownEvent, window, cx| {
            if ev.keystroke.key == "escape"
                && let Some(f) = &on_escape
            {
                f(window, cx);
                cx.stop_propagation();
            }
        });

    if trap {
        let next = handle.clone();
        let prev = handle.clone();
        el = el
            .on_action(move |_: &FocusNext, window, cx| {
                set_keyboard(cx, true);
                window.focus_next();
                if !next.contains_focused(window, cx) {
                    next.focus(window);
                    window.focus_next(); // first stop inside the overlay
                }
                cx.stop_propagation();
            })
            .on_action(move |_: &FocusPrev, window, cx| {
                set_keyboard(cx, true);
                window.focus_prev();
                if !prev.contains_focused(window, cx) {
                    // wrap to the last stop inside: walk forward until we would leave, step back
                    prev.focus(window);
                    for _ in 0..128 {
                        window.focus_next();
                        if !prev.contains_focused(window, cx) {
                            window.focus_prev();
                            break;
                        }
                    }
                }
                cx.stop_propagation();
            });
    }
    el
}
