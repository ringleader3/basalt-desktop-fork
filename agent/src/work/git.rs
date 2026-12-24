//! The folder's git: branch and changes (staged and not), stage, unstage and discard, a diff per file, a commit made
//! with the user's own git identity, the history a page at a time, branches, and fetch, pull and push with the user's
//! own keys. Every path a request names is checked to stay inside the folder, and git reads it literally.
use std::collections::HashSet;
use std::path::Path;
use std::time::Duration;

use serde::Serialize;

use super::fs::resolve;

fn launch_error(dir: &Path, error: std::io::Error) -> String {
    use std::io::ErrorKind;
    match error.kind() {
        // Starting a process also fails with NotFound if its working folder disappeared.
        ErrorKind::NotFound if !dir.is_dir() => {
            "Basalt can't open this folder. Choose it again to see your changes.".into()
        }
        ErrorKind::NotFound => {
            let package = if cfg!(windows) { "Git for Windows" } else { "Git" };
            format!("Basalt couldn't find Git on this computer. Install {package}, then restart Basalt.")
        }
        ErrorKind::PermissionDenied => {
            "Basalt doesn't have permission to run Git in this folder. Check your permissions and try again.".into()
        }
        _ => format!("Basalt couldn't start Git. {error}"),
    }
}

fn command_error(command: &str, detail: &str) -> String {
    // Apple's Git launcher can exist even when the tools it needs are missing.
    if detail.starts_with("xcode-select:") && detail.contains("No developer tools were found")
        || detail.starts_with("xcrun:") && detail.contains("invalid active developer path")
    {
        return "Git needs Apple's Command Line Tools. Install or update them, then restart Basalt.".into();
    }
    format!("git {command}: {detail}")
}

async fn git(dir: &Path, args: &[&str]) -> Result<String, String> {
    // the folder decides the repository, even when the Manager itself runs from inside a git hook
    let out = tokio::process::Command::new("git")
        .args(args)
        .current_dir(dir)
        .env_remove("GIT_DIR")
        .env_remove("GIT_INDEX_FILE")
        .env_remove("GIT_WORK_TREE")
        // and the folder's git config the identity, not settings a hook's environment carries
        .env_remove("GIT_CONFIG_PARAMETERS")
        .env_remove("GIT_CONFIG_COUNT")
        .env_remove("GIT_AUTHOR_NAME")
        .env_remove("GIT_AUTHOR_EMAIL")
        .env_remove("GIT_AUTHOR_DATE")
        .env_remove("GIT_COMMITTER_NAME")
        .env_remove("GIT_COMMITTER_EMAIL")
        .env_remove("GIT_COMMITTER_DATE")
        // a path is a path: `*` or `:` in a file name is never a pattern
        .env("GIT_LITERAL_PATHSPECS", "1")
        // never wait on a password prompt: there is no one at a terminal to answer it
        .env("GIT_TERMINAL_PROMPT", "0")
        .stdin(std::process::Stdio::null())
        .kill_on_drop(true)
        .output()
        .await
        .map_err(|e| launch_error(dir, e))?;
    if !out.status.success() {
        let err = String::from_utf8_lossy(&out.stderr);
        let err = if err.trim().is_empty() { String::from_utf8_lossy(&out.stdout) } else { err };
        return Err(command_error(args[0], err.trim()));
    }
    Ok(String::from_utf8_lossy(&out.stdout).into_owned())
}

/// Whether git answers yes (exit 0) to a question such as `rev-parse --verify`.
async fn yes(dir: &Path, args: &[&str]) -> bool {
    git(dir, args).await.is_ok()
}

const NET_TIMEOUT: Duration = Duration::from_secs(120);

/// A command that talks to a remote, given up on after a while instead of hanging the panel.
async fn net(dir: &Path, args: &[&str]) -> Result<String, String> {
    match tokio::time::timeout(NET_TIMEOUT, git(dir, args)).await {
        Ok(r) => r.map(|out| out.trim().to_string()),
        Err(_) => Err(format!("git {} gave no answer in {} s", args[0], NET_TIMEOUT.as_secs())),
    }
}

