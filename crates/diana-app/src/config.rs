//! App settings kept between runs, in a TOML file in the platform's config directory.

use std::{
    fs,
    io::{self, Write as _},
    path::{Path, PathBuf},
};

use serde::{Deserialize, Serialize};
use tempfile::NamedTempFile;

/// What the app remembers. Unknown fields in the file are ignored and missing ones take their
/// default, so older and newer versions can share the file.
#[derive(Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Config {
    /// Interface language; missing or unrecognized values follow the system.
    pub language: Option<String>,
    /// The folder that was open when the app was last used.
    pub last_vault: Option<PathBuf>,
    /// The note that was open in that folder.
    pub last_note: Option<PathBuf>,
    /// Emojis picked lately, newest first.
    pub recent_emoji: Vec<String>,
    /// How far a mouse wheel step scrolls a note, 1.0 being the usual; `None` means 1.0.
    pub scroll_speed: Option<f32>,
    /// Editor line height multiplier (e.g. 1.75); `None` means the default (1.75).
    pub line_height: Option<f32>,
    /// Editor font style preset (`"sans"`, `"serif"`, `"mono"`, or `"custom"`); `None` means `"sans"`.
    pub font_family: Option<String>,
    /// Custom body primary font family name used when `font_family` is `"custom"`.
    pub custom_font_family: Option<String>,
    /// Custom body fallback font family name (e.g. for CJK glyphs) used when `font_family` is `"custom"`.
    pub custom_font_fallback: Option<String>,
    /// Custom monospace primary font family name for code and Source mode; `None` means bundled JetBrains Mono.
    pub code_font_family: Option<String>,
    /// Custom monospace fallback font family name for code and Source mode; `None` means system fallback.
    pub code_font_fallback: Option<String>,
    /// Editor body font size in px (e.g. 16.0); `None` means the default (16.0).
    pub font_size: Option<f32>,
    /// Editor reading width preset (`"narrow"`, `"normal"`, `"wide"`, `"full"`); `None` means `"normal"`.
    pub editor_width: Option<String>,
    /// Extra vertical space after paragraphs in Live mode (px); `None` means default (10.0).
    pub paragraph_spacing: Option<f32>,
    /// Extra vertical space between list items in Live mode (px); `None` means default (6.0).
    pub list_item_spacing: Option<f32>,
    /// Unordered list marker style in Live mode; missing values use the classic style.
    pub list_style: Option<String>,
    /// Vertical outer margin above and below blocks in Live mode (px); `None` means default (14.0).
    pub block_margin: Option<f32>,
    /// Heading top-padding scale multiplier in Live mode; `None` means default (1.35).
    pub heading_spacing: Option<f32>,
    /// Visual style of `==highlight==` spans (e.g. `"half_stroke"`); `None` means default.
    pub highlight_style: Option<String>,
    /// Color palette of `==highlight==` spans (e.g. `"mint"`); `None` means default.
    pub highlight_color: Option<String>,
    /// Default rendering style of ` ```card ` link cards (e.g. `"classic"`); `None` means default.
    pub card_style: Option<String>,
    /// Whether link cards may fetch webpage metadata and cover images in the background; `None` means yes.
    pub card_fetch_enabled: Option<bool>,
    /// Selected emoji pack ID (e.g. `"noto"`), or `None` for the system font.
    pub emoji_pack: Option<String>,
    /// Whether to look for a newer release in the background; `None` means yes.
    pub auto_check_updates: Option<bool>,
    /// When the last successful update check ran (seconds since the Unix epoch).
    pub last_update_check: Option<u64>,
    /// A release the user chose not to be told about again (`0.2.0`).
    pub skipped_update: Option<String>,
    /// Whether minimal (folded-sidebar) mode was active when last closed; `None` means off.
    pub minimal_mode: Option<bool>,
    /// Whether the text cursor glides smoothly between positions; `None` means on.
    pub smooth_caret: Option<bool>,
    /// Whether Enter formats CJK spacing on the completed line in Live mode; `None` means on.
    pub auto_space: Option<bool>,
    /// Paired deletion and coral hints in Live mode. Defaults to on.
    pub smart_delete: Option<bool>,
    /// Whether quick insert (`{date}`, `{time}`, etc.) is enabled. Defaults to on.
    pub quick_insert: Option<bool>,
    /// Date format preset for quick insert (`"iso"`, `"slash"`, `"dot"`, `"cjk"`); `None` means `"iso"`.
    pub quick_insert_date_format: Option<String>,
    /// Time format preset for quick insert (`"hm"`, `"hms"`); `None` means `"hm"`.
    pub quick_insert_time_format: Option<String>,
    /// Whether the active line stays centered in the viewport while editing; `None` means off.
    pub typewriter_mode: Option<bool>,
    /// Whether unfocused blocks are gently dimmed while typewriter mode is active; `None` means on.
    pub typewriter_dim: Option<bool>,
    /// Text dim veil opacity in typewriter mode (`0.15..=0.60`); `None` means default (`0.35`).
    pub typewriter_dim_opacity: Option<f32>,
    /// Subtle surface shade opacity over unfocused zones (`0.0..=0.14`); `None` means default (`0.06`).
    pub typewriter_dim_shade: Option<f32>,
    /// Whether to draw 1 px divider lines along the typewriter focus boundaries; `None` means on.
    pub typewriter_dim_divider: Option<bool>,
    /// How outline heading clicks scroll the note (`"smart"`, `"full"`, or `"instant"`); `None` means `"smart"`.
    pub outline_scroll: Option<String>,
    /// Entrance animation style for newly created blocks in Live mode (`"off"`, `"clip"`, `"spring"`, `"wipe"`, `"stagger"`, `"pulse"`); `None` means `"clip"`.
    pub block_anim: Option<String>,
    /// Whether typing sound effects are enabled; `None` means off (`false`).
    pub typing_sound: Option<bool>,
    /// Selected typing sound profile ID (`"snow_thock"` or `"snow_crisp"`); `None` means `"snow_thock"`.
    pub typing_sound_profile: Option<String>,
    /// Typing sound volume in `0.1..=1.0`; `None` means default (`0.5`).
    pub typing_sound_volume: Option<f32>,
    /// Whether desktop pets are shown in the note pane; `None` means on (`true`).
    pub show_pet: Option<bool>,
    /// Enabled desktop pet species IDs (e.g. `["gemini", "claude", "whale", "gpt"]`); `None` means all.
    pub enabled_pets: Option<Vec<String>>,
    /// Habitat prop display mode (`"auto"`, `"off"`, `"coffee"`, `"books"`, `"plant"`, `"lamp"`); `None` means `"auto"`.
    pub pet_prop: Option<String>,
    /// Desktop pet visual style (`"mascot"` or `"chibi"`); `None` means `"mascot"`.
    pub pet_style: Option<String>,
    /// Whether desktop pets may jump onto and perch on visible document blocks; `None` means on (`true`).
    pub pet_roam_blocks: Option<bool>,
    /// What falls behind the note text (`"none"`, `"rain"`, `"storm"`, `"snow"`, `"petal"`, `"leaf"`); `None` means `"none"`.
    pub weather_precip: Option<String>,
    /// How windy the weather canvas is (`"none"`, `"breeze"`, `"gust"`); `None` means `"none"`.
    pub weather_wind: Option<String>,
    /// Whether the weather fades out right behind the text column; `None` means on.
    pub weather_avoid_text: Option<bool>,
    /// Whether a storm flashes lightning; `None` means on.
    pub weather_lightning: Option<bool>,
    /// Global drawing canvas shape style (`"crisp"` or `"sketch"`); `None` means `"crisp"`.
    pub canvas_stroke_feel: Option<String>,
    /// Global drawing canvas brush tip (`"default"`, `"crayon"`, `"oil_pastel"`, or `"marker"`); `None` means `"default"`.
    pub canvas_stroke_brush: Option<String>,
    /// Embedded canvas frame style in Live mode (`"card"`, `"dotted_card"`, `"dotted_flat"`, `"tint"`); `None` means `"dotted_card"`.
    pub canvas_frame_style: Option<String>,
    /// Default layout for folder overview pages (`"grid"` or `"list"`); `None` means `"grid"`.
    pub folder_view_layout: Option<String>,
    /// Default sort order for folder overview pages (`"name_asc"`, `"name_desc"`, `"modified_desc"`, `"modified_asc"`); `None` means `"name_asc"`.
    pub folder_view_sort: Option<String>,
}

