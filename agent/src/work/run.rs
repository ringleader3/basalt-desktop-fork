//! Commands in a folder, after approval: the user's shell, a time limit, and the output kept to a size the model reads.
use std::path::Path;
use std::time::{Duration, Instant};

use serde::Serialize;
use tokio_util::sync::CancellationToken;

/// What a command may use: the time it runs (None is no limit; Stop still ends it) and the output the result keeps.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Limits {
    pub timeout: Option<Duration>,
    pub output_max: usize,
}

#[derive(Serialize, Debug)]
pub struct Ran {
    pub command: String,
    /// The exit code; None when the command was stopped (at the time limit or by the user) or ended by a signal.
    pub exit: Option<i32>,
    pub output: String,
    pub seconds: f64,
    pub timed_out: bool,
    /// The user pressed stop while it ran.
    pub stopped: bool,
}

/// The head and tail of `s` when it is longer than `max` bytes, with a line saying how much was left out.
pub fn clip(s: &str, max: usize) -> String {
    if s.len() <= max {
        return s.to_string();
    }
    let mut head = max / 4;
    while !s.is_char_boundary(head) {
        head -= 1;
    }
    let mut tail = s.len() - (max - head);
    while !s.is_char_boundary(tail) {
        tail += 1;
    }
    format!("{}\n[... {} bytes left out ...]\n{}", &s[..head], tail - head, &s[tail..])
}

/// How long the command's processes get to leave after the polite signal before they are killed.
#[cfg(unix)]
const GRACE: Duration = Duration::from_secs(2);

/// Why `command` cannot run as written, said to the model before the user is asked. cmd runs the first line it is given
/// and drops the rest without an error.
pub fn refused(command: &str) -> Option<&'static str> {
    (cfg!(windows) && command.contains(['\n', '\r']))
        .then_some("cmd runs one line only: join the commands with &&, or write a script file and run that")
}

#[cfg(unix)]
fn shell(command: &str) -> tokio::process::Command {
    let mut c = tokio::process::Command::new("sh");
    c.args(["-c", command]);
    c
}

/// An app opened from Finder or the Dock gets only the system folders in `PATH`, so tools the user installed (Homebrew's,
/// for one) are missing. The user's login shell knows them.
#[cfg(target_os = "macos")]
mod login_path {
    use std::{process::Stdio, time::Duration};

    /// Precedes the value, since startup files may print lines of their own.
    const MARK: &str = "basalt-path:";
    /// A startup file that waits for something must not hold up the command.
    const LIMIT: Duration = Duration::from_secs(5);

    /// The login shell's `PATH`, read once. None leaves the one the Agent was started with.
    pub async fn get() -> Option<&'static str> {
        static PATH: tokio::sync::OnceCell<Option<String>> = tokio::sync::OnceCell::const_new();
        PATH.get_or_init(|| async {
            let shell = std::env::var("SHELL").unwrap_or_else(|_| "/bin/zsh".into());
            read(&shell, LIMIT)
                .await
                .inspect_err(|e| eprintln!("basalt-agent: commands keep the app's PATH: {shell}: {e}"))
                .ok()
        })
        .await
        .as_deref()
    }

    /// A login shell but not an interactive one: the interactive startup file is written for a terminal, and what it
    /// touches, the user's protected folders included, would be asked for in the app's name.
    pub async fn read(shell: &str, limit: Duration) -> Result<String, String> {
        let mut cmd = tokio::process::Command::new(shell);
        cmd.args(["-l", "-c", &format!("printf '\\n{MARK}'; /usr/bin/printenv PATH")])
            .stdin(Stdio::null())
            .stderr(Stdio::null())
            .process_group(0)
            .kill_on_drop(true);
        let out = tokio::time::timeout(limit, cmd.output())
            .await
            .map_err(|_| format!("no answer after {} s", limit.as_secs()))?
            .map_err(|e| e.to_string())?;
        let text = String::from_utf8_lossy(&out.stdout);
        let path = text.lines().find_map(|line| line.strip_prefix(MARK)).filter(|path| !path.is_empty());
        path.map(str::to_owned).ok_or_else(|| "it printed no PATH".into())
    }
}

