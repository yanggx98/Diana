//! App settings kept between runs, in a JSON file in the platform's config directory.

use std::{
    fs, io,
    path::{Path, PathBuf},
};

use serde::{Deserialize, Serialize};

/// What the app remembers. Unknown fields in the file are ignored and missing ones take their
/// default, so older and newer versions can share the file.
#[derive(Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Config {
    /// The folder that was open when the app was last used.
    pub last_vault: Option<PathBuf>,
    /// The note that was open in that folder.
    pub last_note: Option<PathBuf>,
    /// Emojis picked lately, newest first.
    pub recent_emoji: Vec<String>,
    /// How far a mouse wheel step scrolls a note, 1.0 being the usual; `None` means 1.0.
    pub scroll_speed: Option<f32>,
    /// Selected emoji pack ID (e.g. `"noto"`), or `None` for the system font.
    pub emoji_pack: Option<String>,
    /// Whether to look for a newer release in the background; `None` means yes.
    pub auto_check_updates: Option<bool>,
    /// When the last successful update check ran (seconds since the Unix epoch).
    pub last_update_check: Option<u64>,
    /// A release the user chose not to be told about again (`0.2.0`).
    pub skipped_update: Option<String>,
}

/// How many recent emojis are kept.
pub const RECENT_EMOJI_LIMIT: usize = 24;

/// Where the settings file lives: `<config dir>/Diana/config.json`.
pub fn default_path() -> Option<PathBuf> {
    dirs::config_dir().map(|dir| dir.join("Diana").join("config.json"))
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

    /// Reads `path`; a missing or unreadable file gives the defaults.
    pub fn load_from(path: &Path) -> Self {
        fs::read_to_string(path)
            .ok()
            .and_then(|text| serde_json::from_str(&text).ok())
            .unwrap_or_default()
    }

    /// Writes `path` through a temporary file and a rename, so a crash never leaves half a file.
    pub fn save_to(&self, path: &Path) -> io::Result<()> {
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent)?;
        }
        let text = serde_json::to_string_pretty(self).map_err(io::Error::other)?;
        let temp = path.with_extension("json.tmp");
        fs::write(&temp, text)?;
        fs::rename(&temp, path)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn settings_survive_a_save_and_a_load() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("sub").join("config.json");
        let config = Config {
            last_vault: Some(PathBuf::from("/notes")),
            last_note: Some(PathBuf::from("/notes/a.md")),
            recent_emoji: vec!["😀".into()],
            scroll_speed: Some(0.75),
            emoji_pack: Some("noto".into()),
            auto_check_updates: Some(false),
            last_update_check: Some(1_700_000_000),
            skipped_update: Some("0.2.0".into()),
        };
        config.save_to(&path).unwrap();
        assert_eq!(Config::load_from(&path), config);
        assert!(!path.with_extension("json.tmp").exists());
    }

    #[test]
    fn a_missing_or_broken_file_gives_the_defaults() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("config.json");
        assert_eq!(Config::load_from(&path), Config::default());
        fs::write(&path, "{ not json").unwrap();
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
    fn an_old_file_without_recent_emoji_still_loads() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("config.json");
        fs::write(&path, r#"{"last_vault": "/a"}"#).unwrap();
        assert!(Config::load_from(&path).recent_emoji.is_empty());
    }

    #[test]
    fn unknown_fields_are_ignored() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("config.json");
        fs::write(&path, r#"{"last_vault": "/a", "from_the_future": 1}"#).unwrap();
        assert_eq!(
            Config::load_from(&path).last_vault,
            Some(PathBuf::from("/a"))
        );
    }
}
