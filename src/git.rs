//! Thin wrapper around the `git` binary.
//!
//! All worktree, branch, status, and diff operations shell out to git rather
//! than using libgit2 bindings, because git's worktree support is most
//! complete and reliable in the CLI itself.

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::process::Command;

use thiserror::Error;

#[derive(Debug, Error)]
pub enum GitError {
    #[error("failed to run git: {0}")]
    Spawn(#[from] std::io::Error),
    /// `stderr` is git's diagnostic text (stderr, plus stdout when stderr was
    /// empty). Display leads with that text so a long `git add --` of many
    /// paths does not bury the actual failure under the command line.
    #[error("{}", format_command_error(args, stderr))]
    Command { args: String, stderr: String },
    #[error("not inside a git repository")]
    NotARepo,
}

/// Shortens a git argv string for error messages so a `git add --` of many
/// files does not push the real diagnostic off the first screen of the popup.
fn summarize_git_args(args: &str) -> String {
    const MAX: usize = 72;
    if let Some((head, rest)) = args.split_once(" -- ") {
        let n = rest.split_ascii_whitespace().count();
        if n > 3 || args.len() > MAX {
            return format!("{head} -- ({n} paths)");
        }
    }
    if args.chars().count() > MAX {
        let trimmed: String = args.chars().take(MAX.saturating_sub(1)).collect();
        format!("{trimmed}…")
    } else {
        args.to_string()
    }
}

/// Builds the user-facing `GitError::Command` text: git's own message first,
/// then a short pointer at the command that produced it.
fn format_command_error(args: &str, stderr: &str) -> String {
    let cmd = summarize_git_args(args);
    if stderr.is_empty() {
        format!("git {cmd} failed")
    } else {
        format!("{stderr}\n\n(from `git {cmd}`)")
    }
}

pub type Result<T> = std::result::Result<T, GitError>;

/// A single worktree as reported by `git worktree list --porcelain`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Worktree {
    pub path: PathBuf,
    /// Branch name without the `refs/heads/` prefix; `None` when detached or bare.
    pub branch: Option<String>,
    pub head: Option<String>,
    pub is_bare: bool,
    pub is_locked: bool,
    pub is_prunable: bool,
}

/// Ahead/behind counts relative to the branch's upstream, when one exists.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, serde::Serialize)]
pub struct AheadBehind {
    pub ahead: u32,
    pub behind: u32,
}

/// One changed file from `git status --porcelain`.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
pub struct StatusEntry {
    /// Two-character porcelain status code, e.g. " M", "??", "A ".
    pub code: String,
    pub path: String,
}

/// A `git` command for wtm's own use. `GIT_OPTIONAL_LOCKS=0` stops read-only
/// commands like `git status` from taking `.git/index.lock` to save refreshed
/// file stats: wtm refreshes status in the background, and that opportunistic
/// lock would otherwise make a concurrent stash, add, or commit fail with
/// "index.lock: File exists". Commands that really write still lock.
fn git_command() -> Command {
    let mut cmd = Command::new("git");
    cmd.env("GIT_OPTIONAL_LOCKS", "0");
    cmd
}

/// Runs git with `args` in `dir` and returns trimmed stdout, or a GitError
/// carrying stderr on non-zero exit.
pub fn run(dir: &Path, args: &[&str]) -> Result<String> {
    let output = git_command().args(args).current_dir(dir).output()?;
    if output.status.success() {
        Ok(String::from_utf8_lossy(&output.stdout)
            .trim_end()
            .to_string())
    } else {
        let stderr = String::from_utf8_lossy(&output.stderr).trim().to_string();
        let stdout = String::from_utf8_lossy(&output.stdout).trim().to_string();
        // Some git subcommands put the useful diagnostic on stdout; keep both
        // so the error popup is never just the command that was run.
        let detail = match (stderr.is_empty(), stdout.is_empty()) {
            (false, false) => format!("{stderr}\n{stdout}"),
            (false, true) => stderr,
            (true, false) => stdout,
            (true, true) => String::new(),
        };
        Err(GitError::Command {
            args: args.join(" "),
            stderr: detail,
        })
    }
}

/// Runs git and reports only whether it exited zero. Used for predicate
/// commands like `diff --quiet` where a clean non-zero exit means "differs",
/// not "failed". Only a failure to spawn git is surfaced as an error.
pub fn run_predicate(dir: &Path, args: &[&str]) -> Result<bool> {
    let output = git_command().args(args).current_dir(dir).output()?;
    Ok(output.status.success())
}

/// Returns the repository root (main worktree) containing `dir`.
pub fn repo_root(dir: &Path) -> Result<PathBuf> {
    // `--show-toplevel` gives the current worktree's root; resolve the main
    // worktree via the common dir so config lookup works from any worktree.
    let common = run(
        dir,
        &["rev-parse", "--path-format=absolute", "--git-common-dir"],
    )
    .map_err(|_| GitError::NotARepo)?;
    let common_path = PathBuf::from(common);
    // The common dir is `<main>/.git` for normal repos; its parent is the main worktree.
    match common_path.parent() {
        Some(parent) if common_path.ends_with(".git") => Ok(parent.to_path_buf()),
        _ => Ok(common_path),
    }
}

/// Lists all worktrees of the repository containing `dir`.
pub fn list_worktrees(dir: &Path) -> Result<Vec<Worktree>> {
    let out = run(dir, &["worktree", "list", "--porcelain"])?;
    Ok(parse_worktree_porcelain(&out))
}

/// Parses `git worktree list --porcelain` output. Entries are separated by
/// blank lines; each starts with a `worktree <path>` line.
pub fn parse_worktree_porcelain(out: &str) -> Vec<Worktree> {
    let mut result = Vec::new();
    let mut current: Option<Worktree> = None;
    for line in out.lines() {
        if let Some(path) = line.strip_prefix("worktree ") {
            if let Some(wt) = current.take() {
                result.push(wt);
            }
            current = Some(Worktree {
                path: PathBuf::from(path),
                branch: None,
                head: None,
                is_bare: false,
                is_locked: false,
                is_prunable: false,
            });
        } else if let Some(wt) = current.as_mut() {
            if let Some(branch) = line.strip_prefix("branch ") {
                wt.branch = Some(
                    branch
                        .strip_prefix("refs/heads/")
                        .unwrap_or(branch)
                        .to_string(),
                );
            } else if let Some(head) = line.strip_prefix("HEAD ") {
                wt.head = Some(head.to_string());
            } else if line == "bare" {
                wt.is_bare = true;
            } else if line == "locked" || line.starts_with("locked ") {
                wt.is_locked = true;
            } else if line == "prunable" || line.starts_with("prunable ") {
                wt.is_prunable = true;
            }
        }
    }
    if let Some(wt) = current {
        result.push(wt);
    }
    result
}

/// Lists local branch names, most recently committed first.
pub fn local_branches(dir: &Path) -> Result<Vec<String>> {
    let out = run(
        dir,
        &[
            "for-each-ref",
            "--sort=-committerdate",
            "--format=%(refname:short)",
            "refs/heads",
        ],
    )?;
    Ok(out
        .lines()
        .filter(|l| !l.is_empty())
        .map(str::to_string)
        .collect())
}

/// Lists remote-tracking branches as `(short_name, remote_ref)` pairs, e.g.
/// `("feature", "origin/feature")`, most recently committed first. Skips each
/// remote's symbolic `HEAD` pointer (`origin/HEAD`), which is not a real branch.
pub fn remote_branches(dir: &Path) -> Result<Vec<(String, String)>> {
    let out = run(
        dir,
        &[
            "for-each-ref",
            "--sort=-committerdate",
            "--format=%(refname:short)",
            "refs/remotes",
        ],
    )?;
    Ok(out
        .lines()
        .filter(|l| !l.is_empty() && !l.ends_with("/HEAD"))
        .filter_map(|full| {
            remote_short_name(full).map(|branch| (branch.to_string(), full.to_string()))
        })
        .collect())
}

/// Strips the `<remote>/` prefix off a `refname:short` value from
/// `refs/remotes` (e.g. `origin/feature` -> `feature`), splitting on the
/// first slash so a branch name that itself contains slashes stays intact.
/// Returns `None` for a bare remote name with no branch component.
pub fn remote_short_name(full: &str) -> Option<&str> {
    full.split_once('/').map(|(_, branch)| branch)
}

/// True if `branch` exists as a local branch.
pub fn branch_exists(dir: &Path, branch: &str) -> bool {
    run(
        dir,
        &[
            "show-ref",
            "--verify",
            "--quiet",
            &format!("refs/heads/{branch}"),
        ],
    )
    .is_ok()
}

/// Adds a worktree at `path` for `branch`. When `create_from` is Some, a new
/// branch is created starting at that ref; otherwise the existing branch is
/// checked out.
pub fn worktree_add(
    dir: &Path,
    path: &Path,
    branch: &str,
    create_from: Option<&str>,
) -> Result<()> {
    let path_str = path.to_string_lossy();
    match create_from {
        Some(base) => run(dir, &["worktree", "add", "-b", branch, &path_str, base])?,
        None => run(dir, &["worktree", "add", &path_str, branch])?,
    };
    Ok(())
}

/// Switches the worktree at `dir` to `branch` (an existing local branch).
/// Lets git's own error surface for a dirty tree that would conflict or a
/// branch already checked out in another worktree.
pub fn switch(dir: &Path, branch: &str) -> Result<()> {
    run(dir, &["switch", branch])?;
    Ok(())
}

/// Creates local branch `branch` tracking `remote_ref` (e.g. `origin/feature`)
/// and checks it out in the worktree at `dir`. Used to switch onto a branch that
/// so far only exists on a remote.
pub fn switch_track(dir: &Path, branch: &str, remote_ref: &str) -> Result<()> {
    run(dir, &["switch", "-c", branch, "--track", remote_ref])?;
    Ok(())
}

/// Creates a new local branch `branch` from the worktree's current HEAD and
/// checks it out (`git switch -c`). Git refuses if the branch already exists.
pub fn switch_create(dir: &Path, branch: &str) -> Result<()> {
    run(dir, &["switch", "-c", branch])?;
    Ok(())
}

/// Removes the worktree at `path`. `force` discards uncommitted changes.
pub fn worktree_remove(dir: &Path, path: &Path, force: bool) -> Result<()> {
    let path_str = path.to_string_lossy();
    let mut args = vec!["worktree", "remove"];
    if force {
        args.push("--force");
    }
    args.push(&path_str);
    run(dir, &args)?;
    Ok(())
}

/// Moves the worktree at `from` to `to` (`git worktree move`), relocating its
/// directory and updating git's admin record. Git refuses if `to` already
/// exists or the worktree has submodules/locks.
pub fn worktree_move(dir: &Path, from: &Path, to: &Path) -> Result<()> {
    let from_str = from.to_string_lossy();
    let to_str = to.to_string_lossy();
    run(dir, &["worktree", "move", &from_str, &to_str])?;
    Ok(())
}

/// Deletes local branch `branch` (`-D`, i.e. even if unmerged).
pub fn branch_delete(dir: &Path, branch: &str) -> Result<()> {
    run(dir, &["branch", "-D", branch])?;
    Ok(())
}

/// Unlocks the worktree at `path`. A locked worktree is refused by both
/// `worktree remove --force` (single force) and `worktree prune`, so unlocking
/// first lets those reclaim it. Returns git's error when it is not locked;
/// callers use this best-effort.
pub fn worktree_unlock(dir: &Path, path: &Path) -> Result<()> {
    let path_str = path.to_string_lossy();
    run(dir, &["worktree", "unlock", &path_str])?;
    Ok(())
}

/// Prunes worktree admin entries whose directories are gone, so a path can be
/// reused after its directory was removed by hand or via `worktree_remove`.
pub fn worktree_prune(dir: &Path) -> Result<()> {
    run(dir, &["worktree", "prune"])?;
    Ok(())
}

/// Counts commits reachable from `branch` but not from `base`
/// (`git rev-list --count base..branch`). Zero when `branch` has no unique
/// work, e.g. when it equals or is fully merged into `base`.
pub fn commits_ahead_of(dir: &Path, base: &str, branch: &str) -> Result<u32> {
    let range = format!("{base}..{branch}");
    let out = run(dir, &["rev-list", "--count", &range])?;
    Ok(out.trim().parse().unwrap_or(0))
}

/// Full hashes of the commits reachable from `branch` but not from `base`
/// (`git rev-list base..branch`), i.e. the branch's own work. The set form
/// (like [`first_parent_commits`]) is what lets a log row be tested one at a
/// time, where [`commits_ahead_of`] only answers how many there are.
pub fn commits_ahead_hashes(dir: &Path, base: &str, branch: &str) -> Result<HashSet<String>> {
    let range = format!("{base}..{branch}");
    let out = run(dir, &["rev-list", &range])?;
    Ok(out
        .lines()
        .map(|l| l.trim().to_string())
        .filter(|l| !l.is_empty())
        .collect())
}

/// True when `ancestor` is reachable from `descendant`, i.e. it sits back along
/// the same history rather than on a divergent line. Used to refuse a reset
/// that would move a branch sideways onto unrelated commits.
pub fn is_ancestor(dir: &Path, ancestor: &str, descendant: &str) -> Result<bool> {
    run_predicate(dir, &["merge-base", "--is-ancestor", ancestor, descendant])
}