/// cmd reads the rest of its line as the command. `arg` would put a backslash before each quote in it, which cmd does
/// not undo; with /S it takes off the outer quotes and leaves the command as it was written.
#[cfg(windows)]
fn shell(command: &str) -> tokio::process::Command {
    let mut c = tokio::process::Command::new("cmd");
    c.raw_arg(format!("/S /C \"{command}\""));
    c
}

/// Run `command` in `dir` with the user's shell. Output, stdout and stderr as they come, goes to `out` piece by piece
/// while the command runs, so a screen can follow it; the result keeps it whole (clipped). The command ends at the
/// time limit (when it has one) or when `cancel` fires (the user pressed stop): its whole process tree is ended, and the result says
/// which, with the output so far.
pub async fn run(
    dir: &Path,
    command: &str,
    limits: &Limits,
    cancel: &CancellationToken,
    out: &(dyn Fn(&str) + Sync),
) -> Result<Ran, String> {
    use std::process::Stdio;
    use tokio::io::AsyncReadExt;
    let start = Instant::now();
    let ran = |text: String, exit: Option<i32>, timed_out: bool, stopped: bool| Ran {
        command: command.to_string(),
        exit,
        output: clip(&text, limits.output_max),
        seconds: start.elapsed().as_secs_f64(),
        timed_out,
        stopped,
    };
    if cancel.is_cancelled() {
        return Ok(ran(STOPPED.into(), None, false, true));
    }
    let mut cmd = shell(command);
    #[cfg(target_os = "macos")]
    if let Some(path) = login_path::get().await {
        cmd.env("PATH", path);
    }
    cmd.current_dir(dir).stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::piped()).kill_on_drop(true);
    // its own process group, so the whole tree can be signalled at once
    #[cfg(unix)]
    cmd.process_group(0);
    let mut child = cmd.spawn().map_err(|e| format!("{command}: {e}"))?;
    let (mut so, mut se) = (child.stdout.take().expect("piped"), child.stderr.take().expect("piped"));
    let mut text = String::new();
    let (mut a, mut b) = ([0u8; 8192], [0u8; 8192]);
    let (mut so_open, mut se_open) = (true, true);
    // without a time limit the deadline is far away and its branches are off
    let limited = limits.timeout.is_some();
    let deadline = tokio::time::sleep(limits.timeout.unwrap_or(Duration::from_secs(365 * 86_400)));
    tokio::pin!(deadline);
    let (mut timed_out, mut stopped) = (false, false);
    while so_open || se_open {
        let piece = tokio::select! {
            r = so.read(&mut a), if so_open => match r { Ok(0) | Err(_) => { so_open = false; continue } Ok(n) => String::from_utf8_lossy(&a[..n]).into_owned() },
            r = se.read(&mut b), if se_open => match r { Ok(0) | Err(_) => { se_open = false; continue } Ok(n) => String::from_utf8_lossy(&b[..n]).into_owned() },
            _ = &mut deadline, if limited => { timed_out = true; break }
            _ = cancel.cancelled() => { stopped = true; break }
        };
        out(&piece);
        text.push_str(&piece);
    }
    let mut exit = None;
    if !timed_out && !stopped {
        // the pipes are closed; the shell may still be finishing
        tokio::select! {
            s = child.wait() => exit = s.map_err(|e| format!("{command}: {e}"))?.code(),
            _ = &mut deadline, if limited => timed_out = true,
            _ = cancel.cancelled() => stopped = true,
        }
    }
    if timed_out || stopped {
        end_tree(&mut child).await;
        let note = if stopped {
            STOPPED.to_string()
        } else {
            format!("stopped after {} s", limits.timeout.map_or(0, |t| t.as_secs()))
        };
        if !text.is_empty() && !text.ends_with('\n') {
            text.push('\n');
        }
        text.push_str(&note);
        out(&format!("\n{note}"));
    }
    Ok(ran(text, exit, timed_out, stopped))
}

pub const STOPPED: &str = "stopped by the user";