/// How many recent emojis are kept.
pub const RECENT_EMOJI_LIMIT: usize = 24;

/// The directory that holds the Diana installation: the executable's folder (or, on macOS when
/// launched from an `.app` bundle, the folder containing the bundle).
pub fn install_root() -> Option<PathBuf> {
    let exe = std::env::current_exe().ok()?;
    install_root_for(&exe)
}

fn install_root_for(exe: &Path) -> Option<PathBuf> {
    let dir = exe.parent()?;
    if dir.file_name().is_some_and(|n| n == "MacOS")
        && let Some(contents) = dir.parent()
        && contents.file_name().is_some_and(|n| n == "Contents")
        && let Some(bundle) = contents.parent()
        && bundle.extension().is_some_and(|ext| ext == "app")
        && let Some(parent) = bundle.parent()
    {
        return Some(parent.to_path_buf());
    }
    Some(dir.to_path_buf())
}

/// Where the settings file lives: `<install root>/config.toml` (falling back to
/// `<config dir>/Diana/config.toml` only if the executable path cannot be determined).
pub fn default_path() -> Option<PathBuf> {
    install_root()
        .map(|dir| dir.join("config.toml"))
        .or_else(|| dirs::config_dir().map(|dir| dir.join("Diana").join("config.toml")))
}

