use std::collections::HashSet;
use std::fs;
use std::io::ErrorKind;
use std::path::{Component, Path, PathBuf};
use std::process::Command;

use chrono::Utc;
use thiserror::Error;
use uuid::Uuid;

pub use crate::models::{GitCommitInfo, WorktreeBase, WorktreeRecord, WorktreeStatus};

const MAX_SLUG_LEN: usize = 40;

#[derive(Debug, Error)]
pub enum GitError {
    #[error("io error: {0}")]
    Io(#[from] std::io::Error),
    #[error("git command failed ({args}): {stderr}")]
    CommandFailed { args: String, stderr: String },
    #[error("git output contained invalid UTF-8")]
    InvalidUtf8,
    #[error("not a git repository: {0}")]
    NotAGitRepo(PathBuf),
    #[error("invalid git path: {0}")]
    InvalidPath(String),
    #[error("invalid commit reference: {0}")]
    InvalidRef(String),
    #[error("worktree path already exists: {0}")]
    WorktreeExists(PathBuf),
}

pub type Result<T> = std::result::Result<T, GitError>;

pub fn detect_repo_root(cwd: &Path) -> Option<PathBuf> {
    if !cwd.exists() {
        return None;
    }
    let dir = if cwd.is_file() { cwd.parent()? } else { cwd };
    let out = Command::new("git")
        .arg("-C")
        .arg(dir)
        .args(["rev-parse", "--show-toplevel"])
        .output()
        .ok()?;
    if !out.status.success() {
        return None;
    }
    let stdout = String::from_utf8(out.stdout).ok()?;
    let trimmed = stdout.trim_end_matches(['\r', '\n']);
    if trimmed.is_empty() {
        None
    } else {
        Some(PathBuf::from(trimmed))
    }
}

pub fn list_recent_commits(repo_root: &Path, limit: usize) -> Result<Vec<GitCommitInfo>> {
    let canonical_repo = ensure_git_repo(repo_root)?;
    if limit == 0 {
        return Ok(Vec::new());
    }

    // Empty/unborn repositories have no HEAD commit yet; return an empty list rather than failing.
    let head_check = Command::new("git")
        .arg("-C")
        .arg(&canonical_repo)
        .args(["rev-parse", "--verify", "--quiet", "HEAD"])
        .output()?;
    if !head_check.status.success() {
        return Ok(Vec::new());
    }

    let limit_str = limit.to_string();
    let stdout = run_git_bytes(
        &canonical_repo,
        &[
            "log",
            "-n",
            &limit_str,
            "-z",
            "--format=%H%x1f%h%x1f%s%x1f%cI",
        ],
    )?;

    let mut commits = Vec::new();
    for record in stdout.split(|&b| b == 0) {
        if record.is_empty() {
            continue;
        }
        let line = std::str::from_utf8(record).map_err(|_| GitError::InvalidUtf8)?;
        let mut parts = line.splitn(4, '\x1f');
        let sha = parts.next().unwrap_or_default().to_string();
        let short_sha = parts.next().unwrap_or_default().to_string();
        let subject = parts.next().unwrap_or_default().to_string();
        let date = parts.next().unwrap_or_default().to_string();
        if !sha.is_empty() {
            commits.push(GitCommitInfo {
                sha,
                short_sha,
                subject,
                date,
            });
        }
    }

    Ok(commits)
}

pub fn create_isolated_worktree(
    repo_root: &Path,
    worktrees_root: &Path,
    slug: &str,
    base: WorktreeBase,
) -> Result<WorktreeRecord> {
    let canonical_repo = ensure_git_repo(repo_root)?;
    fs::create_dir_all(worktrees_root)?;
    let canonical_wt_root = worktrees_root.canonicalize()?;

    let base_sha = match &base {
        WorktreeBase::CurrentWorkingTree => resolve_commit_sha(&canonical_repo, "HEAD")?,
        WorktreeBase::Commit(commit_ref) => resolve_commit_sha(&canonical_repo, commit_ref)?,
    };

    let clean_slug = sanitize_slug(slug);
    let label = {
        let trimmed = slug.trim();
        if trimmed.is_empty() {
            clean_slug.clone()
        } else {
            trimmed.to_string()
        }
    };

    let (branch_name, wt_path) = allocate_worktree_target(&canonical_wt_root, &clean_slug)?;
    let wt_path_str = wt_path.to_string_lossy().into_owned();

    // Never run commit/reset/checkout/stash in the primary repository; `git worktree add` only
    // attaches a new branch and directory from the resolved commit SHA.
    run_git_bytes(
        &canonical_repo,
        &["worktree", "add", "-b", &branch_name, &wt_path_str, &base_sha],
    )?;

    if matches!(base, WorktreeBase::CurrentWorkingTree) {
        if let Err(err) = replicate_working_tree_changes(&canonical_repo, &wt_path) {
            let _ = remove_worktree(&canonical_repo, &wt_path, true);
            return Err(err);
        }
    }

    Ok(WorktreeRecord {
        path: wt_path_str,
        repo_root: canonical_repo.to_string_lossy().into_owned(),
        branch_name,
        base_ref: base_sha,
        label,
        session_id: None,
        created_at: Utc::now().to_rfc3339(),
    })
}

pub fn inspect_worktree_status(wt_path: &Path) -> Result<WorktreeStatus> {
    let path_str = wt_path.to_string_lossy().into_owned();
    if !wt_path.exists() {
        return Ok(WorktreeStatus {
            path: path_str,
            is_dirty: false,
            changed_files: 0,
            exists: false,
        });
    }

    let status_bytes = run_git_bytes(wt_path, &["status", "--porcelain=v1", "-z", "-uall"])?;
    let entries = parse_porcelain_z(&status_bytes)?;
    let changed_files = entries.len();

    Ok(WorktreeStatus {
        path: path_str,
        is_dirty: changed_files > 0,
        changed_files,
        exists: true,
    })
}

pub fn remove_worktree(repo_root: &Path, wt_path: &Path, force: bool) -> Result<()> {
    let canonical_repo = ensure_git_repo(repo_root)?;
    let registered_branch = find_worktree_branch(&canonical_repo, wt_path)?;

    if wt_path.exists() {
        let wt_str = wt_path.to_string_lossy().into_owned();
        if force {
            run_git_bytes(&canonical_repo, &["worktree", "remove", "--force", &wt_str])?;
        } else {
            run_git_bytes(&canonical_repo, &["worktree", "remove", &wt_str])?;
        }
    }

    run_git_bytes(&canonical_repo, &["worktree", "prune"])?;

    if let Some(branch) = registered_branch {
        if branch.starts_with("nf/") {
            let delete_flag = if force { "-D" } else { "-d" };
            let _ = Command::new("git")
                .arg("-C")
                .arg(&canonical_repo)
                .args(["branch", delete_flag, &branch])
                .output();
        }
    }

    Ok(())
}

fn ensure_git_repo(path: &Path) -> Result<PathBuf> {
    let root = detect_repo_root(path).ok_or_else(|| GitError::NotAGitRepo(path.to_path_buf()))?;
    Ok(root.canonicalize().unwrap_or(root))
}

fn resolve_commit_sha(repo_root: &Path, commit_ref: &str) -> Result<String> {
    let trimmed = commit_ref.trim();
    if trimmed.is_empty() || trimmed.starts_with('-') {
        return Err(GitError::InvalidRef(commit_ref.to_string()));
    }
    let spec = format!("{trimmed}^{{commit}}");
    let out = run_git_bytes(repo_root, &["rev-parse", "--verify", &spec])
        .map_err(|_| GitError::InvalidRef(commit_ref.to_string()))?;
    let sha = std::str::from_utf8(&out)
        .map_err(|_| GitError::InvalidUtf8)?
        .trim()
        .to_string();
    if sha.is_empty() {
        return Err(GitError::InvalidRef(commit_ref.to_string()));
    }
    Ok(sha)
}

fn sanitize_slug(slug: &str) -> String {
    let mut out = String::new();
    let mut prev_dash = false;
    for ch in slug.chars() {
        if ch.is_ascii_alphanumeric() {
            out.push(ch.to_ascii_lowercase());
            prev_dash = false;
        } else if !prev_dash && !out.is_empty() {
            out.push('-');
            prev_dash = true;
        }
    }
    while out.ends_with('-') {
        out.pop();
    }
    if out.len() > MAX_SLUG_LEN {
        out.truncate(MAX_SLUG_LEN);
        while out.ends_with('-') {
            out.pop();
        }
    }
    if out.is_empty() {
        "fork".to_string()
    } else {
        out
    }
}

fn allocate_worktree_target(worktrees_root: &Path, clean_slug: &str) -> Result<(String, PathBuf)> {
    for _ in 0..4 {
        let short_rand = &Uuid::new_v4().simple().to_string()[..6];
        let dir_name = format!("{clean_slug}-{short_rand}");
        let wt_path = worktrees_root.join(&dir_name);
        if !wt_path.exists() {
            return Ok((format!("nf/{dir_name}"), wt_path));
        }
    }
    let short_rand = &Uuid::new_v4().simple().to_string()[..8];
    let dir_name = format!("{clean_slug}-{short_rand}");
    let wt_path = worktrees_root.join(&dir_name);
    if wt_path.exists() {
        return Err(GitError::WorktreeExists(wt_path));
    }
    Ok((format!("nf/{dir_name}"), wt_path))
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct PorcelainEntry {
    x: char,
    y: char,
    path: String,
    orig_path: Option<String>,
}

fn parse_porcelain_z(bytes: &[u8]) -> Result<Vec<PorcelainEntry>> {
    let mut entries = Vec::new();
    let mut tokens = bytes.split(|&b| b == 0);

    while let Some(raw) = tokens.next() {
        if raw.is_empty() {
            continue;
        }
        if raw.len() < 4 || raw[2] != b' ' {
            return Err(GitError::InvalidPath(
                String::from_utf8_lossy(raw).into_owned(),
            ));
        }
        let x = raw[0] as char;
        let y = raw[1] as char;
        let path = std::str::from_utf8(&raw[3..])
            .map_err(|_| GitError::InvalidUtf8)?
            .to_string();

        let orig_path = if matches!(x, 'R' | 'C') || matches!(y, 'R' | 'C') {
            let orig_raw = tokens.next().ok_or_else(|| {
                GitError::InvalidPath(format!("missing rename source for {path}"))
            })?;
            Some(
                std::str::from_utf8(orig_raw)
                    .map_err(|_| GitError::InvalidUtf8)?
                    .to_string(),
            )
        } else {
            None
        };

        entries.push(PorcelainEntry {
            x,
            y,
            path,
            orig_path,
        });
    }

    Ok(entries)
}

fn replicate_working_tree_changes(repo_root: &Path, wt_path: &Path) -> Result<()> {
    let status_bytes = run_git_bytes(repo_root, &["status", "--porcelain=v1", "-z", "-uall"])?;
    let entries = parse_porcelain_z(&status_bytes)?;

    let mut deletes: Vec<PathBuf> = Vec::new();
    let mut copies: Vec<PathBuf> = Vec::new();
    let mut seen_deletes: HashSet<PathBuf> = HashSet::new();
    let mut seen_copies: HashSet<PathBuf> = HashSet::new();

    for entry in entries {
        if entry.x == 'R' || entry.y == 'R' {
            if let Some(orig) = entry.orig_path {
                let rel_orig = validate_relative_path(&orig)?;
                if seen_deletes.insert(rel_orig.clone()) {
                    deletes.push(rel_orig);
                }
            }
        }

        let rel_path = validate_relative_path(&entry.path)?;
        let is_deleted = entry.y == 'D' || (entry.x == 'D' && entry.y == ' ');
        if is_deleted {
            if seen_deletes.insert(rel_path.clone()) {
                deletes.push(rel_path);
            }
        } else if seen_copies.insert(rel_path.clone()) {
            copies.push(rel_path);
        }
    }

    // Apply deletions before copies so file-to-dir and rename-over-old transitions never collide.
    for rel in deletes {
        let dst = wt_path.join(&rel);
        remove_if_exists(&dst)?;
    }

    for rel in copies {
        let src = repo_root.join(&rel);
        let dst = wt_path.join(&rel);
        copy_working_tree_entry(&src, &dst)?;
    }

    Ok(())
}

fn validate_relative_path(raw: &str) -> Result<PathBuf> {
    if raw.is_empty() {
        return Err(GitError::InvalidPath("empty path".into()));
    }
    let mut clean = PathBuf::new();
    for comp in Path::new(raw).components() {
        match comp {
            Component::Normal(seg) => clean.push(seg),
            _ => return Err(GitError::InvalidPath(raw.to_string())),
        }
    }
    if clean.as_os_str().is_empty() {
        return Err(GitError::InvalidPath(raw.to_string()));
    }
    Ok(clean)
}

fn remove_if_exists(path: &Path) -> Result<()> {
    match fs::symlink_metadata(path) {
        Ok(meta) => {
            if meta.is_dir() && !meta.file_type().is_symlink() {
                fs::remove_dir_all(path)?;
            } else {
                fs::remove_file(path)?;
            }
            Ok(())
        }
        Err(err) if err.kind() == ErrorKind::NotFound => Ok(()),
        Err(err) => Err(err.into()),
    }
}

fn copy_working_tree_entry(src: &Path, dst: &Path) -> Result<()> {
    let meta = match fs::symlink_metadata(src) {
        Ok(m) => m,
        Err(err) if err.kind() == ErrorKind::NotFound => {
            return remove_if_exists(dst);
        }
        Err(err) => return Err(err.into()),
    };

    if meta.is_dir() && !meta.file_type().is_symlink() {
        // `git status -uall` only reports a directory for nested git repositories; skip safely.
        return Ok(());
    }

    if let Some(parent) = dst.parent() {
        fs::create_dir_all(parent)?;
    }
    remove_if_exists(dst)?;

    if meta.file_type().is_symlink() {
        #[cfg(unix)]
        {
            let target = fs::read_link(src)?;
            std::os::unix::fs::symlink(target, dst)?;
        }
        #[cfg(not(unix))]
        {
            let _ = dst;
        }
    } else {
        fs::copy(src, dst)?;
    }

    Ok(())
}

fn find_worktree_branch(repo_root: &Path, wt_path: &Path) -> Result<Option<String>> {
    let out = run_git_bytes(repo_root, &["worktree", "list", "--porcelain", "-z"])?;
    let target_canonical = wt_path.canonicalize().ok();

    let mut current_path: Option<PathBuf> = None;
    let mut current_branch: Option<String> = None;

    for token in out.split(|&b| b == 0) {
        if token.is_empty() {
            if let Some(ref cp) = current_path {
                if worktree_paths_match(cp, wt_path, target_canonical.as_deref()) {
                    return Ok(current_branch);
                }
            }
            current_path = None;
            current_branch = None;
            continue;
        }
        let line = std::str::from_utf8(token).map_err(|_| GitError::InvalidUtf8)?;
        if let Some(path_str) = line.strip_prefix("worktree ") {
            current_path = Some(PathBuf::from(path_str));
        } else if let Some(branch_ref) = line.strip_prefix("branch ") {
            current_branch = Some(
                branch_ref
                    .strip_prefix("refs/heads/")
                    .unwrap_or(branch_ref)
                    .to_string(),
            );
        }
    }

    if let Some(ref cp) = current_path {
        if worktree_paths_match(cp, wt_path, target_canonical.as_deref()) {
            return Ok(current_branch);
        }
    }

    Ok(None)
}

fn worktree_paths_match(
    listed: &Path,
    target: &Path,
    target_canonical: Option<&Path>,
) -> bool {
    if listed == target {
        return true;
    }
    if let Some(tc) = target_canonical {
        if listed == tc {
            return true;
        }
        if let Ok(lc) = listed.canonicalize() {
            return lc == tc;
        }
    }
    false
}

fn run_git_bytes(dir: &Path, args: &[&str]) -> Result<Vec<u8>> {
    let out = Command::new("git").arg("-C").arg(dir).args(args).output()?;
    if !out.status.success() {
        return Err(GitError::CommandFailed {
            args: args.join(" "),
            stderr: String::from_utf8_lossy(&out.stderr).trim().to_string(),
        });
    }
    Ok(out.stdout)
}

#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::TempDir;

    fn git_run(dir: &Path, args: &[&str]) -> Vec<u8> {
        let out = Command::new("git")
            .arg("-C")
            .arg(dir)
            .args(args)
            .output()
            .expect("spawn git");
        assert!(
            out.status.success(),
            "git {:?} failed in {:?}: {}",
            args,
            dir,
            String::from_utf8_lossy(&out.stderr)
        );
        out.stdout
    }

    fn init_repo(dir: &Path) {
        git_run(dir, &["init"]);
        git_run(dir, &["config", "user.name", "Test User"]);
        git_run(dir, &["config", "user.email", "test@example.com"]);
    }

    fn commit_all(dir: &Path, msg: &str) -> String {
        git_run(dir, &["add", "-A"]);
        git_run(dir, &["commit", "-m", msg]);
        String::from_utf8(git_run(dir, &["rev-parse", "HEAD"]))
            .unwrap()
            .trim()
            .to_string()
    }

    #[test]
    fn detect_repo_root_finds_root_from_subdir_and_none_outside_repo() {
        let temp = TempDir::new().unwrap();
        let non_repo = temp.path().join("plain");
        fs::create_dir_all(&non_repo).unwrap();
        assert_eq!(detect_repo_root(&non_repo), None);

        let repo = temp.path().join("repo");
        let nested = repo.join("a").join("b");
        fs::create_dir_all(&nested).unwrap();
        init_repo(&repo);
        fs::write(repo.join("README.md"), "hi\n").unwrap();
        commit_all(&repo, "init");

        let expected = repo.canonicalize().unwrap();
        assert_eq!(detect_repo_root(&repo).unwrap().canonicalize().unwrap(), expected);
        assert_eq!(
            detect_repo_root(&nested).unwrap().canonicalize().unwrap(),
            expected
        );
    }

    #[test]
    fn current_working_tree_worktree_copies_dirty_and_untracked_files_without_mutating_primary_repo() {
        let temp = TempDir::new().unwrap();
        let repo = temp.path().join("primary");
        let worktrees_root = temp.path().join("worktrees");
        fs::create_dir_all(&repo).unwrap();
        init_repo(&repo);

        fs::write(repo.join(".gitignore"), "*.ignored\n").unwrap();
        fs::write(repo.join("a.txt"), "original a\n").unwrap();
        fs::write(repo.join("b.txt"), "to be deleted\n").unwrap();
        fs::write(repo.join("clean.txt"), "unchanged\n").unwrap();
        fs::write(repo.join("rename_src.txt"), "renamed body\n").unwrap();
        commit_all(&repo, "commit 1");

        // Dirty primary working tree + index:
        // 1. Modify tracked file a.txt (unstaged)
        fs::write(repo.join("a.txt"), "modified a\n").unwrap();
        // 2. Delete tracked file b.txt
        fs::remove_file(repo.join("b.txt")).unwrap();
        // 3. Stage a new file with spaces, quotes, and Unicode
        let staged_rel = "dir with space/staged '笔记'.txt";
        fs::create_dir_all(repo.join("dir with space")).unwrap();
        fs::write(repo.join(staged_rel), "staged unicode\n").unwrap();
        git_run(&repo, &["add", staged_rel]);
        // 4. Rename tracked file in index
        git_run(&repo, &["mv", "rename_src.txt", "rename dst '2'.txt"]);
        // 5. Add untracked file with spaces, single quotes, and Unicode
        let untracked_rel = "dir with space/笔记 '1'.txt";
        fs::write(repo.join(untracked_rel), "untracked unicode\n").unwrap();
        // 6. Add ignored file (must NOT be copied)
        fs::write(repo.join("secret.ignored"), "do not copy\n").unwrap();

        let status_before = git_run(&repo, &["status", "--porcelain"]);
        let head_before = git_run(&repo, &["rev-parse", "HEAD"]);

        let record = create_isolated_worktree(
            &repo,
            &worktrees_root,
            "Try gRPC / 'v1'",
            WorktreeBase::CurrentWorkingTree,
        )
        .expect("create_isolated_worktree");

        let status_after = git_run(&repo, &["status", "--porcelain"]);
        let head_after = git_run(&repo, &["rev-parse", "HEAD"]);

        assert_eq!(status_after, status_before, "primary repo status mutated");
        assert_eq!(head_after, head_before, "primary repo HEAD mutated");
        assert!(record.branch_name.starts_with("nf/try-grpc-v1-"));
        assert_eq!(
            record.base_ref,
            String::from_utf8_lossy(&head_before).trim()
        );

        let wt_path = Path::new(&record.path);
        assert!(wt_path.is_dir());
        assert_eq!(fs::read_to_string(wt_path.join("a.txt")).unwrap(), "modified a\n");
        assert!(!wt_path.join("b.txt").exists());
        assert_eq!(fs::read_to_string(wt_path.join("clean.txt")).unwrap(), "unchanged\n");
        assert_eq!(
            fs::read_to_string(wt_path.join(staged_rel)).unwrap(),
            "staged unicode\n"
        );
        assert!(!wt_path.join("rename_src.txt").exists());
        assert_eq!(
            fs::read_to_string(wt_path.join("rename dst '2'.txt")).unwrap(),
            "renamed body\n"
        );
        assert_eq!(
            fs::read_to_string(wt_path.join(untracked_rel)).unwrap(),
            "untracked unicode\n"
        );
        assert!(!wt_path.join("secret.ignored").exists());
    }

    #[test]
    fn commit_base_worktree_checks_out_selected_historical_commit() {
        let temp = TempDir::new().unwrap();
        let repo = temp.path().join("primary");
        let worktrees_root = temp.path().join("worktrees");
        fs::create_dir_all(&repo).unwrap();
        init_repo(&repo);

        fs::write(repo.join("v1.txt"), "version 1\n").unwrap();
        let commit1 = commit_all(&repo, "first commit");

        fs::write(repo.join("v1.txt"), "version 2\n").unwrap();
        fs::write(repo.join("v2.txt"), "added in v2\n").unwrap();
        let commit2 = commit_all(&repo, "second commit");

        // Primary repo also has dirty changes that must NOT leak into Commit-based worktree
        fs::write(repo.join("dirty.txt"), "primary dirty\n").unwrap();

        let commits = list_recent_commits(&repo, 10).unwrap();
        assert_eq!(commits.len(), 2);
        assert_eq!(commits[0].sha, commit2);
        assert_eq!(commits[0].subject, "second commit");
        assert_eq!(commits[1].sha, commit1);
        assert_eq!(commits[1].subject, "first commit");
        assert!(!commits[1].short_sha.is_empty());
        assert!(!commits[1].date.is_empty());

        let record = create_isolated_worktree(
            &repo,
            &worktrees_root,
            "hist",
            WorktreeBase::Commit(commit1.clone()),
        )
        .expect("create commit-based worktree");

        assert_eq!(record.base_ref, commit1);
        let wt_path = Path::new(&record.path);
        assert_eq!(fs::read_to_string(wt_path.join("v1.txt")).unwrap(), "version 1\n");
        assert!(!wt_path.join("v2.txt").exists());
        assert!(!wt_path.join("dirty.txt").exists());

        // Primary repo still on commit 2 with dirty.txt intact
        let primary_head = String::from_utf8(git_run(&repo, &["rev-parse", "HEAD"]))
            .unwrap()
            .trim()
            .to_string();
        assert_eq!(primary_head, commit2);
        assert!(repo.join("dirty.txt").exists());
    }

    #[test]
    fn inspect_and_remove_worktree_cleans_up_git_registry() {
        let temp = TempDir::new().unwrap();
        let repo = temp.path().join("primary");
        let worktrees_root = temp.path().join("worktrees");
        fs::create_dir_all(&repo).unwrap();
        init_repo(&repo);

        fs::write(repo.join("app.txt"), "base\n").unwrap();
        commit_all(&repo, "init");

        let record = create_isolated_worktree(
            &repo,
            &worktrees_root,
            "cleanup-test",
            WorktreeBase::CurrentWorkingTree,
        )
        .unwrap();
        let wt_path = PathBuf::from(&record.path);

        let clean_status = inspect_worktree_status(&wt_path).unwrap();
        assert!(clean_status.exists);
        assert!(!clean_status.is_dirty);
        assert_eq!(clean_status.changed_files, 0);

        fs::write(wt_path.join("app.txt"), "changed\n").unwrap();
        fs::write(wt_path.join("extra.txt"), "new\n").unwrap();

        let dirty_status = inspect_worktree_status(&wt_path).unwrap();
        assert!(dirty_status.exists);
        assert!(dirty_status.is_dirty);
        assert_eq!(dirty_status.changed_files, 2);

        // Non-forced removal of dirty worktree must fail
        assert!(remove_worktree(&repo, &wt_path, false).is_err());
        assert!(wt_path.exists());

        // Forced removal succeeds and cleans up directory, worktree registry, and nf/ branch
        remove_worktree(&repo, &wt_path, true).unwrap();
        assert!(!wt_path.exists());

        let gone_status = inspect_worktree_status(&wt_path).unwrap();
        assert!(!gone_status.exists);
        assert!(!gone_status.is_dirty);
        assert_eq!(gone_status.changed_files, 0);

        let list_out = String::from_utf8(git_run(&repo, &["worktree", "list", "--porcelain"]))
            .unwrap();
        assert!(
            !list_out.contains(&record.path),
            "stale worktree remained in git worktree list: {list_out}"
        );

        let branch_check = Command::new("git")
            .arg("-C")
            .arg(&repo)
            .args(["show-ref", "--verify", &format!("refs/heads/{}", record.branch_name)])
            .output()
            .unwrap();
        assert!(!branch_check.status.success(), "nf branch was not deleted");
    }

    #[test]
    fn validates_paths_handles_unborn_repo_and_prunes_manually_deleted_worktree() {
        assert!(validate_relative_path("../escape").is_err());
        assert!(validate_relative_path("/abs/path").is_err());
        assert!(validate_relative_path("a/../b").is_err());
        assert!(validate_relative_path("").is_err());
        assert_eq!(
            validate_relative_path("dir with space/笔记 '1'.txt").unwrap(),
            PathBuf::from("dir with space/笔记 '1'.txt")
        );

        let temp = TempDir::new().unwrap();
        let repo = temp.path().join("empty");
        let worktrees_root = temp.path().join("worktrees");
        fs::create_dir_all(&repo).unwrap();
        init_repo(&repo);

        // Unborn repo returns empty commits rather than failing
        assert!(list_recent_commits(&repo, 5).unwrap().is_empty());

        // Now add a commit, create a worktree, delete its directory manually, and verify remove_worktree prunes it
        fs::write(repo.join("seed.txt"), "seed\n").unwrap();
        commit_all(&repo, "seed");

        let record = create_isolated_worktree(
            &repo,
            &worktrees_root,
            "manual-delete",
            WorktreeBase::CurrentWorkingTree,
        )
        .unwrap();
        let wt_path = PathBuf::from(&record.path);
        fs::remove_dir_all(&wt_path).unwrap();

        remove_worktree(&repo, &wt_path, false).unwrap();
        let list_out =
            String::from_utf8(git_run(&repo, &["worktree", "list", "--porcelain"])).unwrap();
        assert!(!list_out.contains(&record.path));
    }
}
