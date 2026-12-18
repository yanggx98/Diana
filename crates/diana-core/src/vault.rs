use std::{
    fs, io,
    path::{Path, PathBuf},
};

use thiserror::Error;

#[derive(Debug, Error)]
pub enum VaultError {
    #[error("vault folder does not exist: {0}")]
    Missing(PathBuf),
    #[error("file changed on disk: {0}")]
    Conflict(PathBuf),
    #[error("a note or folder with that name already exists: {0}")]
    Exists(PathBuf),
    #[error("not a valid note name: {0}")]
    InvalidName(String),
    #[error("io error at {path}: {source}")]
    Io {
        path: PathBuf,
        #[source]
        source: io::Error,
    },
}

/// A Markdown note or standalone canvas board on disk.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Note {
    pub path: PathBuf,
    /// File name without the `.md` (or `.svg` for boards) extension.
    pub title: String,
}

impl Note {
    /// Whether this entry is a standalone `.svg` canvas board rather than a `.md` Markdown note.
    pub fn is_board(&self) -> bool {
        self.path
            .extension()
            .is_some_and(|e| e.eq_ignore_ascii_case("svg"))
    }
}

/// A folder in the vault with its sub-folders, Markdown notes, and standalone canvas boards.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Folder {
    /// The folder's own name (for the vault root, the root folder's name).
    pub name: String,
    pub path: PathBuf,
    /// Sub-folders, sorted by name (case-insensitive). Empty folders are included.
    pub folders: Vec<Folder>,
    /// Markdown notes directly in this folder, sorted by title (case-insensitive).
    pub notes: Vec<Note>,
    /// Standalone Diana `.svg` canvas boards directly in this folder, sorted by title.
    pub boards: Vec<Note>,
}

impl Folder {
    /// The Markdown note stored at `path`, looked up in this folder and all folders below it.
    pub fn find_note(&self, path: &Path) -> Option<&Note> {
        self.notes
            .iter()
            .find(|n| n.path == path)
            .or_else(|| self.folders.iter().find_map(|f| f.find_note(path)))
    }

    /// The standalone canvas board stored at `path`, looked up in this folder and all folders below it.
    pub fn find_board(&self, path: &Path) -> Option<&Note> {
        self.boards
            .iter()
            .find(|b| b.path == path)
            .or_else(|| self.folders.iter().find_map(|f| f.find_board(path)))
    }

    /// Either a Markdown note or a standalone canvas board stored at `path`.
    pub fn find_entry(&self, path: &Path) -> Option<&Note> {
        self.find_note(path).or_else(|| self.find_board(path))
    }

    /// The folder at `path`, this one or any below it.
    pub fn find_folder(&self, path: &Path) -> Option<&Folder> {
        if self.path == path {
            return Some(self);
        }
        self.folders.iter().find_map(|f| f.find_folder(path))
    }

    /// Every Markdown note in this folder and all folders below it.
    pub fn all_notes(&self) -> Vec<Note> {
        let mut out = self.notes.clone();
        for folder in &self.folders {
            out.extend(folder.all_notes());
        }
        out
    }

    /// Every standalone canvas board in this folder and all folders below it.
    pub fn all_boards(&self) -> Vec<Note> {
        let mut out = self.boards.clone();
        for folder in &self.folders {
            out.extend(folder.all_boards());
        }
        out
    }

    /// Notes (and boards) in this folder and all folders below it.
    pub fn note_count(&self) -> usize {
        self.notes.len()
            + self.boards.len()
            + self.folders.iter().map(Folder::note_count).sum::<usize>()
    }
}

/// A folder of `.md` files.
#[derive(Debug, Clone)]
pub struct Vault {
    root: PathBuf,
}

impl Vault {
    pub fn open(root: impl Into<PathBuf>) -> Result<Self, VaultError> {
        let root = root.into();
        if !root.is_dir() {
            return Err(VaultError::Missing(root));
        }
        Ok(Self { root })
    }

    pub fn root(&self) -> &Path {
        &self.root
    }

    /// Every note in the vault, including those in nested folders.
    ///
    /// Folders whose name starts with `.` (e.g. `.git`) are skipped, and so are symlinked
    /// folders (to rule out cycles). `*.md.tmp` files are not notes. Sorted by path relative to
    /// the vault root, case-insensitively; use [`Vault::relative_path`] to build a tree.
    ///
    /// Any unreadable folder fails the whole listing: silently dropping notes would be worse.
    pub fn list_notes(&self) -> Result<Vec<Note>, VaultError> {
        let mut notes = Vec::new();
        let mut dirs = vec![self.root.clone()];
        while let Some(dir) = dirs.pop() {
            let io_err = |source| VaultError::Io {
                path: dir.clone(),
                source,
            };
            for entry in fs::read_dir(&dir).map_err(io_err)? {
                let entry = entry.map_err(io_err)?;
                let file_type = entry.file_type().map_err(io_err)?;
                let path = entry.path();
                if file_type.is_dir() {
                    if !is_hidden(&entry.file_name()) {
                        dirs.push(path);
                    }
                } else if is_markdown(&path)
                    && path.is_file()
                    && let Some(title) = path.file_stem().and_then(|s| s.to_str())
                {
                    notes.push(Note {
                        title: title.to_owned(),
                        path,
                    });
                }
            }
        }
        notes.sort_by_cached_key(|n| {
            self.relative_path(n)
                .components()
                .map(|c| c.as_os_str().to_string_lossy().to_lowercase())
                .collect::<Vec<_>>()
        });
        Ok(notes)
    }