#[derive(Serialize, Debug, PartialEq, Default)]
pub struct Status {
    pub branch: String,
    pub upstream: Option<String>,
    pub ahead: u32,
    pub behind: u32,
    /// Whether the repository has a remote to push to.
    pub remote: bool,
    /// Whether the branch has a commit yet.
    pub head: bool,
    /// What the next commit takes when anything is staged.
    pub staged: Vec<Change>,
    /// Changes in the folder not staged, untracked files and conflicts included.
    pub unstaged: Vec<Change>,
}

#[derive(Serialize, Debug, PartialEq)]
pub struct Change {
    pub path: String,
    /// The path a staged rename came from.
    pub from: Option<String>,
    /// One letter: M changed, A added, D deleted, R renamed, U untracked, C in conflict.
    pub code: String,
    pub added: Option<u32>,
    pub removed: Option<u32>,
}

fn change(path: &str, from: Option<&str>, code: &str) -> Change {
    Change {
        path: path.to_string(),
        from: from.map(str::to_string),
        code: code.to_string(),
        added: None,
        removed: None,
    }
}

/// `git status --porcelain=v1 -z -b` and the staged and unstaged `git diff --numstat -z --relative`, read together.
/// Status paths are the repository's; `prefix` is the folder's place in it, cut off so every path is the folder's.
pub fn parse_status(porcelain: &str, staged: &str, unstaged: &str, prefix: &str) -> Status {
    let mut s = Status::default();
    let mut fields = porcelain.split('\0');
    while let Some(entry) = fields.next() {
        if let Some(head) = entry.strip_prefix("## ") {
            let (names, counts) = head.split_once(" [").map_or((head, ""), |(a, b)| (a, b.trim_end_matches(']')));
            let (branch, upstream) = names.split_once("...").map_or((names, None), |(a, b)| (a, Some(b.to_string())));
            s.branch = branch.trim_start_matches("No commits yet on ").to_string();
            s.upstream = upstream;
            for part in counts.split(", ") {
                if let Some(n) = part.strip_prefix("ahead ") {
                    s.ahead = n.parse().unwrap_or(0);
                } else if let Some(n) = part.strip_prefix("behind ") {
                    s.behind = n.parse().unwrap_or(0);
                }
            }
            continue;
        }
        if entry.len() < 4 {
            continue;
        }
        let (x, y) = (&entry[..1], &entry[1..2]);
        let path = entry[3..].strip_prefix(prefix).unwrap_or(&entry[3..]);
        // a rename or copy names where it came from in the next field
        let from = if x == "R" || x == "C" { fields.next().map(|f| f.strip_prefix(prefix).unwrap_or(f)) } else { None };
        if matches!(&entry[..2], "DD" | "AU" | "UD" | "UA" | "DU" | "AA" | "UU") {
            s.unstaged.push(change(path, None, "C"));
            continue;
        }
        if &entry[..2] == "??" {
            s.unstaged.push(change(path, None, "U"));
            continue;
        }
        match x {
            "M" | "T" => s.staged.push(change(path, None, "M")),
            "A" | "C" => s.staged.push(change(path, None, "A")),
            "D" => s.staged.push(change(path, None, "D")),
            "R" => s.staged.push(change(path, from, "R")),
            _ => {}
        }
        match y {
            "M" | "T" => s.unstaged.push(change(path, None, "M")),
            "D" => s.unstaged.push(change(path, None, "D")),
            "A" => s.unstaged.push(change(path, None, "A")),
            _ => {}
        }
    }
    counts(&mut s.staged, staged);
    counts(&mut s.unstaged, unstaged);
    s
}

/// Line counts from `git diff --numstat -z`: "added\tremoved\tpath", or for a rename "added\tremoved\t" then the old
/// and the new path as fields of their own. A binary file counts "-" and keeps no numbers.
fn counts(changes: &mut [Change], numstat: &str) {
    let mut fields = numstat.split('\0');
    while let Some(rec) = fields.next() {
        let mut f = rec.splitn(3, '\t');
        let (Some(a), Some(r), Some(p)) = (f.next(), f.next(), f.next()) else { continue };
        let path = if p.is_empty() {
            fields.next();
            fields.next().unwrap_or("")
        } else {
            p
        };
        if let Some(c) = changes.iter_mut().find(|c| c.path == path) {
            c.added = a.parse().ok();
            c.removed = r.parse().ok();
        }
    }
}

