mod config;
mod editor;
mod save;
mod settings;
mod workspace;

use std::path::PathBuf;

use anyhow::Context as _;
use diana_core::Vault;
use gpui::{App, AppContext as _, Bounds, WindowBounds, WindowOptions, px, size};
use gpui_kit::component::TitleBar;

use config::Config;
use workspace::Workspace;

/// The vault to open at start: the first command-line argument, else `$DIANA_VAULT`, else the
/// folder that was open last time (if it still exists). `None` when there is none of them, and the
/// app then asks the user to open a folder.
fn open_vault() -> Option<anyhow::Result<Vault>> {
    let given = std::env::args_os()
        .nth(1)
        .or_else(|| std::env::var_os("DIANA_VAULT"))
        .map(PathBuf::from);
    let root = given.or_else(|| Config::load().last_vault.filter(|p| p.is_dir()))?;
    Some(Vault::open(&root).with_context(|| format!("cannot open vault {}", root.display())))
}

fn main() {
    gpui_kit::application()
        .with_assets(gpui_kit::assets::AllAssets)
        .run(|cx: &mut App| {
            gpui_kit::init(cx);
            editor::init(cx);
            workspace::init(cx);
            cx.on_window_closed(|cx, _| {
                // the settings window alone does not keep the app running
                if settings::only_settings_left(cx) {
                    cx.quit();
                }
            })
            .detach();

            let vault = open_vault();
            let bounds = Bounds::centered(None, size(px(1000.0), px(700.0)), cx);
            gpui_kit::open_window(
                WindowOptions {
                    window_bounds: Some(WindowBounds::Windowed(bounds)),
                    // the system title bar is hidden; `TitleBar` draws its own
                    ..TitleBar::window_options()
                },
                cx,
                move |window, cx| cx.new(|cx| Workspace::new(vault, window, cx)),
            )
            .expect("failed to open window");
            cx.activate(true);
        });
}