/// Best common ancestor of `a` and `b` (`git merge-base`). Used when a named
/// tip base is unavailable so we can still detect unique commits on a branch.
pub fn merge_base(dir: &Path, a: &str, b: &str) -> Result<String> {
    Ok(run(dir, &["merge-base", a, b])?.trim().to_string())
}

/// True when `reference` resolves to a commit (branch, tag, remote-tracking
/// ref, or SHA). Used to degrade gracefully when a creation base was deleted.
pub fn ref_exists(dir: &Path, reference: &str) -> bool {
    run_predicate(
        dir,
        &[
            "rev-parse",
            "--verify",
            "--quiet",
            &format!("{reference}^{{commit}}"),
        ],
    )
    .unwrap_or(false)
}

/// The branch name HEAD points at in `dir`, or `None` when detached.
pub fn head_branch(dir: &Path) -> Result<Option<String>> {
    let name = run(dir, &["rev-parse", "--abbrev-ref", "HEAD"])?;
    let name = name.trim();
    if name.is_empty() || name == "HEAD" {
        Ok(None)
    } else {
        Ok(Some(name.to_string()))
    }
}

/// The commits on `reference`'s first-parent trunk (`git rev-list
/// --first-parent`), as a set of full hashes. A branch merged into `reference`
/// through a merge commit lands on a *second*-parent side line and so is absent
/// from this set, which is how a genuinely merged branch is told apart from one
/// that is merely an older ancestor sitting on the mainline itself.
pub fn first_parent_commits(dir: &Path, reference: &str) -> Result<HashSet<String>> {
    let out = run(dir, &["rev-list", "--first-parent", reference])?;
    Ok(out
        .lines()
        .map(|l| l.trim().to_string())
        .filter(|l| !l.is_empty())
        .collect())
}

/// The full commit hash that `reference` points at (`git rev-parse`).
pub fn rev_parse(dir: &Path, reference: &str) -> Result<String> {
    Ok(run(dir, &["rev-parse", reference])?.trim().to_string())
}

/// Changed files in the worktree at `dir` (staged, unstaged, and untracked).
/// `--untracked-files=all` expands new directories into their individual files
/// so each one is listed (and viewable) instead of a single collapsed `dir/`.
pub fn status(dir: &Path) -> Result<Vec<StatusEntry>> {
    let out = run(dir, &["status", "--porcelain", "--untracked-files=all"])?;
    Ok(parse_status_porcelain(&out))
}

/// Parses `git status --porcelain` output.
pub fn parse_status_porcelain(out: &str) -> Vec<StatusEntry> {
    out.lines()
        .filter(|l| l.len() > 3)
        .map(|l| {
            let code = l[..2].to_string();
            let path = porcelain_path(&code, &l[3..]);
            StatusEntry { code, path }
        })
        .collect()
}

/// The path a porcelain line should be addressed by. Rename/copy lines are
/// `old -> new` (or `"old" -> "new"` when git quotes unusual names); later
/// `git add --` calls need the target path, not the whole arrow string.
fn porcelain_path(code: &str, rest: &str) -> String {
    let raw = match code.chars().next() {
        Some('R' | 'C') => rest.split_once(" -> ").map(|(_, t)| t).unwrap_or(rest),
        _ => rest,
    };
    unquote_porcelain_path(raw)
}

/// Strips git's C-style quotes from a porcelain path (`"a b.rs"` → `a b.rs`).
fn unquote_porcelain_path(s: &str) -> String {
    if s.len() >= 2 && s.starts_with('"') && s.ends_with('"') {
        unescape_c_quoted(&s[1..s.len() - 1])
    } else {
        s.to_string()
    }
}

/// Interprets the escapes git uses inside a quoted porcelain path.
fn unescape_c_quoted(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut chars = s.chars();
    while let Some(c) = chars.next() {
        if c != '\\' {
            out.push(c);
            continue;
        }
        match chars.next() {
            Some('n') => out.push('\n'),
            Some('t') => out.push('\t'),
            Some('r') => out.push('\r'),
            Some('\\') => out.push('\\'),
            Some('"') => out.push('"'),
            Some(other) => {
                out.push('\\');
                out.push(other);
            }
            None => out.push('\\'),
        }
    }
    out
}

/// A working-tree folder that looks like it was renamed: every file under
/// `from` is a deletion, matching files under `to` are additions, and `from`
/// is gone from disk.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FolderRename {
    pub from: String,
    pub to: String,
    /// Deleted paths under `from` plus added paths under `to`.
    pub paths: Vec<String>,
}

/// Folder-rename counterparts that are not in `selected`, plus the folder
/// pairs they belong to, so a caller can ask whether to include them.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FolderRenameOffer {
    pub pairs: Vec<(String, String)>,
    pub extra_paths: Vec<String>,
}

/// Detects folder renames among `entries` whose other side is missing from
/// `selected`. `None` when the selection already covers each matching pair
/// (or nothing looks like a folder rename).
pub fn folder_rename_offer(dir: &Path, selected: &[String]) -> Result<Option<FolderRenameOffer>> {
    let entries = status(dir)?;
    let renames = detect_folder_renames(dir, &entries);
    let extra_paths = missing_rename_paths(&renames, selected);
    if extra_paths.is_empty() {
        return Ok(None);
    }
    let selected: HashSet<&str> = selected.iter().map(String::as_str).collect();
    let extra: HashSet<&str> = extra_paths.iter().map(String::as_str).collect();
    let pairs = renames
        .into_iter()
        .filter(|r| {
            r.paths
                .iter()
                .any(|p| selected.contains(p.as_str()) || extra.contains(p.as_str()))
        })
        .map(|r| (r.from, r.to))
        .collect();
    Ok(Some(FolderRenameOffer { pairs, extra_paths }))
}

/// Groups deleted vs added files by parent folder and pairs folders that
/// share most of their filenames, but only when the old folder is gone from
/// disk (so a coincidental `docs/README.md` delete plus `src/README.md` add
/// does not count).
pub fn detect_folder_renames(dir: &Path, entries: &[StatusEntry]) -> Vec<FolderRename> {
    let mut from_groups: HashMap<&str, Vec<&str>> = HashMap::new();
    let mut to_groups: HashMap<&str, Vec<&str>> = HashMap::new();
    for e in entries {
        let parent = parent_dir(&e.path);
        if parent.is_empty() {
            continue;
        }
        if is_folder_rename_deletion(&e.code) {
            from_groups.entry(parent).or_default().push(&e.path);
        } else if is_folder_rename_addition(&e.code) {
            to_groups.entry(parent).or_default().push(&e.path);
        }
    }

    let mut candidates = Vec::new();
    for (&from, from_files) in &from_groups {
        if dir.join(from).exists() {
            continue;
        }
        let from_names: HashSet<&str> = from_files.iter().copied().map(basename).collect();
        for (&to, to_files) in &to_groups {
            if to == from {
                continue;
            }
            let to_names: HashSet<&str> = to_files.iter().copied().map(basename).collect();
            let overlap = from_names.intersection(&to_names).count();
            if overlap == 0 {
                continue;
            }
            let smaller = from_names.len().min(to_names.len());
            if overlap * 2 < smaller {
                continue;
            }
            candidates.push((overlap, from, to, from_files, to_files));
        }
    }
    candidates.sort_by(|a, b| b.0.cmp(&a.0).then_with(|| b.1.len().cmp(&a.1.len())));

    let mut used_from = HashSet::new();
    let mut used_to = HashSet::new();
    let mut out = Vec::new();
    for (_, from, to, from_files, to_files) in candidates {
        if used_from.contains(from) || used_to.contains(to) {
            continue;
        }
        used_from.insert(from);
        used_to.insert(to);
        let mut paths: Vec<String> = from_files.iter().map(|p| (*p).to_string()).collect();
        paths.extend(to_files.iter().map(|p| (*p).to_string()));
        out.push(FolderRename {
            from: from.to_string(),
            to: to.to_string(),
            paths,
        });
    }
    out
}

/// Paths in `renames` that intersect `selected` but were left out of it.
pub fn missing_rename_paths(renames: &[FolderRename], selected: &[String]) -> Vec<String> {
    let selected: HashSet<&str> = selected.iter().map(String::as_str).collect();
    let mut extra = Vec::new();
    for r in renames {
        if !r.paths.iter().any(|p| selected.contains(p.as_str())) {
            continue;
        }
        for p in &r.paths {
            if !selected.contains(p.as_str()) {
                extra.push(p.clone());
            }
        }
    }
    extra.sort();
    extra.dedup();
    extra
}

/// Parent directory of a git path (`src/foo.rs` → `src`). Empty at the root.
fn parent_dir(path: &str) -> &str {
    path.rsplit_once('/').map(|(p, _)| p).unwrap_or("")
}

/// Final path component of a git path (`src/foo.rs` → `foo.rs`).
fn basename(path: &str) -> &str {
    path.rsplit_once('/').map(|(_, n)| n).unwrap_or(path)
}

/// Porcelain codes that are a deletion of a tracked file, not a rename or
/// an unmerged conflict.
fn is_folder_rename_deletion(code: &str) -> bool {
    !is_conflict_code(code) && !matches!(code.chars().next(), Some('R' | 'C')) && code.contains('D')
}

/// Porcelain codes that are a new path (untracked or added to the index).
fn is_folder_rename_addition(code: &str) -> bool {
    code.starts_with('?') || code.starts_with('A') || code == " A"
}

/// Ahead/behind counts vs upstream; `None` when the branch has no upstream.
pub fn ahead_behind(dir: &Path) -> Result<Option<AheadBehind>> {
    branch_ahead_behind(dir, "HEAD")
}

/// Ahead/behind counts of local branch `branch` vs its upstream, without
/// requiring it to be checked out anywhere; `dir` just needs to be inside the
/// repo. `None` when the branch has no upstream configured.
pub fn branch_ahead_behind(dir: &Path, branch: &str) -> Result<Option<AheadBehind>> {
    match run(
        dir,
        &[
            "rev-list",
            "--left-right",
            "--count",
            &format!("{branch}@{{upstream}}...{branch}"),
        ],
    ) {
        Ok(out) => {
            let mut parts = out.split_whitespace();
            let behind = parts.next().and_then(|s| s.parse().ok()).unwrap_or(0);
            let ahead = parts.next().and_then(|s| s.parse().ok()).unwrap_or(0);
            Ok(Some(AheadBehind { ahead, behind }))
        }
        // No upstream configured is expected for fresh branches, not an error.
        Err(GitError::Command { .. }) => Ok(None),
        Err(e) => Err(e),
    }
}

/// Fast-forwards local branch `branch` (not checked out in any worktree) to
/// match its upstream: fetches, then moves the branch ref directly. Only
/// call this when the branch has no commits of its own ahead of upstream, so
/// the move is always a fast-forward.
pub fn fetch_branch_ff(repo_root: &Path, branch: &str) -> Result<()> {
    run(repo_root, &["fetch"])?;
    run(
        repo_root,
        &[
            "update-ref",
            &format!("refs/heads/{branch}"),
            &format!("{branch}@{{upstream}}"),
        ],
    )?;
    Ok(())
}

/// Unified diff of all uncommitted changes (staged + unstaged) in `dir`.
pub fn diff(dir: &Path) -> Result<String> {
    run(dir, &["diff", "HEAD"])
}

/// Lines added and removed by a worktree's uncommitted changes.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, serde::Serialize)]
pub struct LineStats {
    pub added: usize,
    pub deleted: usize,
}

/// Line counts for the uncommitted changes in `dir`: tracked files via
/// `git diff --numstat HEAD` (staged + unstaged), plus every untracked file in
/// `status` counted whole, since `diff HEAD` cannot see files git does not know
/// about. Binary files (which numstat reports as `-`) count as zero lines.
pub fn line_stats(dir: &Path, status: &[StatusEntry]) -> Result<LineStats> {
    // An unborn HEAD (fresh `git init`, nothing committed) has no tree to diff
    // against; index-vs-empty-tree plus worktree-vs-index covers the same
    // changes there.
    let numstat = match run(dir, &["diff", "--numstat", "HEAD"]) {
        Ok(out) => out,
        Err(_) => {
            let cached = run(dir, &["diff", "--numstat", "--cached"])?;
            let unstaged = run(dir, &["diff", "--numstat"])?;
            format!("{cached}\n{unstaged}")
        }
    };
    let mut stats = parse_numstat(&numstat);
    for entry in status.iter().filter(|e| e.code == "??") {
        stats.added += count_file_lines(&dir.join(&entry.path));
    }
    Ok(stats)
}

/// Sums `git diff --numstat` output (`added<TAB>deleted<TAB>path` per line).
/// Binary files show `-` in both columns and are skipped.
pub fn parse_numstat(out: &str) -> LineStats {
    let mut stats = LineStats::default();
    for line in out.lines() {
        let mut cols = line.split('\t');
        let (Some(a), Some(d)) = (cols.next(), cols.next()) else {
            continue;
        };
        stats.added += a.parse::<usize>().unwrap_or(0);
        stats.deleted += d.parse::<usize>().unwrap_or(0);
    }
    stats
}