/// Files the system leaves in folders on its own. They stay out of the changes and commits until git tracks them.
fn litter(path: &str) -> bool {
    let name = path.rsplit('/').next().unwrap_or(path);
    [".DS_Store", "Thumbs.db"].iter().any(|n| n.eq_ignore_ascii_case(name))
}

pub async fn status(dir: &Path) -> Result<Status, String> {
    let prefix = git(dir, &["rev-parse", "--show-prefix"]).await?;
    let porcelain = git(dir, &["status", "--porcelain=v1", "-z", "-b", "--untracked-files=all", "--", "."]).await?;
    let staged = git(dir, &["diff", "--cached", "--numstat", "-z", "--relative"]).await?;
    let unstaged = git(dir, &["diff", "--numstat", "-z", "--relative"]).await?;
    let mut s = parse_status(&porcelain, &staged, &unstaged, prefix.trim_end_matches('\n'));
    s.unstaged.retain(|c| c.code != "U" || !litter(&c.path));
    s.remote = !git(dir, &["remote"]).await?.trim().is_empty();
    s.head = yes(dir, &["rev-parse", "--verify", "-q", "HEAD"]).await;
    Ok(s)
}

/// The folder-relative paths a request names, each checked to stay inside the folder, ready to follow a `--`.
fn inside(dir: &Path, paths: &[String]) -> Result<Vec<String>, String> {
    if paths.is_empty() {
        return Err("name the files".into());
    }
    for p in paths {
        resolve(dir, p)?;
    }
    Ok(paths.to_vec())
}

fn with<'a>(head: &[&'a str], paths: &'a [String]) -> Vec<&'a str> {
    let mut args = head.to_vec();
    args.push("--");
    args.extend(paths.iter().map(String::as_str));
    args
}

async fn untracked(dir: &Path, paths: &[String]) -> Result<HashSet<String>, String> {
    let out = git(dir, &with(&["ls-files", "-z", "--others", "--exclude-standard"], paths)).await?;
    Ok(out.split('\0').filter(|p| !p.is_empty()).map(str::to_string).collect())
}

/// One file's change: staged (the index against HEAD), or not (the file against the index; an untracked file shows
/// whole).
pub async fn diff(dir: &Path, path: &str, staged: bool) -> Result<String, String> {
    let paths = inside(dir, &[path.to_string()])?;
    if staged {
        return git(dir, &with(&["diff", "--cached", "--relative"], &paths)).await;
    }
    if untracked(dir, &paths).await?.contains(path) {
        let text = std::fs::read_to_string(resolve(dir, path)?).map_err(|e| format!("{path}: {e}"))?;
        let d = similar::TextDiff::from_lines("", &text);
        return Ok(d.unified_diff().header("/dev/null", &format!("b/{path}")).to_string());
    }
    git(dir, &with(&["diff", "--relative"], &paths)).await
}

/// What a commit made now would take, for the model to describe: the staged diff when anything is staged; else every
/// change against HEAD, with the untracked files named (their content is not in the diff).
pub async fn draft_input(dir: &Path) -> Result<(String, Vec<String>), String> {
    let s = status(dir).await?;
    if !s.staged.is_empty() {
        return Ok((git(dir, &["diff", "--cached", "--relative"]).await?, Vec::new()));
    }
    let diff = if s.head { git(dir, &["diff", "HEAD", "--relative"]).await? } else { String::new() };
    Ok((diff, s.unstaged.into_iter().filter(|c| c.code == "U").map(|c| c.path).collect()))
}

/// Add the files to the index, deletions included.
pub async fn stage(dir: &Path, paths: &[String]) -> Result<(), String> {
    git(dir, &with(&["add", "-A"], &inside(dir, paths)?)).await.map(drop)
}

