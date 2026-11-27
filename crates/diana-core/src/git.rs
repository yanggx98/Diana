//! Git synchronization over the vault directory using the system `git` CLI. No UI here;
//! callers run network/process operations on a background thread.

use std::{
    fs,
    path::Path,
    process::{Command, Output},
};

use thiserror::Error;

/// Errors returned by Git operations.
#[derive(Debug, Error)]
pub enum GitError {
    #[error("Git is not installed or not found in PATH")]
    NotInstalled,
    #[error("{0}")]
    CommandFailed(String),
    #[error(transparent)]
    Io(#[from] std::io::Error),
}

/// Status of one changed file in the working tree.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FileStatusKind {
    Modified,
    Added,
    Deleted,
    Renamed,
    Untracked,
    Conflicted,
}

impl FileStatusKind {
    pub fn badge(self) -> &'static str {
        match self {
            Self::Modified => "M",
            Self::Added => "A",
            Self::Deleted => "D",
            Self::Renamed => "R",
            Self::Untracked => "?",
            Self::Conflicted => "!",
        }
    }
}

/// One changed file in the repository.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ChangedFile {
    /// Repository-relative path with `/` separators.
    pub path: String,
    pub kind: FileStatusKind,
}

/// One recent commit in the repository log.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CommitEntry {
    pub hash: String,
    pub summary: String,
    pub relative_time: String,
}

/// Snapshot of a vault's Git state.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RepoStatus {
    pub branch: String,
    pub remote: Option<String>,
    pub remote_url: Option<String>,
    pub ahead: usize,
    pub behind: usize,
    pub rebasing: bool,
    pub changes: Vec<ChangedFile>,
    pub history: Vec<CommitEntry>,
}

/// Whether the vault is a Git repository and its current status.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum RepoState {
    NotRepo,
    Ready(RepoStatus),
}

/// Result of a pull or sync operation.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum SyncOutcome {
    Synced {
        committed: bool,
        pulled: bool,
        pushed: bool,
    },
    Conflicts(Vec<String>),
}

/// Which side to keep when resolving a conflicted file.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ConflictChoice {
    Ours,
    Theirs,
}

fn base_git() -> Command {
    let mut cmd = Command::new("git");
    cmd.env("GIT_TERMINAL_PROMPT", "0");
    cmd.arg("-c").arg("core.quotePath=false");
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        cmd.creation_flags(CREATE_NO_WINDOW);
    }
    cmd
}

fn git(repo: &Path, args: &[&str]) -> Result<Output, GitError> {
    let mut cmd = base_git();
    cmd.current_dir(repo).args(args);
    cmd.output().map_err(|e| {
        if e.kind() == std::io::ErrorKind::NotFound {
            GitError::NotInstalled
        } else {
            GitError::Io(e)
        }
    })
}

fn run_ok(repo: &Path, args: &[&str]) -> Result<String, GitError> {
    let out = git(repo, args)?;
    if out.status.success() {
        Ok(String::from_utf8_lossy(&out.stdout).into_owned())
    } else {
        let stderr = String::from_utf8_lossy(&out.stderr).trim().to_owned();
        let stdout = String::from_utf8_lossy(&out.stdout).trim().to_owned();
        let msg = if stderr.is_empty() { stdout } else { stderr };
        Err(GitError::CommandFailed(if msg.is_empty() {
            format!("git {} failed", args.first().copied().unwrap_or_default())
        } else {
            msg
        }))
    }
}

/// Inspects the Git state of `repo`.
pub fn status(repo: &Path) -> Result<RepoState, GitError> {
    let check = git(repo, &["rev-parse", "--is-inside-work-tree"])?;
    if !check.status.success() || String::from_utf8_lossy(&check.stdout).trim() != "true" {
        return Ok(RepoState::NotRepo);
    }

    let raw = run_ok(repo, &["status", "--porcelain=v1", "-b"])?;
    let (branch, ahead, behind, changes) = parse_porcelain(&raw);

    let (remote, remote_url) = detect_remote(repo);
    let rebasing =
        repo.join(".git/rebase-merge").exists() || repo.join(".git/rebase-apply").exists();
    let history = read_history(repo);

    Ok(RepoState::Ready(RepoStatus {
        branch,
        remote,
        remote_url,
        ahead,
        behind,
        rebasing,
        changes,
        history,
    }))
}

