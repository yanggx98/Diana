//! Watches a vault folder for changes made outside the app (another editor, a Git pull, a sync
//! tool). The watcher only collects what changed; whoever owns it asks for the changes now and
//! then with [`VaultWatcher::take`], which also makes a burst of events one batch.

use std::{
    collections::BTreeSet,
    path::{Path, PathBuf},
    sync::{Arc, Mutex},
};

use notify::{Event, EventKind, RecommendedWatcher, RecursiveMode, Watcher, event::ModifyKind};
use thiserror::Error;

use crate::vault::Folder;

#[derive(Debug, Error)]
pub enum WatchError {
    #[error("cannot watch {path}: {source}")]
    Notify {
        path: PathBuf,
        #[source]
        source: notify::Error,
    },
}

/// What changed in the vault since the last [`VaultWatcher::take`].
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Changes {
    /// Every path that was touched in any way.
    pub changed: BTreeSet<PathBuf>,
    /// The paths that were created, removed or renamed (the folder tree may look different).
    pub structural: BTreeSet<PathBuf>,
}

impl Changes {
    pub fn is_empty(&self) -> bool {
        self.changed.is_empty() && self.structural.is_empty()
    }

    /// Whether `path` was touched.
    pub fn touches(&self, path: &Path) -> bool {
        self.changed.contains(path)
    }

    /// Whether `tree` no longer matches the disk for a created, removed or renamed note or
    /// folder. A note that was only saved does not make the tree stale, so the app's own
    /// writes do not rescan the vault.
    pub fn tree_is_stale(&self, tree: &Folder) -> bool {
        self.structural.iter().any(|path| {
            if path.ends_with(crate::icons::PATH) {
                return false;
            }
            let exists = path.exists();
            // other files (images, ...) are not in the tree
            if exists
                && !path.is_dir()
                && !is_note_path(path)
                && !crate::canvas::is_standalone_board_file(path)
            {
                return false;
            }
            let listed = tree.find_entry(path).is_some() || tree.find_folder(path).is_some();
            listed != exists
        })
    }
}

fn is_note_path(path: &Path) -> bool {
    path.extension()
        .is_some_and(|e| e.eq_ignore_ascii_case("md"))
}

/// Whether a change at `path` matters: not inside a hidden folder (`.git`, `.diana`, ...) and
/// not a half-written temporary file of an atomic save.
fn is_relevant(root: &Path, path: &Path) -> bool {
    let relative = path.strip_prefix(root).unwrap_or(path);
    if relative == Path::new(crate::icons::PATH) {
        return true;
    }
    let hidden = relative
        .components()
        .any(|c| c.as_os_str().to_string_lossy().starts_with('.'));
    let temporary = path.file_name().is_some_and(|n| {
        let s = n.to_string_lossy();
        s.ends_with(".md.tmp") || s.ends_with(".svg.tmp")
    });
    !hidden && !temporary
}

/// A running watch on a vault folder; it stops when this is dropped.
pub struct VaultWatcher {
    pending: Arc<Mutex<Changes>>,
    _watcher: RecommendedWatcher,
}

impl VaultWatcher {
    /// Starts watching `root` and everything below it.
    pub fn start(root: &Path) -> Result<Self, WatchError> {
        let pending = Arc::new(Mutex::new(Changes::default()));
        let (sink, base) = (pending.clone(), root.to_path_buf());
        let handler = move |event: notify::Result<Event>| {
            let Ok(event) = event else {
                return;
            };
            if matches!(event.kind, EventKind::Access(_) | EventKind::Other) {
                return;
            }
            let structural = matches!(
                event.kind,
                EventKind::Create(_)
                    | EventKind::Remove(_)
                    | EventKind::Modify(ModifyKind::Name(_))
            );
            let Ok(mut pending) = sink.lock() else {
                return;
            };
            for path in event.paths {
                if is_relevant(&base, &path) {
                    if structural {
                        pending.structural.insert(path.clone());
                    }
                    pending.changed.insert(path);
                }
            }
        };
        let notify_error = |source| WatchError::Notify {
            path: root.to_path_buf(),
            source,
        };
        let mut watcher = notify::recommended_watcher(handler).map_err(notify_error)?;
        watcher
            .watch(root, RecursiveMode::Recursive)
            .map_err(notify_error)?;
        Ok(Self {
            pending,
            _watcher: watcher,
        })
    }

