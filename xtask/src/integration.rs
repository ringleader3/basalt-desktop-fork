// The session test runs against loopback with its own Manager, fake engine and Git project.
use super::*;
use serde_json::json;
use std::{
    collections::BTreeMap,
    io::{BufRead, BufReader, Write},
    net::TcpListener,
    process::Stdio,
    sync::{Arc, Mutex},
    thread::sleep,
    time::Duration,
};

/// A proxy that lets nothing out and counts what was asked for, by host.
struct Closed {
    url: String,
    asked: Arc<Mutex<BTreeMap<String, usize>>>,
}
impl Closed {
    fn start() -> Result<Self> {
        let listener = TcpListener::bind(("127.0.0.1", 0))?;
        let url = format!("http://{}", listener.local_addr()?);
        let asked = Arc::<Mutex<BTreeMap<_, _>>>::default();
        let seen = asked.clone();
        std::thread::spawn(move || {
            for mut stream in listener.incoming().flatten() {
                let _ = stream.set_read_timeout(Some(Duration::from_secs(5)));
                let mut lines = BufReader::new(&stream).lines().map_while(std::io::Result::ok);
                let first = lines.next().unwrap_or_default();
                lines.find(|line| line.is_empty());
                let host = first.split(' ').nth(1).unwrap_or("?").to_owned();
                *seen.lock().unwrap().entry(host).or_default() += 1;
                let _ = stream.write_all(b"HTTP/1.1 502 Bad Gateway\r\nContent-Length: 0\r\nConnection: close\r\n\r\n");
            }
        });
        Ok(Self { url, asked })
    }
    fn report(&self) {
        for (host, times) in &*self.asked.lock().unwrap() {
            eprintln!("Kept from the internet: {host}, {times} times");
        }
    }
}

fn fixture(root: &Path, bin: &Path) -> Result<u16> {
    for dir in [
        "profile",
        "work",
        "data/engines/v9.0.1/bin",
        "data/engines/v9.0.1/docs/models",
        "data/models/Remote packs",
        "data/cuda/13.1.0.3",
    ] {
        fs::create_dir_all(root.join(dir))?;
    }
    let listen = || TcpListener::bind(("127.0.0.1", 0));
    let manager = listen()?;
    let engine = listen()?;
    let port = manager.local_addr()?.port();
    let data = root.join("data");
    let model = data.join("models").join("fake.basalt");
    let name = format!("basalt{EXE}");
    fs::copy(bin.join(&name), data.join("engines/v9.0.1/bin").join(name))?;
    fs::write(data.join("engines/active"), "v9.0.1")?;
    fs::write(
        data.join("engines/v9.0.1/docs/models/models.json"),
        json!({
            "models":[{"id":"fake","name":"Fixture","input":["text"],"maxContext":131072}]
        })
        .to_string(),
    )?;
    fs::write(data.join("cuda/13.1.0.3/.complete"), "")?;
    fs::write(&model, b"fixture pack")?;
    fs::write(data.join("models/fake.basalt.part"), "fixture")?;
    fs::write(data.join("models/fake.basalt.part.ranges"), "fixture\n0 7 7\n")?;
    fs::write(data.join("basalt_config.json"), json!({"models":[{"alias":"fake","model":model}]}).to_string())?;
    fs::write(
        data.join("manager.json"),
        json!({
            "port":port,"engine_port":engine.local_addr()?.port(),"lan":false,"name":"Test server",
            "model_dirs":[{"path":data.join("models"),"writable":true}]
        })
        .to_string(),
    )?;
    let work = root.join("work");
    fs::write(work.join("greet.txt"), "Hello world\n")?;
    for args in [
        &["init", "--quiet"][..],
        &["add", "greet.txt"],
        &["-c", "user.name=Fixture", "-c", "user.email=fixture@example.invalid", "commit", "-qm", "Initial greeting"],
    ] {
        run(Command::new("git")
            .current_dir(&work)
            .args(["-c", "core.hooksPath=../empty-hooks", "-c", "commit.gpgSign=false"])
            .args(args))?;
    }
    Ok(port)
}

