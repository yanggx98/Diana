//! Per-vault SQLite metadata store (`<vault>/.diana/diana.db`).
//!
//! Stores note metadata such as custom emoji icons (and future note links) keyed by
//! vault-relative forward-slash paths so they stay portable across platforms without modifying
//! note filenames.

use std::{
    collections::HashMap,
    path::Path,
    sync::{Arc, Mutex},
};

use rusqlite::{Connection, OptionalExtension, params};
use thiserror::Error;

/// Errors returned by [`VaultDb`].
#[derive(Debug, Error)]
pub enum DbError {
    #[error("database IO error: {0}")]
    Io(#[from] std::io::Error),
    #[error("sqlite error: {0}")]
    Sqlite(#[from] rusqlite::Error),
    #[error("database connection lock poisoned")]
    Poisoned,
}

/// Handle to a vault's SQLite database (`<vault>/.diana/diana.db`).
#[derive(Clone)]
pub struct VaultDb {
    conn: Arc<Mutex<Connection>>,
}

impl std::fmt::Debug for VaultDb {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("VaultDb").finish_non_exhaustive()
    }
}

impl VaultDb {
    /// Opens (or creates) `<vault_root>/.diana/diana.db` and ensures the schema is up to date.
    pub fn open(vault_root: &Path) -> Result<Self, DbError> {
        let dir = vault_root.join(".diana");
        std::fs::create_dir_all(&dir)?;
        let db_path = dir.join("diana.db");
        let conn = Connection::open(db_path)?;
        conn.execute_batch(
            "PRAGMA journal_mode = WAL;
             PRAGMA foreign_keys = ON;
             PRAGMA busy_timeout = 3000;
             CREATE TABLE IF NOT EXISTS note_meta (
                 path TEXT PRIMARY KEY NOT NULL,
                 icon TEXT,
                 updated_at INTEGER NOT NULL DEFAULT (unixepoch())
             );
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
        Ok(Self {
            conn: Arc::new(Mutex::new(conn)),
        })
    }

    /// Converts an absolute `note_path` inside `vault_root` into a normalized forward-slash
    /// relative key, or `None` if it is outside `vault_root`.
    pub fn rel_key(vault_root: &Path, note_path: &Path) -> Option<String> {
        let rel = note_path.strip_prefix(vault_root).ok()?;
        let parts: Vec<&str> = rel
            .components()
            .filter_map(|c| c.as_os_str().to_str())
            .collect();
        (!parts.is_empty()).then(|| parts.join("/"))
    }

    fn lock(&self) -> Result<std::sync::MutexGuard<'_, Connection>, DbError> {
        self.conn.lock().map_err(|_| DbError::Poisoned)
    }

    /// Loads all `(relative_path, icon)` pairs from the database.
    pub fn load_icons(&self) -> Result<HashMap<String, String>, DbError> {
        let conn = self.lock()?;
        let mut stmt = conn.prepare("SELECT path, icon FROM note_meta WHERE icon IS NOT NULL")?;
        let mut rows = stmt.query([])?;
        let mut out = HashMap::new();
        while let Some(row) = rows.next()? {
            let path: String = row.get(0)?;
            let icon: String = row.get(1)?;
            out.insert(path, icon);
        }
        Ok(out)
    }

    /// Returns the icon for `rel_path`, if any.
    pub fn icon(&self, rel_path: &str) -> Result<Option<String>, DbError> {
        let conn = self.lock()?;
        conn.query_row(
            "SELECT icon FROM note_meta WHERE path = ?1",
            params![rel_path],
            |row| row.get::<_, Option<String>>(0),
        )
        .optional()
        .map(Option::flatten)
        .map_err(DbError::from)
    }

    /// Sets or removes (`None`) the icon for `rel_path`.
    pub fn set_icon(&self, rel_path: &str, icon: Option<&str>) -> Result<(), DbError> {
        let conn = self.lock()?;
        match icon {
            Some(icon) => {
                conn.execute(
                    "INSERT INTO note_meta (path, icon, updated_at)
                     VALUES (?1, ?2, unixepoch())
                     ON CONFLICT(path) DO UPDATE SET
                         icon = excluded.icon,
                         updated_at = unixepoch()",
                    params![rel_path, icon],
                )?;
            }
            None => {
                conn.execute("DELETE FROM note_meta WHERE path = ?1", params![rel_path])?;
            }
        }
        Ok(())
    }

    /// Moves metadata from `old_rel_path` to `new_rel_path` after a note rename.
    pub fn rename_note(&self, old_rel_path: &str, new_rel_path: &str) -> Result<(), DbError> {
        let conn = self.lock()?;
        conn.execute(
            "UPDATE note_meta SET path = ?2, updated_at = unixepoch() WHERE path = ?1",
            params![old_rel_path, new_rel_path],
        )?;
        Ok(())
    }

    /// Moves the metadata of the folder `old_rel` itself and every item below it to `new_rel`
    /// after a folder rename.
    pub fn rename_folder(&self, old_rel: &str, new_rel: &str) -> Result<(), DbError> {
        let conn = self.lock()?;
        // compared as plain text (not LIKE), so `%` and `_` in a folder name are not wildcards
        conn.execute(
            "UPDATE note_meta
             SET path = ?2 || substr(path, length(?1) + 1), updated_at = unixepoch()
             WHERE path = ?1 OR substr(path, 1, length(?1) + 1) = ?1 || '/'",
            params![old_rel, new_rel],
        )?;
        Ok(())
    }

    /// Removes the metadata of the folder `rel_path` itself and every item below it after it is
    /// deleted.
    pub fn remove_folder(&self, rel_path: &str) -> Result<(), DbError> {
        let conn = self.lock()?;
        conn.execute(
            "DELETE FROM note_meta
             WHERE path = ?1 OR substr(path, 1, length(?1) + 1) = ?1 || '/'",
            params![rel_path],
        )?;
        Ok(())
    }

    /// Removes metadata for `rel_path` after a note is deleted.
    pub fn remove_note(&self, rel_path: &str) -> Result<(), DbError> {
        let conn = self.lock()?;
        conn.execute("DELETE FROM note_meta WHERE path = ?1", params![rel_path])?;
        Ok(())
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
    fn open_creates_db_and_persists_icons() {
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
