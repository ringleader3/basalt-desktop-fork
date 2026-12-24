use super::*;

#[test]
fn missing_git_explains_how_to_install_it_only_when_the_folder_exists() {
    use std::io::ErrorKind;
    let dir = tempfile::tempdir().unwrap();
    let missing = launch_error(dir.path(), ErrorKind::NotFound.into());
    assert!(missing.starts_with("Basalt couldn't find Git on this computer. Install Git"));
    assert!(missing.ends_with("then restart Basalt."));
    assert_eq!(missing.contains("Git for Windows"), cfg!(windows));
    assert!(launch_error(&dir.path().join("gone"), ErrorKind::NotFound.into()).contains("can't open this folder"));
    assert!(launch_error(dir.path(), ErrorKind::PermissionDenied.into()).contains("permission"));
}

#[test]
fn missing_apple_tools_have_a_specific_fix_and_git_errors_keep_their_details() {
    for detail in [
        "xcode-select: note: No developer tools were found, requesting install.",
        "xcrun: error: invalid active developer path (/Library/Developer/CommandLineTools)",
    ] {
        assert!(command_error("rev-parse", detail).contains("Apple's Command Line Tools"));
    }
    assert_eq!(command_error("status", "fatal: not a git repository"), "git status: fatal: not a git repository");
}

fn codes(c: &[Change]) -> Vec<(&str, &str)> {
    c.iter().map(|c| (c.path.as_str(), c.code.as_str())).collect()
}

async fn repo(p: &Path) {
    git(p, &["init", "-q", "-b", "main"]).await.unwrap();
    git(p, &["config", "core.autocrlf", "false"]).await.unwrap();
    git(p, &["config", "user.name", "Test"]).await.unwrap();
    git(p, &["config", "user.email", "test@example.com"]).await.unwrap();
}

fn write(p: &Path, f: &str, text: &str) {
    std::fs::write(p.join(f), text).unwrap();
}

fn s(v: &[&str]) -> Vec<String> {
    v.iter().map(|x| x.to_string()).collect()
}

#[test]
fn reads_branch_sides_letters_and_counts() {
    let porcelain = "## main...origin/main [ahead 3, behind 1]\0MM src/a.ts\0?? notes.md\0R  new.ts\0old.ts\0UU both.txt\0 D gone.txt\0A  added.txt\0";
    let staged = "2\t0\tsrc/a.ts\x001\t1\t\0old.ts\0new.ts\0-\t-\tadded.txt\0";
    let s = parse_status(porcelain, staged, "3\t1\tsrc/a.ts\x000\t4\tgone.txt\0", "");
    assert_eq!((s.branch.as_str(), s.upstream.as_deref(), s.ahead, s.behind), ("main", Some("origin/main"), 3, 1));
    assert_eq!(codes(&s.staged), [("src/a.ts", "M"), ("new.ts", "R"), ("added.txt", "A")]);
    assert_eq!(codes(&s.unstaged), [("src/a.ts", "M"), ("notes.md", "U"), ("both.txt", "C"), ("gone.txt", "D")]);
    assert_eq!((s.staged[0].added, s.unstaged[0].added, s.unstaged[0].removed), (Some(2), Some(3), Some(1)));
    assert_eq!((s.staged[1].from.as_deref(), s.staged[1].added), (Some("old.ts"), Some(1)));
    assert_eq!((s.staged[2].added, s.unstaged[1].added), (None, None));
    assert_eq!(parse_status("## No commits yet on main\0", "", "", "").branch, "main");
    // a folder inside a repository sees its own paths
    assert_eq!(codes(&parse_status("## main\0 M web/app.ts\0", "", "", "web/").unstaged), [("app.ts", "M")]);
}

