use std::{
    collections::{HashMap, HashSet},
    fs,
    path::{Path, PathBuf},
};

use rusqlite::{Connection, Row, params};

use crate::{
    DbError, VaultDb,
    link::{Backlink, LinkIndex, NoteLink, note_link_entries, path_key},
    search::read_note_text,
    vault::Note,
};

pub(crate) fn init(conn: &Connection) -> Result<(), DbError> {
    conn.execute_batch(
        "CREATE TABLE IF NOT EXISTS link_sources (
             path TEXT PRIMARY KEY NOT NULL,
             stamp TEXT NOT NULL
         );
         CREATE TABLE IF NOT EXISTS note_links (
             source TEXT NOT NULL REFERENCES link_sources(path) ON DELETE CASCADE,
             target TEXT NOT NULL,
             target_key TEXT NOT NULL,
             anchor TEXT,
             line INTEGER NOT NULL,
             start INTEGER NOT NULL,
             end INTEGER NOT NULL,
             snippet TEXT NOT NULL
         );
         CREATE INDEX IF NOT EXISTS note_links_source ON note_links(source, start);
         CREATE INDEX IF NOT EXISTS note_links_target ON note_links(target_key, source, start);",
    )?;
    Ok(())
}

fn file_stamp(path: &Path) -> Option<String> {
    let meta = fs::metadata(path).ok()?;
    Some(format!("1:{:?}:{}", meta.modified().ok()?, meta.len()))
}

struct IndexedSource {
    key: String,
    stamp: Option<String>,
    links: Vec<NoteLink>,
}

impl VaultDb {
    /// Reconciles persisted sources against the vault tree, parsing only new or changed files.
    pub fn sync_note_links(&self, notes: &[Note]) -> Result<(), DbError> {
        let present: HashSet<_> = notes
            .iter()
            .filter_map(|note| Self::rel_key(&self.root, &note.path))
            .collect();
        let saved: HashMap<String, String> = {
            let mut conn = self.lock()?;
            let tx = conn.transaction()?;
            let saved = {
                let mut stmt = tx.prepare("SELECT path, stamp FROM link_sources")?;
                stmt.query_map([], |row| Ok((row.get(0)?, row.get(1)?)))?
                    .collect::<Result<HashMap<_, _>, _>>()?
            };
            {
                let mut remove = tx.prepare("DELETE FROM link_sources WHERE path = ?1")?;
                for source in saved.keys().filter(|source| !present.contains(*source)) {
                    remove.execute([source])?;
                }
            }
            tx.commit()?;
            saved
        };
        for batch in notes.chunks(128) {
            let updates = batch.iter().filter_map(|note| {
                let key = Self::rel_key(&self.root, &note.path)?;
                let stamp = file_stamp(&note.path);
                if saved.get(&key) == stamp.as_ref() {
                    return None;
                }
                self.read_source(&note.path, key, stamp)
            });
            self.replace_note_links(updates.collect())?;
        }
        Ok(())
    }

    /// Reindexes touched files even when filesystem timestamps have coarse resolution.
    pub fn refresh_note_links(&self, paths: &[PathBuf]) -> Result<(), DbError> {
        for batch in paths.chunks(128) {
            let updates = batch.iter().filter_map(|path| {
                let key = Self::rel_key(&self.root, path)?;
                self.read_source(path, key, file_stamp(path))
            });
            self.replace_note_links(updates.collect())?;
        }
        Ok(())
    }

    fn read_source(
        &self,
        path: &Path,
        key: String,
        stamp: Option<String>,
    ) -> Option<IndexedSource> {
        let text = stamp.as_ref().and_then(|_| read_note_text(path));
        let links = text
            .as_deref()
            .map_or_else(Vec::new, |text| note_link_entries(&self.root, path, text));
        // A watch event or the next reconciliation will process a file changed during parsing.
        (stamp == file_stamp(path)).then_some(IndexedSource {
            key,
            stamp: stamp.filter(|_| text.is_some()),
            links,
        })
    }

    fn replace_note_links(&self, updates: Vec<IndexedSource>) -> Result<(), DbError> {
        if updates.is_empty() {
            return Ok(());
        }
        let mut conn = self.lock()?;
        let tx = conn.transaction()?;
        {
            let mut delete = tx.prepare("DELETE FROM link_sources WHERE path = ?1")?;
            let mut upsert = tx.prepare("INSERT INTO link_sources(path, stamp) VALUES (?1, ?2)")?;
            let mut insert = tx.prepare(
                "INSERT INTO note_links(source, target, target_key, anchor, line, start, end, snippet)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)",
            )?;
            for source in updates {
                delete.execute([&source.key])?;
                if let Some(stamp) = source.stamp {
                    upsert.execute(params![source.key, stamp])?;
                    for entry in source.links {
                        if let Some(target) = Self::rel_key(&self.root, &entry.target) {
                            insert.execute(params![
                                source.key,
                                target,
                                path_key(Path::new(&target)),
                                entry.anchor,
                                entry.line,
                                entry.range.start,
                                entry.range.end,
                                entry.snippet
                            ])?;
                        }
                    }
                }
            }
        }
        tx.commit()?;
        Ok(())
    }

