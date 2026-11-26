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
}

/// Where the settings file lives: `<config dir>/Diana/config.json`.
fn default_path() -> Option<PathBuf> {
    dirs::config_dir().map(|dir| dir.join("Diana").join("config.json"))
}

impl Config {
    /// The saved settings, or the defaults when there is no usable file.
    pub fn load() -> Self {
        default_path()
            .map(|path| Self::load_from(&path))
            .unwrap_or_default()
    }

    /// Saves the settings (see [`Config::save_to`]).
    pub fn save(&self) -> io::Result<()> {
        match default_path() {
            Some(path) => self.save_to(&path),
            None => Err(io::Error::new(
                io::ErrorKind::NotFound,
                "no config directory on this system",
            )),
        }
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
