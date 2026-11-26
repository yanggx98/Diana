mod editor;
mod save;
mod title_bar;
mod workspace;

use std::{fs, path::Path, path::PathBuf};

use anyhow::Context as _;
use diana_core::Vault;
use gpui::{
    App, Application, Bounds, TitlebarOptions, WindowBounds, WindowOptions, prelude::*, px, size,
};
use material_for_gpui::{Assets, init, prelude::ThemeMode};

use workspace::Workspace;

/// Notes written into `./dev-vault` the first time the app runs there.
const DEMO_NOTES: &[(&str, &str)] = &[
    (
        "Welcome.md",
        "# Welcome to Diana\n\nNotes are plain Markdown files in this folder.\n",
    ),
    (
        "Work/Weekly plan.md",
        "# Weekly plan\n\n- [x] Pick a seed color\n- [ ] Write the format spec\n",
    ),
    (
        "Work/Meeting notes.md",
        "# Meeting notes\n\nSync about the file tree.\n",
    ),
    (
        "Work/Projects/Diana.md",
        "# Diana\n\nA local-first Markdown notes app.\n",
    ),
    (
        "Ideas/App concepts.md",
        "# App concepts\n\nFocus mode, outline, command palette.\n",
    ),
    (
        "Reading list.md",
        "# Reading list\n\nMaterial 3 guidelines.\n",
    ),
    ("Inbox.md", "# Inbox\n"),
];

/// The vault to open: the first command-line argument, else `$DIANA_VAULT`, else `./dev-vault`
/// (created with a few demo notes if it does not exist yet; an existing one is never touched).
fn open_vault() -> anyhow::Result<Vault> {
    let given = std::env::args_os()
        .nth(1)
        .or_else(|| std::env::var_os("DIANA_VAULT"));
    let root = match given {
        Some(path) => PathBuf::from(path),
        None => {
            let dev = PathBuf::from("dev-vault");
            if !dev.exists() {
                seed_demo_vault(&dev)?;
            }
            dev
        }
    };
    Vault::open(&root).with_context(|| format!("cannot open vault {}", root.display()))
}

fn seed_demo_vault(root: &Path) -> anyhow::Result<()> {
    for (rel, text) in DEMO_NOTES {
        let path = root.join(rel);
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent)
                .with_context(|| format!("cannot create {}", parent.display()))?;
        }
        fs::write(&path, text).with_context(|| format!("cannot write {}", path.display()))?;
    }
    Ok(())
}

fn main() {
    Application::new().with_assets(Assets).run(|cx: &mut App| {
        init(cx, 0x6750A4, ThemeMode::Light);
        editor::init(cx);
        workspace::init(cx);
        cx.on_window_closed(|cx| {
            if cx.windows().is_empty() {
                cx.quit();
            }
        })
        .detach();

        let vault = open_vault();
        let bounds = Bounds::centered(None, size(px(1000.0), px(700.0)), cx);
        cx.open_window(
            WindowOptions {
                window_bounds: Some(WindowBounds::Windowed(bounds)),
                titlebar: Some(TitlebarOptions {
                    title: Some("Diana".into()),
                    // hide the system title bar; `title_bar` draws our own
                    appears_transparent: true,
                    ..Default::default()
                }),
                ..Default::default()
            },
            move |window, cx| cx.new(|cx| Workspace::new(vault, window, cx)),
        )
        .expect("failed to open window");
        cx.activate(true);
    });
}