#[tokio::test]
async fn stage_unstage_and_discard_per_file_and_all() {
    let d = tempfile::tempdir().unwrap();
    let p = d.path();
    repo(p).await;
    write(p, "a.txt", "one\n");
    write(p, "b.txt", "bee\n");
    commit(p, "first", true).await.unwrap();
    write(p, "a.txt", "one\ntwo\n");
    write(p, "b.txt", "bee\nbuzz\n");
    write(p, "c.txt", "new\n");
    let st = status(p).await.unwrap();
    assert!(st.head && st.staged.is_empty());
    assert_eq!(codes(&st.unstaged), [("a.txt", "M"), ("b.txt", "M"), ("c.txt", "U")]);

    stage(p, &s(&["a.txt"])).await.unwrap();
    let st = status(p).await.unwrap();
    assert_eq!(codes(&st.staged), [("a.txt", "M")]);
    assert_eq!((st.staged[0].added, st.staged[0].removed), (Some(1), Some(0)));
    assert!(diff(p, "a.txt", true).await.unwrap().contains("+two"));
    assert!(diff(p, "a.txt", false).await.unwrap().is_empty());
    assert!(diff(p, "c.txt", false).await.unwrap().contains("+new"));

    // stage all and unstage all, as the panel sends them: every listed path
    stage(p, &s(&["b.txt", "c.txt"])).await.unwrap();
    assert_eq!(codes(&status(p).await.unwrap().staged), [("a.txt", "M"), ("b.txt", "M"), ("c.txt", "A")]);
    unstage(p, &s(&["c.txt"])).await.unwrap();
    assert_eq!(codes(&status(p).await.unwrap().unstaged), [("c.txt", "U")]);
    unstage(p, &s(&["a.txt", "b.txt"])).await.unwrap();
    let st = status(p).await.unwrap();
    assert!(st.staged.is_empty());
    assert_eq!(std::fs::read_to_string(p.join("a.txt")).unwrap(), "one\ntwo\n");

    // discard one file, then all: an untracked file is deleted, the rest go back
    discard(p, &s(&["a.txt"])).await.unwrap();
    assert_eq!(std::fs::read_to_string(p.join("a.txt")).unwrap(), "one\n");
    discard(p, &s(&["b.txt", "c.txt"])).await.unwrap();
    assert!(!p.join("c.txt").exists());
    assert_eq!(std::fs::read_to_string(p.join("b.txt")).unwrap(), "bee\n");
    let st = status(p).await.unwrap();
    assert!(st.staged.is_empty() && st.unstaged.is_empty());

    // discard goes back to what is staged, not to HEAD
    write(p, "a.txt", "staged\n");
    stage(p, &s(&["a.txt"])).await.unwrap();
    write(p, "a.txt", "later\n");
    discard(p, &s(&["a.txt"])).await.unwrap();
    assert_eq!(std::fs::read_to_string(p.join("a.txt")).unwrap(), "staged\n");
}

#[tokio::test]
async fn paths_stay_inside_the_folder_and_are_read_literally() {
    let d = tempfile::tempdir().unwrap();
    let p = d.path().join("work");
    std::fs::create_dir(&p).unwrap();
    repo(&p).await;
    write(&p, "a.txt", "one\n");
    write(&p, "[a].txt", "star\n");
    for bad in ["../x", "/etc/passwd"] {
        assert!(stage(&p, &s(&[bad])).await.is_err(), "{bad}");
        assert!(discard(&p, &s(&[bad])).await.is_err(), "{bad}");
        assert!(diff(&p, bad, false).await.is_err(), "{bad}");
    }
    assert!(stage(&p, &[]).await.is_err());
    // "[a].txt" is a file name, not a pattern for every text file
    stage(&p, &s(&["[a].txt"])).await.unwrap();
    assert_eq!(codes(&status(&p).await.unwrap().staged), [("[a].txt", "A")]);
    discard(&p, &s(&["a.txt"])).await.unwrap();
    assert!(!p.join("a.txt").exists() && p.join("[a].txt").exists());
}

#[tokio::test]
async fn unstage_works_before_the_first_commit() {
    let d = tempfile::tempdir().unwrap();
    let p = d.path();
    repo(p).await;
    write(p, "a.txt", "one\n");
    stage(p, &s(&["a.txt"])).await.unwrap();
    let st = status(p).await.unwrap();
    assert!(!st.head);
    assert_eq!(codes(&st.staged), [("a.txt", "A")]);
    unstage(p, &s(&["a.txt"])).await.unwrap();
    assert_eq!(codes(&status(p).await.unwrap().unstaged), [("a.txt", "U")]);
    assert_eq!(log(p, 0, 10).await.unwrap(), Page { commits: Vec::new(), more: false });
}

