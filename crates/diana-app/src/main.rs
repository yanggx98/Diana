#![cfg_attr(
    all(target_os = "windows", not(debug_assertions)),
    windows_subsystem = "windows"
)]

mod anim;
mod canvas;
mod config;
mod diagram;
mod editor;
mod emoji_packs;
mod emoji_picker;
mod find_bar;
mod folder_view;
mod git_panel;
mod graph_view;
mod i18n;
mod link_card;
mod pet;
mod popover;
mod save;
mod search_panel;
mod settings;
mod single_instance;
mod slash_menu;
mod sound;
mod update;
mod weather;
mod workspace;

use std::path::PathBuf;

use anyhow::Context as _;
use diana_core::Vault;
use gpui::{App, AppContext as _, Bounds, WindowBounds, WindowOptions, px, size};
use gpui_kit::component::TitleBar;

use config::Config;
use workspace::Workspace;

/// What the app opens at start.
struct Start {
    /// `None` when there is nothing to open, and the app then asks for a folder.
    vault: Option<anyhow::Result<Vault>>,
    /// The note to reopen once the vault is scanned (only for a remembered vault).
    note: Option<PathBuf>,
}

/// The vault to open: the first command-line argument, else `$DIANA_VAULT`, else the folder (and
/// note) that was open last time, if it still exists.
fn start() -> Start {
    let given = std::env::args_os()
        .nth(1)
        .or_else(|| std::env::var_os("DIANA_VAULT"))
        .map(PathBuf::from);
    let saved = Config::load();
    let (root, note) = match given {
        Some(root) => (Some(root), None),
        None => (saved.last_vault.filter(|p| p.is_dir()), saved.last_note),
    };
    let vault = root.map(|root| {
        Vault::open(&root).with_context(|| format!("cannot open vault {}", root.display()))
    });
    Start { vault, note }
}

fn main() {
    let instance = match single_instance::acquire() {
        single_instance::Acquire::Primary(instance) => instance,
        single_instance::Acquire::Secondary => return,
    };

    gpui_kit::application()
        .with_assets(gpui_kit::assets::AllAssets)
        .run(move |cx: &mut App| {
            gpui_kit::init(cx);
            i18n::init(cx);
            editor::init(cx);
            workspace::init(cx);
            settings::init(cx);
            update::init(cx);
            emoji_packs::init(cx);
            cx.on_window_closed(|cx, _| {
                // the settings window alone does not keep the app running
                if settings::only_settings_left(cx) {
                    cx.quit();
                }
            })
            .detach();

            let start = start();
            let bounds = Bounds::centered(None, size(px(1000.0), px(700.0)), cx);
            let (main_window, _) = gpui_kit::open_window(
                WindowOptions {
                    window_bounds: Some(WindowBounds::Windowed(bounds)),
                    // the system title bar is hidden; `TitleBar` draws its own
                    ..TitleBar::window_options()
                },
                cx,
                move |window, cx| {
                    cx.new(|cx| {
                        let mut workspace = Workspace::new(start.vault, window, cx);
                        workspace.remember_in_config(start.note);
                        workspace.enable_watching(cx);
                        workspace
                    })
                },
            )
            .expect("failed to open window");
            single_instance::listen(instance, main_window, cx);
            cx.activate(true);
        });
}
