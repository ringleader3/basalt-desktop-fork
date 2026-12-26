mod support;
use basalt_desktop::{chat::held, host::Session, state::*};
use serde_json::Value as V;
use std::{cell::RefCell, time::Duration};
use support::Memory;

#[test]
#[ignore = "run with cargo xtask integration"]
fn local_machine_to_approval() {
    let env = |key| std::env::var(key).unwrap();
    let keys = Memory::default();
    let start = || {
        let host = Session::start(env("BASALT_E2E_USER_DATA").into(), Box::new(keys.clone())).unwrap();
        let output = host.events.clone();
        let (tx, rx) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            while let Ok(v) = output.recv_blocking() {
                if tx.send(v).is_err() {
                    break;
                }
            }
        });
        (host, rx)
    };
    let link = RefCell::new(Some(start()));
    let wait = |s: &mut State, tag: &str, done: fn(&State) -> bool| {
        let until = std::time::Instant::now() + Duration::from_secs(45);
        let link = link.borrow();
        let (host, rx) = link.as_ref().unwrap();
        loop {
            let mut fake_gpu = None;
            for request in s.outbox.drain(..) {
                if request["channel"] == "pair:gpu" {
                    // Keep the test on its isolated loopback Manager even on a GPU workstation.
                    fake_gpu = Some(request["id"].clone());
                } else {
                    host.requests.send_blocking(request).unwrap()
                }
            }
            if let Some(id) = fake_gpu {
                s.receive(serde_json::json!({"id":id,"reply":{"ok":true,"value":false}}));
                continue;
            }
            assert!(s.error.is_empty() || tag == "failed load", "{tag}: {}", s.error);
            if done(s) {
                eprintln!("Passed {tag}");
                break;
            }
            let packet = rx
                .recv_timeout(until.saturating_duration_since(std::time::Instant::now()))
                .unwrap_or_else(|_| panic!("{tag} timed out on {:?}", s.page));
            s.receive(packet);
        }
    };

    let mut s = State::default();
    s.begin();
    wait(&mut s, "discovery", |s| s.setup.found.is_array());
    s.go(Page::Address);
    s.fields.insert("address", format!("127.0.0.1:{}", env("E2E_BOX_PORT")));
    s.advance();
    s.code(0, &env("E2E_BOX_CODE"));
    s.advance();
    wait(&mut s, "pairing", |s| s.page == Page::Paired);
    s.advance();
    wait(&mut s, "routing", |s| s.page == Page::Engine && s.connected);
    // No network fetch is allowed in the fixture. Both dependencies must already be present.
    assert_eq!(s.engine["cuda"], true);
    assert_eq!(s.engine["active"], "v9.0.1");
    wait(&mut s, "agent compaction threshold", |s| number(&s.data("/a/v1/hello")["compact_at"]) > 0.);
    s.go(Page::Welcome);
    s.start_setup(true);
    wait(&mut s, "cached engine-only setup", |s| {
        s.page == Page::Progress && s.setup.progress["state"] == "done" && !s.setup.busy
    });
    assert_eq!(s.setup.progress["already"], true);
    let parts = s.setup.parts();
    assert_eq!(parts.len(), 2);
    assert!(parts.iter().all(|p| p.done && p.detail == "Already installed"));
    s.advance();
    assert_eq!(s.page, Page::Models);
    // The Manager revokes this app: the app offers pairing again, and that replaces the old pairing.
    s.go(Page::Settings);
    wait(&mut s, "paired devices", |s| s.data("/m/v1/devices").is_array());
    let revoked = s.machine.clone();
    let id = text(&s.data("/m/v1/devices")[0]["id"]).to_owned();
    assert_eq!(revoked["device"], id);
    s.post("/m/v1/pair/code", V::Null, |s, v| {
        s.cache.insert("new-code".into(), v["code"].clone());
    });
    wait(&mut s, "new pairing code", |s| s.data("new-code").is_string());
    let code = text(s.data("new-code")).to_owned();
    s.ask_removal(basalt_desktop::preferences::Removal::Device(s.data("/m/v1/devices")[0].clone()));
    s.confirm_removal();
    wait(&mut s, "revoked pairing", |s| s.page == Page::Repair && s.machines[0]["needsPairing"] == true);
    s.repair(&revoked);
    s.code(0, &code);
    s.advance();
    wait(&mut s, "pairing again", |s| s.page == Page::Paired);
    s.advance();
    wait(&mut s, "connected again", |s| s.page.shell() && s.connected && list(&s.machines).len() == 1);
    assert_ne!(s.machine["id"], revoked["id"]);
    s.go(Page::Settings);
    wait(&mut s, "server settings", |s| {
        s.data("/m/v1/settings")["name"] == "Test server"
            && s.data("/m/v1/storage").is_object()
            && s.data("/m/v1/devices").is_array()
    });
    wait(&mut s, "private API sharing defaults", |s| s.sharing()["share_api"].is_boolean());
    assert_eq!(s.sharing()["share_api"], false);
    s.refresh_doctor();
    wait(&mut s, "engine port check", |s| s.data("doctor-busy") != true);
    let port = s.data("/m/v1/settings")["engine_port"].as_u64().unwrap();
    assert_eq!(s.data("/m/v1/engine/doctor")["lines"][0]["what"], format!("port {port} on 127.0.0.1"));
    assert!(s.sharing()["share_port"].is_number());
    assert!(s.data("share-visible").is_null());
    s.open_tab(basalt_desktop::state::ServerTab::Versions);
    s.edit_keep();
    s.fields.insert("engine-keep", "5".into());
    s.save_keep();
    wait(&mut s, "isolated engine retention", |s| s.modal.is_none() && s.data("/m/v1/settings")["engine_keep"] == 5);
    s.open_tab(basalt_desktop::state::ServerTab::Storage);
    s.picker("server-folder");
    wait(&mut s, "current models folder", |s| s.data("listing")["writable"] == true);
    assert_eq!(s.data("listing")["path"], s.data("/m/v1/settings")["model_dirs"][0]["path"]);
    let models = text(&s.data("listing")["path"]).to_owned();
    let index = s.picker_entries().iter().position(|e| e["name"] == "Remote packs").unwrap();
    s.pick_row(index, false, false, false);
    wait(&mut s, "browse nested Manager folder", |s| {
        s.picks.opening.is_none() && s.data("listing")["parent"].is_string()
    });
    assert!(text(&s.data("listing")["path"]).ends_with("Remote packs"));
    s.browse(text(&s.data("listing")["parent"]).to_owned());
    wait(&mut s, "return to remote models folder", |s| {
        s.picks.opening.is_none() && s.data("listing")["path"].is_string()
    });
    assert_eq!(s.data("listing")["path"], models);
    s.confirm_picker();
    wait(&mut s, "confirm fixture models folder", |s| s.modal.is_none() && s.notice == "Models folder changed.");
    s.open_tab(basalt_desktop::state::ServerTab::Config);
    s.edit_limit("conversation-cache-mib");
    s.fields.insert("cache-limit", "512".into());
    s.review_limit();
    wait(&mut s, "conversation cache draft validation", |s| s.data("check")["valid"].is_boolean());
    assert!(text(&s.data("check")["diff"]).contains("conversation-cache-mib"));
    assert!(!text(&s.config["text"]).contains("conversation-cache-mib"));
    s.edit_config(text(&s.config["text"]).to_owned());
    s.check_config();
    wait(&mut s, "config validation", |s| s.data("check")["valid"] == true);
    s.go(Page::Models);
    wait(&mut s, "model inventory", |s| list(&s.models["local"]).iter().any(|p| p["file"] == "fake.basalt"));
    wait(&mut s, "installed pack plan", |s| s.plans.answers.contains_key("fake"));
    let plan = &s.plans.answers["fake"];
    let original_entry = plan["entry"].clone();
    assert_eq!(plan["from"], "here", "{plan}");
    assert!(plan["memory"]["cards"].is_array(), "{plan}");
    assert_eq!(plan["entry"]["alias"], "fake");
    s.open_model("fake");
    s.choose_setting("max-context", "4096");
    wait(&mut s, "model draft plan", |s| !s.editor.plan.is_null());
    assert!(s.editor.plan["memory"]["cards"].is_array(), "{}", s.editor.plan);
    assert_eq!(s.editor.plan["entry"]["max-context"], 4096);
    s.save_model();
    wait(&mut s, "saved draft in isolated config", |s| {
        s.modal.is_none() && s.plans.answers.get("fake").is_some_and(|a| a["entry"]["max-context"] == 4096)
    });
    s.open_tab(basalt_desktop::state::ServerTab::Config);
    wait(&mut s, "config history after model save", |s| !list(s.data("/m/v1/config/history")).is_empty());
    let id = text(&s.data("/m/v1/config/history")[0]["id"]).to_owned();
    s.view_save(&id);
    wait(&mut s, "saved config diff", |s| s.modal.is_none() && s.data("settings-viewing") == true);
    assert_eq!(s.data("saved")["id"], id);
    assert!(text(&s.data("saved")["diff"]).contains("max-context"));
    s.ask_rollback();
    assert_eq!(s.modal.as_deref(), Some("rollback"));
    s.rollback();
    wait(&mut s, "restore isolated config", |s| {
        s.modal.is_none()
            && !text(&s.config["text"]).contains("max-context")
            && list(s.data("/m/v1/config/history")).len() >= 2
    });
    s.go(Page::Models);
    wait(&mut s, "fit after rollback", |s| s.plans.answers.contains_key("fake"));
    assert_eq!(s.plans.answers["fake"]["entry"], original_entry);
    assert!(s.paused("fake.basalt"));
    s.ask_cancel_pack("fake.basalt");
    assert_eq!(s.modal.as_deref(), Some("cancel-pack"));
    assert!(s.outbox.is_empty());
    s.cancel_pack();
    wait(&mut s, "discard fixture partial and preserve installed pack", |s| {
        !s.paused("fake.basalt") && list(&s.models["local"]).iter().any(|p| p["file"] == "fake.basalt")
    });
    s.picker("server-pack");
    wait(&mut s, "server pack picker", |s| s.picker_entries().iter().any(|e| e["name"] == "fake.basalt"));
    let i = s.picker_entries().iter().position(|e| e["name"] == "fake.basalt").unwrap();
    assert_eq!(s.data("listing")["path"], s.models["local"][0]["dir"]);
    s.pick_row(i, false, false, true);
    wait(&mut s, "existing pack avoids duplicate config entry", |s| s.modal.is_none() && s.notice.contains("already"));
    s.server_op("start");
    wait(&mut s, "fake engine", |s| !s.model().is_empty());
    s.open_benchmark();
    wait(&mut s, "benchmark confirmation", |s| s.modal.as_deref() == Some("bench-confirm"));
    s.run_benchmark();
    wait(&mut s, "first benchmark step", |s| s.bench.started.is_some());
    s.close_benchmark();
    assert!(s.bench.saved.is_null());
    s.open_benchmark();
    wait(&mut s, "benchmark after cancellation", |s| s.modal.as_deref() == Some("bench-confirm"));
    s.run_benchmark();
    wait(&mut s, "four fake engine measurements", |s| s.modal.as_deref() == Some("bench-result"));
    assert_eq!(s.bench.saved["rows"]["prefill"]["tps"], 10412.0);
    for id in ["conv", "struct", "prose"] {
        assert_eq!(s.bench.saved["rows"][id]["tps"], 548.6)
    }
    s.close_benchmark();
    s.go(Page::Ready);
    s.demo();
    wait(&mut s, "temporary demo reply", |s| {
        !s.setup.demo.active && s.setup.demo.output.contains("Hello from the fake engine")
    });
    s.demo();
    wait(&mut s, "repeat demo", |s| !s.setup.demo.active && s.setup.demo.output.contains("Hello from the fake engine"));
    s.advance();
    assert_eq!(s.page, Page::Chat);
    s.get("/a/v1/chats", |s, v| {
        s.cache.insert("after-demo".into(), v);
    });
    wait(&mut s, "demo hidden from history", |s| s.data("after-demo")["chats"].is_array());
    assert!(list(&s.data("after-demo")["chats"]).is_empty());
    wait(&mut s, "Salty suggestions before opening", |s| s.greeting.ready.is_some() || s.greeting.error.is_some());
    assert!(s.greeting.error.is_none(), "{:?}", s.greeting.error);
    let q = s.greeting.ready.as_ref().unwrap()[0].clone();
    s.show_panel(Panel::Salty);
    assert_eq!(s.greeting.questions()[0], q);
    s.ask_salty(&q);
    wait(&mut s, "Salty temporary reply", |s| {
        !s.salty.streaming && s.salty.turns.iter().any(|t| t["role"] == "assistant")
    });
    assert!(s.salty.id.starts_with("e_"));
    assert!(s.chat.id.is_empty());
    s.reset_salty();
    assert!(s.greeting.questions().iter().all(|q| !q.is_empty()));
    s.get("/a/v1/chats", |s, v| {
        s.cache.insert("after-salty".into(), v);
    });
    wait(&mut s, "Salty hidden from history", |s| s.data("after-salty")["chats"].is_array());
    assert!(list(&s.data("after-salty")["chats"]).is_empty());
    s.show_panel(Panel::Closed);
    s.modal = Some("project".into());
    s.browse(env("E2E_WORK_DIR"));
    wait(&mut s, "writable folder listing", |s| s.data("listing")["writable"] == true);
    s.confirm_picker();
    wait(&mut s, "local workspace", |s| s.chat.folder.is_object());
    s.agent_settings();
    wait(&mut s, "agent preferences", |s| s.data("/a/v1/settings")["command_output_kb"].is_number());
    let original = s.data("/a/v1/settings")["command_output_kb"].clone();
    assert_ne!(original, 64);
    s.patch_agent("command_output_kb", V::from(64));
    wait(&mut s, "isolated command output preference", |s| s.data("/a/v1/settings")["command_output_kb"] == 64);
    s.agent_settings();
    wait(&mut s, "reload agent preferences", |s| s.data("/a/v1/settings")["command_output_kb"] == 64);
    s.patch_agent("command_output_kb", original.clone());
    wait(&mut s, "restore fixture preference", |s| s.data("agent-saving").is_null());
    assert_eq!(s.data("/a/v1/settings")["command_output_kb"], original);
    s.modal = None;
    s.show_panel(Panel::Files);
    wait(&mut s, "file tree", |s| !list(&s.data("tree")["entries"]).is_empty());
    s.open_file("greet.txt".into());
    wait(&mut s, "file viewer", |s| s.data("viewer")["text"] == "Hello world\n");
    assert_eq!(s.field("view-path"), "greet.txt");
    s.attach_viewer();
    assert_eq!(s.chat.files.pop().unwrap()["name"], "greet.txt");
    s.modal = Some("attach".into());
    s.browse(env("E2E_WORK_DIR"));
    wait(&mut s, "attachment picker", |s| !s.picker_entries().is_empty());
    s.fields.insert("filter", "greet.txt".into());
    s.pick_row(0, false, false, false);
    s.confirm_picker();
    wait(&mut s, "text attachment", |s| s.chat.files.first().is_some_and(|v| v["text"] == "Hello world\n"));
    s.fields.insert("message", "hello".into());
    s.send(false);
    wait(&mut s, "streamed greeting", |s| {
        !s.chat.streaming && s.chat.turns.iter().any(|v| text(&v["content"]).contains("Hello from the fake engine"))
    });
    s.fields.insert("message", "draft".into());
    s.begin_edit(false, 0);
    assert!(!s.can_edit_send(false));
    s.fields.insert("edit-message", "hello again".into());
    s.submit_edit(false);
    wait(&mut s, "replace attached question", |s| {
        !s.chat.streaming && s.chat.turns.len() == 2 && s.chat.turns[0]["content"] == "hello again"
    });
    assert_eq!(s.chat.turns[0]["files"][0]["name"], "greet.txt");
    s.regenerate(false, 1);
    assert!(s.chat.streaming);
    wait(&mut s, "regenerate with original attachment", |s| {
        !s.chat.streaming && s.chat.turns.len() == 2 && s.chat.turns[0]["files"][0]["name"] == "greet.txt"
    });
    assert_eq!(s.field("message"), "draft");
    s.fields.insert("message", "[diff]".into());
    s.send(false);
    wait(&mut s, "streamed diff fence", |s| {
        !s.chat.streaming && s.chat.turns.iter().any(|t| text(&t["content"]).contains("```diff"))
    });
    s.fields.insert("message", "[create] new".into());
    s.send(false);
    wait(&mut s, "pending file creation", |s| !s.chat.approval.id.is_empty());
    let created = std::path::Path::new(&env("E2E_WORK_DIR")).join("fresh.txt");
    assert!(!created.exists());
    s.begin_denial(false, &s.chat.approval.id.clone());
    s.fields.insert("reason", "Do not add a file.".into());
    s.submit_approval_field("reason");
    wait(&mut s, "denied creation", |s| {
        !s.chat.streaming && s.chat.approval.id.is_empty() && s.chat.turns.iter().any(|v| v["decided"] == "denied")
    });
    assert!(!created.exists());
    s.fields.insert("message", "[edit] greet".into());
    s.send(false);
    wait(&mut s, "edit approval", |s| !held(&s.chat.turns).is_empty());
    let read = || std::fs::read_to_string(std::path::Path::new(&env("E2E_WORK_DIR")).join("greet.txt")).unwrap();
    assert_eq!(read(), "Hello world\n");
    let id = text(&held(&s.chat.turns)[0]["id"]).to_owned();
    s.decide(false, id, true, None);
    wait(&mut s, "approved edit", |s| !s.chat.streaming && held(&s.chat.turns).is_empty());
    assert_eq!(read(), "Hi world\n");
    wait(&mut s, "follow applied edit", |s| s.panel == Panel::Files && s.data("viewer")["text"] == "Hi world\n");
    s.show_panel(Panel::Changes);
    wait(&mut s, "first change expands automatically", |s| {
        text(&s.data("diff/unstaged/greet.txt")["diff"]).contains("+Hi world")
    });
    wait(&mut s, "draft from the actual project diff", |s| s.field("commit") == "Say Hi instead of Hello in greet.txt");
    s.fields.insert("commit", "A user edit".into());
    s.toggle_history();
    wait(&mut s, "commit history", |s| !list(&s.data("history")["commits"]).is_empty());
    let hash = text(&s.data("history")["commits"][0]["hash"]).to_owned();
    s.revision(&hash);
    wait(&mut s, "revision files", |s| s.data("revision")["files"][0]["path"] == "greet.txt");
    s.toggle_diff(&hash, "greet.txt");
    wait(&mut s, "revision diff", |s| {
        text(&s.data(&format!("diff/{}/greet.txt", s.field("hash")))["diff"]).contains("+Hello world")
    });
    s.toggle_history();
    s.git("stage", serde_json::json!({"paths":["greet.txt"]}));
    wait(&mut s, "stage file", |s| !list(&s.data("git")["staged"]).is_empty());
    s.git("unstage", serde_json::json!({"paths":["greet.txt"]}));
    wait(&mut s, "unstage file", |s| list(&s.data("git")["staged"]).is_empty());
    assert_eq!(s.field("commit"), "A user edit");
    let original_branch = text(&s.data("git")["branch"]).to_owned();
    s.branches();
    wait(&mut s, "fixture branches", |s| !list(&s.data("branches")["local"]).is_empty());
    s.new_branch(None);
    s.fields.insert("branch-name", "fixture/review".into());
    s.create_branch();
    wait(&mut s, "create local fixture branch", |s| s.data("git")["branch"] == "fixture/review");
    s.branches();
    wait(&mut s, "fixture branch list after create", |s| list(&s.data("branches")["local"]).len() == 2);
    s.switch_branch(&original_branch);
    assert_eq!(s.modal.as_deref(), Some("switch-branch"));
    s.confirm_git();
    wait(&mut s, "return to original fixture branch", |s| {
        !s.project.changes.busy && s.data("git")["branch"] != "fixture/review"
    });
    assert_eq!(s.data("git")["branch"], original_branch);
    s.ask_discard(Some("greet.txt"));
    assert_eq!(s.modal.as_deref(), Some("discard"));
    s.modal = None;
    assert_eq!(read(), "Hi world\n");
    let id = s.chat.id.clone();
    s.open_chat(String::new());
    s.open_chat(id);
    wait(&mut s, "reopen history", |s| !s.chat.turns.is_empty() && s.chat.folder.is_object());
    s.fields.insert("message", "[slow]".into());
    s.send(false);
    wait(&mut s, "stream in progress", |s| s.chat.turns.iter().any(|t| t["content"] == "[slow]"));
    s.fields.insert("message", "do not send".into());
    s.send(false);
    assert!(s.chat.queued.is_some());
    s.stop(false);
    wait(&mut s, "stop reply", |s| !s.chat.streaming);
    assert_eq!(s.field("message"), "do not send");
    assert!(s.chat.queued.is_none());
    // New chat and opening another chat leave a running reply alone. Both chats run at the same time in the Agent, each
    // goes on when it is opened again, and both accept a new question afterwards.
    s.cache.insert("first".into(), serde_json::json!(s.chat.id));
    s.fields.insert("message", "[steady] first".into());
    s.send(false);
    wait(&mut s, "first reply streams", |s| {
        s.chat.streaming && s.chat.turns.last().is_some_and(|t| text(&t["content"]).contains("w2 "))
    });
    s.open_chat(String::new());
    assert!(s.chat.id.is_empty() && s.chat.turns.is_empty());
    assert_eq!(s.chat.folder["name"], "work", "a new chat stays in the project");
    s.fields.insert("message", "[steady] second".into());
    s.send(false);
    wait(&mut s, "second reply streams while the first runs", |s| {
        s.chat.streaming && s.chat.turns.last().is_some_and(|t| text(&t["content"]).contains("w2 "))
    });
    s.cache.insert("second".into(), serde_json::json!(s.chat.id));
    s.get("/a/v1/chats", |s, v| {
        s.cache.insert("running".into(), v);
    });
    wait(&mut s, "chat list while both run", |s| s.data("running")["chats"].is_array());
    let running: Vec<_> = list(&s.data("running")["chats"]).iter().filter(|c| c["streaming"] == true).collect();
    assert_eq!(running.len(), 2, "{running:?}");
    assert!(s.replies_running());
    let first = text(s.data("first")).to_owned();
    s.open_chat(first.clone());
    wait(&mut s, "first chat again, still streaming", |s| {
        s.chat.id == text(s.data("first")) && s.chat.streaming && !s.chat.turns.is_empty()
    });
    s.cache.insert("seen".into(), serde_json::json!(text(&s.chat.turns.last().unwrap()["content"]).len()));
    wait(&mut s, "live text goes on after coming back", |s| {
        s.chat.turns.last().is_some_and(|t| text(&t["content"]).len() as u64 > s.data("seen").as_u64().unwrap())
    });
    wait(&mut s, "first reply completes", |s| {
        !s.chat.streaming && s.chat.turns.iter().any(|t| text(&t["content"]).contains("w79 "))
    });
    let words = |s: &State| text(&s.chat.turns.last().unwrap()["content"]).matches("w79 ").count();
    assert_eq!(words(&s), 1, "nothing doubled");
    s.fields.insert("message", "typing works again".into());
    s.send(false);
    wait(&mut s, "first chat answers a new question", |s| {
        !s.chat.streaming
            && s.chat.turns.last().is_some_and(|t| text(&t["content"]).contains("Hello from the fake engine"))
    });
    let second = text(s.data("second")).to_owned();
    s.open_chat(second);
    wait(&mut s, "second chat finished in the background", |s| {
        s.chat.id == text(s.data("second"))
            && !s.chat.streaming
            && s.chat.turns.iter().any(|t| text(&t["content"]).contains("w79 "))
    });
    assert_eq!(words(&s), 1, "nothing doubled");
    s.fields.insert("message", "and here".into());
    s.send(false);
    wait(&mut s, "second chat answers a new question", |s| {
        !s.chat.streaming
            && s.chat.turns.last().is_some_and(|t| text(&t["content"]).contains("Hello from the fake engine"))
    });
    assert!(!s.replies_running());
    // Two projects with a chat running in each: removing one stops and deletes its chats, and nothing else.
    let work = std::path::PathBuf::from(env("E2E_WORK_DIR"));
    let other = work.with_file_name("other");
    std::fs::create_dir(&other).unwrap();
    s.picker("project");
    s.browse(other.to_str().unwrap().into());
    wait(&mut s, "second folder", |s| s.data("listing")["writable"] == true);
    s.confirm_picker();
    wait(&mut s, "second project", |s| s.chat.id.is_empty() && s.chat.folder["name"] == "other");
    let names = |s: &State| s.groups().iter().map(|g| text(&g.folder["name"]).to_owned()).collect::<Vec<_>>();
    assert_eq!(names(&s), ["other", "work"], "new ones on top");
    s.fields.insert("message", "[slow] other".into());
    s.send(false);
    wait(&mut s, "reply in the second project", |s| {
        s.chat.streaming && s.chat.turns.last().is_some_and(|t| text(&t["content"]).contains("w2 "))
    });
    let kept = s.chat.id.clone();
    let first = text(&s.groups()[1].folder["id"]).to_owned();
    s.new_chat_in(&first);
    s.fields.insert("message", "[run] here".into());
    s.send(false);
    wait(&mut s, "approval in the first project", |s| !s.chat.approval.id.is_empty());
    use basalt_desktop::groups::Mark;
    wait(&mut s, "both projects say what runs", |s| {
        s.project_marks() == [Some(Mark::Running), Some(Mark::Waiting)] && s.project_chats(&s.groups()[1]) == (3, 1)
    });
    let held = s.chat.id.clone();
    let saved = |id: &str| {
        std::path::PathBuf::from(env("BASALT_E2E_USER_DATA")).join("chats").join(format!("{id}.json")).exists()
    };
    assert!(saved(&held) && saved(&kept));
    s.open_project_menu(&first);
    s.project_action(true);
    s.confirm_remove_project();
    wait(&mut s, "removed project", |s| s.groups().len() == 1 && s.chat.id.is_empty());
    assert_eq!(names(&s), ["other"]);
    assert_eq!(s.chat.folder["name"], "other");
    assert!(!saved(&held) && saved(&kept));
    assert_eq!(read(), "Hi world\n");
    assert!(!work.join("ran.txt").exists());
    s.open_chat(kept.clone());
    wait(&mut s, "the other project's reply still runs", |s| s.chat.streaming && !s.chat.id.is_empty());
    s.stop(false);
    wait(&mut s, "and stops on request", |s| !s.chat.streaming);
    // The app starts again: the same project, the same chat, and nothing of the removed one.
    link.take();
    link.replace(Some(start()));
    s = State::default();
    s.begin();
    wait(&mut s, "second start", |s| s.page == Page::Chat && !s.chats.is_null() && !s.model().is_empty());
    wait(&mut s, "projects after the start", |s| s.groups().len() == 1 && s.chat.folder["name"] == "other");
    assert_eq!(s.project_chats(&s.groups()[0]), (1, 0));
    assert!(!saved(&held));
    s.open_chat(kept);
    wait(&mut s, "chat after the start", |s| s.chat.turns.iter().any(|t| t["content"] == "[slow] other"));
    s.fields.insert("message", "and on".into());
    s.send(false);
    wait(&mut s, "reply after the start", |s| {
        !s.chat.streaming
            && s.chat.turns.last().is_some_and(|t| text(&t["content"]).contains("Hello from the fake engine"))
    });
    // opened again, the removed folder is a project without chats, and the web page below goes into it
    s.add_project(env("E2E_WORK_DIR"));
    wait(&mut s, "removed folder opened again", |s| s.chat.folder["name"] == "work" && s.groups().len() == 2);
    assert_eq!((names(&s), s.project_chats(&s.groups()[0])), (vec!["work".to_owned(), "other".to_owned()], (0, 0)));
    #[cfg(target_os = "macos")]
    {
        let web = std::path::PathBuf::from(env("E2E_WORK_DIR")).join("web");
        std::fs::create_dir(&web).unwrap();
        std::fs::write(
            web.join("index.html"),
            r#"<link rel="stylesheet" href="page.css"><script src="click.js"></script><img src="icon.svg">"#,
        )
        .unwrap();
        std::fs::write(web.join("page.css"), "body{background:url(icon.svg)}").unwrap();
        std::fs::write(web.join("click.js"), "document.title='fixture';").unwrap();
        std::fs::write(web.join("icon.svg"), r#"<svg xmlns="http://www.w3.org/2000/svg"></svg>"#).unwrap();
        s.open_file("web/index.html".into());
        wait(&mut s, "inline project scripts styles and images", |s| s.data("preview-html").is_string());
        let doc = text(s.data("preview-html"));
        assert!(doc.contains("document.title='fixture'"));
        assert_eq!(doc.matches("data:image/svg+xml;base64,").count(), 2);
        assert!(text(&s.data("viewer")["text"]).contains("click.js"));
    }
    // Pick a pack the config does not have: it is added, loaded and ready in a new chat.
    let pack = |s: &State, file: &str| {
        list(&s.models["local"]).iter().find(|p| p["file"] == file).unwrap_or_else(|| panic!("no {file}")).clone()
    };
    s.go(Page::Models);
    wait(&mut s, "packs outside the config", |s| {
        ["Second.basalt", "TooBig.basalt"].iter().all(|f| list(&s.models["local"]).iter().any(|p| p["file"] == *f))
    });
    let second = pack(&s, "Second.basalt");
    s.use_pack(&second);
    wait(&mut s, "restart for the new entry", |s| s.modal.as_deref() == Some("engine-confirm"));
    let config: V = serde_json::from_str(text(&s.config["text"])).unwrap();
    let entry = list(&config["models"]).iter().find(|m| m["alias"] == "second").unwrap();
    assert!(entry["max-context"].as_u64().is_some_and(|n| n >= 32768), "{entry}");
    s.confirm_engine();
    wait(&mut s, "chat with the chosen model", |s| s.model() == "second" && s.chat.picked == "second");
    assert!(s.page == Page::Chat);
    s.modal = Some("folder".into());
    s.browse(env("E2E_WORK_DIR"));
    wait(&mut s, "folder for the new chat", |s| s.data("listing")["writable"] == true);
    s.confirm_picker();
    wait(&mut s, "workspace for the new chat", |s| s.chat.folder.is_object());
    s.fields.insert("message", "[model]".into());
    s.send(false);
    wait(&mut s, "reply from the chosen model", |s| !s.chat.streaming && s.chat.turns.len() == 2);
    assert_eq!(s.chat.turns[1]["content"], "This is second.");
    // A model that does not load says so, and the one before it can be used again.
    let big = pack(&s, "TooBig.basalt");
    s.use_pack(&big);
    wait(&mut s, "restart for the large model", |s| s.modal.as_deref() == Some("engine-confirm"));
    s.confirm_engine();
    wait(&mut s, "failed load", |s| !s.error.is_empty());
    assert_eq!(s.error, "toobig did not load. The Log on the Engine page says why.");
    s.error.clear();
    s.use_pack(&second);
    wait(&mut s, "chat after a failed load", |s| s.model() == "second" && s.data("want-model").is_null());
    assert!(s.page == Page::Chat && s.chat.picked == "second");
    s.ask_engine("stop");
    assert_eq!(s.modal.as_deref(), Some("engine-confirm"));
    assert!(s.outbox.is_empty());
    s.confirm_engine();
    wait(&mut s, "engine stopped", |s| s.server["state"] == "stopped");
    // Remove Basalt from the isolated box: its Manager deletes everything in its data folder but the models and exits.
    s.go(Page::Models);
    s.open_uninstall();
    wait(&mut s, "removal plan", |s| s.uninstall.plan.is_object());
    let machine = &s.uninstall.plan["machines"][0];
    assert_eq!(machine["reachable"], true, "{machine}");
    assert!(machine["parts"]["engine"].as_f64().unwrap() > 0.);
    s.start_uninstall();
    assert!(s.uninstall.locked());
    wait(&mut s, "removal done", |s| s.uninstall.phase == basalt_desktop::uninstall::Phase::Done);
    assert_eq!(s.uninstall.result["problems"], serde_json::json!([]), "{}", s.uninstall.result);
    assert!(s.uninstall_freed() > 0.);
    let profile = std::path::PathBuf::from(env("BASALT_E2E_USER_DATA"));
    let mut left: Vec<String> =
        std::fs::read_dir(&profile).unwrap().map(|e| e.unwrap().file_name().to_string_lossy().into_owned()).collect();
    left.sort();
    // the chats stay unless asked, and the paired boxes until Quit
    assert_eq!(left, ["chats", "paired-machines.json"]);
    link.take();
}