    /// Every standalone canvas board `.svg` in the vault (excluding inline drawings inside `assets/`).
    pub fn list_boards(&self) -> Result<Vec<Note>, VaultError> {
        Ok(self.tree()?.all_boards())
    }

    /// The note's path relative to the vault root (the note's own path if it lies outside).
    pub fn relative_path<'a>(&self, note: &'a Note) -> &'a Path {
        note.path.strip_prefix(&self.root).unwrap_or(&note.path)
    }

    /// The vault as a tree: folders first (empty ones too), then notes, each sorted by name.
    ///
    /// Skips the same things as [`Vault::list_notes`] and fails on any unreadable folder. The
    /// walk recurses once per nesting level, which path-length limits keep shallow.
    pub fn tree(&self) -> Result<Folder, VaultError> {
        read_folder(&self.root)
    }

    pub fn read(&self, note: &Note) -> Result<String, VaultError> {
        fs::read_to_string(&note.path).map_err(|source| VaultError::Io {
            path: note.path.clone(),
            source,
        })
    }

    /// The raw bytes of a note.
    pub fn read_bytes(&self, note: &Note) -> Result<Vec<u8>, VaultError> {
        fs::read(&note.path).map_err(|source| VaultError::Io {
            path: note.path.clone(),
            source,
        })
    }

    /// Hash of the note's bytes as they are on disk now.
    pub fn current_hash(&self, note: &Note) -> Result<u64, VaultError> {
        Ok(crate::content_hash(&self.read_bytes(note)?))
    }

    /// Writes `bytes` atomically, but only if the file still hashes to `expected_hash`;
    /// otherwise (or if it is gone) returns [`VaultError::Conflict`] and writes nothing.
    /// Returns the hash of what was written. The check and the rename are not one atomic
    /// step, so a change in between can still be lost; the window is a few microseconds.
    pub fn write_checked(
        &self,
        note: &Note,
        bytes: &[u8],
        expected_hash: u64,
    ) -> Result<u64, VaultError> {
        match fs::read(&note.path) {
            Ok(current) if crate::content_hash(&current) == expected_hash => {}
            Ok(_) => return Err(VaultError::Conflict(note.path.clone())),
            Err(e) if e.kind() == io::ErrorKind::NotFound => {
                return Err(VaultError::Conflict(note.path.clone()));
            }
            Err(source) => {
                return Err(VaultError::Io {
                    path: note.path.clone(),
                    source,
                });
            }
        }
        let io_err = |source| VaultError::Io {
            path: note.path.clone(),
            source,
        };
        let tmp = note
            .path
            .with_extension(if note.is_board() { "svg.tmp" } else { "md.tmp" });
        fs::write(&tmp, bytes).map_err(io_err)?;
        if let Err(source) = fs::rename(&tmp, &note.path) {
            let _ = fs::remove_file(&tmp);
            return Err(io_err(source));
        }
        Ok(crate::content_hash(bytes))
    }

    /// Creates an empty `Untitled.md` (or `Untitled 2.md`, ...) in `folder`, never
    /// overwriting an existing file. `folder` must be inside the vault.
    pub fn create_note(&self, folder: &Path) -> Result<Note, VaultError> {
        if !folder.starts_with(&self.root) || !folder.is_dir() {
            return Err(VaultError::Missing(folder.to_path_buf()));
        }
        for n in 1u32.. {
            let title = if n == 1 {
                "Untitled".to_owned()
            } else {
                format!("Untitled {n}")
            };
            let path = folder.join(format!("{title}.md"));
            match fs::OpenOptions::new()
                .write(true)
                .create_new(true)
                .open(&path)
            {
                Ok(_) => return Ok(Note { path, title }),
                Err(e) if e.kind() == io::ErrorKind::AlreadyExists => continue,
                Err(source) => return Err(VaultError::Io { path, source }),
            }
        }
        unreachable!("the loop only ends by returning")
    }

    /// Creates a new standalone canvas board `Board.svg` (or `Board 2.svg`, ...) in `folder`,
    /// initialized with a valid empty Diana canvas SVG. Never overwrites an existing file.
    pub fn create_board(
        &self,
        folder: &Path,
        stroke_feel: crate::canvas::StrokeFeel,
    ) -> Result<Note, VaultError> {
        if !folder.starts_with(&self.root) || !folder.is_dir() {
            return Err(VaultError::Missing(folder.to_path_buf()));
        }
        let doc = crate::canvas::CanvasDoc::new(stroke_feel);
        let svg = crate::canvas::to_svg(&doc, false).map_err(|e| VaultError::Io {
            path: folder.to_path_buf(),
            source: io::Error::other(e.to_string()),
        })?;
        for n in 1u32.. {
            let title = if n == 1 {
                "Board".to_owned()
            } else {
                format!("Board {n}")
            };
            let path = folder.join(format!("{title}.svg"));
            match fs::OpenOptions::new()
                .write(true)
                .create_new(true)
                .open(&path)
            {
                Ok(mut file) => {
                    use std::io::Write as _;
                    if let Err(source) = file.write_all(svg.as_bytes()) {
                        drop(file);
                        let _ = fs::remove_file(&path);
                        return Err(VaultError::Io { path, source });
                    }
                    return Ok(Note { path, title });
                }
                Err(e) if e.kind() == io::ErrorKind::AlreadyExists => continue,
                Err(source) => return Err(VaultError::Io { path, source }),
            }
        }
        unreachable!("the loop only ends by returning")
    }

    /// Renames `note` (or standalone board) to `new_title` (keeping its `.md` or `.svg` extension)
    /// in the same folder and returns the renamed entry. Never overwrites: a different existing
    /// file with that name is [`VaultError::Exists`]. A name that cannot be a file name is
    /// [`VaultError::InvalidName`].
    pub fn rename_note(&self, note: &Note, new_title: &str) -> Result<Note, VaultError> {
        let title = new_title.trim();
        check_title(title)?;
        let folder = note
            .path
            .parent()
            .filter(|f| f.starts_with(&self.root))
            .ok_or_else(|| VaultError::Missing(note.path.clone()))?;
        let ext = if note.is_board() { "svg" } else { "md" };
        let path = folder.join(format!("{title}.{ext}"));
        if path == note.path {
            return Ok(note.clone());
        }
        if path.exists() {
            // the same file under a different letter case (Windows, macOS) is a plain rename
            if !same_file(&path, &note.path) {
                return Err(VaultError::Exists(path));
            }
        }
        fs::rename(&note.path, &path).map_err(|source| VaultError::Io {
            path: note.path.clone(),
            source,
        })?;
        Ok(Note {
            path,
            title: title.to_owned(),
        })
    }

    /// Moves the note to the system trash (it can be restored from there).
    pub fn trash_note(&self, note: &Note) -> Result<(), VaultError> {
        if !note.path.starts_with(&self.root) {
            return Err(VaultError::Missing(note.path.clone()));
        }
        move_to_trash(&note.path).map_err(|e| VaultError::Io {
            path: note.path.clone(),
            source: io::Error::other(e.to_string()),
        })
    }

    /// Creates the folder `name` inside `parent` (which must be in the vault) and returns its
    /// path. `name` may contain `/` or `\` separators (e.g. `a/b/c`) to create nested folders in
    /// one step; missing intermediate folders are created along the way, while every segment must
    /// be a valid folder name (see [`Vault::rename_folder`]). Never touches an existing file or
    /// final folder: that is [`VaultError::Exists`].
    pub fn create_folder(&self, parent: &Path, name: &str) -> Result<PathBuf, VaultError> {
        let raw = name.trim();
        if raw.is_empty() {
            return Err(VaultError::InvalidName(raw.to_owned()));
        }
        let segments: Vec<&str> = raw.split(['/', '\\']).map(str::trim).collect();
        for seg in &segments {
            check_folder_name(seg)?;
        }
        if !parent.starts_with(&self.root) || !parent.is_dir() {
            return Err(VaultError::Missing(parent.to_path_buf()));
        }
        let mut current = parent.to_path_buf();
        let last = segments.len() - 1;
        for (i, seg) in segments.iter().enumerate() {
            current.push(seg);
            if i < last {
                if current.is_dir() {
                    continue;
                }
                if current.exists() {
                    return Err(VaultError::Exists(current));
                }
                match fs::create_dir(&current) {
                    Ok(()) => {}
                    Err(e) if e.kind() == io::ErrorKind::AlreadyExists && current.is_dir() => {}
                    Err(e) if e.kind() == io::ErrorKind::AlreadyExists => {
                        return Err(VaultError::Exists(current));
                    }
                    Err(source) => {
                        return Err(VaultError::Io {
                            path: current,
                            source,
                        });
                    }
                }
            } else {
                match fs::create_dir(&current) {
                    Ok(()) => return Ok(current),
                    Err(e) if e.kind() == io::ErrorKind::AlreadyExists => {
                        return Err(VaultError::Exists(current));
                    }
                    Err(source) => {
                        return Err(VaultError::Io {
                            path: current,
                            source,
                        });
                    }
                }
            }
        }
        unreachable!("segments is non-empty")
    }

    /// Renames `folder` to `new_name` in the same parent folder and returns the new path. The
    /// notes inside move with it. Never overwrites: a different existing entry with that name is
    /// [`VaultError::Exists`]. The vault root cannot be renamed. A folder name follows the note
    /// name rules and may not start with a dot (such folders are hidden from the vault).
    pub fn rename_folder(&self, folder: &Path, new_name: &str) -> Result<PathBuf, VaultError> {
        let name = new_name.trim();
        check_folder_name(name)?;
        let parent = self.inner_folder_parent(folder)?;
        let path = parent.join(name);
        if path == folder {
            return Ok(path);
        }
        if path.exists() && !same_file(&path, folder) {
            return Err(VaultError::Exists(path));
        }
        fs::rename(folder, &path).map_err(|source| VaultError::Io {
            path: folder.to_path_buf(),
            source,
        })?;
        Ok(path)
    }

    /// Moves `note` into `dest_folder` (which must be a directory inside the vault) while keeping
    /// its filename, and returns the moved note. Never overwrites: an existing file with the same
    /// name in `dest_folder` is [`VaultError::Exists`].
    pub fn move_note(&self, note: &Note, dest_folder: &Path) -> Result<Note, VaultError> {
        if !note.path.starts_with(&self.root) || !note.path.is_file() {
            return Err(VaultError::Missing(note.path.clone()));
        }
        if !dest_folder.starts_with(&self.root) || !dest_folder.is_dir() {
            return Err(VaultError::Missing(dest_folder.to_path_buf()));
        }
        let file_name = note
            .path
            .file_name()
            .ok_or_else(|| VaultError::Missing(note.path.clone()))?;
        let dest = dest_folder.join(file_name);
        if dest == note.path || (dest.exists() && same_file(&dest, &note.path)) {
            return Ok(note.clone());
        }
        if dest.exists() {
            return Err(VaultError::Exists(dest));
        }
        fs::rename(&note.path, &dest).map_err(|source| VaultError::Io {
            path: note.path.clone(),
            source,
        })?;
        Ok(Note {
            path: dest,
            title: note.title.clone(),
        })
    }

    /// Moves `folder` into `dest_parent` (which must be a directory inside the vault) while
    /// keeping its name, and returns its new path. Refuses moving the vault root, moving a folder
    /// into itself or any of its descendants, or overwriting an existing entry.
    pub fn move_folder(&self, folder: &Path, dest_parent: &Path) -> Result<PathBuf, VaultError> {
        self.inner_folder_parent(folder)?;
        if !dest_parent.starts_with(&self.root) || !dest_parent.is_dir() {
            return Err(VaultError::Missing(dest_parent.to_path_buf()));
        }
        if dest_parent == folder || dest_parent.starts_with(folder) {
            return Err(VaultError::InvalidName(
                dest_parent.to_string_lossy().into_owned(),
            ));
        }
        let name = folder
            .file_name()
            .ok_or_else(|| VaultError::Missing(folder.to_path_buf()))?;
        let dest = dest_parent.join(name);
        if dest == folder || (dest.exists() && same_file(&dest, folder)) {
            return Ok(folder.to_path_buf());
        }
        if dest.exists() {
            return Err(VaultError::Exists(dest));
        }
        fs::rename(folder, &dest).map_err(|source| VaultError::Io {
            path: folder.to_path_buf(),
            source,
        })?;
        Ok(dest)
    }

    /// Moves `folder` and everything in it to the system trash (it can be restored from there).
    /// The vault root cannot be trashed.
    pub fn trash_folder(&self, folder: &Path) -> Result<(), VaultError> {
        self.inner_folder_parent(folder)?;
        move_to_trash(folder).map_err(|e| VaultError::Io {
            path: folder.to_path_buf(),
            source: io::Error::other(e.to_string()),
        })
    }

    /// The parent of `folder`, which must be an existing folder below the vault root.
    fn inner_folder_parent<'a>(&self, folder: &'a Path) -> Result<&'a Path, VaultError> {
        if folder == self.root || !folder.starts_with(&self.root) || !folder.is_dir() {
            return Err(VaultError::Missing(folder.to_path_buf()));
        }
        folder
            .parent()
            .ok_or_else(|| VaultError::Missing(folder.to_path_buf()))
    }

    /// Atomic write: temp file in the same folder, then rename.
    pub fn write(&self, note: &Note, text: &str) -> Result<(), VaultError> {
        let io_err = |source| VaultError::Io {
            path: note.path.clone(),
            source,
        };
        let tmp = note
            .path
            .with_extension(if note.is_board() { "svg.tmp" } else { "md.tmp" });
        fs::write(&tmp, text).map_err(io_err)?;
        fs::rename(&tmp, &note.path).map_err(io_err)
    }
}