fn detect_remote(repo: &Path) -> (Option<String>, Option<String>) {
    let Ok(remotes) = run_ok(repo, &["remote"]) else {
        return (None, None);
    };
    let names: Vec<&str> = remotes
        .lines()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .collect();
    let name = if names.contains(&"origin") {
        Some("origin".to_owned())
    } else {
        names.first().map(|s| (*s).to_owned())
    };
    let url = name.as_deref().and_then(|r| {
        run_ok(repo, &["remote", "get-url", r])
            .ok()
            .map(|u| u.trim().to_owned())
    });
    (name, url)
}

fn read_history(repo: &Path) -> Vec<CommitEntry> {
    let Ok(out) = run_ok(repo, &["log", "-n", "15", "--format=%h\t%s\t%cr"]) else {
        return Vec::new();
    };
    out.lines()
        .filter_map(|line| {
            let mut parts = line.splitn(3, '\t');
            Some(CommitEntry {
                hash: parts.next()?.to_owned(),
                summary: parts.next()?.to_owned(),
                relative_time: parts.next()?.to_owned(),
            })
        })
        .collect()
}

fn parse_porcelain(raw: &str) -> (String, usize, usize, Vec<ChangedFile>) {
    let mut branch = String::from("main");
    let mut ahead = 0;
    let mut behind = 0;
    let mut changes = Vec::new();

    for (idx, line) in raw.lines().enumerate() {
        if idx == 0
            && let Some(header) = line.strip_prefix("## ")
        {
            (branch, ahead, behind) = parse_branch_header(header);
            continue;
        }
        if line.len() < 4 {
            continue;
        }
        let xy = &line[..2];
        let rest = &line[3..];
        let path = if xy.contains('R') {
            rest.split(" -> ").last().unwrap_or(rest).to_owned()
        } else {
            rest.to_owned()
        };
        let kind = match xy {
            "UU" | "AA" | "DD" | "AU" | "UA" | "DU" | "UD" => FileStatusKind::Conflicted,
            "??" => FileStatusKind::Untracked,
            _ if xy.contains('A') => FileStatusKind::Added,
            _ if xy.contains('D') => FileStatusKind::Deleted,
            _ if xy.contains('R') => FileStatusKind::Renamed,
            _ => FileStatusKind::Modified,
        };
        changes.push(ChangedFile { path, kind });
    }
    (branch, ahead, behind, changes)
}

fn parse_branch_header(header: &str) -> (String, usize, usize) {
    if let Some(b) = header.strip_prefix("No commits yet on ") {
        return (b.trim().to_owned(), 0, 0);
    }
    let (left, bracket) = match header.split_once(" [") {
        Some((l, r)) => (l, Some(r.trim_end_matches(']'))),
        None => (header, None),
    };
    let branch = left.split("...").next().unwrap_or(left).trim().to_owned();
    let mut ahead = 0;
    let mut behind = 0;
    if let Some(info) = bracket {
        for part in info.split(',') {
            let part = part.trim();
            if let Some(n) = part.strip_prefix("ahead ") {
                ahead = n.parse().unwrap_or(0);
            } else if let Some(n) = part.strip_prefix("behind ") {
                behind = n.parse().unwrap_or(0);
            }
        }
    }
    (branch, ahead, behind)
}