/// Number of lines in an untracked file, counted the way numstat would count
/// a newly added file: one per newline, plus one for an unterminated last
/// line. Files git would call binary (a NUL in the first 8 KiB) count as zero,
/// and an unreadable file (deleted between status and here) counts as zero
/// rather than failing the whole listing.
fn count_file_lines(path: &Path) -> usize {
    use std::io::Read;
    let Ok(mut file) = std::fs::File::open(path) else {
        return 0;
    };
    let mut buf = [0u8; 8192];
    let mut lines = 0;
    let mut last = b'\n';
    let mut first_chunk = true;
    loop {
        let n = match file.read(&mut buf) {
            Ok(0) => break,
            Ok(n) => n,
            Err(_) => return 0,
        };
        if first_chunk && buf[..n].contains(&0) {
            return 0;
        }
        first_chunk = false;
        lines += buf[..n].iter().filter(|b| **b == b'\n').count();
        last = buf[n - 1];
    }
    if last != b'\n' {
        lines += 1;
    }
    lines
}

/// Unified diff of a single `path`. Untracked files are diffed against
/// `/dev/null` so their whole contents show as additions.
pub fn diff_file(dir: &Path, path: &str, untracked: bool) -> Result<String> {
    if untracked {
        // `--no-index` exits non-zero when the files differ, which is the
        // normal case here, so read stdout directly instead of via `run`.
        let output = git_command()
            .args(["diff", "--no-index", "--", "/dev/null", path])
            .current_dir(dir)
            .output()?;
        Ok(String::from_utf8_lossy(&output.stdout)
            .trim_end()
            .to_string())
    } else {
        run(dir, &["diff", "HEAD", "--", path])
    }
}

/// Files changed by commit `hash`, as porcelain-style `StatusEntry`s (a
/// two-letter code plus the path). The single-letter status from
/// `diff-tree` (A/M/D/R/…) is padded to two characters so it renders and
/// colours the same way as working-tree status codes.
pub fn commit_files(dir: &Path, hash: &str) -> Result<Vec<StatusEntry>> {
    // `-r` recurses into subtrees, `-m` shows a merge commit's changes against
    // its first parent, `--no-commit-id`/`--format=` suppress the header so only
    // the "STATUS\tpath" lines remain.
    let out = run(
        dir,
        &[
            "show",
            "--no-color",
            "--name-status",
            "--first-parent",
            "-m",
            "--format=",
            hash,
        ],
    )?;
    Ok(parse_name_status(&out))
}

/// Unified diff of a single `path` as changed by commit `hash` (against its
/// first parent, or the empty tree for a root commit).
pub fn commit_file_diff(dir: &Path, hash: &str, path: &str) -> Result<String> {
    run(
        dir,
        &[
            "show",
            "--no-color",
            "--first-parent",
            "-m",
            "--format=",
            hash,
            "--",
            path,
        ],
    )
}

/// Discards changes to `path`, restoring it to HEAD. Untracked files are
/// removed outright since they have no HEAD version to restore.
pub fn revert_file(dir: &Path, path: &str, untracked: bool) -> Result<()> {
    if untracked {
        run(dir, &["clean", "-fd", "--", path])?;
    } else {
        run(
            dir,
            &[
                "restore",
                "--source=HEAD",
                "--staged",
                "--worktree",
                "--",
                path,
            ],
        )?;
    }
    Ok(())
}

/// Deletes `path` from the worktree entirely. Untracked files are removed with
/// `git clean`; tracked files are removed with `git rm -f`, which deletes them
/// from disk and stages the removal.
pub fn delete_file(dir: &Path, path: &str, untracked: bool) -> Result<()> {
    if untracked {
        run(dir, &["clean", "-fd", "--", path])?;
    } else {
        run(dir, &["rm", "-f", "--", path])?;
    }
    Ok(())
}

/// One entry from `git stash list`.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
pub struct StashEntry {
    pub index: u32,
    /// Full reflog subject, e.g. "WIP on main: 1a2b3c4 fix parser".
    pub message: String,
    /// Branch the stash was taken on.
    pub branch: String,
}

/// One local branch with the metadata shown in `wtm branch list`.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
pub struct BranchDetail {
    pub name: String,
    pub upstream: Option<String>,
    pub ahead: u32,
    pub behind: u32,
    /// Subject line of the branch's tip commit.
    pub subject: String,
    /// Relative commit date, e.g. "2 days ago".
    pub date: String,
}

/// One commit from `git log`.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
pub struct LogEntry {
    pub hash: String,
    pub subject: String,
    pub author: String,
    /// Relative author date, e.g. "3 hours ago".
    pub date: String,
    /// Refs pointing at this commit, e.g. `["HEAD -> main", "origin/main"]`.
    /// Empty for the vast majority of commits.
    pub refs: Vec<String>,
}

/// One line of `git log --graph` output: the ASCII graph drawn to the left,
/// plus the commit on that line. `entry` is `None` for the connector-only lines
/// git emits between commits (`|\`, `|/`, …), which carry art but no commit.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GraphLine {
    /// The graph art prefix, e.g. `"* "` or `"|\\  "`.
    pub graph: String,
    pub entry: Option<LogEntry>,
}

/// Stages every change in `dir` (`git add -A`).
pub fn stage_all(dir: &Path) -> Result<()> {
    run(dir, &["add", "-A"])?;
    Ok(())
}

/// Stages only `paths` (`git add -- <paths>`).
pub fn stage_paths(dir: &Path, paths: &[String]) -> Result<()> {
    let mut args = vec!["add", "--"];
    args.extend(paths.iter().map(String::as_str));
    run(dir, &args)?;
    Ok(())
}

/// True when `path` already has staged changes and the working tree matches
/// the index. `git add` is a no-op or a hard failure in that state: a staged
/// deletion is gone from both the index and the disk, and a `git rm --cached`
/// leftover that is now gitignored cannot be added back without `-f`.
fn path_fully_staged(dir: &Path, path: &str) -> Result<bool> {
    let staged = !run_predicate(dir, &["diff", "--cached", "--quiet", "--", path])?;
    if !staged {
        return Ok(false);
    }
    let unstaged = !run_predicate(dir, &["diff", "--quiet", "--", path])?;
    Ok(!unstaged)
}

/// Stages `paths` for a commit. Paths that are already fully staged are left
/// alone so a selected deletion can be committed after the file was ignored
/// or removed with `git rm`. Everything else still goes through `git add`.
pub fn stage_paths_for_commit(dir: &Path, paths: &[String]) -> Result<()> {
    let mut needs_add = Vec::new();
    for path in paths {
        if !path_fully_staged(dir, path)? {
            needs_add.push(path.clone());
        }
    }
    if !needs_add.is_empty() {
        stage_paths(dir, &needs_add)?;
    }
    Ok(())
}

/// True when the index holds staged changes ready to commit.
pub fn has_staged_changes(dir: &Path) -> Result<bool> {
    // `diff --cached --quiet` exits non-zero precisely when something is staged.
    Ok(!run_predicate(dir, &["diff", "--cached", "--quiet"])?)
}

/// Commits the staged changes with `message` as the subject and an optional
/// `body`. The body goes in its own `-m`, which is what makes git insert the
/// blank line between subject and body.
pub fn commit(dir: &Path, message: &str, body: Option<&str>) -> Result<()> {
    let mut args = vec!["commit", "-m", message];
    if let Some(body) = body {
        args.extend_from_slice(&["-m", body]);
    }
    run(dir, &args)?;
    Ok(())
}

/// Abbreviated hash of HEAD.
pub fn short_hash(dir: &Path) -> Result<String> {
    run(dir, &["rev-parse", "--short", "HEAD"])
}

/// Subject line of the HEAD commit.
pub fn head_subject(dir: &Path) -> Result<String> {
    run(dir, &["log", "-1", "--format=%s"])
}

/// Number of files touched by the HEAD commit. `--root` makes this work for
/// the very first commit, which has no parent to diff against.
pub fn head_files_changed(dir: &Path) -> Result<usize> {
    let out = run(
        dir,
        &[
            "diff-tree",
            "--no-commit-id",
            "--name-only",
            "-r",
            "--root",
            "HEAD",
        ],
    )?;
    Ok(out.lines().filter(|l| !l.is_empty()).count())
}

/// Stashes changes including untracked files (`git stash push -u`).
pub fn stash_push(dir: &Path, message: Option<&str>) -> Result<String> {
    let mut args = vec!["stash", "push", "-u"];
    if let Some(m) = message {
        args.push("-m");
        args.push(m);
    }
    run(dir, &args)
}

/// Stashes only `paths` (including any untracked ones), leaving the rest of
/// the working tree in place.
pub fn stash_push_paths(dir: &Path, paths: &[String], message: Option<&str>) -> Result<String> {
    let mut args = vec!["stash", "push", "--include-untracked"];
    if let Some(m) = message {
        args.push("-m");
        args.push(m);
    }
    args.push("--");
    args.extend(paths.iter().map(String::as_str));
    run(dir, &args)
}

/// Lists stash entries, newest first.
pub fn stash_list(dir: &Path) -> Result<Vec<StashEntry>> {
    // 0x1f (unit separator) keeps the selector and subject apart safely.
    let out = run(dir, &["stash", "list", "--format=%gd\u{1f}%gs"])?;
    Ok(parse_stash_list(&out))
}

/// Runs `git stash <verb>` on an optional specific entry index.
fn stash_op(dir: &Path, verb: &str, index: Option<u32>) -> Result<String> {
    let selector = index.map(|i| format!("stash@{{{i}}}"));
    let mut args = vec!["stash", verb];
    if let Some(s) = selector.as_deref() {
        args.push(s);
    }
    run(dir, &args)
}

/// Outcome of a `git stash pop`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum StashPopStatus {
    /// The stash applied cleanly and was dropped; carries git's output.
    Applied(String),
    /// Applying the stash produced conflicts. The stash was NOT dropped and the
    /// listed files are left with conflict markers to resolve.
    Conflicted(Vec<String>),
}

/// Applies and (on success) drops a stash entry (`git stash pop`). A conflicting
/// pop writes conflict markers, exits non-zero, and deliberately keeps the stash
/// entry; that case is reported as [`StashPopStatus::Conflicted`] rather than an
/// error so a resolver can take over. Any other failure is surfaced as an error.
pub fn stash_pop(dir: &Path, index: Option<u32>) -> Result<StashPopStatus> {
    match stash_op(dir, "pop", index) {
        Ok(out) => Ok(StashPopStatus::Applied(out)),
        Err(e) => {
            // A conflict leaves unmerged index entries behind (and keeps the
            // stash); anything else is a real failure.
            let files = conflicted_files(dir).unwrap_or_default();
            if !files.is_empty() {
                Ok(StashPopStatus::Conflicted(files))
            } else {
                Err(e)
            }
        }
    }
}

/// Applies a stash entry without dropping it (`git stash apply`).
pub fn stash_apply(dir: &Path, index: Option<u32>) -> Result<String> {
    stash_op(dir, "apply", index)
}

/// Drops a stash entry (`git stash drop`).
pub fn stash_drop(dir: &Path, index: Option<u32>) -> Result<String> {
    stash_op(dir, "drop", index)
}

/// Files changed by stash entry `index`, as porcelain-style `StatusEntry`s.
/// Includes untracked files that were stashed with `-u`/`--include-untracked`.
pub fn stash_files(dir: &Path, index: u32) -> Result<Vec<StatusEntry>> {
    let selector = format!("stash@{{{index}}}");
    let out = run(
        dir,
        &[
            "stash",
            "show",
            "--name-status",
            "--include-untracked",
            &selector,
        ],
    )?;
    Ok(parse_name_status(&out))
}

/// Unified diff of a single `path` as changed by stash entry `index`.
/// Tracked changes come from the stash WIP commit vs its first parent; files
/// that only exist as untracked content fall out of the stash's third parent.
pub fn stash_file_diff(dir: &Path, index: u32, path: &str) -> Result<String> {
    let selector = format!("stash@{{{index}}}");
    let parent = format!("{selector}^1");
    let tracked = run(dir, &["diff", &parent, &selector, "--", path])?;
    if !tracked.trim().is_empty() {
        return Ok(tracked);
    }
    // Untracked-only: the third parent holds the untracked tree when the stash
    // was created with `-u`. Missing ^3 (or a missing path) means nothing to show.
    let blob = format!("{selector}^3:{path}");
    match run(dir, &["show", &blob]) {
        Ok(content) => Ok(synthetic_added_diff(path, &content)),
        Err(_) => Ok(String::new()),
    }
}

/// Parses `git … --name-status` lines into `StatusEntry`s. Shared by commit and
/// stash browsers so both surfaces colour and label files the same way.
fn parse_name_status(out: &str) -> Vec<StatusEntry> {
    let mut seen = std::collections::HashSet::new();
    let mut files = Vec::new();
    for line in out.lines().filter(|l| !l.trim().is_empty()) {
        let mut parts = line.split('\t');
        let Some(status) = parts.next() else { continue };
        let Some(path) = parts.next_back() else {
            continue;
        };
        let code = status.chars().next().unwrap_or(' ');
        if seen.insert(path.to_string()) {
            files.push(StatusEntry {
                code: format!("{code} "),
                path: path.to_string(),
            });
        }
    }
    files
}