impl Config {
    /// The saved settings, or the defaults when there is no usable file.
    pub fn load() -> Self {
        default_path()
            .map(|path| Self::load_from(&path))
            .unwrap_or_default()
    }

    /// Puts `emoji` first in the recent list, without duplicates and within the limit.
    pub fn push_recent_emoji(&mut self, emoji: &str) {
        self.recent_emoji.retain(|e| e != emoji);
        self.recent_emoji.insert(0, emoji.to_owned());
        self.recent_emoji.truncate(RECENT_EMOJI_LIMIT);
    }

    /// Reads TOML, importing the legacy JSON once when the TOML file is missing.
    pub fn load_from(path: &Path) -> Self {
        match fs::read_to_string(path) {
            Ok(text) => toml::from_str(&text).unwrap_or_default(),
            Err(e) if e.kind() == io::ErrorKind::NotFound => {
                Self::import_legacy(path).unwrap_or_default()
            }
            Err(_) => Self::default(),
        }
    }

    /// Writes `path` through a temporary file and a rename, so a crash never leaves half a file.
    pub fn save_to(&self, path: &Path) -> io::Result<()> {
        self.stage_toml(path)?.persist(path)?;
        Ok(())
    }

    fn import_legacy(path: &Path) -> Option<Self> {
        let text = fs::read_to_string(path.with_extension("json")).ok()?;
        let config: Self = serde_json::from_str(&text).ok()?;
        let result = config
            .stage_toml(path)
            .and_then(|temp| temp.persist_noclobber(path).map_err(io::Error::from));
        if result.is_err_and(|e| e.kind() == io::ErrorKind::AlreadyExists) {
            // Another instance created the new file while we were reading the old one.
            return toml::from_str(&fs::read_to_string(path).ok()?).ok();
        }
        // The legacy file still provides usable settings if the directory is read-only.
        Some(config)
    }

