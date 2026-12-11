use std::{
    collections::{BTreeMap, BTreeSet, HashMap},
    fs,
    hash::{DefaultHasher, Hash, Hasher},
    io::{self, Write},
    path::{Component, Path},
};

use rusqlite::{Connection, DatabaseName, OpenFlags};
use serde::{Deserialize, Serialize};

use crate::{
    db::{DbError, VaultDb},
    git,
    link::path_key,
};

pub(crate) const PATH: &str = ".diana/icons.toml";
pub(crate) const LEGACY_DB: &str = ".diana/diana.db";

#[derive(Default, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Icons {
    #[serde(default)]
    icons: BTreeMap<String, String>,
}

pub(crate) fn read(root: &Path) -> Result<BTreeMap<String, String>, DbError> {
    read_file(&root.join(PATH))
}

/// Match the spelling returned by the vault tree on Windows. Keep the file unchanged
/// so reading a vault never creates a Git diff.
pub(crate) fn with_disk_paths(
    root: &Path,
    icons: BTreeMap<String, String>,
) -> HashMap<String, String> {
    if !cfg!(windows) {
        return icons.into_iter().collect();
    }
    let Ok(disk_root) = fs::canonicalize(root) else {
        return icons.into_iter().collect();
    };
    icons
        .iter()
        .filter_map(|(path, icon)| {
            let disk_path = fs::canonicalize(root.join(path))
                .ok()
                .and_then(|path| VaultDb::rel_key(&disk_root, &path))
                .unwrap_or_else(|| path.clone());
            // If the file contains both spellings, prefer the exact on-disk key.
            (disk_path == *path || !icons.contains_key(&disk_path))
                .then(|| (disk_path, icon.clone()))
        })
        .collect()
}

pub(crate) fn same_path(left: &str, right: &str) -> bool {
    left == right || (cfg!(windows) && path_key(Path::new(left)) == path_key(Path::new(right)))
}

/// Returns the suffix within a folder, or an empty suffix for the folder itself.
pub(crate) fn folder_suffix<'a>(path: &'a str, folder: &str) -> Option<&'a str> {
    match path.match_indices('/').nth(folder.matches('/').count()) {
        Some((end, _)) => same_path(&path[..end], folder).then_some(&path[end + 1..]),
        None => same_path(path, folder).then_some(""),
    }
}

pub(crate) fn take_icon(icons: &mut BTreeMap<String, String>, path: &str) -> Option<String> {
    let mut icon = icons.remove(path);
    if cfg!(windows) {
        icons.retain(|key, value| {
            if same_path(key, path) {
                if icon.is_none() {
                    icon = Some(value.clone());
                }
                false
            } else {
                true
            }
        });
    }
    icon
}

fn read_file(path: &Path) -> Result<BTreeMap<String, String>, DbError> {
    match fs::read_to_string(path) {
        Ok(text) => {
            let file = toml::from_str::<Icons>(&text)?;
            validate_paths(&file.icons)?;
            Ok(file.icons)
        }
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(BTreeMap::new()),
        Err(e) => Err(e.into()),
    }
}

fn validate_paths(icons: &BTreeMap<String, String>) -> Result<(), DbError> {
    for key in icons.keys() {
        if !key.split('/').all(|part| {
            let mut components = Path::new(part).components();
            matches!(components.next(), Some(Component::Normal(_))) && components.next().is_none()
        }) {
            return Err(DbError::IconMigration(format!("Invalid icon path: {key}")));
        }
    }
    Ok(())
}

fn write(path: &Path, icons: BTreeMap<String, String>) -> Result<(), DbError> {
    validate_paths(&icons)?;
    let mut temp = tempfile::NamedTempFile::new_in(path.parent().expect("icon directory"))?;
    temp.write_all(toml::to_string(&Icons { icons })?.as_bytes())?;
    temp.as_file().sync_all()?;
    temp.persist(path).map_err(|error| error.error)?;
    Ok(())
}

pub(crate) fn edit(
    root: &Path,
    edit: impl FnOnce(&mut BTreeMap<String, String>),
) -> Result<(), DbError> {
    let before = read(root)?;
    let mut after = before.clone();
    edit(&mut after);
    if before != after {
        write(&root.join(PATH), after)?;
    }
    Ok(())
}

fn legacy_icons(path: &Path) -> Result<BTreeMap<String, String>, DbError> {
    let conn = Connection::open_with_flags(path, OpenFlags::SQLITE_OPEN_READ_ONLY)?;
    let has_icons: bool = conn.query_row(
        "SELECT EXISTS(SELECT 1 FROM sqlite_master WHERE type = 'table' AND name = 'note_meta')",
        [],
        |row| row.get(0),
    )?;
    if !has_icons {
        return Ok(BTreeMap::new());
    }
    let mut stmt = conn.prepare("SELECT path, icon FROM note_meta WHERE icon IS NOT NULL")?;
    Ok(stmt
        .query_map([], |row| Ok((row.get(0)?, row.get(1)?)))?
        .collect::<Result<_, _>>()?)
}