/// Initializes a Git repository in `repo`, ensures a sensible `.gitignore`, and optionally
/// configures `origin` to `remote_url`.
pub fn init_repo(repo: &Path, remote_url: Option<&str>) -> Result<(), GitError> {
    run_ok(repo, &["init"])?;
    ensure_gitignore(repo)?;
    if let Some(url) = remote_url.map(str::trim).filter(|u| !u.is_empty()) {
        set_remote(repo, url)?;
    }
    Ok(())
}

fn ensure_gitignore(repo: &Path) -> Result<(), GitError> {
    let path = repo.join(".gitignore");
    let mut content = fs::read_to_string(&path).unwrap_or_default();
    let defaults = [
        ".DS_Store",
        "Thumbs.db",
        ".diana/*.db-wal",
        ".diana/*.db-shm",
    ];
    let mut changed = false;
    for entry in defaults {
        if !content.lines().any(|l| l.trim() == entry) {
            if !content.is_empty() && !content.ends_with('\n') {
                content.push('\n');
            }
            content.push_str(entry);
            content.push('\n');
            changed = true;
        }
    }
    if changed {
        fs::write(&path, content)?;
    }
    Ok(())
}

/// Sets or updates the `origin` remote URL.
pub fn set_remote(repo: &Path, url: &str) -> Result<(), GitError> {
    let url = url.trim();
    if url.is_empty() {
        return Err(GitError::CommandFailed(
            "Remote URL cannot be empty".to_owned(),
        ));
    }
    let has_origin = git(repo, &["remote", "get-url", "origin"])?
        .status
        .success();
    if has_origin {
        run_ok(repo, &["remote", "set-url", "origin", url])?;
    } else {
        run_ok(repo, &["remote", "add", "origin", url])?;
    }
    Ok(())
}

/// Stages all changes and commits them with `message`. Returns `false` when there was nothing
/// to commit.
pub fn commit_all(repo: &Path, message: &str) -> Result<bool, GitError> {
    let message = message.trim();
    if message.is_empty() {
        return Err(GitError::CommandFailed(
            "Commit message cannot be empty".to_owned(),
        ));
    }
    run_ok(repo, &["add", "-A"])?;
    let status_out = run_ok(repo, &["status", "--porcelain"])?;
    if status_out.trim().is_empty() {
        return Ok(false);
    }
    run_ok(repo, &["commit", "-m", message])?;
    Ok(true)
}

fn has_upstream(repo: &Path) -> bool {
    git(repo, &["rev-parse", "--abbrev-ref", "@{u}"])
        .map(|o| o.status.success())
        .unwrap_or(false)
}

fn conflict_paths(repo: &Path) -> Result<Vec<String>, GitError> {
    let raw = run_ok(repo, &["status", "--porcelain=v1", "-b"])?;
    let (_, _, _, changes) = parse_porcelain(&raw);
    Ok(changes
        .into_iter()
        .filter(|c| c.kind == FileStatusKind::Conflicted)
        .map(|c| c.path)
        .collect())
}

/// Pulls from the configured upstream using `--rebase`. Returns `Conflicts` when rebase pauses
/// on conflicting files.
pub fn pull(repo: &Path) -> Result<SyncOutcome, GitError> {
    if !has_upstream(repo) {
        return Ok(SyncOutcome::Synced {
            committed: false,
            pulled: false,
            pushed: false,
        });
    }
    let out = git(repo, &["pull", "--rebase"])?;
    if out.status.success() {
        return Ok(SyncOutcome::Synced {
            committed: false,
            pulled: true,
            pushed: false,
        });
    }
    let conflicts = conflict_paths(repo)?;
    if !conflicts.is_empty() {
        return Ok(SyncOutcome::Conflicts(conflicts));
    }
    let stderr = String::from_utf8_lossy(&out.stderr).trim().to_owned();
    let stdout = String::from_utf8_lossy(&out.stdout).trim().to_owned();
    Err(GitError::CommandFailed(if stderr.is_empty() {
        stdout
    } else {
        stderr
    }))
}

