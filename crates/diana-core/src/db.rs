//! Per-vault local cache database and synchronized icon storage.

use std::{
    collections::HashMap,
    path::{Component, Path, PathBuf},
    sync::{Arc, Mutex},
};

use rusqlite::{Connection, OptionalExtension, TransactionBehavior, params};
use thiserror::Error;

/// Errors returned by [`VaultDb`].
#[derive(Debug, Error)]
pub enum DbError {
    #[error(transparent)]
    IconRead(#[from] toml::de::Error),
    #[error(transparent)]
    IconWrite(#[from] toml::ser::Error),
    #[error("{0}")]
    IconMigration(String),
    #[error("database IO error: {0}")]
    Io(#[from] std::io::Error),
    #[error("sqlite error: {0}")]
    Sqlite(#[from] rusqlite::Error),
    #[error("database connection lock poisoned")]
    Poisoned,
}

/// Handle to a vault's SQLite database (`<vault>/.diana/cache/diana.db`).
#[derive(Clone)]
pub struct VaultDb {
    pub(crate) root: PathBuf,
    conn: Arc<Mutex<Connection>>,
}

impl std::fmt::Debug for VaultDb {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("VaultDb").finish_non_exhaustive()
    }
}

impl VaultDb {
    /// Opens (or creates) `<vault_root>/.diana/cache/diana.db` and ensures the schema is up to date.
    pub fn open(vault_root: &Path) -> Result<Self, DbError> {
        let dir = vault_root.join(".diana/cache");
        std::fs::create_dir_all(&dir)?;
        let db_path = dir.join("diana.db");
        let conn = Connection::open(db_path)?;
        conn.execute_batch(
            "PRAGMA journal_mode = WAL;
             PRAGMA foreign_keys = ON;
             PRAGMA busy_timeout = 3000;
             CREATE TABLE IF NOT EXISTS link_preview_cache (
                 url TEXT PRIMARY KEY NOT NULL,
                 title TEXT,
                 description TEXT,
                 image_url TEXT,
                 favicon_url TEXT,
                 image_file TEXT,
                 favicon_file TEXT,
                 failed INTEGER NOT NULL DEFAULT 0,
                 fetched_at INTEGER NOT NULL DEFAULT (unixepoch())
             );",
        )?;
        crate::link_store::init(&conn)?;
        Ok(Self {
            root: vault_root.to_path_buf(),
            conn: Arc::new(Mutex::new(conn)),
        })
    }

    /// Converts an absolute `note_path` inside `vault_root` into a normalized forward-slash
    /// relative key, or `None` if it is outside `vault_root`.
    pub fn rel_key(vault_root: &Path, note_path: &Path) -> Option<String> {
        let rel = note_path.strip_prefix(vault_root).ok()?;
        let parts: Vec<&str> = rel
            .components()
            .map(|c| match c {
                Component::Normal(part) => part.to_str(),
                _ => None,
            })
            .collect::<Option<_>>()?;
        (!parts.is_empty()).then(|| parts.join("/"))
    }

    pub(crate) fn lock(&self) -> Result<std::sync::MutexGuard<'_, Connection>, DbError> {
        self.conn.lock().map_err(|_| DbError::Poisoned)
    }

    /// Loads icons from the synchronized file, migrating any legacy database first.
    pub fn load_icons(&self) -> Result<HashMap<String, String>, DbError> {
        let mut conn = self.lock()?;
        let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
        crate::icons::migrate(&self.root)?;
        let icons = crate::icons::read(&self.root)?;
        tx.commit()?;
        drop(conn);
        Ok(crate::icons::with_disk_paths(&self.root, icons))
    }

    pub fn icon(&self, rel_path: &str) -> Result<Option<String>, DbError> {
        let mut icons = self.load_icons()?;
        Ok(icons.remove(rel_path).or_else(|| {
            icons
                .into_iter()
                .find_map(|(path, icon)| crate::icons::same_path(&path, rel_path).then_some(icon))
        }))
    }

    fn edit_icons(
        &self,
        edit: impl FnOnce(&mut std::collections::BTreeMap<String, String>),
    ) -> Result<(), DbError> {
        let mut conn = self.lock()?;
        let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
        crate::icons::migrate(&self.root)?;
        crate::icons::edit(&self.root, edit)?;
        tx.commit()?;
        Ok(())
    }

    pub fn set_icon(&self, rel_path: &str, icon: Option<&str>) -> Result<(), DbError> {
        self.edit_icons(|icons| {
            crate::icons::take_icon(icons, rel_path);
            if let Some(icon) = icon {
                icons.insert(rel_path.to_owned(), icon.to_owned());
            }
        })
    }

    pub fn rename_note(&self, old_rel_path: &str, new_rel_path: &str) -> Result<(), DbError> {
        self.edit_icons(|icons| {
            if let Some(icon) = crate::icons::take_icon(icons, old_rel_path) {
                icons.insert(new_rel_path.to_owned(), icon);
            }
        })
    }

    pub fn rename_folder(&self, old_rel: &str, new_rel: &str) -> Result<(), DbError> {
        self.edit_icons(|icons| {
            let moved: Vec<_> = icons
                .keys()
                .filter_map(|path| {
                    let suffix = crate::icons::folder_suffix(path, old_rel)?;
                    let new = if suffix.is_empty() {
                        new_rel.to_owned()
                    } else {
                        format!("{new_rel}/{suffix}")
                    };
                    Some((path.clone(), new))
                })
                .collect();
            for (old, new) in moved {
                if let Some(icon) = icons.remove(&old) {
                    icons.insert(new, icon);
                }
            }
        })
    }

    pub fn remove_folder(&self, rel_path: &str) -> Result<(), DbError> {
        self.edit_icons(|icons| {
            icons.retain(|key, _| crate::icons::folder_suffix(key, rel_path).is_none())
        })
    }

    pub fn remove_note(&self, rel_path: &str) -> Result<(), DbError> {
        self.set_icon(rel_path, None)
    }

    /// Loads a cached link card preview by URL, if present.
    pub fn link_preview(&self, url: &str) -> Result<Option<CachedLinkPreview>, DbError> {
        let conn = self.lock()?;
        conn.query_row(
            "SELECT url, title, description, image_url, favicon_url, image_file, favicon_file, failed, fetched_at
             FROM link_preview_cache WHERE url = ?1",
            params![url],
            |row| {
                Ok(CachedLinkPreview {
                    url: row.get(0)?,
                    title: row.get(1)?,
                    desc: row.get(2)?,
                    image_url: row.get(3)?,
                    favicon_url: row.get(4)?,
                    image_file: row.get(5)?,
                    favicon_file: row.get(6)?,
                    failed: row.get::<_, i64>(7)? != 0,
                    fetched_at: row.get(8)?,
                })
            },
        )
        .optional()
        .map_err(DbError::from)
    }

    /// Inserts or updates a cached link card preview.
    pub fn set_link_preview(&self, entry: &CachedLinkPreview) -> Result<(), DbError> {
        let conn = self.lock()?;
        conn.execute(
            "INSERT INTO link_preview_cache
                (url, title, description, image_url, favicon_url, image_file, favicon_file, failed, fetched_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, unixepoch())
             ON CONFLICT(url) DO UPDATE SET
                title = excluded.title,
                description = excluded.description,
                image_url = excluded.image_url,
                favicon_url = excluded.favicon_url,
                image_file = excluded.image_file,
                favicon_file = excluded.favicon_file,
                failed = excluded.failed,
                fetched_at = unixepoch()",
            params![
                entry.url,
                entry.title,
                entry.desc,
                entry.image_url,
                entry.favicon_url,
                entry.image_file,
                entry.favicon_file,
                i64::from(entry.failed),
            ],
        )?;
        Ok(())
    }

    /// Clears all cached link preview metadata rows.
    pub fn clear_link_previews(&self) -> Result<(), DbError> {
        let conn = self.lock()?;
        conn.execute("DELETE FROM link_preview_cache", [])?;
        Ok(())
    }
}

/// One row of `link_preview_cache` in `<vault>/.diana/diana.db`.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct CachedLinkPreview {
    pub url: String,
    pub title: Option<String>,
    pub desc: Option<String>,
    pub image_url: Option<String>,
    pub favicon_url: Option<String>,
    /// File name under `<vault>/.diana/cache/cards/`.
    pub image_file: Option<String>,
    /// File name under `<vault>/.diana/cache/cards/`.
    pub favicon_file: Option<String>,
    pub failed: bool,
    pub fetched_at: i64,
}

#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::TempDir;