fn pairing_code(output: &str) -> Option<&str> {
    output.lines().map(str::trim).find(|line| {
        let groups: Vec<_> = line.split(' ').collect();
        groups.len() == 3
            && groups
                .iter()
                .all(|part| part.len() == 3 && part.bytes().all(|b| b.is_ascii_uppercase() || b.is_ascii_digit()))
    })
}

pub fn test(target: &Path) -> Result<()> {
    // Run from a git hook, git exports GIT_DIR, GIT_INDEX_FILE and friends for the repository being committed. The
    // fixture's git and the Agent's git would inherit them and act on that repository instead of the fixture.
    for (key, _) in std::env::vars_os().filter(|(k, _)| k.to_string_lossy().starts_with("GIT_")).collect::<Vec<_>>() {
        // SAFETY: xtask is single-threaded here; no other thread reads the environment.
        unsafe { std::env::remove_var(key) };
    }
    run(cargo("build").args(["-p", "basalt-manager", "-p", "basalt-fake-engine"]))?;
    let bin = target.join("debug");
    let temp = tempfile::Builder::new().prefix("basalt-session-").tempdir()?;
    let root = temp.path().canonicalize()?;
    // Expand short names, then match the directory browser's ordinary drive paths.
    #[cfg(windows)]
    let root = match root.to_str().and_then(|s| s.strip_prefix(r"\\?\")) {
        Some(path) if !path.starts_with("UNC") => std::path::PathBuf::from(path),
        _ => root,
    };
    let port = fixture(&root, &bin)?;
    let outside = Closed::start()?;
    // The Manager looks for its autostart in the home folder when it removes itself: give it an empty one.
    fs::create_dir_all(root.join("home"))?;
    let command = || {
        let mut cmd = Command::new(bin.join(format!("basalt-manager{EXE}")));
        cmd.arg("--data-dir").arg(root.join("data")).stdin(Stdio::null());
        cmd.env("HOME", root.join("home")).env_remove("XDG_CONFIG_HOME");
        cmd.env("HTTPS_PROXY", &outside.url).env("NO_PROXY", "127.0.0.1,localhost");
        cmd
    };
    let mut manager = ChildGuard(command().arg("serve").stdout(Stdio::null()).spawn()?);
    for _ in 0..60 {
        ensure!(manager.0.try_wait()?.is_none(), "Isolated Manager stopped");
        let output = command().arg("code").output()?;
        if output.status.success()
            && let Some(code) = pairing_code(&String::from_utf8_lossy(&output.stdout))
        {
            run(cargo("test")
                .args(["-p", DESKTOP, "--test", "session", "--", "--ignored", "--nocapture"])
                .env("BASALT_E2E_USER_DATA", root.join("profile"))
                .env("E2E_WORK_DIR", root.join("work"))
                .env("E2E_BOX_CODE", code)
                .env("E2E_BOX_PORT", port.to_string())
                .env("HTTPS_PROXY", &outside.url)
                .env("NO_PROXY", "127.0.0.1,localhost"))?;
            outside.report();
            return removed(&mut manager, &root.join("data"));
        }
        sleep(Duration::from_millis(150));
    }
    bail!("The isolated Manager did not start")
}

/// After the session removed Basalt from the box, its Manager has exited and only the models are left.
fn removed(manager: &mut ChildGuard, data: &Path) -> Result<()> {
    for _ in 0..100 {
        if manager.0.try_wait()?.is_some() {
            let left: Vec<_> = fs::read_dir(data)?.map(|e| e.map(|e| e.file_name())).collect::<Result<_, _>>()?;
            ensure!(left == ["models"], "Removal left {left:?} in the Manager's data folder");
            ensure!(data.join("models/fake.basalt").exists(), "Removal deleted a model");
            return Ok(());
        }
        sleep(Duration::from_millis(200));
    }
    bail!("The Manager did not exit after removing Basalt")
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn code_is_a_complete_line() {
        assert_eq!(pairing_code("Ready\n ABC 123 4DX\r\n"), Some("ABC 123 4DX"));
        assert_eq!(pairing_code("Status ABC 123 4DX\nABC 123 4Dx"), None);
    }
}