#[tokio::test]
async fn commit_takes_what_is_staged_or_everything() {
    let d = tempfile::tempdir().unwrap();
    let p = d.path();
    repo(p).await;
    write(p, "a.txt", "one\n");
    assert!(commit(p, "nothing staged", false).await.is_err());
    assert!(commit(p, " ", true).await.is_err());
    let hash = commit(p, "first", true).await.unwrap();
    assert!(!hash.is_empty());
    write(p, "a.txt", "one\ntwo\n");
    write(p, "b.txt", "new\n");
    stage(p, &s(&["b.txt"])).await.unwrap();
    // the model is shown what the commit takes: only the staged file
    let (d1, new) = draft_input(p).await.unwrap();
    assert!(d1.contains("+new") && !d1.contains("+two") && new.is_empty());
    commit(p, "staged only", false).await.unwrap();
    let st = status(p).await.unwrap();
    assert!(st.staged.is_empty());
    assert_eq!(codes(&st.unstaged), [("a.txt", "M")]);
    write(p, "c.txt", "see\n");
    let (d2, new) = draft_input(p).await.unwrap();
    assert!(d2.contains("+two") && new == ["c.txt"]);
    commit(p, "the rest", true).await.unwrap();
    let st = status(p).await.unwrap();
    assert!(st.staged.is_empty() && st.unstaged.is_empty());
    assert_eq!(log(p, 0, 10).await.unwrap().commits.len(), 3);
}

#[tokio::test]
async fn history_comes_a_page_at_a_time_with_each_commits_files() {
    let d = tempfile::tempdir().unwrap();
    let p = d.path();
    repo(p).await;
    for i in 0..5 {
        write(p, "a.txt", &format!("{i}\n"));
        write(p, &format!("f{i}.txt"), "x\n");
        commit(p, &format!("change {i}\n\nwhy {i}"), true).await.unwrap();
    }
    let first = log(p, 0, 2).await.unwrap();
    assert!(first.more);
    assert_eq!(first.commits.iter().map(|c| c.subject.as_str()).collect::<Vec<_>>(), ["change 4", "change 3"]);
    let c = &first.commits[0];
    assert_eq!((c.body.as_str(), c.author.as_str(), c.unpushed), ("why 4", "Test", false));
    assert!(c.hash.starts_with(&c.short) && c.when > 0);
    let last = log(p, 4, 2).await.unwrap();
    assert!(!last.more);
    assert_eq!(last.commits.iter().map(|c| c.subject.as_str()).collect::<Vec<_>>(), ["change 0"]);

    let files = show(p, &c.hash).await.unwrap();
    assert_eq!(
        files.iter().map(|f| (f.path.as_str(), f.code.as_str(), f.added)).collect::<Vec<_>>(),
        [("a.txt", "M", Some(1)), ("f4.txt", "A", Some(1))]
    );
    let root = show(p, &last.commits[0].hash).await.unwrap();
    assert_eq!(root.len(), 2);
    let d = commit_diff(p, &c.short, "a.txt").await.unwrap();
    assert!(d.contains("-3") && d.contains("+4"));
    assert!(show(p, "--all").await.is_err() && show(p, "HEAD").await.is_err());
    assert!(commit_diff(p, &c.hash, "../a.txt").await.is_err());
}

