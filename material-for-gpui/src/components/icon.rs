use gpui::{App, Hsla, IntoElement, Pixels, RenderOnce, Window, prelude::*, px, svg};

use crate::theme::ActiveTheme;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum IconName {
    Check,
    Close,
    Add,
    Favorite,
    MoreVert,
    Copy,
    Delete,
    Edit,
    Home,
    Search,
    Settings,
    Person,
    ArrowDropDown,
    ChevronLeft,
    ChevronRight,
    Info,
    Visibility,
    VisibilityOff,
    /// Outlined folder.
    Folder,
    /// Solid folder (use for an expanded or selected folder).
    FolderFilled,
    /// Document with text lines.
    Description,
    ExpandMore,
    MenuOpen,
    Code,
    FormatListBulleted,
    FormatBold,
    FormatItalic,
    FormatStrikethrough,
    /// A capital "T" (heading).
    Title,
    CheckBox,
    Link,
    Tag,
    CalendarToday,
    /// A horizontal bar (window minimize).
    Remove,
    /// An outlined square (window maximize).
    CropSquare,
}

impl IconName {
    pub fn path(self) -> &'static str {
        match self {
            IconName::Check => "icons/check.svg",
            IconName::Close => "icons/close.svg",
            IconName::Add => "icons/add.svg",
            IconName::Favorite => "icons/favorite.svg",
            IconName::MoreVert => "icons/more_vert.svg",
            IconName::Copy => "icons/content_copy.svg",
            IconName::Delete => "icons/delete.svg",
            IconName::Edit => "icons/edit.svg",
            IconName::Home => "icons/home.svg",
            IconName::Search => "icons/search.svg",
            IconName::Settings => "icons/settings.svg",
            IconName::Person => "icons/person.svg",
            IconName::ArrowDropDown => "icons/arrow_drop_down.svg",
            IconName::ChevronLeft => "icons/chevron_left.svg",
            IconName::ChevronRight => "icons/chevron_right.svg",
            IconName::Info => "icons/info.svg",
            IconName::Visibility => "icons/visibility.svg",
            IconName::VisibilityOff => "icons/visibility_off.svg",
            IconName::Folder => "icons/folder.svg",
            IconName::FolderFilled => "icons/folder_filled.svg",
            IconName::Description => "icons/description.svg",
            IconName::ExpandMore => "icons/expand_more.svg",
            IconName::MenuOpen => "icons/menu_open.svg",
            IconName::Code => "icons/code.svg",
            IconName::FormatListBulleted => "icons/format_list_bulleted.svg",
            IconName::FormatBold => "icons/format_bold.svg",
            IconName::FormatItalic => "icons/format_italic.svg",
            IconName::FormatStrikethrough => "icons/format_strikethrough.svg",
            IconName::Title => "icons/title.svg",
            IconName::CheckBox => "icons/check_box.svg",
            IconName::Link => "icons/link.svg",
            IconName::Tag => "icons/tag.svg",
            IconName::CalendarToday => "icons/calendar_today.svg",
            IconName::Remove => "icons/remove.svg",
            IconName::CropSquare => "icons/crop_square.svg",
        }
    }
}

/// SVG icon (needs [`crate::Assets`] registered). GPUI draws an SVG only with a color of its own,
/// not the surrounding text color, so without [`Icon::color`] it uses the theme's
/// `on_surface_variant`.
#[derive(IntoElement)]
pub struct Icon {
    name: IconName,
    size: Pixels,
    color: Option<Hsla>,
}

impl Icon {
    pub fn new(name: IconName) -> Self {
        Self {
            name,
            size: px(24.0),
            color: None,
        }
    }

    pub fn size(mut self, size: Pixels) -> Self {
        self.size = size;
        self
    }

    pub fn color(mut self, color: Hsla) -> Self {
        self.color = Some(color);
        self
    }
}

impl RenderOnce for Icon {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        let color = self.color.unwrap_or(cx.theme().colors.on_surface_variant);
        svg()
            .path(self.name.path())
            .size(self.size)
            .flex_none()
            .text_color(color)
    }
}