/// Pushes local commits to the remote. Sets upstream to `origin/<branch>` on first push if
/// needed. Returns `false` when no remote is configured.
pub fn push(repo: &Path) -> Result<bool, GitError> {
    let (remote, _) = detect_remote(repo);
    let Some(remote) = remote else {
        return Ok(false);
    };
    if has_upstream(repo) {
        run_ok(repo, &["push"])?;
    } else {
        let branch = run_ok(repo, &["rev-parse", "--abbrev-ref", "HEAD"])?;
        let branch = branch.trim();
        run_ok(repo, &["push", "-u", &remote, branch])?;
    }
    Ok(true)
}

/// Runs a full sync: commits any local changes, pulls with rebase, and pushes to remote.
pub fn sync(repo: &Path, message: &str) -> Result<SyncOutcome, GitError> {
    let committed = commit_all(repo, message)?;
    match pull(repo)? {
        SyncOutcome::Conflicts(paths) => Ok(SyncOutcome::Conflicts(paths)),
        SyncOutcome::Synced { pulled, .. } => {
            let pushed = push(repo)?;
            Ok(SyncOutcome::Synced {
                committed,
                pulled,
                pushed,
            })
        }
    }
}

/// Discards local changes to one file (or deletes it if untracked).
pub fn discard_file(repo: &Path, rel_path: &str, untracked: bool) -> Result<(), GitError> {
    if untracked {
        let full = repo.join(rel_path);
        if full.is_dir() {
            fs::remove_dir_all(full)?;
        } else if full.exists() {
            fs::remove_file(full)?;
        }
    } else {
        run_ok(repo, &["restore", "--worktree", "--staged", "--", rel_path])?;
    }
    Ok(())
}

/// Resolves a conflicted file by taking `Ours` or `Theirs` and staging it.
pub fn resolve_conflict(
    repo: &Path,
    rel_path: &str,
    choice: ConflictChoice,
) -> Result<(), GitError> {
    let flag = match choice {
        ConflictChoice::Ours => "--ours",
        ConflictChoice::Theirs => "--theirs",
    };
    run_ok(repo, &["checkout", flag, "--", rel_path])?;
    run_ok(repo, &["add", "--", rel_path])?;
    Ok(())
}

/// Stages any remaining resolved files, continues an in-progress rebase, and pushes if clean.
pub fn continue_rebase(repo: &Path) -> Result<SyncOutcome, GitError> {
    run_ok(repo, &["add", "-A"])?;
    let mut cmd = base_git();
    cmd.current_dir(repo)
        .args(["-c", "core.editor=true", "rebase", "--continue"]);
    let out = cmd.output()?;
    if out.status.success() {
        let pushed = push(repo)?;
        return Ok(SyncOutcome::Synced {
            committed: false,
            pulled: true,
            pushed,
        });
    }
    let conflicts = conflict_paths(repo)?;
    if !conflicts.is_empty() {
        return Ok(SyncOutcome::Conflicts(conflicts));
    }
    let stderr = String::from_utf8_lossy(&out.stderr).trim().to_owned();
    Err(GitError::CommandFailed(stderr))
}