    pub fn backlinks_for(&self, path: &Path) -> Result<Vec<Backlink>, DbError> {
        let Some(target) = Self::rel_key(&self.root, path) else {
            return Ok(Vec::new());
        };
        let conn = self.lock()?;
        let mut stmt = conn.prepare(
            "SELECT source, anchor, line, start, end, snippet FROM note_links
             WHERE target_key = ?1 ORDER BY source, start",
        )?;
        Ok(stmt
            .query_map([path_key(Path::new(&target))], |row| {
                Ok(Backlink {
                    source: self.root.join(row.get::<_, String>(0)?),
                    anchor: row.get(1)?,
                    line: row.get(2)?,
                    range: row.get::<_, usize>(3)?..row.get(4)?,
                    snippet: row.get(5)?,
                })
            })?
            .collect::<Result<_, _>>()?)
    }

    pub fn outgoing_links_for(&self, path: &Path) -> Result<Vec<NoteLink>, DbError> {
        let Some(source) = Self::rel_key(&self.root, path) else {
            return Ok(Vec::new());
        };
        let conn = self.lock()?;
        let mut stmt = conn.prepare(
            "SELECT target, anchor, line, start, end, snippet FROM note_links
             WHERE source = ?1 ORDER BY start",
        )?;
        Ok(stmt
            .query_map([source], |row| self.read_link(row, 0))?
            .collect::<Result<_, _>>()?)
    }

    /// Creates a snapshot only when the graph is opened. Normal note rendering queries a single key.
    pub fn link_graph_snapshot(&self, notes: &[Note]) -> Result<LinkIndex, DbError> {
        let conn = self.lock()?;
        let mut stmt = conn.prepare(
            "SELECT source, target, anchor, line, start, end, snippet FROM note_links
             ORDER BY source, start",
        )?;
        let mut outgoing: HashMap<PathBuf, Vec<NoteLink>> = HashMap::new();
        for row in stmt.query_map([], |row| {
            Ok((
                self.root.join(row.get::<_, String>(0)?),
                self.read_link(row, 1)?,
            ))
        })? {
            let (source, link) = row?;
            outgoing.entry(source).or_default().push(link);
        }
        let mut index = LinkIndex::default();
        for note in notes {
            let links = outgoing.remove(&note.path).unwrap_or_default();
            index.insert_links(note.path.clone(), links);
        }
        Ok(index)
    }

    fn read_link(&self, row: &Row<'_>, column: usize) -> rusqlite::Result<NoteLink> {
        Ok(NoteLink {
            target: self.root.join(row.get::<_, String>(column)?),
            anchor: row.get(column + 1)?,
            line: row.get(column + 2)?,
            range: row.get::<_, usize>(column + 3)?..row.get(column + 4)?,
            snippet: row.get(column + 5)?,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Vault;

    #[test]
    fn stored_links_reopen_update_and_reconcile_by_source() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        let a = root.join("a.md");
        let b = root.join("b.md");
        let c = root.join("c.md");
        fs::write(&a, "[second](b.md#section)").unwrap();
        fs::write(&b, "# Section").unwrap();
        let vault = Vault::open(root).unwrap();
        let db = VaultDb::open(vault.root()).unwrap();
        let a = vault.root().join(a.file_name().unwrap());
        let b = vault.root().join(b.file_name().unwrap());
        let c = vault.root().join(c.file_name().unwrap());
        db.sync_note_links(&vault.tree().unwrap().all_notes())
            .unwrap();
        drop(db);

        let db = VaultDb::open(vault.root()).unwrap();
        assert_eq!(db.outgoing_links_for(&a).unwrap()[0].target, b);
        let backlinks = db.backlinks_for(&b).unwrap();
        assert_eq!(backlinks[0].source, a);
        assert_eq!(backlinks[0].anchor.as_deref(), Some("section"));
        fs::write(&a, "Intro\n\n[third](c.md)").unwrap();
        db.refresh_note_links(std::slice::from_ref(&a)).unwrap();
        assert!(db.backlinks_for(&b).unwrap().is_empty());
        assert_eq!(db.backlinks_for(&c).unwrap()[0].line, 2);
        fs::remove_file(&a).unwrap();
        db.sync_note_links(&vault.tree().unwrap().all_notes())
            .unwrap();
        assert!(db.backlinks_for(&c).unwrap().is_empty());
    }
}