/// Rejects titles that are empty or cannot be a file name on Windows, macOS or Linux.
fn move_to_trash(path: &Path) -> Result<(), trash::Error> {
    #[cfg(target_os = "macos")]
    {
        use trash::macos::{DeleteMethod, TrashContextExtMacos};

        // The native file manager API works without Finder automation permission.
        let mut context = trash::TrashContext::new();
        context.set_delete_method(DeleteMethod::NsFileManager);
        context.delete(path)
    }
    #[cfg(not(target_os = "macos"))]
    trash::delete(path)
}

fn check_title(title: &str) -> Result<(), VaultError> {
    let bad = title.is_empty()
        || title.ends_with('.')
        || title
            .chars()
            .any(|c| c.is_control() || "\\/:*?\"<>|".contains(c));
    if bad {
        Err(VaultError::InvalidName(title.to_owned()))
    } else {
        Ok(())
    }
}

/// Like [`check_title`], and the name may not start with a dot: such folders are not shown.
fn check_folder_name(name: &str) -> Result<(), VaultError> {
    check_title(name)?;
    if name.starts_with('.') {
        return Err(VaultError::InvalidName(name.to_owned()));
    }
    Ok(())
}

/// Whether both paths are the same file, e.g. one name in two letter cases on Windows.
fn same_file(a: &Path, b: &Path) -> bool {
    matches!((fs::canonicalize(a), fs::canonicalize(b)), (Ok(a), Ok(b)) if a == b)
}