/// Take the files out of the index and leave the work tree alone. A branch with no commits has no HEAD to go back
/// to, so the files leave the index instead.
pub async fn unstage(dir: &Path, paths: &[String]) -> Result<(), String> {
    let paths = inside(dir, paths)?;
    if yes(dir, &["rev-parse", "--verify", "-q", "HEAD"]).await {
        git(dir, &with(&["reset", "-q", "HEAD"], &paths)).await.map(drop)
    } else {
        git(dir, &with(&["rm", "--cached", "-r", "-q", "--ignore-unmatch"], &paths)).await.map(drop)
    }
}

/// Put unstaged changes back to the index. An untracked file is deleted: there is nothing to put it back to.
pub async fn discard(dir: &Path, paths: &[String]) -> Result<(), String> {
    let paths = inside(dir, paths)?;
    let new = untracked(dir, &paths).await?;
    for p in &new {
        std::fs::remove_file(resolve(dir, p)?).map_err(|e| format!("{p}: {e}"))?;
    }
    let tracked: Vec<String> = paths.into_iter().filter(|p| !new.contains(p)).collect();
    if tracked.is_empty() {
        return Ok(());
    }
    git(dir, &with(&["checkout", "-q"], &tracked)).await.map(drop)
}

/// Commit with `message`: what is staged, or with `all`, every change in the folder. Answers the new commit's short
/// hash.
pub async fn commit(dir: &Path, message: &str, all: bool) -> Result<String, String> {
    if message.trim().is_empty() {
        return Err("write a commit message".into());
    }
    // Commit consumes the whole index. Check it before changing anything, including both ends of a rename.
    let prefix = git(dir, &["rev-parse", "--show-prefix"]).await?;
    let prefix = prefix.strip_suffix('\n').unwrap_or(&prefix);
    if !prefix.is_empty() {
        let staged = git(dir, &["diff", "--cached", "--no-relative", "--no-renames", "--name-only", "-z"]).await?;
        if staged.split_terminator('\0').any(|path| !path.starts_with(prefix)) {
            return Err(
                "Files outside this folder are staged. Review them at the repository root before committing.".into()
            );
        }
    }
    if all {
        let mut left: Vec<String> = untracked(dir, &[".".into()]).await?.into_iter().filter(|p| litter(p)).collect();
        git(dir, &["add", "-A", "--", "."]).await?;
        if !left.is_empty() {
            left.sort();
            git(dir, &with(&["rm", "--cached", "-q"], &left)).await?;
        }
    } else if yes(dir, &["diff", "--cached", "--quiet"]).await {
        return Err("nothing is staged".into());
    }
    git(dir, &["commit", "-q", "-m", message]).await?;
    Ok(git(dir, &["rev-parse", "--short", "HEAD"]).await?.trim().to_string())
}

/// Push the current branch to its upstream (or set `origin` as the upstream when there is none); answers git's report.
pub async fn push(dir: &Path) -> Result<String, String> {
    let s = status(dir).await?;
    let args: Vec<&str> = if s.upstream.is_some() {
        vec!["push", "--porcelain"]
    } else {
        vec!["push", "--porcelain", "-u", "origin", &s.branch]
    };
    net(dir, &args).await
}

/// Read every remote.
pub async fn fetch(dir: &Path) -> Result<(), String> {
    net(dir, &["fetch", "--all", "--prune", "-q"]).await.map(drop)
}

/// Bring the upstream in when it fast-forwards; a pull that would merge is left to the user.
pub async fn pull(dir: &Path) -> Result<(), String> {
    net(dir, &["pull", "--ff-only", "-q"]).await.map(drop)
}

/// Put every change in the folder, untracked files included, on the stash.
pub async fn stash(dir: &Path) -> Result<(), String> {
    git(dir, &["stash", "push", "-q", "--include-untracked", "--", "."]).await.map(drop)
}