    #[test]
    fn icons_persist_in_sorted_toml() {
        let dir = TempDir::new().unwrap();
        {
            let db = VaultDb::open(dir.path()).unwrap();
            db.set_icon("notes/Reading.md", Some("📚")).unwrap();
            db.set_icon("a.md", Some("🎉")).unwrap();
            assert_eq!(db.icon("notes/Reading.md").unwrap().as_deref(), Some("📚"));
        }
        let reopened = VaultDb::open(dir.path()).unwrap();
        let icons = reopened.load_icons().unwrap();
        assert_eq!(
            icons.get("notes/Reading.md").map(String::as_str),
            Some("📚")
        );
        assert_eq!(icons.get("a.md").map(String::as_str), Some("🎉"));
        let text = std::fs::read_to_string(dir.path().join(".diana/icons.toml")).unwrap();
        assert!(text.find("a.md").unwrap() < text.find("notes/Reading.md").unwrap());
    }

    #[cfg(windows)]
    #[test]
    fn icons_follow_the_disk_spelling_and_keep_working_after_edits() {
        use std::fs;

        let dir = TempDir::new().unwrap();
        let db = VaultDb::open(dir.path()).unwrap();
        fs::create_dir(dir.path().join("matter")).unwrap();
        fs::write(dir.path().join("matter/OTA.md"), "").unwrap();
        db.set_icon("Matter", Some("📁")).unwrap();
        db.set_icon("Matter/OTA.md", Some("📚")).unwrap();

        let path = dir.path().join(".diana/icons.toml");
        let saved = fs::read_to_string(&path).unwrap();
        let icons = db.load_icons().unwrap();
        assert_eq!(icons["matter"], "📁");
        assert_eq!(icons["matter/OTA.md"], "📚");
        assert_eq!(fs::read_to_string(&path).unwrap(), saved);

        fs::rename(dir.path().join("matter"), dir.path().join("notes")).unwrap();
        db.rename_folder("matter", "notes").unwrap();
        assert_eq!(db.icon("notes/OTA.md").unwrap().as_deref(), Some("📚"));
        db.set_icon("notes/ota.md", Some("🧪")).unwrap();
        assert_eq!(db.icon("notes/OTA.md").unwrap().as_deref(), Some("🧪"));
        db.remove_note("notes/OTA.md").unwrap();
        assert_eq!(db.load_icons().unwrap().len(), 1);
        db.remove_folder("Notes").unwrap();
        assert!(db.load_icons().unwrap().is_empty());
    }