fn read_folder(dir: &Path) -> Result<Folder, VaultError> {
    let io_err = |source| VaultError::Io {
        path: dir.to_path_buf(),
        source,
    };
    let mut folder = Folder {
        name: dir
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_default(),
        path: dir.to_path_buf(),
        folders: Vec::new(),
        notes: Vec::new(),
        boards: Vec::new(),
    };
    for entry in fs::read_dir(dir).map_err(io_err)? {
        let entry = entry.map_err(io_err)?;
        let file_type = entry.file_type().map_err(io_err)?;
        let path = entry.path();
        if file_type.is_dir() {
            if !is_hidden(&entry.file_name()) {
                folder.folders.push(read_folder(&path)?);
            }
        } else if is_markdown(&path)
            && path.is_file()
            && let Some(title) = path.file_stem().and_then(|s| s.to_str())
        {
            folder.notes.push(Note {
                title: title.to_owned(),
                path,
            });
        } else if path.is_file()
            && crate::canvas::is_standalone_board_file(&path)
            && let Some(title) = path.file_stem().and_then(|s| s.to_str())
        {
            folder.boards.push(Note {
                title: title.to_owned(),
                path,
            });
        }
    }
    folder.folders.sort_by_cached_key(|f| f.name.to_lowercase());
    folder.notes.sort_by_cached_key(|n| n.title.to_lowercase());
    folder.boards.sort_by_cached_key(|b| b.title.to_lowercase());
    Ok(folder)
}