/// Take the last commit off the branch and keep its changes staged; the first commit empties the branch. A commit a
/// remote already has is left alone.
pub async fn undo(dir: &Path) -> Result<(), String> {
    if !git(dir, &["branch", "-r", "--contains", "HEAD"]).await?.trim().is_empty() {
        return Err("that commit is already pushed".into());
    }
    if yes(dir, &["rev-parse", "--verify", "-q", "HEAD~1"]).await {
        git(dir, &["reset", "--soft", "-q", "HEAD~1"]).await.map(drop)
    } else {
        git(dir, &["update-ref", "-d", "HEAD"]).await.map(drop)
    }
}

#[derive(Serialize, Debug, PartialEq)]
pub struct Branch {
    pub name: String,
    pub current: bool,
    pub upstream: Option<String>,
    pub ahead: u32,
    pub behind: u32,
}

#[derive(Serialize, Debug, PartialEq)]
pub struct Branches {
    /// Most recently committed first.
    pub local: Vec<Branch>,
    /// Remote branches by name ("origin/topic"), without the remotes' HEAD.
    pub remote: Vec<String>,
}

pub async fn branches(dir: &Path) -> Result<Branches, String> {
    let fmt = "--format=%(refname:short)%00%(HEAD)%00%(upstream:short)%00%(upstream:track,nobracket)";
    let out = git(dir, &["for-each-ref", "--sort=-committerdate", fmt, "refs/heads"]).await?;
    let mut local = Vec::new();
    for line in out.lines() {
        let f: Vec<&str> = line.split('\0').collect();
        if f.len() < 4 || f[0].is_empty() {
            continue;
        }
        let mut b = Branch {
            name: f[0].to_string(),
            current: f[1] == "*",
            upstream: (!f[2].is_empty()).then(|| f[2].to_string()),
            ahead: 0,
            behind: 0,
        };
        for part in f[3].split(", ") {
            if let Some(n) = part.strip_prefix("ahead ") {
                b.ahead = n.parse().unwrap_or(0);
            } else if let Some(n) = part.strip_prefix("behind ") {
                b.behind = n.parse().unwrap_or(0);
            }
        }
        local.push(b);
    }
    let fmt = "--format=%(refname:short)%00%(symref)";
    let out = git(dir, &["for-each-ref", "--sort=-committerdate", fmt, "refs/remotes"]).await?;
    let remote = out
        .lines()
        .filter_map(|l| l.split_once('\0'))
        .filter(|(name, symref)| symref.is_empty() && name.contains('/'))
        .map(|(name, _)| name.to_string())
        .collect();
    Ok(Branches { local, remote })
}

fn hash(h: &str) -> Result<&str, String> {
    if (4..=64).contains(&h.len()) && h.bytes().all(|b| b.is_ascii_hexdigit()) {
        Ok(h)
    } else {
        Err(format!("{h} is not a commit hash"))
    }
}

/// Switch to `name`; with `create`, make it first (from `start`, a commit, or from HEAD). A remote branch with no
/// local one of its name becomes a local branch that tracks it.
pub async fn switch(dir: &Path, name: &str, create: bool, start: Option<&str>) -> Result<(), String> {
    let name = name.trim();
    if name.is_empty() || name.starts_with('-') || !yes(dir, &["check-ref-format", "--branch", name]).await {
        return Err(format!("\"{name}\" is not a valid branch name"));
    }
    if create {
        let mut args = vec!["switch", "-q", "-c", name];
        if let Some(s) = start {
            args.push(hash(s)?);
        }
        return git(dir, &args).await.map(drop);
    }
    if yes(dir, &["rev-parse", "--verify", "-q", &format!("refs/heads/{name}")]).await {
        return git(dir, &["switch", "-q", name]).await.map(drop);
    }
    if yes(dir, &["rev-parse", "--verify", "-q", &format!("refs/remotes/{name}")]).await {
        let local = name.split_once('/').map_or(name, |(_, b)| b);
        if yes(dir, &["rev-parse", "--verify", "-q", &format!("refs/heads/{local}")]).await {
            return git(dir, &["switch", "-q", local]).await.map(drop);
        }
        return git(dir, &["switch", "-q", "--track", name]).await.map(drop);
    }
    Err(format!("there is no branch named {name}"))
}