    #[test]
    fn migration_includes_wal_and_does_not_restore_a_removed_icon() {
        let dir = TempDir::new().unwrap();
        std::fs::create_dir(dir.path().join(".diana")).unwrap();
        let old = Connection::open(dir.path().join(".diana/diana.db")).unwrap();
        old.execute_batch(
            "PRAGMA journal_mode=WAL;
             CREATE TABLE note_meta(path TEXT PRIMARY KEY, icon TEXT);
             INSERT INTO note_meta VALUES ('a.md', '📚');",
        )
        .unwrap();
        let db = VaultDb::open(dir.path()).unwrap();
        assert_eq!(db.icon("a.md").unwrap().as_deref(), Some("📚"));
        assert!(dir.path().join(".diana/cache/legacy-diana.db").is_file());
        db.set_icon("a.md", None).unwrap();
        std::fs::remove_file(dir.path().join(".diana/icons.toml")).unwrap();
        assert_eq!(db.icon("a.md").unwrap(), None);
    }

    #[test]
    fn rename_and_remove_update_metadata() {
        let dir = TempDir::new().unwrap();
        let db = VaultDb::open(dir.path()).unwrap();
        db.set_icon("a.md", Some("📚")).unwrap();
        db.rename_note("a.md", "b.md").unwrap();
        assert_eq!(db.icon("a.md").unwrap(), None);
        assert_eq!(db.icon("b.md").unwrap().as_deref(), Some("📚"));

        db.set_icon("b.md", None).unwrap();
        assert_eq!(db.icon("b.md").unwrap(), None);

        db.set_icon("c.md", Some("🔥")).unwrap();
        db.remove_note("c.md").unwrap();
        assert!(db.load_icons().unwrap().is_empty());
    }

    #[test]
    fn folder_rename_and_remove_touch_only_folder_and_items_below_it() {
        let dir = TempDir::new().unwrap();
        let db = VaultDb::open(dir.path()).unwrap();
        for p in ["a", "a/b", "a/x.md", "a/b/y.md", "a_b", "a_b/z.md", "ab.md"] {
            db.set_icon(p, Some("📚")).unwrap();
        }
        db.rename_folder("a", "c").unwrap();
        let mut keys: Vec<_> = db.load_icons().unwrap().into_keys().collect();
        keys.sort();
        assert_eq!(
            keys,
            ["a_b", "a_b/z.md", "ab.md", "c", "c/b", "c/b/y.md", "c/x.md"]
        );
        db.remove_folder("c").unwrap();
        let mut keys: Vec<_> = db.load_icons().unwrap().into_keys().collect();
        keys.sort();
        assert_eq!(keys, ["a_b", "a_b/z.md", "ab.md"]);
    }

    #[test]
    fn rel_key_normalizes_separators() {
        let root = Path::new("vault");
        let note = root.join("sub").join("note.md");
        assert_eq!(
            VaultDb::rel_key(root, &note).as_deref(),
            Some("sub/note.md")
        );
        assert_eq!(VaultDb::rel_key(root, Path::new("other/note.md")), None);
    }
}