fn is_markdown(path: &Path) -> bool {
    path.extension()
        .is_some_and(|e| e.eq_ignore_ascii_case("md"))
}

fn is_hidden(name: &std::ffi::OsStr) -> bool {
    name.to_string_lossy().starts_with('.')
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lists_only_markdown_sorted() {
        let dir = tempfile::tempdir().unwrap();
        for f in ["b.md", "A.MD", "c.txt"] {
            fs::write(dir.path().join(f), "").unwrap();
        }
        let titles: Vec<_> = Vault::open(dir.path())
            .unwrap()
            .list_notes()
            .unwrap()
            .into_iter()
            .map(|n| n.title)
            .collect();
        assert_eq!(titles, ["A", "b"]);
    }

    #[test]
    fn find_note_looks_in_sub_folders() {
        let dir = tempfile::tempdir().unwrap();
        fs::create_dir_all(dir.path().join("a").join("b")).unwrap();
        fs::write(dir.path().join("a").join("b").join("deep.md"), "").unwrap();
        fs::write(dir.path().join("top.md"), "").unwrap();
        let tree = Vault::open(dir.path()).unwrap().tree().unwrap();
        let deep = dir.path().join("a").join("b").join("deep.md");
        assert_eq!(tree.find_note(&deep).unwrap().title, "deep");
        assert_eq!(
            tree.find_note(&dir.path().join("top.md")).unwrap().title,
            "top"
        );
        assert!(tree.find_note(&dir.path().join("nope.md")).is_none());
    }

    #[test]
    fn write_roundtrips_and_leaves_no_temp() {
        let dir = tempfile::tempdir().unwrap();
        let vault = Vault::open(dir.path()).unwrap();
        let note = Note {
            path: dir.path().join("n.md"),
            title: "n".into(),
        };
        vault.write(&note, "# hi\n").unwrap();
        assert_eq!(vault.read(&note).unwrap(), "# hi\n");
        assert_eq!(fs::read_dir(dir.path()).unwrap().count(), 1);
    }

    #[test]
    fn missing_folder_errors() {
        assert!(matches!(
            Vault::open("/definitely/not/here"),
            Err(VaultError::Missing(_))
        ));
    }

    fn touch(root: &Path, rel: &str) {
        let path = root.join(rel);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, "").unwrap();
    }

    fn rel_paths(vault: &Vault) -> Vec<String> {
        vault
            .list_notes()
            .unwrap()
            .iter()
            .map(|n| {
                vault
                    .relative_path(n)
                    .components()
                    .map(|c| c.as_os_str().to_string_lossy().into_owned())
                    .collect::<Vec<_>>()
                    .join("/")
            })
            .collect()
    }

    #[test]
    fn scans_nested_folders() {
        let dir = tempfile::tempdir().unwrap();
        for f in ["top.md", "a/mid.md", "a/b/deep.md", "z/last.md"] {
            touch(dir.path(), f);
        }
        let vault = Vault::open(dir.path()).unwrap();
        assert_eq!(
            rel_paths(&vault),
            ["a/b/deep.md", "a/mid.md", "top.md", "z/last.md"]
        );
    }

    #[test]
    fn same_title_in_different_folders_is_listed_twice() {
        let dir = tempfile::tempdir().unwrap();
        for f in ["x/note.md", "y/note.md"] {
            touch(dir.path(), f);
        }
        let notes = Vault::open(dir.path()).unwrap().list_notes().unwrap();
        assert_eq!(notes.len(), 2);
        assert!(notes.iter().all(|n| n.title == "note"));
    }

    #[test]
    fn skips_dot_folders_and_temp_files() {
        let dir = tempfile::tempdir().unwrap();
        for f in [
            "keep.md",
            ".git/x.md",
            ".obsidian/plugins/y.md",
            "sub/.hidden/z.md",
            "sub/n.md.tmp",
            "sub/ok.md",
        ] {
            touch(dir.path(), f);
        }
        let vault = Vault::open(dir.path()).unwrap();
        assert_eq!(rel_paths(&vault), ["keep.md", "sub/ok.md"]);
    }

    #[test]
    fn folder_named_like_a_note_is_descended_not_listed() {
        let dir = tempfile::tempdir().unwrap();
        touch(dir.path(), "weird.md/inner.md");
        let vault = Vault::open(dir.path()).unwrap();
        assert_eq!(rel_paths(&vault), ["weird.md/inner.md"]);
    }

    #[test]
    fn tree_has_folders_first_includes_empty_ones_and_skips_hidden() {
        let dir = tempfile::tempdir().unwrap();
        for f in ["b.md", "A.md", "work/x.md", "work/deep/y.md", ".git/z.md"] {
            touch(dir.path(), f);
        }
        fs::create_dir(dir.path().join("empty")).unwrap();
        let tree = Vault::open(dir.path()).unwrap().tree().unwrap();

        let names = |fs: &[Folder]| fs.iter().map(|f| f.name.clone()).collect::<Vec<_>>();
        assert_eq!(names(&tree.folders), ["empty", "work"]);
        let titles = |ns: &[Note]| ns.iter().map(|n| n.title.clone()).collect::<Vec<_>>();
        assert_eq!(titles(&tree.notes), ["A", "b"]);

        let work = &tree.folders[1];
        assert_eq!(titles(&work.notes), ["x"]);
        assert_eq!(names(&work.folders), ["deep"]);
        assert_eq!(work.folders[0].notes.len(), 1);
        assert!(tree.folders[0].folders.is_empty() && tree.folders[0].notes.is_empty());
        assert_eq!(tree.note_count(), 4);
    }

    #[test]
    fn tree_and_flat_listing_agree() {
        let dir = tempfile::tempdir().unwrap();
        for f in ["a.md", "p/b.md", "p/q/c.md", "r/d.md"] {
            touch(dir.path(), f);
        }
        let vault = Vault::open(dir.path()).unwrap();
        assert_eq!(
            vault.tree().unwrap().note_count(),
            vault.list_notes().unwrap().len()
        );
    }

    #[test]
    fn sorts_case_insensitively_by_relative_path() {
        let dir = tempfile::tempdir().unwrap();
        for f in ["B/one.md", "a/two.md", "C.md"] {
            touch(dir.path(), f);
        }
        let vault = Vault::open(dir.path()).unwrap();
        assert_eq!(rel_paths(&vault), ["a/two.md", "B/one.md", "C.md"]);
    }

    fn note_in(dir: &Path, name: &str, bytes: &[u8]) -> Note {
        let path = dir.join(name);
        fs::write(&path, bytes).unwrap();
        Note {
            path,
            title: name.trim_end_matches(".md").to_owned(),
        }
    }

    #[test]
    fn write_checked_writes_when_hash_matches() {
        let dir = tempfile::tempdir().unwrap();
        let vault = Vault::open(dir.path()).unwrap();
        let note = note_in(dir.path(), "n.md", b"old");
        let hash = vault.current_hash(&note).unwrap();
        assert_eq!(hash, crate::content_hash(&vault.read_bytes(&note).unwrap()));
        let new_hash = vault.write_checked(&note, b"new", hash).unwrap();
        assert_eq!(fs::read(&note.path).unwrap(), b"new");
        assert_eq!(new_hash, crate::content_hash(b"new"));
    }

    #[test]
    fn write_checked_rejects_external_change() {
        let dir = tempfile::tempdir().unwrap();
        let vault = Vault::open(dir.path()).unwrap();
        let note = note_in(dir.path(), "n.md", b"old");
        let hash = vault.current_hash(&note).unwrap();
        fs::write(&note.path, b"changed elsewhere").unwrap();
        let err = vault.write_checked(&note, b"mine", hash).unwrap_err();
        assert!(matches!(err, VaultError::Conflict(_)));
        assert_eq!(fs::read(&note.path).unwrap(), b"changed elsewhere");
        assert!(!note.path.with_extension("md.tmp").exists());
    }

    #[test]
    fn write_checked_missing_file_is_conflict() {
        let dir = tempfile::tempdir().unwrap();
        let vault = Vault::open(dir.path()).unwrap();
        let note = Note {
            path: dir.path().join("gone.md"),
            title: "gone".into(),
        };
        let err = vault.write_checked(&note, b"x", 0).unwrap_err();
        assert!(matches!(err, VaultError::Conflict(_)));
        assert!(!note.path.exists());
    }

    #[test]
    fn create_note_picks_unused_names() {
        let dir = tempfile::tempdir().unwrap();
        let vault = Vault::open(dir.path()).unwrap();
        fs::write(dir.path().join("Untitled.md"), "mine").unwrap();
        let note = vault.create_note(dir.path()).unwrap();
        assert_eq!(note.title, "Untitled 2");
        assert_eq!(fs::read(&note.path).unwrap(), b"");
        assert_eq!(fs::read(dir.path().join("Untitled.md")).unwrap(), b"mine");
        let third = vault.create_note(dir.path()).unwrap();
        assert_eq!(third.title, "Untitled 3");
    }

    #[test]
    fn rename_moves_the_file_and_never_overwrites() {
        let dir = tempfile::tempdir().unwrap();
        let vault = Vault::open(dir.path()).unwrap();
        let a = note_in(dir.path(), "a.md", b"A");
        note_in(dir.path(), "b.md", b"B");
        let renamed = vault.rename_note(&a, "  c d ").unwrap();
        assert_eq!(renamed.title, "c d");
        assert_eq!(fs::read(dir.path().join("c d.md")).unwrap(), b"A");
        assert!(!a.path.exists());
        assert!(matches!(
            vault.rename_note(&renamed, "b"),
            Err(VaultError::Exists(_))
        ));
        assert_eq!(fs::read(dir.path().join("b.md")).unwrap(), b"B");
        // renaming to its own name changes nothing
        assert_eq!(vault.rename_note(&renamed, "c d").unwrap(), renamed);
    }

    #[test]
    fn rename_can_change_only_the_letter_case() {
        let dir = tempfile::tempdir().unwrap();
        let vault = Vault::open(dir.path()).unwrap();
        let a = note_in(dir.path(), "a.md", b"A");
        let renamed = vault.rename_note(&a, "A").unwrap();
        assert_eq!(renamed.title, "A");
        assert_eq!(fs::read(&renamed.path).unwrap(), b"A");
    }

    #[test]
    fn rename_rejects_bad_names() {
        let dir = tempfile::tempdir().unwrap();
        let vault = Vault::open(dir.path()).unwrap();
        let a = note_in(dir.path(), "a.md", b"A");
        for bad in ["", "  ", "x/y", "x\\y", "what?", "end.", "a:b", "a\tb"] {
            assert!(
                matches!(vault.rename_note(&a, bad), Err(VaultError::InvalidName(_))),
                "{bad:?}"
            );
        }
        assert!(a.path.exists());
    }

    #[test]
    fn trash_removes_the_note_and_refuses_outside_files() {
        let dir = tempfile::tempdir().unwrap();
        let other = tempfile::tempdir().unwrap();
        let vault = Vault::open(dir.path()).unwrap();
        let a = note_in(dir.path(), "a.md", b"A");
        let outside = note_in(other.path(), "o.md", b"O");
        assert!(vault.trash_note(&outside).is_err());
        assert!(outside.path.exists());
        vault.trash_note(&a).unwrap();
        assert!(!a.path.exists());
    }

    #[test]
    fn create_folder_never_overwrites_and_checks_names() {
        let dir = tempfile::tempdir().unwrap();
        let vault = Vault::open(dir.path()).unwrap();
        let made = vault.create_folder(dir.path(), " Work ").unwrap();
        assert_eq!(made, dir.path().join("Work"));
        assert!(made.is_dir());
        let inner = vault.create_folder(&made, "Deep").unwrap();
        assert!(inner.is_dir());
        assert!(matches!(
            vault.create_folder(dir.path(), "Work"),
            Err(VaultError::Exists(_))
        ));
        for bad in [
            "",
            " ",
            "/",
            "/a",
            "a/",
            "a//b",
            "a/ /b",
            ".hidden",
            "a/.hidden",
            "a/../b",
            "end.",
            "a/end.",
            "q?",
            "a/q?",
        ] {
            assert!(
                matches!(
                    vault.create_folder(dir.path(), bad),
                    Err(VaultError::InvalidName(_))
                ),
                "{bad:?}"
            );
        }
        let other = tempfile::tempdir().unwrap();
        assert!(matches!(
            vault.create_folder(other.path(), "x"),
            Err(VaultError::Missing(_))
        ));
    }

    #[test]
    fn create_folder_supports_nested_paths() {
        let dir = tempfile::tempdir().unwrap();
        let vault = Vault::open(dir.path()).unwrap();
        // creates missing intermediate folders in one call
        let deep = vault.create_folder(dir.path(), "2026 / Q4/Notes").unwrap();
        assert_eq!(deep, dir.path().join("2026").join("Q4").join("Notes"));
        assert!(deep.is_dir());
        // reuses existing intermediate folders when creating a sibling
        let sibling = vault
            .create_folder(dir.path(), "2026\\Q4\\Archive")
            .unwrap();
        assert_eq!(sibling, dir.path().join("2026").join("Q4").join("Archive"));
        assert!(sibling.is_dir());
        // final folder already exists -> Exists
        assert!(matches!(
            vault.create_folder(dir.path(), "2026/Q4/Notes"),
            Err(VaultError::Exists(_))
        ));
        // intermediate segment is an existing file -> Exists
        fs::write(dir.path().join("file"), b"x").unwrap();
        assert!(matches!(
            vault.create_folder(dir.path(), "file/child"),
            Err(VaultError::Exists(_))
        ));
    }

    #[test]
    fn rename_folder_moves_its_notes_and_never_overwrites() {
        let dir = tempfile::tempdir().unwrap();
        let vault = Vault::open(dir.path()).unwrap();
        let a = vault.create_folder(dir.path(), "a").unwrap();
        vault.create_folder(dir.path(), "taken").unwrap();
        fs::write(a.join("n.md"), "N").unwrap();
        assert!(matches!(
            vault.rename_folder(&a, "taken"),
            Err(VaultError::Exists(_))
        ));
        assert!(matches!(
            vault.rename_folder(&a, ".b"),
            Err(VaultError::InvalidName(_))
        ));
        let b = vault.rename_folder(&a, "b").unwrap();
        assert_eq!(b, dir.path().join("b"));
        assert!(!a.exists());
        assert_eq!(fs::read(b.join("n.md")).unwrap(), b"N");
        // the same name again is not an error; a different letter case is a plain rename
        assert_eq!(vault.rename_folder(&b, "b").unwrap(), b);
        let upper = vault.rename_folder(&b, "B").unwrap();
        assert!(upper.join("n.md").exists());
    }

    #[test]
    fn the_vault_root_and_outside_folders_cannot_be_renamed_or_trashed() {
        let dir = tempfile::tempdir().unwrap();
        let other = tempfile::tempdir().unwrap();
        let vault = Vault::open(dir.path()).unwrap();
        for target in [dir.path(), other.path()] {
            assert!(matches!(
                vault.rename_folder(target, "x"),
                Err(VaultError::Missing(_))
            ));
            assert!(matches!(
                vault.trash_folder(target),
                Err(VaultError::Missing(_))
            ));
            assert!(target.exists());
        }
    }

    #[test]
    fn trash_folder_removes_it_with_its_notes() {
        let dir = tempfile::tempdir().unwrap();
        let vault = Vault::open(dir.path()).unwrap();
        let a = vault.create_folder(dir.path(), "a").unwrap();
        fs::write(a.join("n.md"), "N").unwrap();
        vault.trash_folder(&a).unwrap();
        assert!(!a.exists());
    }

    #[test]
    fn find_folder_looks_in_sub_folders() {
        let dir = tempfile::tempdir().unwrap();
        fs::create_dir_all(dir.path().join("a").join("b")).unwrap();
        let tree = Vault::open(dir.path()).unwrap().tree().unwrap();
        let deep = dir.path().join("a").join("b");
        assert_eq!(tree.find_folder(&deep).unwrap().name, "b");
        assert!(tree.find_folder(&dir.path().join("zz")).is_none());
    }

    #[test]
    fn create_note_outside_vault_is_rejected() {
        let dir = tempfile::tempdir().unwrap();
        let other = tempfile::tempdir().unwrap();
        let vault = Vault::open(dir.path()).unwrap();
        assert!(matches!(
            vault.create_note(other.path()),
            Err(VaultError::Missing(_))
        ));
    }

    #[test]
    fn move_note_moves_across_folders_and_never_overwrites() {
        let dir = tempfile::tempdir().unwrap();
        let vault = Vault::open(dir.path()).unwrap();
        let sub = vault.create_folder(dir.path(), "sub").unwrap();
        let a_path = dir.path().join("a.md");
        fs::write(&a_path, "hello").unwrap();
        let a = Note {
            path: a_path.clone(),
            title: "a".into(),
        };
        let moved = vault.move_note(&a, &sub).unwrap();
        assert_eq!(moved.path, sub.join("a.md"));
        assert!(!a_path.exists());
        assert_eq!(fs::read_to_string(&moved.path).unwrap(), "hello");

        // Moving to the same folder is a no-op
        assert_eq!(vault.move_note(&moved, &sub).unwrap().path, moved.path);

        // Moving onto an existing note with the same name fails without overwriting
        fs::write(&a_path, "other").unwrap();
        assert!(matches!(
            vault.move_note(&moved, dir.path()),
            Err(VaultError::Exists(_))
        ));
        assert_eq!(fs::read_to_string(&a_path).unwrap(), "other");
    }

    #[test]
    fn move_folder_moves_subtree_and_rejects_self_or_descendant() {
        let dir = tempfile::tempdir().unwrap();
        let vault = Vault::open(dir.path()).unwrap();
        let a = vault.create_folder(dir.path(), "a").unwrap();
        let a_sub = vault.create_folder(&a, "sub").unwrap();
        let b = vault.create_folder(dir.path(), "b").unwrap();
        fs::write(a_sub.join("n.md"), "inside").unwrap();

        // Reject moving into itself or its own descendant
        assert!(matches!(
            vault.move_folder(&a, &a),
            Err(VaultError::InvalidName(_))
        ));
        assert!(matches!(
            vault.move_folder(&a, &a_sub),
            Err(VaultError::InvalidName(_))
        ));

        // Move `a` into `b`
        let moved = vault.move_folder(&a, &b).unwrap();
        assert_eq!(moved, b.join("a"));
        assert!(!a.exists());
        assert_eq!(
            fs::read_to_string(moved.join("sub").join("n.md")).unwrap(),
            "inside"
        );

        // Move back to vault root
        let back = vault.move_folder(&moved, dir.path()).unwrap();
        assert_eq!(back, dir.path().join("a"));
        assert!(back.join("sub").join("n.md").exists());
    }

    #[test]
    fn standalone_boards_create_scan_rename_and_skip_assets_folder() {
        let dir = tempfile::tempdir().unwrap();
        let vault = Vault::open(dir.path()).unwrap();
        let b1 = vault
            .create_board(dir.path(), crate::canvas::StrokeFeel::Crisp)
            .unwrap();
        let b2 = vault
            .create_board(dir.path(), crate::canvas::StrokeFeel::Sketch)
            .unwrap();
        assert!(b1.is_board());
        assert_eq!(b1.title, "Board");
        assert_eq!(b2.title, "Board 2");

        // An inline drawing inside assets/ must NOT appear as a standalone board.
        let assets = dir.path().join("assets");
        fs::create_dir_all(&assets).unwrap();
        let inline_svg =
            crate::canvas::to_svg(&crate::canvas::CanvasDoc::default(), false).unwrap();
        fs::write(assets.join("Drawing 20261218.svg"), &inline_svg).unwrap();
        // A plain SVG without Diana metadata must also be skipped.
        fs::write(dir.path().join("logo.svg"), "<svg></svg>").unwrap();

        let tree = vault.tree().unwrap();
        assert_eq!(tree.boards.len(), 2);
        assert!(tree.find_board(&b1.path).is_some());
        assert!(tree.find_entry(&b2.path).is_some());
        assert!(vault.list_notes().unwrap().is_empty());
        assert_eq!(vault.list_boards().unwrap().len(), 2);

        // Renaming a board keeps the .svg extension.
        let renamed = vault.rename_note(&b1, "System Map").unwrap();
        assert!(renamed.is_board());
        assert_eq!(renamed.path, dir.path().join("System Map.svg"));
        assert!(renamed.path.exists());
        assert!(!b1.path.exists());
    }
}