    fn stage_toml(&self, path: &Path) -> io::Result<NamedTempFile> {
        let text = toml::to_string_pretty(self).map_err(io::Error::other)?;
        let parent = path
            .parent()
            .filter(|parent| !parent.as_os_str().is_empty())
            .unwrap_or_else(|| Path::new("."));
        fs::create_dir_all(parent)?;
        let mut temp = NamedTempFile::new_in(parent)?;
        temp.write_all(text.as_bytes())?;
        Ok(temp)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn settings_survive_a_save_and_a_load() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("sub").join("config.toml");
        let config = Config {
            language: Some("zh-CN".into()),
            last_vault: Some(PathBuf::from("/notes")),
            last_note: Some(PathBuf::from("/notes/a.md")),
            recent_emoji: vec!["😀".into()],
            scroll_speed: Some(0.75),
            line_height: Some(1.8),
            font_family: Some("custom".into()),
            custom_font_family: Some("Georgia".into()),
            custom_font_fallback: Some("LXGW WenKai Lite".into()),
            code_font_family: Some("Cascadia Mono".into()),
            code_font_fallback: Some("Microsoft YaHei".into()),
            font_size: Some(17.0),
            editor_width: Some("wide".into()),
            paragraph_spacing: Some(12.0),
            list_item_spacing: Some(6.0),
            list_style: Some("diamond_guides".into()),
            block_margin: Some(16.0),
            heading_spacing: Some(1.4),
            highlight_style: Some("sketch_brush".into()),
            highlight_color: Some("rose".into()),
            card_style: Some("banner".into()),
            card_fetch_enabled: Some(false),
            emoji_pack: Some("noto".into()),
            auto_check_updates: Some(false),
            last_update_check: Some(1_700_000_000),
            skipped_update: Some("0.2.0".into()),
            minimal_mode: Some(true),
            smooth_caret: Some(false),
            auto_space: Some(false),
            smart_delete: Some(false),
            quick_insert: Some(false),
            quick_insert_date_format: Some("slash".into()),
            quick_insert_time_format: Some("hms".into()),
            typewriter_mode: Some(true),
            typewriter_dim: Some(false),
            typewriter_dim_opacity: Some(0.4),
            typewriter_dim_shade: Some(0.08),
            typewriter_dim_divider: Some(false),
            outline_scroll: Some("full".into()),
            block_anim: Some("spring".into()),
            typing_sound: Some(true),
            typing_sound_profile: Some("snow_thock".into()),
            typing_sound_volume: Some(0.7),
            show_pet: Some(false),
            enabled_pets: Some(vec!["gemini".into(), "claude".into()]),
            pet_prop: Some("lamp".into()),
            pet_style: Some("chibi".into()),
            pet_roam_blocks: Some(false),
            weather_precip: Some("snow".into()),
            weather_wind: Some("gust".into()),
            weather_avoid_text: Some(false),
            weather_lightning: Some(false),
            canvas_stroke_feel: Some("sketch".into()),
            canvas_stroke_brush: Some("crayon".into()),
            canvas_frame_style: Some("dotted_card".into()),
            folder_view_layout: Some("list".into()),
            folder_view_sort: Some("modified_desc".into()),
        };
        config.save_to(&path).unwrap();
        assert_eq!(Config::load_from(&path), config);
        Config::default().save_to(&path).unwrap();
        assert_eq!(Config::load_from(&path), Config::default());
        assert_eq!(fs::read_dir(path.parent().unwrap()).unwrap().count(), 1);
    }

    #[test]
    fn a_missing_or_broken_file_gives_the_defaults() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("config.toml");
        assert_eq!(Config::load_from(&path), Config::default());
        fs::write(&path, "not valid TOML").unwrap();
        assert_eq!(Config::load_from(&path), Config::default());
    }

    #[test]
    fn recent_emoji_are_newest_first_unique_and_limited() {
        let mut config = Config::default();
        for e in ["a", "b", "c", "a"] {
            config.push_recent_emoji(e);
        }
        assert_eq!(config.recent_emoji, ["a", "c", "b"]);
        for i in 0..40 {
            config.push_recent_emoji(&i.to_string());
        }
        assert_eq!(config.recent_emoji.len(), RECENT_EMOJI_LIMIT);
        assert_eq!(config.recent_emoji[0], "39");
    }

    #[test]
    fn legacy_json_is_imported_once_and_kept_as_a_backup() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("config.toml");
        let legacy = path.with_extension("json");
        let old = r#"{"last_vault": "/a", "auto_check_updates": false}"#;
        fs::write(&legacy, old).unwrap();

        let config = Config::load_from(&path);
        assert_eq!(config.last_vault, Some(PathBuf::from("/a")));
        assert_eq!(config.auto_check_updates, Some(false));
        assert!(config.recent_emoji.is_empty());
        assert_eq!(fs::read_to_string(&legacy).unwrap(), old);
        assert_eq!(
            toml::from_str::<Config>(&fs::read_to_string(&path).unwrap()).unwrap(),
            config
        );

        fs::write(&legacy, r#"{"last_vault": "/different"}"#).unwrap();
        assert_eq!(Config::load_from(&path), config);
    }

    #[test]
    fn unknown_fields_are_ignored() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("config.toml");
        fs::write(&path, "last_vault = \"/a\"\nfrom_the_future = 1\n").unwrap();
        assert_eq!(
            Config::load_from(&path).last_vault,
            Some(PathBuf::from("/a"))
        );
    }

    #[test]
    fn install_root_resolves_exe_dir_and_macos_bundle_parent() {
        assert_eq!(
            install_root_for(Path::new("/opt/Diana/diana")),
            Some(PathBuf::from("/opt/Diana"))
        );
        assert_eq!(
            install_root_for(Path::new("/Applications/Diana.app/Contents/MacOS/Diana")),
            Some(PathBuf::from("/Applications"))
        );
    }
}
