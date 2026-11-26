use anyhow::Result;
use gpui::{AssetSource, SharedString};
use std::borrow::Cow;

/// Embedded icon assets. Register with `Application::new().with_assets(Assets)`.
pub struct Assets;

const ICONS: &[(&str, &str)] = &[
    ("icons/check.svg", include_str!("../assets/icons/check.svg")),
    ("icons/close.svg", include_str!("../assets/icons/close.svg")),
    ("icons/add.svg", include_str!("../assets/icons/add.svg")),
    (
        "icons/favorite.svg",
        include_str!("../assets/icons/favorite.svg"),
    ),
    (
        "icons/more_vert.svg",
        include_str!("../assets/icons/more_vert.svg"),
    ),
    (
        "icons/content_copy.svg",
        include_str!("../assets/icons/content_copy.svg"),
    ),
    (
        "icons/delete.svg",
        include_str!("../assets/icons/delete.svg"),
    ),
    ("icons/edit.svg", include_str!("../assets/icons/edit.svg")),
    (
        "progress/arc.svg",
        include_str!("../assets/progress/arc.svg"),
    ),
    (
        "icons/arrow_drop_down.svg",
        include_str!("../assets/icons/arrow_drop_down.svg"),
    ),
    (
        "icons/chevron_left.svg",
        include_str!("../assets/icons/chevron_left.svg"),
    ),
    (
        "icons/chevron_right.svg",
        include_str!("../assets/icons/chevron_right.svg"),
    ),
    ("icons/info.svg", include_str!("../assets/icons/info.svg")),
    (
        "icons/visibility.svg",
        include_str!("../assets/icons/visibility.svg"),
    ),
    (
        "icons/visibility_off.svg",
        include_str!("../assets/icons/visibility_off.svg"),
    ),
    ("icons/home.svg", include_str!("../assets/icons/home.svg")),
    (
        "icons/search.svg",
        include_str!("../assets/icons/search.svg"),
    ),
    (
        "icons/settings.svg",
        include_str!("../assets/icons/settings.svg"),
    ),
    (
        "icons/person.svg",
        include_str!("../assets/icons/person.svg"),
    ),
    (
        "icons/folder.svg",
        include_str!("../assets/icons/folder.svg"),
    ),
    (
        "icons/folder_filled.svg",
        include_str!("../assets/icons/folder_filled.svg"),
    ),
    (
        "icons/description.svg",
        include_str!("../assets/icons/description.svg"),
    ),
    (
        "icons/expand_more.svg",
        include_str!("../assets/icons/expand_more.svg"),
    ),
    (
        "icons/menu_open.svg",
        include_str!("../assets/icons/menu_open.svg"),
    ),
    ("icons/code.svg", include_str!("../assets/icons/code.svg")),
    (
        "icons/format_list_bulleted.svg",
        include_str!("../assets/icons/format_list_bulleted.svg"),
    ),
    (
        "icons/format_bold.svg",
        include_str!("../assets/icons/format_bold.svg"),
    ),
    (
        "icons/format_italic.svg",
        include_str!("../assets/icons/format_italic.svg"),
    ),
    (
        "icons/format_strikethrough.svg",
        include_str!("../assets/icons/format_strikethrough.svg"),
    ),
    ("icons/title.svg", include_str!("../assets/icons/title.svg")),
    (
        "icons/check_box.svg",
        include_str!("../assets/icons/check_box.svg"),
    ),
    ("icons/link.svg", include_str!("../assets/icons/link.svg")),
    ("icons/tag.svg", include_str!("../assets/icons/tag.svg")),
    (
        "icons/calendar_today.svg",
        include_str!("../assets/icons/calendar_today.svg"),
    ),
    (
        "icons/remove.svg",
        include_str!("../assets/icons/remove.svg"),
    ),
    (
        "icons/crop_square.svg",
        include_str!("../assets/icons/crop_square.svg"),
    ),
];

impl AssetSource for Assets {
    fn load(&self, path: &str) -> Result<Option<Cow<'static, [u8]>>> {
        Ok(ICONS
            .iter()
            .find(|(p, _)| *p == path)
            .map(|(_, s)| Cow::Borrowed(s.as_bytes())))
    }

    fn list(&self, path: &str) -> Result<Vec<SharedString>> {
        Ok(ICONS
            .iter()
            .filter(|(p, _)| p.starts_with(path))
            .map(|(p, _)| (*p).into())
            .collect())
    }
}