/// Aborts an in-progress rebase and restores the pre-pull state.
pub fn abort_rebase(repo: &Path) -> Result<(), GitError> {
    run_ok(repo, &["rebase", "--abort"])?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn git_with_identity(dir: &Path, args: &[&str]) {
        let out = base_git()
            .current_dir(dir)
            .args(["-c", "user.name=Test", "-c", "user.email=test@example.com"])
            .args(args)
            .output()
            .unwrap();
        assert!(
            out.status.success(),
            "git {:?} failed: {}",
            args,
            String::from_utf8_lossy(&out.stderr)
        );
    }

    fn setup_pair() -> (tempfile::TempDir, tempfile::TempDir, tempfile::TempDir) {
        let bare = tempfile::tempdir().unwrap();
        git_with_identity(bare.path(), &["init", "--bare"]);

        let a = tempfile::tempdir().unwrap();
        init_repo(a.path(), Some(&bare.path().to_string_lossy())).unwrap();
        git_with_identity(a.path(), &["config", "user.name", "Alice"]);
        git_with_identity(a.path(), &["config", "user.email", "alice@example.com"]);
        git_with_identity(a.path(), &["config", "core.autocrlf", "false"]);
        fs::write(a.path().join("note.md"), "hello\n").unwrap();
        assert_eq!(
            sync(a.path(), "initial").unwrap(),
            SyncOutcome::Synced {
                committed: true,
                pulled: false,
                pushed: true,
            }
        );

        let b = tempfile::tempdir().unwrap();
        git_with_identity(b.path(), &["clone", &bare.path().to_string_lossy(), "."]);
        git_with_identity(b.path(), &["config", "user.name", "Bob"]);
        git_with_identity(b.path(), &["config", "user.email", "bob@example.com"]);
        git_with_identity(b.path(), &["config", "core.autocrlf", "false"]);

        (bare, a, b)
    }

    #[test]
    fn non_repo_reports_not_repo() {
        let dir = tempfile::tempdir().unwrap();
        assert_eq!(status(dir.path()).unwrap(), RepoState::NotRepo);
    }

    #[test]
    fn sync_pushes_and_pulls_between_two_clones() {
        let (_bare, a, b) = setup_pair();

        fs::write(a.path().join("second.md"), "from alice\n").unwrap();
        sync(a.path(), "add second").unwrap();

        fs::write(b.path().join("third.md"), "from bob\n").unwrap();
        let outcome = sync(b.path(), "add third").unwrap();
        assert!(matches!(
            outcome,
            SyncOutcome::Synced {
                committed: true,
                pulled: true,
                pushed: true,
            }
        ));
        assert!(b.path().join("second.md").exists());

        let RepoState::Ready(st) = status(b.path()).unwrap() else {
            panic!("expected ready repo");
        };
        assert!(st.changes.is_empty());
        assert!(!st.history.is_empty());
    }

    #[test]
    fn conflict_is_reported_and_can_be_aborted() {
        let (_bare, a, b) = setup_pair();

        fs::write(a.path().join("note.md"), "alice edit\n").unwrap();
        sync(a.path(), "alice").unwrap();

        fs::write(b.path().join("note.md"), "bob edit\n").unwrap();
        let outcome = sync(b.path(), "bob").unwrap();
        assert_eq!(outcome, SyncOutcome::Conflicts(vec!["note.md".to_owned()]));

        let RepoState::Ready(st) = status(b.path()).unwrap() else {
            panic!("expected ready repo");
        };
        assert!(st.rebasing);
        assert!(st.changes.contains(&ChangedFile {
            path: "note.md".to_owned(),
            kind: FileStatusKind::Conflicted,
        }));

        abort_rebase(b.path()).unwrap();
        assert_eq!(
            fs::read_to_string(b.path().join("note.md")).unwrap(),
            "bob edit\n"
        );
    }

    #[test]
    fn discard_reverts_tracked_and_removes_untracked() {
        let a = tempfile::tempdir().unwrap();
        init_repo(a.path(), None).unwrap();
        git_with_identity(a.path(), &["config", "user.name", "Alice"]);
        git_with_identity(a.path(), &["config", "user.email", "alice@example.com"]);
        git_with_identity(a.path(), &["config", "core.autocrlf", "false"]);
        fs::write(a.path().join("note.md"), "hello\n").unwrap();
        assert!(commit_all(a.path(), "initial").unwrap());

        fs::write(a.path().join("note.md"), "dirty\n").unwrap();
        fs::write(a.path().join("extra.md"), "temp\n").unwrap();

        discard_file(a.path(), "note.md", false).unwrap();
        discard_file(a.path(), "extra.md", true).unwrap();

        assert_eq!(
            fs::read_to_string(a.path().join("note.md")).unwrap(),
            "hello\n"
        );
        assert!(!a.path().join("extra.md").exists());
    }
}