#[derive(Serialize, Debug, PartialEq)]
pub struct Commit {
    pub hash: String,
    pub short: String,
    pub subject: String,
    pub body: String,
    pub author: String,
    /// Seconds since the epoch.
    pub when: i64,
    /// No remote branch has it yet (always false without a remote).
    pub unpushed: bool,
}

#[derive(Serialize, Debug, PartialEq)]
pub struct Page {
    pub commits: Vec<Commit>,
    /// Older commits follow.
    pub more: bool,
}

/// `limit` commits of HEAD's history after the newest `skip`.
pub async fn log(dir: &Path, skip: usize, limit: usize) -> Result<Page, String> {
    if !yes(dir, &["rev-parse", "--verify", "-q", "HEAD"]).await {
        return Ok(Page { commits: Vec::new(), more: false });
    }
    let (skip_arg, n_arg) = (format!("--skip={skip}"), format!("-n{}", limit + 1));
    let out = git(dir, &["log", &skip_arg, &n_arg, "--format=%H%x00%h%x00%s%x00%an%x00%at%x00%b%x1e"]).await?;
    let mut unpushed = HashSet::new();
    if !git(dir, &["remote"]).await?.trim().is_empty() {
        let n = format!("-n{}", skip + limit + 1);
        let out = git(dir, &["rev-list", &n, "HEAD", "--not", "--remotes"]).await?;
        unpushed.extend(out.split_whitespace().map(str::to_string));
    }
    let mut commits: Vec<Commit> = out
        .split('\x1e')
        .filter_map(|rec| {
            let f: Vec<&str> = rec.trim_start_matches('\n').splitn(6, '\0').collect();
            (f.len() == 6 && !f[0].is_empty()).then(|| Commit {
                hash: f[0].to_string(),
                short: f[1].to_string(),
                subject: f[2].to_string(),
                author: f[3].to_string(),
                when: f[4].trim().parse().unwrap_or(0),
                body: f[5].trim().to_string(),
                unpushed: unpushed.contains(f[0]),
            })
        })
        .collect();
    let more = commits.len() > limit;
    commits.truncate(limit);
    Ok(Page { commits, more })
}

#[derive(Serialize, Debug, PartialEq)]
pub struct CommitFile {
    pub path: String,
    /// M, A or D.
    pub code: String,
    /// None for a binary file.
    pub added: Option<u32>,
    pub removed: Option<u32>,
}

/// What one commit changed in the folder.
pub async fn show(dir: &Path, commit: &str) -> Result<Vec<CommitFile>, String> {
    let h = hash(commit)?;
    let base = ["diff-tree", "--no-commit-id", "-r", "--root", "--no-renames", "-z", "--relative"];
    let states = git(dir, &[&base[..], &["--name-status", h]].concat()).await?;
    let numstat = git(dir, &[&base[..], &["--numstat", h]].concat()).await?;
    let f: Vec<&str> = states.trim_end_matches('\0').split('\0').collect();
    let mut files: Vec<CommitFile> = f
        .as_chunks::<2>()
        .0
        .iter()
        .map(|[state, path]| CommitFile {
            path: path.to_string(),
            code: match *state {
                "A" => "A",
                "D" => "D",
                _ => "M",
            }
            .to_string(),
            added: None,
            removed: None,
        })
        .collect();
    for rec in numstat.split('\0') {
        let mut f = rec.splitn(3, '\t');
        let (Some(a), Some(r), Some(p)) = (f.next(), f.next(), f.next()) else { continue };
        if let Some(c) = files.iter_mut().find(|c| c.path == p) {
            c.added = a.parse().ok();
            c.removed = r.parse().ok();
        }
    }
    Ok(files)
}

/// One file's change in one commit.
pub async fn commit_diff(dir: &Path, commit: &str, path: &str) -> Result<String, String> {
    let paths = inside(dir, &[path.to_string()])?;
    let head = ["diff-tree", "-p", "--root", "--no-commit-id", "--no-renames", "--relative", hash(commit)?];
    git(dir, &with(&head, &paths)).await
}

#[cfg(test)]
#[path = "git_tests.rs"]
mod tests;