pub(crate) fn migrate(root: &Path) -> Result<(), DbError> {
    let legacy = root.join(LEGACY_DB);
    let cache = root.join(".diana/cache");
    let backup = cache.join("legacy-diana.db");
    let destination = root.join(PATH);
    // Back up through SQLite so committed changes still in the WAL are included.
    if legacy.try_exists()? && !backup.try_exists()? {
        let conn = Connection::open_with_flags(&legacy, OpenFlags::SQLITE_OPEN_READ_ONLY)?;
        let temp = tempfile::NamedTempFile::new_in(&cache)?;
        conn.backup(DatabaseName::Main, temp.path(), None)?;
        temp.persist(&backup).map_err(|error| error.error)?;
    }

    let stages =
        git::legacy_db_conflict(root).map_err(|e| DbError::IconMigration(e.to_string()))?;
    if let Some(stages) = stages {
        let current = read(root)?;
        let migrated = [stages[1].is_none(), stages[2].is_none()];
        let [base, stage2, stage3] = stages.map(|blob| -> Result<_, DbError> {
            let Some(bytes) = blob else {
                return Ok(BTreeMap::new());
            };
            let mut temp = tempfile::NamedTempFile::new_in(&cache)?;
            temp.write_all(&bytes)?;
            legacy_icons(temp.path())
        });
        let (base, mut stage2, mut stage3) = (base?, stage2?, stage3?);
        // A migration removes the tracked DB. Its icon values now live in the TOML
        // that Git applied alongside that removal.
        if destination.try_exists()? {
            if migrated[0] {
                stage2.clone_from(&current);
            }
            if migrated[1] {
                stage3.clone_from(&current);
            }
        }
        let (mut merged, conflicts) = merge_legacy(&base, &stage2, &stage3);
        if !conflicts.is_empty() {
            let mut hasher = DefaultHasher::new();
            (&base, &stage2, &stage3).hash(&mut hasher);
            let recovery = cache.join(format!("legacy-icons-{:016x}", hasher.finish()));
            fs::create_dir_all(&recovery)?;
            let resolved = recovery.join("resolved.toml");
            if !resolved.try_exists()? {
                write(&recovery.join("stage-2.toml"), stage2)?;
                write(&recovery.join("stage-3.toml"), stage3)?;
                write(&recovery.join("automatic.toml"), merged)?;
                return Err(DbError::IconMigration(format!(
                    "Legacy icon conflicts for {}. Compare stage-2.toml and stage-3.toml in {}, copy automatic.toml to resolved.toml there, fill in your choices, then retry.",
                    conflicts.join(", "),
                    recovery.display()
                )));
            }
            merged = read_file(&resolved)?;
        } else if !migrated[0]
            && !migrated[1]
            && destination.try_exists()?
            && backup.try_exists()?
        {
            let original = legacy_icons(&backup)?;
            for path in original.keys().chain(current.keys()) {
                if original.get(path) != current.get(path) {
                    if let Some(icon) = current.get(path) {
                        merged.insert(path.clone(), icon.clone());
                    } else {
                        merged.remove(path);
                    }
                }
            }
        }
        write(&destination, merged)?;
        fs::write(cache.join("legacy-icons-migrated"), b"")?;
    } else if !cache.join("legacy-icons-migrated").try_exists()? && backup.try_exists()? {
        if !destination.try_exists()? {
            write(&destination, legacy_icons(&backup)?)?;
        }
        fs::write(cache.join("legacy-icons-migrated"), b"")?;
    }
    Ok(())
}

fn merge_legacy(
    base: &BTreeMap<String, String>,
    stage2: &BTreeMap<String, String>,
    stage3: &BTreeMap<String, String>,
) -> (BTreeMap<String, String>, Vec<String>) {
    let paths: BTreeSet<_> = base
        .keys()
        .chain(stage2.keys())
        .chain(stage3.keys())
        .collect();
    let mut merged = BTreeMap::new();
    let mut conflicts = Vec::new();
    for path in paths {
        let (base, left, right) = (base.get(path), stage2.get(path), stage3.get(path));
        let icon = if left == right || right == base {
            left
        } else if left == base {
            right
        } else {
            conflicts.push(path.clone());
            continue;
        };
        if let Some(icon) = icon {
            merged.insert(path.clone(), icon.clone());
        }
    }
    (merged, conflicts)
}