#[tokio::test]
async fn branches_are_listed_created_and_switched() {
    let d = tempfile::tempdir().unwrap();
    let p = d.path();
    repo(p).await;
    write(p, "a.txt", "one\n");
    let first = commit(p, "first", true).await.unwrap();
    write(p, "a.txt", "two\n");
    commit(p, "second", true).await.unwrap();

    switch(p, "topic", true, None).await.unwrap();
    assert_eq!(status(p).await.unwrap().branch, "topic");
    switch(p, "old", true, Some(&first)).await.unwrap();
    assert_eq!(std::fs::read_to_string(p.join("a.txt")).unwrap(), "one\n");
    // uncommitted changes come along to the next branch
    write(p, "b.txt", "wip\n");
    switch(p, "main", false, None).await.unwrap();
    let st = status(p).await.unwrap();
    assert_eq!((st.branch.as_str(), codes(&st.unstaged)), ("main", vec![("b.txt", "U")]));
    let b = branches(p).await.unwrap();
    let mut names: Vec<&str> = b.local.iter().map(|b| b.name.as_str()).collect();
    names.sort();
    assert_eq!(names, ["main", "old", "topic"]);
    assert!(b.local.iter().find(|b| b.name == "main").unwrap().current);
    assert!(b.remote.is_empty());
    for bad in ["", "-x", "a..b", "has space"] {
        assert!(switch(p, bad, true, None).await.is_err(), "{bad}");
    }
    assert!(switch(p, "nope", false, None).await.is_err());
    assert!(switch(p, "x", true, Some("HEAD~1")).await.is_err());
}

#[tokio::test]
async fn files_the_system_leaves_stay_out_until_git_tracks_them() {
    let d = tempfile::tempdir().unwrap();
    let p = d.path().join("work");
    std::fs::create_dir_all(p.join("sub")).unwrap();
    repo(&p).await;
    for f in ["a.txt", ".DS_Store", "sub/.DS_Store", "sub/Thumbs.db"] {
        write(&p, f, "one\n");
    }
    assert_eq!(codes(&status(&p).await.unwrap().unstaged), [("a.txt", "U")]);
    commit(&p, "first", true).await.unwrap();
    assert_eq!(git(&p, &["ls-files"]).await.unwrap(), "a.txt\n");
    assert!(p.join("sub/.DS_Store").exists());
    // one that is tracked shows and commits like any file
    git(&p, &["add", ".DS_Store"]).await.unwrap();
    commit(&p, "kept on purpose", false).await.unwrap();
    write(&p, ".DS_Store", "two\n");
    assert_eq!(codes(&status(&p).await.unwrap().unstaged), [(".DS_Store", "M")]);
    commit(&p, "changed", true).await.unwrap();
    assert!(status(&p).await.unwrap().unstaged.is_empty());
}

#[tokio::test]
async fn push_fetch_pull_undo_and_remote_branches() {
    let d = tempfile::tempdir().unwrap();
    let (p, remote, other) = (d.path().join("work"), d.path().join("remote.git"), d.path().join("other"));
    std::fs::create_dir(&p).unwrap();
    git(d.path(), &["init", "-q", "--bare", "-b", "main", remote.to_str().unwrap()]).await.unwrap();
    repo(&p).await;
    git(&p, &["remote", "add", "origin", remote.to_str().unwrap()]).await.unwrap();
    write(&p, "a.txt", "one\n");
    commit(&p, "first", true).await.unwrap();
    push(&p).await.unwrap();
    let s1 = status(&p).await.unwrap();
    assert_eq!((s1.upstream.as_deref(), s1.remote), (Some("origin/main"), true));
    // a pushed commit is not taken back
    assert!(undo(&p).await.is_err());
    write(&p, "a.txt", "two\n");
    commit(&p, "second", true).await.unwrap();
    let page = log(&p, 0, 10).await.unwrap();
    assert_eq!(page.commits.iter().map(|c| c.unpushed).collect::<Vec<_>>(), [true, false]);
    assert_eq!(status(&p).await.unwrap().ahead, 1);
    // undo keeps the commit's change, staged
    undo(&p).await.unwrap();
    let st = status(&p).await.unwrap();
    assert_eq!((codes(&st.staged), st.ahead), (vec![("a.txt", "M")], 0));
    commit(&p, "second again", false).await.unwrap();
    push(&p).await.unwrap();
    assert_eq!(status(&p).await.unwrap().ahead, 0);

    // someone else pushes a commit and a branch; fetch sees them, pull brings the commit, switch tracks the branch
    git(d.path(), &["clone", "-q", remote.to_str().unwrap(), other.to_str().unwrap()]).await.unwrap();
    git(&other, &["config", "user.name", "Other"]).await.unwrap();
    git(&other, &["config", "user.email", "other@example.com"]).await.unwrap();
    write(&other, "a.txt", "three\n");
    commit(&other, "third", true).await.unwrap();
    git(&other, &["push", "-q"]).await.unwrap();
    git(&other, &["push", "-q", "origin", "HEAD:refs/heads/feature"]).await.unwrap();
    fetch(&p).await.unwrap();
    assert_eq!(status(&p).await.unwrap().behind, 1);
    assert_eq!(branches(&p).await.unwrap().remote.iter().filter(|r| *r == "origin/feature").count(), 1);
    pull(&p).await.unwrap();
    assert_eq!(std::fs::read_to_string(p.join("a.txt")).unwrap(), "three\n");
    switch(&p, "origin/feature", false, None).await.unwrap();
    let st = status(&p).await.unwrap();
    assert_eq!((st.branch.as_str(), st.upstream.as_deref()), ("feature", Some("origin/feature")));

    // stash puts every change away, untracked files too
    write(&p, "a.txt", "dirty\n");
    write(&p, "n.txt", "new\n");
    stash(&p).await.unwrap();
    let st = status(&p).await.unwrap();
    assert!(st.staged.is_empty() && st.unstaged.is_empty());
}