/// End the command's whole tree: the polite signal first, a short grace, then the kill. Orphans of the shell
/// (servers, sleeps, background jobs) go with it, so none keeps the output pipes open.
#[cfg(unix)]
async fn end_tree(child: &mut tokio::process::Child) {
    let Some(pgid) = child.id().map(|p| p as libc::pid_t) else {
        return; // already reaped
    };
    // SAFETY: kill(2) on a process group this function created; no memory is touched.
    let alive = |sig: libc::c_int| unsafe { libc::kill(-pgid, sig) == 0 };
    alive(libc::SIGTERM);
    let until = Instant::now() + GRACE;
    while Instant::now() < until {
        let _ = child.try_wait(); // reap the shell, so its group is not kept by a zombie
        if !alive(0) {
            return;
        }
        tokio::time::sleep(Duration::from_millis(25)).await;
    }
    alive(libc::SIGKILL);
    let _ = child.wait().await;
}

/// `taskkill /T /F` ends the shell and everything it started. (A Job Object would also catch processes that leave
/// the tree, but its Win32 calls cannot be built or tried from this box.)
#[cfg(windows)]
async fn end_tree(child: &mut tokio::process::Child) {
    if let Some(pid) = child.id() {
        let _ = tokio::process::Command::new("taskkill")
            .args(["/T", "/F", "/PID", &pid.to_string()])
            .stdin(std::process::Stdio::null())
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .status()
            .await;
    }
    let _ = child.kill().await;
}

/// A short line for a finished command: the test count when its output reports one ("12 passed"), else its exit.
pub fn summary(output: &str, exit: Option<i64>, timed_out: bool, stopped: bool) -> String {
    let passed = last_count(output, "passed");
    let failed = last_count(output, "failed").filter(|n| *n > 0);
    match (passed, failed, exit) {
        (_, Some(f), _) => format!("{f} failed"),
        (Some(p), None, Some(0)) => format!("{p} passed"),
        (_, _, Some(c)) => format!("exit {c}"),
        _ if stopped => "stopped".into(),
        _ if timed_out => "stopped at the time limit".into(),
        _ => "ended by a signal".into(),
    }
}