/// Builds a unified-diff addition for an untracked stash blob so the diff
/// viewer can render it like any other new file.
fn synthetic_added_diff(path: &str, content: &str) -> String {
    let line_count = content.lines().count();
    let mut out = format!(
        "diff --git a/{path} b/{path}\nnew file mode 100644\n--- /dev/null\n+++ b/{path}\n@@ -0,0 +1,{line_count} @@\n"
    );
    if line_count == 0 {
        // Empty untracked file: still emit a hunk so the panel isn't blank.
        out = format!(
            "diff --git a/{path} b/{path}\nnew file mode 100644\n--- /dev/null\n+++ b/{path}\n@@ -0,0 +1 @@\n+\n"
        );
        return out;
    }
    for line in content.lines() {
        out.push('+');
        out.push_str(line);
        out.push('\n');
    }
    out
}

/// True when HEAD has an upstream tracking branch configured.
pub fn has_upstream(dir: &Path) -> bool {
    run_predicate(
        dir,
        &[
            "rev-parse",
            "--abbrev-ref",
            "--symbolic-full-name",
            "@{upstream}",
        ],
    )
    .unwrap_or(false)
}

/// The remote and remote-side branch `branch` tracks, e.g. `("origin",
/// "main")` for a branch tracking `origin/main`. `None` when `branch` has no
/// upstream configured.
///
/// Read from `branch.<name>.remote`/`.merge` rather than `@{upstream}` so it
/// works for any branch, not just the one HEAD is on.
pub fn branch_upstream(dir: &Path, branch: &str) -> Result<Option<(String, String)>> {
    let remote_key = format!("branch.{branch}.remote");
    let merge_key = format!("branch.{branch}.merge");
    let (Ok(remote), Ok(merge)) = (
        run(dir, &["config", "--get", &remote_key]),
        run(dir, &["config", "--get", &merge_key]),
    ) else {
        return Ok(None);
    };
    let remote = remote.trim();
    // `merge` is a full ref (refs/heads/main); the fetch refspec wants the
    // branch name.
    let merge = merge
        .trim()
        .strip_prefix("refs/heads/")
        .unwrap_or(merge.trim());
    if remote.is_empty() || merge.is_empty() {
        return Ok(None);
    }
    Ok(Some((remote.to_string(), merge.to_string())))
}

/// Points `branch` at the remote-tracking ref `upstream` (e.g. `origin/main`),
/// without checking `branch` out. git verifies `upstream` exists and fails with
/// its own message when it doesn't.
pub fn set_upstream(dir: &Path, branch: &str, upstream: &str) -> Result<()> {
    run(
        dir,
        &["branch", &format!("--set-upstream-to={upstream}"), branch],
    )?;
    Ok(())
}

/// Removes `branch`'s upstream tracking, leaving the branch itself alone. git
/// fails when the branch has no upstream to begin with, so callers check first.
pub fn unset_upstream(dir: &Path, branch: &str) -> Result<()> {
    run(dir, &["branch", "--unset-upstream", branch])?;
    Ok(())
}

/// Every remote-tracking ref (`origin/main`, …), newest commit first. These are
/// the candidates a branch can track.
///
/// `refs/remotes/origin/HEAD` shortens to a bare `origin`, which is a remote
/// rather than a branch and cannot be tracked, so entries with no `<remote>/`
/// prefix are dropped along with any explicit `…/HEAD`.
pub fn remote_tracking_refs(dir: &Path) -> Result<Vec<String>> {
    let out = run(
        dir,
        &[
            "for-each-ref",
            "--sort=-committerdate",
            "--format=%(refname:short)",
            "refs/remotes",
        ],
    )?;
    Ok(out
        .lines()
        .map(str::trim)
        .filter(|l| !l.ends_with("/HEAD") && remote_short_name(l).is_some())
        .map(str::to_string)
        .collect())
}

/// Fast-forwards the local `branch` to `remote`'s `src` branch without checking
/// it out, by fetching straight into the local ref. git refuses the update when
/// it would not be a fast-forward, which is exactly the guarantee we want, and
/// also refuses when `branch` is checked out anywhere (callers pull there
/// instead).
pub fn fetch_into_branch(dir: &Path, remote: &str, src: &str, branch: &str) -> Result<String> {
    let refspec = format!("{src}:{branch}");
    run(dir, &["fetch", remote, &refspec])
}

/// True when a git error message means a fast-forward-only update was refused
/// because the branch has diverged from its upstream. Matches both `git pull
/// --ff-only` ("Not possible to fast-forward") and the fetch refspec rejection
/// used by [`fetch_into_branch`] ("non-fast-forward").
pub fn is_non_fast_forward(msg: &str) -> bool {
    msg.contains("Not possible to fast-forward") || msg.contains("non-fast-forward")
}

/// Pulls the current branch. Fast-forward only by default; `rebase` rebases
/// local commits onto the upstream instead.
pub fn pull(dir: &Path, rebase: bool) -> Result<String> {
    let mode = if rebase { "--rebase" } else { "--ff-only" };
    run(dir, &["pull", mode])
}

/// Pushes the current branch to its existing upstream.
pub fn push(dir: &Path, force_with_lease: bool) -> Result<String> {
    let mut args = vec!["push"];
    if force_with_lease {
        args.push("--force-with-lease");
    }
    run(dir, &args)
}

/// Pushes `branch` to `remote` and records it as the upstream (`push -u`).
pub fn push_set_upstream(
    dir: &Path,
    remote: &str,
    branch: &str,
    force_with_lease: bool,
) -> Result<String> {
    let mut args = vec!["push"];
    if force_with_lease {
        args.push("--force-with-lease");
    }
    args.push("-u");
    args.push(remote);
    args.push(branch);
    run(dir, &args)
}

/// Deletes `branch` on `remote` (`git push <remote> --delete <branch>`). The
/// local branch is untouched; callers that want both delete the local one too.
pub fn push_delete(dir: &Path, remote: &str, branch: &str) -> Result<String> {
    run(dir, &["push", remote, "--delete", branch])
}

/// Deletes the local remote-tracking ref `<remote>/<branch>` without touching
/// the remote. Used to drop a stale ref whose branch is already gone upstream.
pub fn delete_remote_tracking_ref(dir: &Path, remote: &str, branch: &str) -> Result<()> {
    run(dir, &["branch", "-d", "-r", &format!("{remote}/{branch}")])?;
    Ok(())
}

/// Names of the repository's configured remotes.
pub fn remotes(dir: &Path) -> Result<Vec<String>> {
    let out = run(dir, &["remote"])?;
    Ok(out
        .lines()
        .filter(|l| !l.is_empty())
        .map(str::to_string)
        .collect())
}

/// Fetches every remote and prunes deleted remote branches.
pub fn fetch_all_prune(dir: &Path) -> Result<String> {
    run(dir, &["fetch", "--all", "--prune"])
}

/// Creates branch `name` (optionally starting at `from`) without a worktree.
pub fn branch_create(dir: &Path, name: &str, from: Option<&str>) -> Result<()> {
    let mut args = vec!["branch", name];
    if let Some(f) = from {
        args.push(f);
    }
    run(dir, &args)?;
    Ok(())
}

/// Deletes branch `name`; `force` uses `-D` (delete even if unmerged).
pub fn branch_delete_flag(dir: &Path, name: &str, force: bool) -> Result<()> {
    let flag = if force { "-D" } else { "-d" };
    run(dir, &["branch", flag, name])?;
    Ok(())
}

/// True when `err` is git's "not fully merged" refusal from a safe (`-d`)
/// branch delete, as opposed to any other failure. Lets callers offer a force
/// (`-D`) retry only for that specific, recoverable case.
pub fn is_not_merged_error(err: &GitError) -> bool {
    matches!(err, GitError::Command { stderr, .. } if stderr.contains("not fully merged"))
}

/// Best-effort name of the repository's default branch, used when a worktree
/// must be moved off a branch that is about to be deleted. Prefers what
/// `origin/HEAD` points at, then a local `main`, then `master`, then the first
/// local branch. Errors only when the repo has no local branches at all.
pub fn default_branch(dir: &Path) -> Result<String> {
    if let Ok(head) = run(
        dir,
        &[
            "symbolic-ref",
            "--quiet",
            "--short",
            "refs/remotes/origin/HEAD",
        ],
    ) {
        let name = head.strip_prefix("origin/").unwrap_or(&head).to_string();
        if !name.is_empty() {
            return Ok(name);
        }
    }
    if branch_exists(dir, "main") {
        return Ok("main".to_string());
    }
    if branch_exists(dir, "master") {
        return Ok("master".to_string());
    }
    local_branches(dir)?
        .into_iter()
        .next()
        .ok_or_else(|| GitError::Command {
            args: "for-each-ref refs/heads".to_string(),
            stderr: "repository has no local branches".to_string(),
        })
}

/// Renames branch `old` to `new` (`git branch -m`).
pub fn branch_rename(dir: &Path, old: &str, new: &str) -> Result<()> {
    run(dir, &["branch", "-m", old, new])?;
    Ok(())
}

/// Lists refs matching `pattern` (e.g. `refs/heads` or `refs/remotes`) with
/// upstream tracking, tip subject, and date, most recently committed first.
pub fn ref_details(dir: &Path, pattern: &str) -> Result<Vec<BranchDetail>> {
    // Fields are separated by 0x1f so subjects containing spaces stay intact.
    let format = "--format=%(refname:short)\u{1f}%(upstream:short)\u{1f}\
                  %(upstream:track)\u{1f}%(contents:subject)\u{1f}%(committerdate:relative)";
    let out = run(
        dir,
        &["for-each-ref", "--sort=-committerdate", format, pattern],
    )?;
    Ok(parse_branch_details(&out))
}

/// `git log` pretty format for [`parse_log_line`], with `%h` (abbreviated) or
/// `%H` (full) substituted in for the hash.
fn log_format(full_hash: bool) -> &'static str {
    if full_hash {
        "%H\u{1f}%s\u{1f}%an\u{1f}%ad\u{1f}%D"
    } else {
        "%h\u{1f}%s\u{1f}%an\u{1f}%ad\u{1f}%D"
    }
}

/// Recent commits reachable from HEAD in `dir` (newest first).
pub fn log(dir: &Path, count: u32) -> Result<Vec<LogEntry>> {
    let count = count.to_string();
    let format = format!("--format={}", log_format(false));
    let out = run(dir, &["log", "-n", &count, "--date=relative", &format])?;
    Ok(parse_log(&out))
}

/// Recent commits reachable from an arbitrary ref (branch, tag, hash), newest
/// first. Runs in `dir` (typically the repo root) so any local branch can be
/// inspected without checking it out. Full (`%H`) hashes are used so the
/// results can be passed straight to `cherry_pick`.
pub fn log_ref(dir: &Path, refname: &str, count: u32) -> Result<Vec<LogEntry>> {
    let count = count.to_string();
    let format = format!("--format={}", log_format(true));
    let out = run(
        dir,
        &["log", refname, "-n", &count, "--date=relative", &format],
    )?;
    Ok(parse_log(&out))
}

/// The same history as [`log_ref`], but rendered by `git log --graph` so the
/// branch/merge topology comes back drawn. `refname` of `None` graphs HEAD.
///
/// Letting git draw the art (rather than assigning lanes ourselves) keeps the
/// topology exactly right; a NUL byte leads the pretty format so each line
/// splits cleanly into "graph art" and "commit fields".
pub fn log_graph(
    dir: &Path,
    refname: Option<&str>,
    count: u32,
    full_hash: bool,
) -> Result<Vec<GraphLine>> {
    let count = count.to_string();
    let format = format!("--format=%x00{}", log_format(full_hash));
    let mut args = vec!["log", "--graph", "-n", &count, "--date=relative", &format];
    if let Some(refname) = refname {
        args.push(refname);
    }
    let out = run(dir, &args)?;
    Ok(parse_log_graph(&out))
}

/// Outcome of a `git cherry-pick` sequence.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CherryPickStatus {
    /// Every commit applied (committed, or staged under `no_commit`).
    Applied,
    /// A commit conflicted; the cherry-pick is left in progress with the listed
    /// files in conflict, so a resolver can finish it.
    Conflicted(Vec<String>),
}

/// Cherry-picks `commits` onto the branch checked out in `dir`. `commits` must
/// be ordered oldest-first, the order git applies them. When `no_commit` is
/// true (`-n`) the changes land staged in the working tree without a commit, so
/// the caller can review or edit before committing; otherwise each commit is
/// recorded with its original message. A conflict is reported as
/// [`CherryPickStatus::Conflicted`] and deliberately leaves the sequence in
/// progress (conflict markers in the files) so a resolver can take over; use
/// `cherry_pick_abort` or `cherry_pick_continue` to finish. Any other failure
/// is surfaced as an error after cleaning up the half-applied sequence.
pub fn cherry_pick(dir: &Path, commits: &[String], no_commit: bool) -> Result<CherryPickStatus> {
    let mut args: Vec<&str> = vec!["cherry-pick"];
    if no_commit {
        args.push("-n");
    }
    args.extend(commits.iter().map(String::as_str));
    match run(dir, &args) {
        Ok(_) => Ok(CherryPickStatus::Applied),
        Err(e) => {
            // A genuine conflict leaves unmerged index entries behind; report it
            // and leave the sequence in progress for the resolver. Anything else
            // is a real failure, so clean up rather than leaving a mess.
            let files = conflicted_files(dir).unwrap_or_default();
            if !files.is_empty() {
                Ok(CherryPickStatus::Conflicted(files))
            } else {
                let _ = run(dir, &["cherry-pick", "--abort"]);
                Err(e)
            }
        }
    }
}