    /// The changes since the last call, or `None` when there are none.
    pub fn take(&self) -> Option<Changes> {
        let mut pending = self.pending.lock().ok()?;
        (!pending.is_empty()).then(|| std::mem::take(&mut *pending))
    }
}

#[cfg(test)]
mod tests {
    use std::{
        fs,
        time::{Duration, Instant},
    };

    use super::*;
    use crate::Vault;

    /// Waits (the OS reports changes a moment later) until what has been reported so far
    /// satisfies `done`, and returns all of it.
    fn wait_until(watcher: &VaultWatcher, what: &str, done: impl Fn(&Changes) -> bool) -> Changes {
        let mut seen = Changes::default();
        let end = Instant::now() + Duration::from_secs(10);
        while Instant::now() < end {
            if let Some(more) = watcher.take() {
                seen.changed.extend(more.changed);
                seen.structural.extend(more.structural);
                if done(&seen) {
                    return seen;
                }
            }
            std::thread::sleep(Duration::from_millis(50));
        }
        panic!("never reported: {what}; got {seen:?}");
    }

    #[test]
    fn a_new_edited_and_removed_note_are_reported() {
        let dir = tempfile::tempdir().unwrap();
        let root = fs::canonicalize(dir.path()).unwrap();
        let vault = Vault::open(&root).unwrap();
        let empty_tree = vault.tree().unwrap();
        let watcher = VaultWatcher::start(&root).unwrap();
        let note = root.join("a.md");
        fs::write(&note, "one").unwrap();
        wait_until(&watcher, "a new note", |c| c.tree_is_stale(&empty_tree));
        let tree = vault.tree().unwrap();
        // Use a fresh watch so queued creation events cannot satisfy the edit check.
        drop(watcher);
        let watcher = VaultWatcher::start(&root).unwrap();
        fs::write(&note, "two").unwrap();
        let edited = wait_until(&watcher, "an edit", |c| c.touches(&note));
        // macOS can report create flags again for an existing file. The tree is
        // still current as long as the note at this path is already listed.
        assert!(!edited.tree_is_stale(&tree));
        drop(watcher);
        let watcher = VaultWatcher::start(&root).unwrap();
        fs::remove_file(&note).unwrap();
        wait_until(&watcher, "a removed note", |c| c.tree_is_stale(&tree));
    }

    #[test]
    fn hidden_folders_and_temporary_files_are_ignored() {
        let root = Path::new("/v");
        assert!(is_relevant(root, Path::new("/v/a.md")));
        assert!(is_relevant(root, Path::new("/v/sub/b.md")));
        assert!(!is_relevant(root, Path::new("/v/.git/index")));
        assert!(!is_relevant(root, Path::new("/v/.diana/diana.db-wal")));
        assert!(!is_relevant(root, Path::new("/v/sub/a.md.tmp")));
    }

    #[test]
    fn the_tree_is_stale_only_when_a_note_or_folder_appeared_or_went() {
        let dir = tempfile::tempdir().unwrap();
        fs::write(dir.path().join("a.md"), "a").unwrap();
        fs::create_dir(dir.path().join("sub")).unwrap();
        let vault = Vault::open(dir.path()).unwrap();
        let tree = vault.tree().unwrap();
        let changes = |paths: &[PathBuf]| Changes {
            changed: paths.iter().cloned().collect(),
            structural: paths.iter().cloned().collect(),
        };
        // a note we already list, saved again (atomic saves report a rename): not stale
        assert!(!changes(&[dir.path().join("a.md")]).tree_is_stale(&tree));
        // a new note, a new folder, a note that is gone
        fs::write(dir.path().join("b.md"), "b").unwrap();
        assert!(changes(&[dir.path().join("b.md")]).tree_is_stale(&tree));
        fs::create_dir(dir.path().join("new")).unwrap();
        assert!(changes(&[dir.path().join("new")]).tree_is_stale(&tree));
        fs::remove_file(dir.path().join("a.md")).unwrap();
        assert!(changes(&[dir.path().join("a.md")]).tree_is_stale(&tree));
        // a file that is not a note never matters
        fs::write(dir.path().join("pic.png"), "x").unwrap();
        assert!(!changes(&[dir.path().join("pic.png")]).tree_is_stale(&tree));
    }
}