/// The number before the last `word` in `text` ("12 passed;" in cargo, "Tests: 3 passed" in jest, "5 passed" in pytest).
fn last_count(text: &str, word: &str) -> Option<u64> {
    let at = text.rmatch_indices(word).find_map(|(i, _)| {
        let before = text[..i].trim_end();
        let digits: String = before.chars().rev().take_while(char::is_ascii_digit).collect();
        (!digits.is_empty() && before.len() < i).then(|| digits.chars().rev().collect::<String>())
    })?;
    at.parse().ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The limits the tests run with: ten minutes, 16 KB.
    pub(crate) const LIMITS: Limits = Limits { timeout: Some(Duration::from_secs(600)), output_max: 16 << 10 };

    #[test]
    fn long_output_keeps_head_and_tail() {
        let s = "a".repeat(100) + &"b".repeat(100);
        let c = clip(&s, 40);
        assert!(c.starts_with("aaaaaaaaaa\n[... 160 bytes left out ...]\n"));
        assert!(c.ends_with(&"b".repeat(30)));
        assert_eq!(clip("short", 40), "short");
    }

    #[tokio::test]
    async fn runs_in_the_folder_with_a_time_limit() {
        let d = tempfile::tempdir().unwrap();
        std::fs::write(d.path().join("here.txt"), "x").unwrap();
        let list = if cfg!(windows) { "dir /b" } else { "ls" };
        let seen = std::sync::Mutex::new(String::new());
        let r = run(d.path(), list, &LIMITS, &CancellationToken::new(), &|p| seen.lock().unwrap().push_str(p))
            .await
            .unwrap();
        assert_eq!(r.exit, Some(0));
        assert!(r.output.contains("here.txt"));
        assert!(seen.lock().unwrap().contains("here.txt"));
        let slow = if cfg!(windows) { "ping -n 5 127.0.0.1" } else { "sleep 5" };
        let r = run(
            d.path(),
            slow,
            &Limits { timeout: Some(Duration::from_millis(200)), ..LIMITS },
            &CancellationToken::new(),
            &|_| {},
        )
        .await
        .unwrap();
        assert!(r.timed_out && r.exit.is_none() && !r.stopped);
        assert!(r.output.contains("stopped after 0 s"));
    }

    #[tokio::test]
    async fn quotes_in_a_command_reach_the_shell_as_written() {
        let d = tempfile::tempdir().unwrap();
        std::fs::create_dir(d.path().join("a folder")).unwrap();
        std::fs::write(d.path().join("a folder/here.txt"), "x").unwrap();
        let cases = if cfg!(windows) {
            [
                (r#"dir /b "a folder""#, "here.txt"),
                (r#"powershell -NoProfile -Command "$x = 2 + 3; Write-Output $x""#, "5"),
                (r#""%ComSpec%" /C echo "a b""#, r#""a b""#),
            ]
        } else {
            [(r#"ls "a folder""#, "here.txt"), (r#"sh -c "echo \$((2 + 3))""#, "5"), (r#"echo '"a b"'"#, r#""a b""#)]
        };
        for (command, said) in cases {
            let r = run(d.path(), command, &LIMITS, &CancellationToken::new(), &|_| {}).await.unwrap();
            assert_eq!((r.exit, r.output.trim()), (Some(0), said), "{command}");
        }
    }

    #[tokio::test]
    async fn a_command_of_two_lines_runs_whole_or_not_at_all() {
        let d = tempfile::tempdir().unwrap();
        let two = "echo one\necho two";
        let r = run(d.path(), two, &LIMITS, &CancellationToken::new(), &|_| {}).await.unwrap();
        assert_eq!(r.output.contains("two"), refused(two).is_none(), "{}", r.output);
        assert!(refused("echo one && echo two").is_none());
    }

    #[tokio::test]
    async fn output_is_clipped_to_the_limit_and_no_time_limit_means_no_deadline() {
        let d = tempfile::tempdir().unwrap();
        let big = if cfg!(windows) { "for /L %i in (1,1,200) do @echo line %i of output" } else { "seq 1 2000" };
        let r = run(d.path(), big, &Limits { output_max: 200, ..LIMITS }, &CancellationToken::new(), &|_| {})
            .await
            .unwrap();
        assert!(r.output.contains("bytes left out") && r.output.len() < 300, "{}", r.output.len());
        // with no limit a command outlasting what would have been a deadline finishes by itself
        let slow = if cfg!(windows) { "ping -n 2 127.0.0.1" } else { "sleep 1" };
        let free = Limits { timeout: None, ..LIMITS };
        let r = run(d.path(), slow, &free, &CancellationToken::new(), &|_| {}).await.unwrap();
        assert_eq!((r.exit, r.timed_out, r.stopped), (Some(0), false, false));
    }

    #[cfg(target_os = "macos")]
    #[tokio::test]
    async fn the_login_shell_gives_its_path_past_chatter_and_a_stuck_one_is_given_up() {
        use std::os::unix::fs::PermissionsExt;
        let d = tempfile::tempdir().unwrap();
        // a stand-in shell: its "startup file" comes first, then it runs the command after -c
        let shell = |name: &str, startup: &str| {
            let file = d.path().join(name);
            std::fs::write(&file, format!("#!/bin/sh\n{startup}\neval \"$3\"\n")).unwrap();
            std::fs::set_permissions(&file, std::fs::Permissions::from_mode(0o755)).unwrap();
            file.display().to_string()
        };
        let limit = Duration::from_secs(5);
        let chatty = shell("chatty", "printf 'Welcome back'; export PATH=/opt/tools/bin:/usr/bin");
        assert_eq!(login_path::read(&chatty, limit).await.unwrap(), "/opt/tools/bin:/usr/bin");
        let silent = shell("silent", "exit 0");
        assert!(login_path::read(&silent, limit).await.is_err());
        let stuck = shell("stuck", "sleep 1000");
        let t = Instant::now();
        assert!(login_path::read(&stuck, Duration::from_millis(300)).await.is_err());
        assert!(t.elapsed() < Duration::from_secs(3));
        assert!(login_path::read("/no/such/shell", limit).await.is_err());
    }

    #[cfg(unix)]
    mod stop {
        use super::*;

        /// Stop `command` after `after`; the result and how long the stop took.
        async fn stopped(command: &str, after: Duration, limits: Limits) -> (Ran, Duration) {
            let d = tempfile::tempdir().unwrap();
            let cancel = CancellationToken::new();
            let c2 = cancel.clone();
            tokio::spawn(async move {
                tokio::time::sleep(after).await;
                c2.cancel();
            });
            let t = Instant::now();
            let r = run(d.path(), command, &limits, &cancel, &|_| {}).await.unwrap();
            (r, t.elapsed())
        }

        fn gone(pid: i32) -> bool {
            // SAFETY: signal 0 only checks that the group exists.
            unsafe { libc::kill(-pid, 0) != 0 }
        }

        /// Whether the group is empty within a moment (the kernel takes a beat to reap the killed).
        async fn group_ends(pgid: i32) -> bool {
            let until = Instant::now() + Duration::from_secs(3);
            while !gone(pgid) && Instant::now() < until {
                tokio::time::sleep(Duration::from_millis(50)).await;
            }
            gone(pgid)
        }

        #[tokio::test]
        async fn stop_ends_a_long_command_at_once_and_keeps_its_output() {
            let (r, took) = stopped("echo before; sleep 1000", Duration::from_millis(300), LIMITS).await;
            assert!(took < Duration::from_secs(5), "took {took:?}");
            assert!(r.stopped && !r.timed_out && r.exit.is_none());
            assert!(r.output.starts_with("before\n") && r.output.ends_with(STOPPED), "{}", r.output);
        }

        #[tokio::test]
        async fn stop_still_ends_a_command_that_has_no_time_limit() {
            let (r, took) =
                stopped("echo before; sleep 1000", Duration::from_millis(300), Limits { timeout: None, ..LIMITS })
                    .await;
            assert!(took < Duration::from_secs(5) && r.stopped && !r.timed_out, "{took:?}");
        }

        #[tokio::test]
        async fn stop_before_the_start_runs_nothing() {
            let d = tempfile::tempdir().unwrap();
            let cancel = CancellationToken::new();
            cancel.cancel();
            let r = run(d.path(), "touch ran", &LIMITS, &cancel, &|_| {}).await.unwrap();
            assert!(r.stopped && !d.path().join("ran").exists());
        }

        #[tokio::test]
        async fn stop_and_timeout_end_background_children_too() {
            for stop in [true, false] {
                // the shell prints its group id, starts a background sleep and waits on another
                let cmd = "echo $$; sleep 1000 & sleep 1000";
                let (after, limits) = if stop {
                    (Duration::from_millis(400), LIMITS)
                } else {
                    (Duration::from_secs(3600), Limits { timeout: Some(Duration::from_millis(400)), ..LIMITS })
                };
                let (r, took) = stopped(cmd, after, limits).await;
                assert!(took < Duration::from_secs(5), "took {took:?}");
                assert_eq!((r.stopped, r.timed_out), (stop, !stop));
                let pgid: i32 = r.output.lines().next().unwrap().parse().unwrap();
                assert!(group_ends(pgid).await, "processes of group {pgid} survived (stop: {stop})");
            }
        }

        #[tokio::test]
        async fn a_command_that_ignores_the_polite_signal_is_killed_after_the_grace() {
            let (r, took) =
                stopped("trap '' TERM; echo $$; while true; do sleep 1; done", Duration::from_millis(400), LIMITS)
                    .await;
            assert!(r.stopped);
            assert!(took >= GRACE && took < GRACE + Duration::from_secs(3), "took {took:?}");
            assert!(group_ends(r.output.lines().next().unwrap().parse().unwrap()).await);
        }
    }

    #[test]
    fn a_test_run_is_summed_up_by_its_counts() {
        assert_eq!(summary("test result: ok. 12 passed; 0 failed; finished", Some(0), false, false), "12 passed");
        assert_eq!(summary("Tests:       2 failed, 7 passed, 9 total", Some(1), false, false), "2 failed");
        assert_eq!(summary("all good", Some(0), false, false), "exit 0");
        assert_eq!(summary("nothing passed here", Some(3), false, false), "exit 3");
        assert_eq!(summary("", None, true, false), "stopped at the time limit");
        assert_eq!(summary("", None, false, true), "stopped");
    }
}