/// True while a cherry-pick is in progress in `dir` (CHERRY_PICK_HEAD exists).
pub fn is_cherry_picking(dir: &Path) -> bool {
    run_predicate(
        dir,
        &["rev-parse", "--verify", "--quiet", "CHERRY_PICK_HEAD"],
    )
    .unwrap_or(false)
}

/// Continues an in-progress cherry-pick once its conflicts are resolved and
/// staged, recording the commit with git's prepared message. `core.editor=true`
/// suppresses the editor so the message is accepted non-interactively.
pub fn cherry_pick_continue(dir: &Path) -> Result<()> {
    run(
        dir,
        &["-c", "core.editor=true", "cherry-pick", "--continue"],
    )?;
    Ok(())
}

/// Aborts an in-progress cherry-pick, restoring the pre-cherry-pick state.
pub fn cherry_pick_abort(dir: &Path) -> Result<()> {
    run(dir, &["cherry-pick", "--abort"])?;
    Ok(())
}

/// How a `git revert` finished.
pub enum RevertStatus {
    /// The inverse applied cleanly (committed, or staged under `no_commit`).
    Applied,
    /// Undoing the commit conflicted with later work; the revert is left in
    /// progress with the listed files in conflict, for the resolver to finish.
    Conflicted(Vec<String>),
}

/// Reverts `commit` on the branch checked out in `dir`: records a *new* commit
/// that undoes it, leaving history intact. With `no_commit` (`-n`) the inverse
/// lands staged in the working tree instead, so the caller can review, amend,
/// or drop it before committing.
///
/// Mirrors [`cherry_pick`]: a genuine conflict is reported rather than raised
/// and the sequence is left in progress for the resolver, while any other
/// failure cleans up instead of leaving a half-applied revert behind.
/// `core.editor=true` suppresses the message editor.
pub fn revert_commit(dir: &Path, commit: &str, no_commit: bool) -> Result<RevertStatus> {
    let mut args: Vec<&str> = vec!["-c", "core.editor=true", "revert"];
    if no_commit {
        args.push("-n");
    } else {
        args.push("--no-edit");
    }
    args.push(commit);
    match run(dir, &args) {
        Ok(_) => Ok(RevertStatus::Applied),
        Err(e) => {
            let files = conflicted_files(dir).unwrap_or_default();
            if !files.is_empty() {
                Ok(RevertStatus::Conflicted(files))
            } else {
                let _ = run(dir, &["revert", "--abort"]);
                Err(e)
            }
        }
    }
}

/// True while a revert is in progress in `dir` (REVERT_HEAD exists).
pub fn is_reverting(dir: &Path) -> bool {
    run_predicate(dir, &["rev-parse", "--verify", "--quiet", "REVERT_HEAD"]).unwrap_or(false)
}

/// Continues an in-progress revert once its conflicts are resolved and staged.
pub fn revert_continue(dir: &Path) -> Result<()> {
    run(dir, &["-c", "core.editor=true", "revert", "--continue"])?;
    Ok(())
}

/// Aborts an in-progress revert, restoring the pre-revert state.
pub fn revert_abort(dir: &Path) -> Result<()> {
    run(dir, &["revert", "--abort"])?;
    Ok(())
}

/// What `git reset` does with the work that the discarded commits contained.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ResetMode {
    /// `--soft`: the changes stay in the working tree *and* staged, ready to be
    /// recommitted as one commit.
    Soft,
    /// `--mixed`: the changes stay in the working tree, unstaged.
    Mixed,
    /// `--hard`: the changes are thrown away with the commits.
    Hard,
}

impl ResetMode {
    fn flag(self) -> &'static str {
        match self {
            ResetMode::Soft => "--soft",
            ResetMode::Mixed => "--mixed",
            ResetMode::Hard => "--hard",
        }
    }
}

/// Moves the branch checked out in `dir` back to `commit`, dropping every
/// commit after it. Unlike [`revert_commit`] this rewrites history, so a branch
/// already pushed will need a force-push afterwards; `mode` decides whether the
/// dropped commits' changes survive in the working tree.
pub fn reset_to(dir: &Path, commit: &str, mode: ResetMode) -> Result<()> {
    run(dir, &["reset", mode.flag(), commit])?;
    Ok(())
}

/// Discards all tracked changes in the working tree and index, resetting to
/// HEAD. Used to undo a conflicting stash pop's application while leaving the
/// (still-present) stash entry intact.
pub fn reset_hard(dir: &Path) -> Result<()> {
    run(dir, &["reset", "--hard", "HEAD"])?;
    Ok(())
}

/// Discards every uncommitted change in the working tree: tracked
/// modifications reset to HEAD, plus untracked (but not gitignored) files and
/// directories removed via `git clean`.
pub fn discard_all(dir: &Path) -> Result<()> {
    reset_hard(dir)?;
    run(dir, &["clean", "-fd"])?;
    Ok(())
}

/// Outcome of a `git merge` invocation.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum MergeStatus {
    /// The current branch already contained the source; nothing changed.
    AlreadyUpToDate,
    /// The merge completed, either by fast-forward or a new merge commit.
    Merged,
    /// The merge stopped on conflicts; the paths of the conflicted files.
    Conflicted(Vec<String>),
}

/// Merges `source_ref` into the branch checked out in `dir`. `no_ff` forces a
/// merge commit even when a fast-forward would do. On a conflict the merge is
/// deliberately left in progress (MERGE_HEAD present, conflict markers in the
/// files) so a resolver can take over; use `merge_abort` or `merge_continue`
/// to finish. Any other failure (dirty tree, unknown ref) is surfaced as an
/// error.
pub fn merge(dir: &Path, source_ref: &str, no_ff: bool, autostash: bool) -> Result<MergeStatus> {
    let mut args = vec!["merge"];
    if no_ff {
        args.push("--no-ff");
    }
    // Stash local changes before the merge and re-apply them when it ends. Git
    // holds the stash (as MERGE_AUTOSTASH) through a conflicted merge and
    // re-applies it on `merge --continue`/`--abort`, so no extra bookkeeping is
    // needed here.
    if autostash {
        args.push("--autostash");
    }
    args.push(source_ref);
    match run(dir, &args) {
        Ok(out) => {
            if out.contains("Already up to date") {
                Ok(MergeStatus::AlreadyUpToDate)
            } else {
                Ok(MergeStatus::Merged)
            }
        }
        Err(e) => {
            // A genuine conflict exits non-zero but leaves MERGE_HEAD and
            // unmerged index entries behind; anything else is a real failure.
            let files = conflicted_files(dir).unwrap_or_default();
            if is_merging(dir) && !files.is_empty() {
                Ok(MergeStatus::Conflicted(files))
            } else {
                Err(e)
            }
        }
    }
}

/// Paths currently in an unmerged (conflict) state, i.e. porcelain codes
/// UU, AA, DD, AU, UA, DU, or UD.
pub fn conflicted_files(dir: &Path) -> Result<Vec<String>> {
    let out = run(dir, &["status", "--porcelain"])?;
    Ok(parse_status_porcelain(&out)
        .into_iter()
        .filter(|e| is_conflict_code(&e.code))
        .map(|e| e.path)
        .collect())
}

/// True when a porcelain status code marks an unmerged (conflicted) path.
/// Shared so callers that already hold a `status` listing can count conflicts
/// without paying for a second `git status`.
pub fn is_conflict_code(code: &str) -> bool {
    const CONFLICT_CODES: [&str; 7] = ["UU", "AA", "DD", "AU", "UA", "DU", "UD"];
    CONFLICT_CODES.contains(&code)
}

/// True while a merge is in progress in `dir` (MERGE_HEAD exists).
pub fn is_merging(dir: &Path) -> bool {
    run_predicate(dir, &["rev-parse", "--verify", "--quiet", "MERGE_HEAD"]).unwrap_or(false)
}

/// Aborts an in-progress merge, restoring the pre-merge state.
pub fn merge_abort(dir: &Path) -> Result<()> {
    run(dir, &["merge", "--abort"])?;
    Ok(())
}

/// Commits an in-progress merge once its conflicts are resolved and staged,
/// keeping the merge message git prepared (`--no-edit`).
pub fn merge_continue(dir: &Path) -> Result<()> {
    run(dir, &["commit", "--no-edit"])?;
    Ok(())
}

/// Outcome of a `git rebase` invocation.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RebaseStatus {
    /// The branch was already on top of the target; nothing was replayed.
    UpToDate,
    /// Every commit replayed cleanly.
    Rebased,
    /// A replayed commit stopped on conflicts; the paths of the conflicted
    /// files.
    Conflicted(Vec<String>),
}

/// Absolute path of the git dir belonging to the worktree at `dir`. For a
/// linked worktree this is the per-worktree directory under the main repo's
/// `.git/worktrees/`, not the shared common dir, so the in-progress operation
/// markers found inside it belong to this worktree alone.
pub fn git_dir(dir: &Path) -> Result<PathBuf> {
    let out = run(dir, &["rev-parse", "--path-format=absolute", "--git-dir"])?;
    Ok(PathBuf::from(out))
}

/// Which sequencing operation the worktree at `dir` is stopped in the middle
/// of, if any.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum InProgress {
    Merge,
    Rebase,
    CherryPick,
    Revert,
}

/// Detects an interrupted merge, rebase, cherry-pick, or revert from the marker files
/// git leaves in the worktree's git dir, using a single git invocation to
/// locate that directory and plain filesystem checks for the markers. `list`
/// calls this per worktree on every refresh, so it is deliberately cheaper than
/// asking git about each marker in turn.
///
/// Rebase is reported ahead of cherry-pick: an interactive rebase replays
/// commits with the cherry-pick machinery and can leave CHERRY_PICK_HEAD set,
/// so checking cherry-pick first would misidentify it.
pub fn detect_in_progress(dir: &Path) -> Option<InProgress> {
    let git_dir = git_dir(dir).ok()?;
    // A rebase writes `rebase-merge` (the default/interactive machinery) or
    // `rebase-apply` (`--apply`, and `git am`); merge and cherry-pick each
    // write a marker ref file.
    if git_dir.join("rebase-merge").exists() || git_dir.join("rebase-apply").exists() {
        Some(InProgress::Rebase)
    } else if git_dir.join("MERGE_HEAD").exists() {
        Some(InProgress::Merge)
    } else if git_dir.join("CHERRY_PICK_HEAD").exists() {
        Some(InProgress::CherryPick)
    } else if git_dir.join("REVERT_HEAD").exists() {
        Some(InProgress::Revert)
    } else {
        None
    }
}

/// True while a rebase is in progress in `dir`.
pub fn is_rebasing(dir: &Path) -> bool {
    detect_in_progress(dir) == Some(InProgress::Rebase)
}

/// Names of the two sides of a stopped rebase in `dir`, as (ours, theirs):
/// the branch being rebased onto, and the branch whose commits are being
/// replayed. Both are `None` when the state files aren't there or can't be
/// named.
///
/// This exists because git labels a rebase's conflict markers `HEAD` and a bare
/// commit hash, and the worktree is on a detached HEAD while it runs, so
/// neither the markers nor the checked-out branch name the sides. The state
/// files git keeps for `rebase --continue` do.
pub fn rebase_side_names(dir: &Path) -> (Option<String>, Option<String>) {
    let Ok(git_dir) = git_dir(dir) else {
        return (None, None);
    };
    // `rebase-merge` is the default/interactive machinery, `rebase-apply` the
    // `--apply` backend; both keep the same two files.
    let state = [git_dir.join("rebase-merge"), git_dir.join("rebase-apply")]
        .into_iter()
        .find(|p| p.exists());
    let Some(state) = state else {
        return (None, None);
    };
    let read = |name: &str| {
        std::fs::read_to_string(state.join(name))
            .ok()
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty())
    };
    // `onto` is a raw commit, so ask git for a branch name pointing at it and
    // fall back to the short hash. `head-name` is already a full ref name.
    let ours = read("onto").map(|onto| {
        run(dir, &["describe", "--all", "--exact-match", &onto])
            .ok()
            .map(|s| s.trim_start_matches("heads/").to_string())
            .or_else(|| run(dir, &["rev-parse", "--short", &onto]).ok())
            .unwrap_or(onto)
    });
    let theirs = read("head-name").map(|r| r.trim_start_matches("refs/heads/").to_string());
    (ours, theirs)
}

/// Rebases the branch checked out in `dir` onto `onto_ref`, replaying the
/// branch's own commits on top of it. On a conflict the rebase is deliberately
/// left in progress (conflict markers in the files) so a resolver can take
/// over; use `rebase_abort`, `rebase_continue`, or `rebase_skip` to finish. Any
/// other failure is surfaced as an error after cleaning up the half-finished
/// rebase, matching `cherry_pick`.
pub fn rebase(dir: &Path, onto_ref: &str, autostash: bool) -> Result<RebaseStatus> {
    let mut args = vec!["rebase"];
    // Git holds the stash through a conflicted rebase and re-applies it on
    // `rebase --continue`/`--abort`, so no extra bookkeeping is needed here.
    if autostash {
        args.push("--autostash");
    }
    args.push(onto_ref);
    match run(dir, &args) {
        Ok(out) => {
            if out.contains("is up to date") {
                Ok(RebaseStatus::UpToDate)
            } else {
                Ok(RebaseStatus::Rebased)
            }
        }
        Err(e) => {
            let files = conflicted_files(dir).unwrap_or_default();
            if is_rebasing(dir) && !files.is_empty() {
                Ok(RebaseStatus::Conflicted(files))
            } else {
                // Not a conflict: a dirty tree, an unknown ref, or a rebase that
                // stopped for some other reason. Don't strand the worktree.
                if is_rebasing(dir) {
                    let _ = run(dir, &["rebase", "--abort"]);
                }
                Err(e)
            }
        }
    }
}