#[tokio::test]
async fn a_folder_inside_a_repository_sees_only_its_own_files() {
    let d = tempfile::tempdir().unwrap();
    let root = d.path();
    repo(root).await;
    std::fs::create_dir(root.join("web")).unwrap();
    write(root, "top.txt", "top\n");
    write(&root.join("web"), "app.ts", "one\n");
    commit(root, "first", true).await.unwrap();
    write(root, "top.txt", "changed\n");
    write(&root.join("web"), "app.ts", "two\n");
    let p = root.join("web");
    let st = status(&p).await.unwrap();
    assert_eq!(codes(&st.unstaged), [("app.ts", "M")]);
    assert_eq!(st.unstaged[0].added, Some(1));
    stage(&p, &s(&["app.ts"])).await.unwrap();
    assert!(diff(&p, "app.ts", true).await.unwrap().contains("+two"));
    commit(&p, "web only", true).await.unwrap();
    // the change outside the folder is left as it was
    assert_eq!(codes(&status(root).await.unwrap().unstaged), [("top.txt", "M")]);
    let head = &log(&p, 0, 1).await.unwrap().commits[0];
    assert_eq!(show(&p, &head.hash).await.unwrap().iter().map(|f| f.path.as_str()).collect::<Vec<_>>(), ["app.ts"]);
}

#[tokio::test]
async fn subfolder_commit_leaves_unseen_staging_alone() {
    let d = tempfile::tempdir().unwrap();
    let root = d.path();
    repo(root).await;
    let web = root.join("web");
    std::fs::create_dir(&web).unwrap();
    write(root, "outside.txt", "one\n");
    write(&web, "inside.txt", "one\n");
    commit(root, "initial", true).await.unwrap();
    write(root, "outside.txt", "two\n");
    stage(root, &s(&["outside.txt"])).await.unwrap();
    write(&web, "inside.txt", "two\n");
    let visible = status(&web).await.unwrap();
    assert!(visible.staged.is_empty());
    assert_eq!(visible.unstaged.len(), 1);
    for all in [true, false] {
        assert!(commit(&web, "only web", all).await.unwrap_err().contains("outside"));
        let staged = git(root, &["diff", "--cached", "--name-only"]).await.unwrap();
        assert_eq!(staged.trim(), "outside.txt");
    }
    unstage(root, &s(&["outside.txt"])).await.unwrap();
    commit(&web, "only web", true).await.unwrap();
    let taken = git(root, &["show", "--name-only", "--format=", "HEAD"]).await.unwrap();
    assert_eq!(taken.trim(), "web/inside.txt");
}