/// Continues an in-progress rebase once the current commit's conflicts are
/// resolved and staged, keeping the replayed commit's own message.
/// `core.editor=true` suppresses the editor so it is accepted
/// non-interactively, as in `cherry_pick_continue`.
pub fn rebase_continue(dir: &Path) -> Result<()> {
    run(dir, &["-c", "core.editor=true", "rebase", "--continue"])?;
    Ok(())
}

/// Aborts an in-progress rebase, restoring the pre-rebase state.
pub fn rebase_abort(dir: &Path) -> Result<()> {
    run(dir, &["rebase", "--abort"])?;
    Ok(())
}

/// Drops the commit the rebase is currently stopped on and carries on with the
/// rest. The escape hatch for a commit whose changes are already present in the
/// branch being rebased onto, where `--continue` would refuse with an empty
/// commit.
pub fn rebase_skip(dir: &Path) -> Result<()> {
    run(dir, &["rebase", "--skip"])?;
    Ok(())
}

/// Resolves a conflicted path by taking one whole side: `ours` selects
/// `--ours`, otherwise `--theirs`. Leaves the result unstaged; pair with
/// `stage_paths` to mark it resolved.
pub fn checkout_conflict_side(dir: &Path, path: &str, ours: bool) -> Result<()> {
    let flag = if ours { "--ours" } else { "--theirs" };
    run(dir, &["checkout", flag, "--", path])?;
    Ok(())
}

/// Finds a remote-tracking ref matching `branch` (e.g. "origin/feature"),
/// searching each configured remote. Returns the short `<remote>/<branch>`
/// form for use as a branch base.
pub fn find_remote_ref(dir: &Path, branch: &str) -> Result<Option<String>> {
    for remote in remotes(dir)? {
        let refname = format!("refs/remotes/{remote}/{branch}");
        if run_predicate(dir, &["show-ref", "--verify", "--quiet", &refname])? {
            return Ok(Some(format!("{remote}/{branch}")));
        }
    }
    Ok(None)
}

/// Parses `git stash list` output formatted as `<selector>\x1f<subject>`.
pub fn parse_stash_list(out: &str) -> Vec<StashEntry> {
    out.lines()
        .filter_map(|line| {
            let (selector, subject) = line.split_once('\u{1f}')?;
            let index = selector
                .strip_prefix("stash@{")?
                .strip_suffix('}')?
                .parse()
                .ok()?;
            Some(StashEntry {
                index,
                message: subject.to_string(),
                branch: parse_stash_branch(subject),
            })
        })
        .collect()
}

/// Extracts the branch name from a stash reflog subject like
/// "WIP on main: ..." or "On main: my message".
fn parse_stash_branch(subject: &str) -> String {
    let rest = subject
        .strip_prefix("WIP on ")
        .or_else(|| subject.strip_prefix("On "))
        .unwrap_or(subject);
    match rest.split_once(':') {
        Some((branch, _)) => branch.to_string(),
        None => String::new(),
    }
}

/// Parses `ref_details` output (one branch per line, 0x1f-separated fields).
pub fn parse_branch_details(out: &str) -> Vec<BranchDetail> {
    out.lines()
        .filter_map(|line| {
            let mut fields = line.split('\u{1f}');
            let name = fields.next()?.to_string();
            let upstream = fields.next().unwrap_or("");
            let track = fields.next().unwrap_or("");
            let subject = fields.next().unwrap_or("").to_string();
            let date = fields.next().unwrap_or("").to_string();
            let (ahead, behind) = parse_track(track);
            Some(BranchDetail {
                name,
                upstream: (!upstream.is_empty()).then(|| upstream.to_string()),
                ahead,
                behind,
                subject,
                date,
            })
        })
        .collect()
}

/// Parses a `%(upstream:track)` value such as "[ahead 1, behind 2]",
/// "[ahead 3]", "[gone]", or "" into ahead/behind counts.
fn parse_track(track: &str) -> (u32, u32) {
    let mut ahead = 0;
    let mut behind = 0;
    for part in track.trim_matches(['[', ']']).split(',') {
        let part = part.trim();
        if let Some(n) = part.strip_prefix("ahead ") {
            ahead = n.parse().unwrap_or(0);
        } else if let Some(n) = part.strip_prefix("behind ") {
            behind = n.parse().unwrap_or(0);
        }
    }
    (ahead, behind)
}

/// Parses one `<hash>\x1f<subject>\x1f<author>\x1f<date>\x1f<refs>` record.
/// Returns `None` for a line with no hash.
fn parse_log_line(line: &str) -> Option<LogEntry> {
    let mut fields = line.split('\u{1f}');
    let hash = fields.next()?.to_string();
    if hash.is_empty() {
        return None;
    }
    let subject = fields.next().unwrap_or("").to_string();
    let author = fields.next().unwrap_or("").to_string();
    let date = fields.next().unwrap_or("").to_string();
    // `%D` is a comma-separated list ("HEAD -> main, origin/main"), empty for
    // commits no ref points at.
    let refs = fields
        .next()
        .unwrap_or("")
        .split(',')
        .map(str::trim)
        .filter(|r| !r.is_empty())
        .map(str::to_string)
        .collect();
    Some(LogEntry {
        hash,
        subject,
        author,
        date,
        refs,
    })
}

/// Parses `git log` output formatted by [`log_format`].
pub fn parse_log(out: &str) -> Vec<LogEntry> {
    out.lines().filter_map(parse_log_line).collect()
}

/// Parses `git log --graph` output whose pretty format starts with a NUL.
/// Lines containing a NUL are commits (art before it, fields after); the rest
/// are connector-only art. Blank lines are dropped, but art-only lines are kept
/// since they carry the branch/merge structure.
pub fn parse_log_graph(out: &str) -> Vec<GraphLine> {
    out.lines()
        .filter_map(|line| match line.split_once('\u{0}') {
            Some((graph, data)) => Some(GraphLine {
                graph: graph.to_string(),
                entry: parse_log_line(data),
            }),
            None => {
                let graph = line.trim_end();
                (!graph.trim().is_empty()).then(|| GraphLine {
                    graph: graph.to_string(),
                    entry: None,
                })
            }
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::process::Command;

    /// wtm's git commands must not take optional locks: a background
    /// `git status` holding `.git/index.lock` makes a concurrent stash, add,
    /// or commit fail with "index.lock: File exists".
    #[test]
    fn git_command_disables_optional_locks() {
        let cmd = git_command();
        let set = cmd
            .get_envs()
            .any(|(k, v)| k == "GIT_OPTIONAL_LOCKS" && v == Some(std::ffi::OsStr::new("0")));
        assert!(
            set,
            "GIT_OPTIONAL_LOCKS=0 must be set on every wtm git command"
        );
    }

    /// Builds a throwaway git repo with a single commit on `main` and no
    /// remotes, returning its temp dir and path.
    fn temp_repo() -> (tempfile::TempDir, PathBuf) {
        let tmp = tempfile::tempdir().unwrap();
        let repo = tmp.path().join("proj");
        std::fs::create_dir(&repo).unwrap();
        for args in [
            vec!["init", "-b", "main"],
            vec!["config", "user.email", "t@e.st"],
            vec!["config", "user.name", "t"],
            vec!["commit", "--allow-empty", "-m", "init"],
        ] {
            let out = Command::new("git")
                .args(&args)
                .current_dir(&repo)
                .output()
                .unwrap();
            assert!(out.status.success(), "git {args:?} failed");
        }
        (tmp, repo)
    }

    /// Sets up a conflict between `main` and `feature` in `repo`, leaving
    /// `feature` checked out, so any attempt to combine them stops.
    fn diverge(repo: &Path) {
        std::fs::write(repo.join("shared.txt"), "base\n").unwrap();
        run(repo, &["add", "."]).unwrap();
        run(repo, &["commit", "-m", "base"]).unwrap();
        run(repo, &["checkout", "-b", "feature"]).unwrap();
        std::fs::write(repo.join("shared.txt"), "feature version\n").unwrap();
        run(repo, &["commit", "-am", "feature edit"]).unwrap();
        run(repo, &["checkout", "main"]).unwrap();
        std::fs::write(repo.join("shared.txt"), "main version\n").unwrap();
        run(repo, &["commit", "-am", "main edit"]).unwrap();
        run(repo, &["checkout", "feature"]).unwrap();
    }

    /// Line counts cover staged, unstaged, and untracked changes alike, and
    /// an untracked file's unterminated last line still counts as a line.
    #[test]
    fn line_stats_count_tracked_and_untracked_changes() {
        let (_tmp, repo) = temp_repo();
        std::fs::write(repo.join("a.txt"), "1\n2\n3\n").unwrap();
        run(&repo, &["add", "a.txt"]).unwrap();
        run(&repo, &["commit", "-m", "a"]).unwrap();
        assert_eq!(
            line_stats(&repo, &status(&repo).unwrap()).unwrap(),
            LineStats::default(),
            "a clean tree has nothing to count"
        );
        // Unstaged: drop one line, add two.
        std::fs::write(repo.join("a.txt"), "1\n3\n4\n5\n").unwrap();
        // Staged: a new file.
        std::fs::write(repo.join("b.txt"), "x\n").unwrap();
        run(&repo, &["add", "b.txt"]).unwrap();
        // Untracked, no trailing newline; and a binary that counts as zero.
        std::fs::write(repo.join("c.txt"), "p\nq").unwrap();
        std::fs::write(repo.join("blob.bin"), b"\x00\n\n\n").unwrap();
        let stats = line_stats(&repo, &status(&repo).unwrap()).unwrap();
        assert_eq!(
            stats,
            LineStats {
                added: 2 + 1 + 2,
                deleted: 1
            }
        );
    }

    /// A fresh `git init` with nothing committed has no HEAD to diff against;
    /// the index-plus-worktree fallback still counts the staged file.
    #[test]
    fn line_stats_handle_an_unborn_head() {
        let tmp = tempfile::tempdir().unwrap();
        let repo = tmp.path().join("fresh");
        std::fs::create_dir(&repo).unwrap();
        run(&repo, &["init", "-b", "main"]).unwrap();
        std::fs::write(repo.join("a.txt"), "1\n2\n").unwrap();
        run(&repo, &["add", "a.txt"]).unwrap();
        let stats = line_stats(&repo, &status(&repo).unwrap()).unwrap();
        assert_eq!(
            stats,
            LineStats {
                added: 2,
                deleted: 0
            }
        );
    }

    #[test]
    fn parse_numstat_skips_binary_rows() {
        let stats = parse_numstat("3\t1\ta.rs\n-\t-\timg.png\n0\t4\tb.rs\n");
        assert_eq!(
            stats,
            LineStats {
                added: 3,
                deleted: 5
            }
        );
    }

    #[test]
    fn rebase_conflict_is_detected_and_abort_recovers() {
        let (_tmp, repo) = temp_repo();
        diverge(&repo);
        assert!(!is_rebasing(&repo), "clean repo is not mid-rebase");
        assert_eq!(detect_in_progress(&repo), None);

        let status = rebase(&repo, "main", false).unwrap();
        assert_eq!(
            status,
            RebaseStatus::Conflicted(vec!["shared.txt".to_string()])
        );
        assert!(is_rebasing(&repo));
        // A rebase replays commits with the cherry-pick machinery, so this must
        // still report Rebase rather than CherryPick or the wrong command gets
        // used to finish it.
        assert_eq!(detect_in_progress(&repo), Some(InProgress::Rebase));

        rebase_abort(&repo).unwrap();
        assert!(!is_rebasing(&repo));
        assert_eq!(detect_in_progress(&repo), None);
        assert_eq!(
            std::fs::read_to_string(repo.join("shared.txt")).unwrap(),
            "feature version\n"
        );
    }

    #[test]
    fn rebase_replays_cleanly_when_nothing_overlaps() {
        let (_tmp, repo) = temp_repo();
        std::fs::write(repo.join("a.txt"), "a\n").unwrap();
        run(&repo, &["add", "."]).unwrap();
        run(&repo, &["commit", "-m", "base"]).unwrap();
        run(&repo, &["checkout", "-b", "feature"]).unwrap();
        std::fs::write(repo.join("feature.txt"), "f\n").unwrap();
        run(&repo, &["add", "."]).unwrap();
        run(&repo, &["commit", "-m", "feature"]).unwrap();
        run(&repo, &["checkout", "main"]).unwrap();
        std::fs::write(repo.join("main.txt"), "m\n").unwrap();
        run(&repo, &["add", "."]).unwrap();
        run(&repo, &["commit", "-m", "main"]).unwrap();
        run(&repo, &["checkout", "feature"]).unwrap();

        assert_eq!(rebase(&repo, "main", false).unwrap(), RebaseStatus::Rebased);
        assert!(!is_rebasing(&repo));
        assert!(repo.join("main.txt").exists(), "replayed on top of main");
    }

    #[test]
    fn detect_in_progress_distinguishes_merge_from_cherry_pick() {
        let (_tmp, repo) = temp_repo();
        diverge(&repo);

        assert!(matches!(
            merge(&repo, "main", false, false).unwrap(),
            MergeStatus::Conflicted(_)
        ));
        assert_eq!(detect_in_progress(&repo), Some(InProgress::Merge));
        merge_abort(&repo).unwrap();

        let main_tip = rev_parse(&repo, "main").unwrap();
        assert!(matches!(
            cherry_pick(&repo, &[main_tip], false).unwrap(),
            CherryPickStatus::Conflicted(_)
        ));
        assert_eq!(detect_in_progress(&repo), Some(InProgress::CherryPick));
        cherry_pick_abort(&repo).unwrap();
        assert_eq!(detect_in_progress(&repo), None);
    }

    #[test]
    fn rebase_skip_drops_the_conflicting_commit() {
        let (_tmp, repo) = temp_repo();
        diverge(&repo);
        assert!(matches!(
            rebase(&repo, "main", false).unwrap(),
            RebaseStatus::Conflicted(_)
        ));
        rebase_skip(&repo).unwrap();
        assert!(!is_rebasing(&repo), "the only commit was skipped");
        assert_eq!(
            std::fs::read_to_string(repo.join("shared.txt")).unwrap(),
            "main version\n",
            "the feature commit was dropped"
        );
    }

    #[test]
    fn is_conflict_code_matches_the_unmerged_codes() {
        for code in ["UU", "AA", "DD", "AU", "UA", "DU", "UD"] {
            assert!(is_conflict_code(code), "{code}");
        }
        for code in [" M", "??", "A ", "M ", "R "] {
            assert!(!is_conflict_code(code), "{code}");
        }
    }

    #[test]
    fn default_branch_falls_back_to_initial_branch_without_origin() {
        let (_tmp, repo) = temp_repo();
        // No origin remote, but a local `main`, so it should report "main".
        assert_eq!(default_branch(&repo).unwrap(), "main");
    }

    #[test]
    fn merge_base_finds_common_ancestor() {
        let (_tmp, repo) = temp_repo();
        run(&repo, &["branch", "feature"]).unwrap();
        run(&repo, &["commit", "--allow-empty", "-m", "on main"]).unwrap();
        let mb = merge_base(&repo, "feature", "main").unwrap();
        let feature_tip = rev_parse(&repo, "feature").unwrap();
        assert_eq!(mb, feature_tip, "feature still at the fork point");
    }

    #[test]
    fn remote_branches_lists_short_names_and_skips_head() {
        let (_tmp, repo) = temp_repo();
        let sha = run(&repo, &["rev-parse", "HEAD"]).unwrap();
        let sha = sha.trim();
        // Simulate fetched remote-tracking refs, including a slashed name and
        // the symbolic HEAD that must be filtered out.
        for refname in [
            "refs/remotes/origin/teammate",
            "refs/remotes/origin/feature/x",
        ] {
            run(&repo, &["update-ref", refname, sha]).unwrap();
        }
        run(
            &repo,
            &[
                "symbolic-ref",
                "refs/remotes/origin/HEAD",
                "refs/remotes/origin/teammate",
            ],
        )
        .unwrap();
        let mut got = remote_branches(&repo).unwrap();
        got.sort();
        assert_eq!(
            got,
            vec![
                ("feature/x".to_string(), "origin/feature/x".to_string()),
                ("teammate".to_string(), "origin/teammate".to_string()),
            ]
        );
    }

    #[test]
    fn delete_file_removes_untracked_and_tracked_files() {
        let (_tmp, repo) = temp_repo();
        // An untracked new file is removed from disk with `git clean`.
        std::fs::write(repo.join("new.txt"), "hi").unwrap();
        delete_file(&repo, "new.txt", true).unwrap();
        assert!(!repo.join("new.txt").exists());

        // A committed file is removed from disk and staged for deletion.
        std::fs::write(repo.join("tracked.txt"), "hi").unwrap();
        run(&repo, &["add", "tracked.txt"]).unwrap();
        run(&repo, &["commit", "-m", "add tracked"]).unwrap();
        delete_file(&repo, "tracked.txt", false).unwrap();
        assert!(!repo.join("tracked.txt").exists());
        let status = status(&repo).unwrap();
        assert!(
            status
                .iter()
                .any(|e| e.path == "tracked.txt" && e.code.starts_with('D')),
            "expected staged deletion, got {status:?}"
        );
    }

    #[test]
    fn discard_all_resets_tracked_and_removes_untracked() {
        let (_tmp, repo) = temp_repo();
        std::fs::write(repo.join("tracked.txt"), "original").unwrap();
        run(&repo, &["add", "tracked.txt"]).unwrap();
        run(&repo, &["commit", "-m", "add tracked"]).unwrap();

        std::fs::write(repo.join("tracked.txt"), "modified").unwrap();
        std::fs::write(repo.join("new.txt"), "untracked").unwrap();

        discard_all(&repo).unwrap();

        assert_eq!(
            std::fs::read_to_string(repo.join("tracked.txt")).unwrap(),
            "original"
        );
        assert!(!repo.join("new.txt").exists());
        assert!(status(&repo).unwrap().is_empty());
    }

    #[test]
    fn command_error_leads_with_git_stderr_not_the_full_argv() {
        let err = GitError::Command {
            args: "add -- a.rs b.rs c.rs d.rs e.rs f.rs".to_string(),
            stderr: "fatal: pathspec 'a.rs' did not match any files".to_string(),
        };
        let msg = err.to_string();
        assert!(
            msg.starts_with("fatal: pathspec"),
            "stderr must be the first thing shown:\n{msg}"
        );
        assert!(
            !msg.contains("b.rs"),
            "must not dump every staged path:\n{msg}"
        );
        assert!(msg.contains("add -- (6 paths)"), "{msg}");
    }

    #[test]
    fn run_failure_includes_gits_own_diagnostic() {
        let (_tmp, repo) = temp_repo();
        let err = run(&repo, &["add", "--", "missing.txt"]).unwrap_err();
        let msg = err.to_string();
        assert!(
            msg.contains("pathspec") || msg.contains("did not match"),
            "git's diagnostic must be in the message:\n{msg}"
        );
        assert!(
            msg.find("fatal:")
                .or_else(|| msg.find("error:"))
                .unwrap_or(usize::MAX)
                < msg.find("(from").unwrap_or(0),
            "the diagnostic must appear before the command:\n{msg}"
        );
    }

    #[test]
    fn is_not_merged_error_matches_only_the_merge_refusal() {
        let merge = GitError::Command {
            args: "branch -d x".to_string(),
            stderr: "error: the branch 'x' is not fully merged".to_string(),
        };
        let other = GitError::Command {
            args: "branch -d x".to_string(),
            stderr: "error: branch 'x' not found".to_string(),
        };
        assert!(is_not_merged_error(&merge));
        assert!(!is_not_merged_error(&other));
    }

    #[test]
    fn parses_worktree_porcelain_multiple_entries() {
        let out = "worktree /repo\n\
                   HEAD abc123\n\
                   branch refs/heads/main\n\
                   \n\
                   worktree /repo-worktrees/feature-x\n\
                   HEAD def456\n\
                   branch refs/heads/feature-x\n\
                   \n\
                   worktree /repo-worktrees/detached\n\
                   HEAD 789abc\n\
                   detached\n";
        let wts = parse_worktree_porcelain(out);
        assert_eq!(wts.len(), 3);
        assert_eq!(wts[0].path, PathBuf::from("/repo"));
        assert_eq!(wts[0].branch.as_deref(), Some("main"));
        assert_eq!(wts[1].branch.as_deref(), Some("feature-x"));
        assert_eq!(wts[2].branch, None);
        assert_eq!(wts[2].head.as_deref(), Some("789abc"));
    }

    #[test]
    fn parses_worktree_porcelain_bare_and_locked() {
        let out = "worktree /repo\n\
                   bare\n\
                   \n\
                   worktree /wt\n\
                   HEAD abc\n\
                   branch refs/heads/x\n\
                   locked reason here\n\
                   prunable gitdir file points to non-existent location\n";
        let wts = parse_worktree_porcelain(out);
        assert!(wts[0].is_bare);
        assert!(wts[1].is_locked);
        assert!(wts[1].is_prunable);
    }

    #[test]
    fn parses_status_porcelain() {
        let out = " M src/main.rs\n?? new.txt\nA  staged.rs\n";
        let entries = parse_status_porcelain(out);
        assert_eq!(entries.len(), 3);
        assert_eq!(entries[0].code, " M");
        assert_eq!(entries[0].path, "src/main.rs");
        assert_eq!(entries[1].code, "??");
        assert_eq!(entries[2].path, "staged.rs");
    }

    #[test]
    fn parse_status_porcelain_uses_rename_target_not_the_arrow_string() {
        let out = "R  olddir/a.rs -> newdir/a.rs\nRM olddir/b.rs -> newdir/b.rs\n";
        let entries = parse_status_porcelain(out);
        assert_eq!(entries.len(), 2);
        assert_eq!(entries[0].code, "R ");
        assert_eq!(entries[0].path, "newdir/a.rs");
        assert_eq!(entries[1].code, "RM");
        assert_eq!(entries[1].path, "newdir/b.rs");
    }

    #[test]
    fn parse_status_porcelain_unquotes_rename_targets() {
        let out = "R  \"old dir/a file.rs\" -> \"new dir/a file.rs\"\n";
        let entries = parse_status_porcelain(out);
        assert_eq!(entries[0].path, "new dir/a file.rs");
    }

    #[test]
    fn detect_folder_renames_pairs_a_moved_directory() {
        let tmp = tempfile::tempdir().unwrap();
        let dir = tmp.path();
        std::fs::create_dir(dir.join("newdir")).unwrap();
        let entries = vec![
            StatusEntry {
                code: " D".into(),
                path: "olddir/a.rs".into(),
            },
            StatusEntry {
                code: " D".into(),
                path: "olddir/b.rs".into(),
            },
            StatusEntry {
                code: "??".into(),
                path: "newdir/a.rs".into(),
            },
            StatusEntry {
                code: "??".into(),
                path: "newdir/b.rs".into(),
            },
        ];
        let found = detect_folder_renames(dir, &entries);
        assert_eq!(found.len(), 1, "{found:?}");
        assert_eq!(found[0].from, "olddir");
        assert_eq!(found[0].to, "newdir");
        let selected = vec!["newdir/a.rs".into(), "newdir/b.rs".into()];
        assert_eq!(
            missing_rename_paths(&found, &selected),
            vec!["olddir/a.rs", "olddir/b.rs"]
        );
        let all = vec![
            "olddir/a.rs".into(),
            "olddir/b.rs".into(),
            "newdir/a.rs".into(),
            "newdir/b.rs".into(),
        ];
        assert!(missing_rename_paths(&found, &all).is_empty());
    }

    #[test]
    fn detect_folder_renames_ignores_same_basename_when_old_folder_still_exists() {
        let tmp = tempfile::tempdir().unwrap();
        let dir = tmp.path();
        std::fs::create_dir(dir.join("docs")).unwrap();
        std::fs::create_dir(dir.join("src")).unwrap();
        let entries = vec![
            StatusEntry {
                code: " D".into(),
                path: "docs/README.md".into(),
            },
            StatusEntry {
                code: "??".into(),
                path: "src/README.md".into(),
            },
        ];
        assert!(detect_folder_renames(dir, &entries).is_empty());
    }

    #[test]
    fn status_after_staged_folder_rename_addresses_the_new_path() {
        let (_tmp, repo) = temp_repo();
        std::fs::create_dir(repo.join("olddir")).unwrap();
        std::fs::write(repo.join("olddir/a.rs"), "a\n").unwrap();
        run(&repo, &["add", "olddir"]).unwrap();
        run(&repo, &["commit", "-m", "add olddir"]).unwrap();
        std::fs::rename(repo.join("olddir"), repo.join("newdir")).unwrap();
        run(&repo, &["add", "-A"]).unwrap();
        let entries = status(&repo).unwrap();
        assert!(
            entries
                .iter()
                .any(|e| e.path == "newdir/a.rs" && e.code.starts_with('R')),
            "staged rename must use the new path, got {entries:?}"
        );
        assert!(
            entries.iter().all(|e| !e.path.contains(" -> ")),
            "arrow string must not be used as a path: {entries:?}"
        );
        stage_paths(&repo, &["newdir/a.rs".into()]).unwrap();
    }

    /// A file that was tracked, then ignored, then removed with `git rm` is
    /// already staged as deleted. `git add` refuses that path, so commit
    /// staging has to leave it in the index as-is.
    #[test]
    fn stage_paths_for_commit_keeps_a_staged_deletion_of_an_ignored_file() {
        let (_tmp, repo) = temp_repo();
        std::fs::write(repo.join("noise.log"), "n\n").unwrap();
        std::fs::write(repo.join("keep.txt"), "k\n").unwrap();
        run(&repo, &["add", "noise.log", "keep.txt"]).unwrap();
        run(&repo, &["commit", "-m", "add files"]).unwrap();
        std::fs::write(repo.join(".gitignore"), "noise.log\n").unwrap();
        run(&repo, &["add", ".gitignore"]).unwrap();
        run(&repo, &["commit", "-m", "ignore noise"]).unwrap();

        run(&repo, &["rm", "-f", "noise.log"]).unwrap();
        std::fs::write(repo.join("keep.txt"), "changed\n").unwrap();

        // Plain `git add` is what used to break the commit.
        assert!(stage_paths(&repo, &["noise.log".into(), "keep.txt".into()]).is_err());

        stage_paths_for_commit(&repo, &["noise.log".into(), "keep.txt".into()]).unwrap();
        let staged = run(&repo, &["diff", "--cached", "--name-only"]).unwrap();
        assert!(staged.lines().any(|p| p == "noise.log"), "{staged}");
        assert!(staged.lines().any(|p| p == "keep.txt"), "{staged}");
    }

    /// `git rm --cached` of a now-ignored file leaves the bytes on disk. Commit
    /// staging must keep the deletion staged instead of trying to add the
    /// ignored leftover back.
    #[test]
    fn stage_paths_for_commit_keeps_rm_cached_of_an_ignored_file() {
        let (_tmp, repo) = temp_repo();
        std::fs::write(repo.join("noise.log"), "n\n").unwrap();
        run(&repo, &["add", "noise.log"]).unwrap();
        run(&repo, &["commit", "-m", "add noise"]).unwrap();
        std::fs::write(repo.join(".gitignore"), "noise.log\n").unwrap();
        run(&repo, &["add", ".gitignore"]).unwrap();
        run(&repo, &["commit", "-m", "ignore noise"]).unwrap();

        run(&repo, &["rm", "--cached", "noise.log"]).unwrap();
        assert!(repo.join("noise.log").exists());
        assert!(stage_paths(&repo, &["noise.log".into()]).is_err());

        stage_paths_for_commit(&repo, &["noise.log".into()]).unwrap();
        let staged = run(&repo, &["diff", "--cached", "--name-status"]).unwrap();
        assert!(
            staged
                .lines()
                .any(|l| l.starts_with('D') && l.contains("noise.log")),
            "{staged}"
        );
        assert!(repo.join("noise.log").exists());
    }

    /// An unstaged deletion of a tracked, gitignored file still needs `git add`
    /// so the removal lands in the index before commit.
    #[test]
    fn stage_paths_for_commit_stages_an_unstaged_deletion() {
        let (_tmp, repo) = temp_repo();
        std::fs::write(repo.join("noise.log"), "n\n").unwrap();
        run(&repo, &["add", "noise.log"]).unwrap();
        run(&repo, &["commit", "-m", "add noise"]).unwrap();
        std::fs::write(repo.join(".gitignore"), "noise.log\n").unwrap();
        run(&repo, &["add", ".gitignore"]).unwrap();
        run(&repo, &["commit", "-m", "ignore noise"]).unwrap();

        std::fs::remove_file(repo.join("noise.log")).unwrap();
        stage_paths_for_commit(&repo, &["noise.log".into()]).unwrap();
        let status = status(&repo).unwrap();
        assert!(
            status
                .iter()
                .any(|e| e.path == "noise.log" && e.code.starts_with('D')),
            "expected staged deletion, got {status:?}"
        );
    }

    #[test]
    fn parses_empty_output() {
        assert!(parse_worktree_porcelain("").is_empty());
        assert!(parse_status_porcelain("").is_empty());
        assert!(parse_stash_list("").is_empty());
        assert!(parse_branch_details("").is_empty());
        assert!(parse_log("").is_empty());
    }

    #[test]
    fn parses_stash_list_entries() {
        let out = "stash@{0}\u{1f}WIP on main: 1a2b3c4 fix parser\n\
                   stash@{1}\u{1f}On feature/login: my saved work\n";
        let entries = parse_stash_list(out);
        assert_eq!(entries.len(), 2);
        assert_eq!(entries[0].index, 0);
        assert_eq!(entries[0].branch, "main");
        assert_eq!(entries[0].message, "WIP on main: 1a2b3c4 fix parser");
        assert_eq!(entries[1].index, 1);
        assert_eq!(entries[1].branch, "feature/login");
    }

    #[test]
    fn parse_name_status_keeps_rename_target_and_dedupes() {
        let out = "M\tsrc/a.rs\nR100\told.rs\tnew.rs\nA\tadded.txt\n";
        let files = parse_name_status(out);
        assert_eq!(files.len(), 3);
        assert_eq!(files[0].code, "M ");
        assert_eq!(files[0].path, "src/a.rs");
        assert_eq!(files[1].code, "R ");
        assert_eq!(files[1].path, "new.rs");
        assert_eq!(files[2].code, "A ");
        assert_eq!(files[2].path, "added.txt");
    }

    #[test]
    fn synthetic_added_diff_prefixes_every_line() {
        let diff = synthetic_added_diff("notes.md", "alpha\nbeta\n");
        assert!(diff.contains("+++ b/notes.md"));
        assert!(diff.contains("+alpha\n"));
        assert!(diff.contains("+beta\n"));
    }

    #[test]
    fn parses_track_variants() {
        assert_eq!(parse_track("[ahead 1, behind 2]"), (1, 2));
        assert_eq!(parse_track("[ahead 3]"), (3, 0));
        assert_eq!(parse_track("[behind 4]"), (0, 4));
        assert_eq!(parse_track("[gone]"), (0, 0));
        assert_eq!(parse_track(""), (0, 0));
    }

    #[test]
    fn parses_branch_details_with_and_without_upstream() {
        let out = "main\u{1f}origin/main\u{1f}[ahead 1, behind 2]\u{1f}latest work\u{1f}2 days ago\n\
                   feature\u{1f}\u{1f}\u{1f}wip\u{1f}5 minutes ago\n";
        let details = parse_branch_details(out);
        assert_eq!(details.len(), 2);
        assert_eq!(details[0].name, "main");
        assert_eq!(details[0].upstream.as_deref(), Some("origin/main"));
        assert_eq!(details[0].ahead, 1);
        assert_eq!(details[0].behind, 2);
        assert_eq!(details[0].subject, "latest work");
        assert_eq!(details[0].date, "2 days ago");
        assert_eq!(details[1].name, "feature");
        assert_eq!(details[1].upstream, None);
        assert_eq!(details[1].ahead, 0);
    }

    #[test]
    fn parses_log_entries() {
        let out = "1a2b3c4\u{1f}fix parser\u{1f}Ada\u{1f}3 hours ago\n\
                   5d6e7f8\u{1f}add tests\u{1f}Grace\u{1f}yesterday\n";
        let entries = parse_log(out);
        assert_eq!(entries.len(), 2);
        assert_eq!(entries[0].hash, "1a2b3c4");
        assert_eq!(entries[0].subject, "fix parser");
        assert_eq!(entries[0].author, "Ada");
        assert_eq!(entries[0].date, "3 hours ago");
        assert_eq!(entries[1].hash, "5d6e7f8");
    }

    #[test]
    fn parses_log_ref_decorations() {
        let out = "1a2b3c4\u{1f}fix parser\u{1f}Ada\u{1f}3 hours ago\u{1f}HEAD -> main, origin/main\n\
                   5d6e7f8\u{1f}add tests\u{1f}Grace\u{1f}yesterday\u{1f}\n";
        let entries = parse_log(out);
        assert_eq!(entries[0].refs, vec!["HEAD -> main", "origin/main"]);
        // A commit no ref points at decorates to nothing, not to one empty ref.
        assert!(entries[1].refs.is_empty());
    }

    #[test]
    fn parses_graph_art_and_commit_lines() {
        let out = "* \u{0}1a2b3c4\u{1f}merge feature\u{1f}Ada\u{1f}1 hour ago\u{1f}HEAD -> main\n\
                   |\\  \n\
                   | * \u{0}5d6e7f8\u{1f}add tests\u{1f}Grace\u{1f}2 hours ago\u{1f}\n\
                   |/  \n\
                   * \u{0}9a8b7c6\u{1f}init\u{1f}Ada\u{1f}3 hours ago\u{1f}\n";
        let lines = parse_log_graph(out);
        assert_eq!(lines.len(), 5);
        // Commit rows keep their art and their fields.
        assert_eq!(lines[0].graph, "* ");
        assert_eq!(lines[0].entry.as_ref().unwrap().subject, "merge feature");
        assert_eq!(lines[0].entry.as_ref().unwrap().refs, vec!["HEAD -> main"]);
        // Art-only rows carry structure but no commit.
        assert_eq!(lines[1].graph, "|\\");
        assert!(lines[1].entry.is_none());
        assert_eq!(lines[2].entry.as_ref().unwrap().hash, "5d6e7f8");
        assert!(lines[3].entry.is_none());
        assert_eq!(lines[4].entry.as_ref().unwrap().subject, "init");
    }

    #[test]
    fn parses_empty_graph_output() {
        assert!(parse_log_graph("").is_empty());
        // Blank lines are dropped rather than becoming empty art rows.
        assert!(parse_log_graph("\n  \n").is_empty());
    }

    /// The real `git log --graph` on a merge: the art must come back drawn, and
    /// every commit must still be readable off it.
    #[test]
    fn commits_ahead_hashes_lists_only_the_branchs_own_work() {
        let (_tmp, repo) = temp_repo();
        let git = |args: &[&str]| {
            let out = Command::new("git")
                .args(args)
                .current_dir(&repo)
                .output()
                .unwrap();
            assert!(out.status.success(), "git {args:?} failed");
        };
        git(&["checkout", "-b", "feature"]);
        git(&["commit", "--allow-empty", "-m", "mine one"]);
        git(&["commit", "--allow-empty", "-m", "mine two"]);

        let own = commits_ahead_hashes(&repo, "main", "feature").unwrap();
        assert_eq!(own.len(), 2, "only the two commits made on feature");
        // Every hash is full length and none of them is main's tip.
        let main_tip = rev_parse(&repo, "main").unwrap();
        assert!(own.iter().all(|h| h.len() == 40));
        assert!(!own.contains(&main_tip), "the base tip is not the branch's");
        // The subjects confirm which commits landed in the set.
        let subjects: Vec<String> = log_ref(&repo, "feature", 2)
            .unwrap()
            .into_iter()
            .map(|e| e.subject)
            .collect();
        assert_eq!(subjects, ["mine two", "mine one"]);
        for e in log_ref(&repo, "feature", 2).unwrap() {
            assert!(own.contains(&e.hash), "{} is the branch's own", e.subject);
        }

        // A branch that has nothing of its own yields an empty set, which is
        // what leaves a log unhighlighted rather than fully highlighted.
        assert!(
            commits_ahead_hashes(&repo, "feature", "main")
                .unwrap()
                .is_empty()
        );
        assert!(
            commits_ahead_hashes(&repo, "main", "main")
                .unwrap()
                .is_empty()
        );
    }

    #[test]
    fn log_graph_draws_a_merge() {
        let (_tmp, repo) = temp_repo();
        let git = |args: &[&str]| {
            let out = Command::new("git")
                .args(args)
                .current_dir(&repo)
                .output()
                .unwrap();
            assert!(out.status.success(), "git {args:?} failed");
        };
        git(&["checkout", "-b", "feature"]);
        git(&["commit", "--allow-empty", "-m", "feature work"]);
        git(&["checkout", "main"]);
        git(&["commit", "--allow-empty", "-m", "main work"]);
        git(&["merge", "--no-ff", "feature", "-m", "merge feature"]);

        let lines = log_graph(&repo, Some("main"), 20, false).unwrap();
        let subjects: Vec<&str> = lines
            .iter()
            .filter_map(|l| l.entry.as_ref())
            .map(|e| e.subject.as_str())
            .collect();
        // `--graph` implies `--topo-order`, so the merged-in branch is drawn as
        // one unbroken run rather than interleaved by date with `main work`.
        assert_eq!(
            subjects,
            ["merge feature", "feature work", "main work", "init"]
        );
        // A merge forces git to draw connector rows; without them the art would
        // be meaningless.
        assert!(
            lines.iter().any(|l| l.entry.is_none()),
            "expected art-only connector rows, got {lines:#?}"
        );
        // The merge commit sits on a lane, and a second lane exists beside it.
        assert!(lines.iter().any(|l| l.graph.contains('*')));
        assert!(lines.iter().any(|l| l.graph.contains('|')));
    }

    #[test]
    fn branch_upstream_is_none_without_tracking() {
        let (_tmp, repo) = temp_repo();
        assert_eq!(branch_upstream(&repo, "main").unwrap(), None);
    }

    /// A branch tracking a remote reports the remote and the remote-side branch
    /// name, with `refs/heads/` stripped so it can go straight into a refspec.
    #[test]
    fn branch_upstream_reads_tracking_config() {
        let (_tmp, repo) = temp_repo();
        for args in [
            vec!["config", "branch.main.remote", "origin"],
            vec!["config", "branch.main.merge", "refs/heads/trunk"],
        ] {
            let out = Command::new("git")
                .args(&args)
                .current_dir(&repo)
                .output()
                .unwrap();
            assert!(out.status.success());
        }
        assert_eq!(
            branch_upstream(&repo, "main").unwrap(),
            Some(("origin".to_string(), "trunk".to_string()))
        );
    }
}
