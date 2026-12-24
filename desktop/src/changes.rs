use crate::state::*;
use serde_json::{Value as V, json};
use std::collections::BTreeSet;

#[derive(Default)]
pub struct Changes {
    pub drafting: bool,
    pub draft_error: String,
    pub drafted: String,
    pub committed: Option<(String, String)>,
    pub pending: String,
    pub history: bool,
    pub busy: bool,
    pub loading: bool,
    opened: BTreeSet<String>,
    initialized: bool,
}
pub fn diff_key(side: &str, path: &str) -> String {
    format!("diff/{side}/{path}")
}
pub fn paths(files: &[V], staged: bool) -> Vec<&str> {
    let mut result = vec![];
    for file in files {
        result.push(text(&file["path"]));
        if staged && let Some(from) = file["from"].as_str() {
            result.push(from);
        }
    }
    result
}
pub fn count(g: &V) -> usize {
    changed_files(g).into_iter().flat_map(list).map(|f| text(&f["path"])).collect::<BTreeSet<_>>().len()
}
fn changed_files(g: &V) -> [&V; 2] {
    [&g["staged"], &g["unstaged"]]
}
impl State {
    fn draft_commit(&mut self) {
        let model = self.model();
        let files = changed_files(self.data("git"));
        if self.panel != Panel::Changes
            || self.project.changes.drafting
            || !self.field("commit").is_empty()
            || model.is_empty()
            || files.iter().all(|f| list(f).is_empty())
            || text(&self.chat.folder["id"]).is_empty()
        {
            return;
        }
        let files = files.map(Clone::clone);
        let body = json!({"model":model});
        self.project.changes.drafting = true;
        self.project.changes.draft_error.clear();
        self.project_request("git/message", "commit-draft", Some(body), move |s, r| {
            s.project.changes.drafting = false;
            if !s.field("commit").is_empty() {
                return;
            }
            if changed_files(s.data("git")) != files.each_ref() {
                s.draft_commit();
                return;
            }
            match r {
                Ok(v) => {
                    let message = text(&v["message"]).to_owned();
                    s.project.changes.drafted = message.clone();
                    s.fields.insert("commit", message);
                }
                Err(e) => s.project.changes.draft_error = e,
            }
        });
    }
    fn update_changes(&mut self, g: V) {
        if changed_files(self.data("git")) != changed_files(&g) {
            if self.field("commit") == self.project.changes.drafted {
                self.fields.remove("commit");
            }
            if changed_files(&g).iter().any(|side| !list(side).is_empty()) {
                self.project.changes.committed = None;
            }
            self.project.changes.drafted.clear();
            self.project.changes.draft_error.clear();
        }
        self.cache.insert("git".into(), g);
        self.draft_commit();
    }
    pub fn refresh_changes(&mut self) {
        self.project_read("git", "git", |s, r| match r {
            Ok(g) => {
                s.cache.remove("git-error");
                s.update_changes(g);
                if s.panel == Panel::Changes {
                    if s.project.changes.history { s.load_history(false) } else { s.sync_diffs() }
                }
            }
            Err(e) => {
                s.cache.remove("git");
                s.cache.insert("git-error".into(), json!(e));
            }
        });
    }
    fn sync_diffs(&mut self) {
        let g = self.data("git");
        let current: Vec<_> = ["staged", "unstaged"]
            .into_iter()
            .flat_map(|side| list(&g[side]).iter().map(move |v| (side, text(&v["path"]).to_owned())))
            .collect();
        let valid: BTreeSet<_> = current.iter().map(|(side, path)| diff_key(side, path)).collect();
        let working = |k: &String| k.starts_with("diff/staged/") || k.starts_with("diff/unstaged/");
        let stale: Vec<_> =
            self.project.changes.opened.iter().filter(|k| working(k) && !valid.contains(*k)).cloned().collect();
        let moved = !stale.is_empty();
        for k in stale {
            self.clear_project_item(&k);
            self.project.changes.opened.remove(&k);
        }
        if !self.project.changes.initialized
            || current.is_empty()
            || (moved && !self.project.changes.opened.iter().any(working))
        {
            self.project.changes.initialized = !current.is_empty();
            if let Some((side, path)) = current.first() {
                self.project.changes.opened.insert(diff_key(side, path));
            }
        }
        for (side, path) in current {
            if self.diff_open(side, &path) {
                self.read_diff(side, &path);
            }
        }
    }
    pub fn diff_open(&self, side: &str, path: &str) -> bool {
        self.project.changes.opened.contains(&diff_key(side, path))
    }
    fn read_diff(&mut self, side: &str, path: &str) {
        let route = if matches!(side, "staged" | "unstaged") {
            format!("git/diff?path={}&staged={}", encode(path), side == "staged")
        } else {
            format!("git/commits/{}/diff?path={}", encode(side), encode(path))
        };
        let key = diff_key(side, path);
        self.project_read(&route, &key.clone(), move |s, r| {
            s.cache.insert(key, r.unwrap_or_else(|error| json!({"error":error})));
        });
    }
    pub fn toggle_diff(&mut self, side: &str, path: &str) {
        let key = diff_key(side, path);
        if self.project.changes.opened.remove(&key) {
            self.clear_project_item(&key);
        } else {
            self.project.changes.opened.insert(key);
            self.read_diff(side, path);
        }
    }
    pub fn toggle_history(&mut self) {
        self.project.changes.history = !self.project.changes.history;
        if self.project.changes.history { self.load_history(false) } else { self.sync_diffs() }
    }
    pub fn load_history(&mut self, more: bool) {
        if more && self.project.changes.loading {
            return;
        }
        let n = list(&self.data("history")["commits"]).len();
        let (skip, limit) = if more { (n, 50) } else { (0, n.max(50)) };
        self.project.changes.loading = true;
        self.project_read(&format!("git/commits?skip={skip}&limit={limit}"), "history", move |s, r| {
            s.project.changes.loading = false;
            match r {
                Ok(mut v) => {
                    if more {
                        let mut commits = list(&s.data("history")["commits"]).to_vec();
                        commits.extend_from_slice(list(&v["commits"]));
                        v["commits"] = V::Array(commits);
                    }
                    s.cache.insert("history".into(), v);
                }
                Err(e) => {
                    if list(&s.data("history")["commits"]).is_empty() {
                        s.cache.insert("history".into(), json!({"error":e}));
                    }
                    s.error = e;
                }
            }
        });
    }
    pub fn revision(&mut self, hash: &str) {
        self.clear_project_item("revision");
        let previous = self.fields.remove("hash").unwrap_or_default();
        let keys: Vec<_> = self
            .project
            .changes
            .opened
            .iter()
            .filter(|k| k.starts_with(&format!("diff/{previous}/")))
            .cloned()
            .collect();
        for k in keys {
            self.project.changes.opened.remove(&k);
            self.clear_project_item(&k);
        }
        if hash != previous {
            self.fields.insert("hash", hash.into());
            self.project_read(&format!("git/commits/{}", encode(hash)), "revision", |s, r| match r {
                Ok(files) => {
                    s.cache.insert("revision".into(), files);
                }
                Err(e) => {
                    s.fields.remove("hash");
                    s.error = e;
                }
            });
        }
    }
    /// Commit what is staged, else every change.
    pub fn commit(&mut self) {
        let all = list(&self.data("git")["staged"]).is_empty();
        self.git("commit", json!({"message":self.field("commit").trim(),"all":all}));
    }
    /// What the empty message box says.
    pub fn commit_hint(&self) -> String {
        if !self.project.changes.drafting {
            "Commit message".into()
        } else if self.model().is_empty() {
            "Writing a commit message. You can type your own.".into()
        } else {
            format!("{} is writing a commit message. You can type your own.", self.model())
        }
    }
    pub fn git(&mut self, op: &str, body: V) {
        let id = text(&self.chat.folder["id"]).to_owned();
        if id.is_empty() || self.project.changes.busy {
            return;
        }
        let generation = self.chat.generation;
        self.project.changes.busy = true;
        self.error.clear();
        let op = op.to_owned();
        self.project.changes.pending = op.clone();
        let commit = op == "commit";
        let tip = self.data("history")["commits"][0].clone();
        let path = format!("/a/v1/folders/{}/git/{op}", encode(&id));
        self.request("agent:request", json!(["POST", path, body]), move |s, r| {
            if generation != s.chat.generation || s.chat.folder["id"] != id {
                return;
            }
            s.project.changes.busy = false;
            s.project.changes.pending.clear();
            match r {
                Ok(result) => {
                    if commit {
                        s.project.changes.committed =
                            Some((text(&result["commit"]).to_owned(), text(&body["message"]).to_owned()));
                        s.project.changes.drafted.clear();
                    } else if matches!(op.as_str(), "push" | "undo" | "switch" | "pull") {
                        s.project.changes.committed = None;
                    }
                    if commit && s.field("commit").trim() == text(&body["message"]) {
                        s.fields.remove("commit");
                    }
                    if op == "undo" && s.field("commit").is_empty() {
                        let message = [text(&tip["subject"]), text(&tip["body"])]
                            .into_iter()
                            .filter(|v| !v.is_empty())
                            .collect::<Vec<_>>()
                            .join("\n\n");
                        s.fields.insert("commit", message);
                    }
                    if matches!(op.as_str(), "switch" | "undo" | "pull" | "stash") {
                        s.project.changes.history = false;
                        s.clear_project_item("revision");
                        s.fields.remove("hash");
                        s.clear_project_item("history");
                        s.project.changes.loading = false;
                        s.clear_project_item("viewer");
                    }
                    s.notice = match op.as_str() {
                        "switch" if body["create"] == true => format!("Created {}", text(&body["branch"])),
                        "switch" => format!("Switched to {}", text(&body["branch"])),
                        "stash" => "Stashed every change".into(),
                        "fetch" => "Fetched".into(),
                        "pull" => "Pulled".into(),
                        "push" => format!("Pushed {}", text(&s.data("git")["branch"])),
                        "commit" => "Committed".into(),
                        "undo" => "Commit undone".into(),
                        _ => String::new(),
                    };
                    s.project.changes.initialized = false;
                }
                Err(e) => s.error = e,
            }
            s.refresh_panel()
        });
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    fn drafting() -> State {
        let mut s = State::default();
        s.chat.folder = json!({"id":"a"});
        s.server = json!({"state":"running"});
        s.frame = json!({"engine":{"model":"tiny"}});
        s.panel = Panel::Changes;
        s.update_changes(json!({"unstaged":[{"path":"file","added":1}]}));
        assert_eq!(s.outbox[0]["args"], json!(["POST","/a/v1/folders/a/git/message",{"model":"tiny"},true]));
        s
    }
    #[test]
    fn git_count_deduplicates_partially_staged_paths() {
        assert_eq!(count(&json!({"staged":[{"path":"a"}],"unstaged":[{"path":"a"},{"path":"b"}]})), 2);
        assert_eq!(count(&V::Null), 0);
    }
    #[test]
    fn commit_receipt_survives_clean_refresh_and_clears_on_push() {
        let mut s = State::default();
        s.chat.folder = json!({"id":"folder"});
        s.panel = Panel::Changes;
        s.fields.insert("commit", "Title".into());
        s.git("commit", json!({"message":"Title","all":true}));
        assert_eq!(s.project.changes.pending, "commit");
        s.receive(json!({"id":1,"reply":{"ok":true,"value":{"commit":"1234abc"}}}));
        s.receive(json!({"id":2,"reply":{"ok":true,"value":{"branch":"topic","staged":[],"unstaged":[],"ahead":1,"remote":true}}}));
        assert_eq!(s.project.changes.committed, Some(("1234abc".into(), "Title".into())));
        assert!(s.field("commit").is_empty());
        s.git("push", V::Null);
        s.receive(json!({"id":3,"reply":{"ok":true}}));
        assert!(s.project.changes.committed.is_none());
        assert!(s.project.changes.pending.is_empty());
    }
    #[test]
    fn the_message_box_names_who_is_writing() {
        let mut s = drafting();
        assert_eq!(s.commit_hint(), "tiny is writing a commit message. You can type your own.");
        s.receive(json!({"id":1,"reply":{"ok":true,"value":{"message":"draft"}}}));
        assert_eq!(s.commit_hint(), "Commit message");
    }
    #[test]
    fn a_commit_during_a_reply_asks_first() {
        let mut s = State::default();
        s.panel = Panel::Changes;
        s.chat.folder = json!({"id":"a"});
        s.cache.insert("git".into(), json!({"unstaged":[{"path":"one"}]}));
        s.chat.streaming = true;
        s.ask_commit();
        assert!(s.modal.is_none(), "nothing to commit with");
        s.fields.insert("commit", "Title ".into());
        s.ask_commit();
        assert_eq!(s.modal.as_deref(), Some("commit-now"));
        assert!(s.outbox.is_empty());
        s.confirm_git();
        assert!(s.modal.is_none());
        assert_eq!(s.outbox[0]["args"][2], json!({"message":"Title","all":true}));
        s.receive(json!({"id":1,"reply":{"ok":true,"value":{"commit":"1234abc"}}}));
        s.chat.streaming = false;
        s.cache.insert("git".into(), json!({"staged":[{"path":"one"}]}));
        s.fields.insert("commit", "Next".into());
        s.ask_commit();
        assert!(s.modal.is_none());
        assert_eq!(s.outbox.last().unwrap()["args"][2], json!({"message":"Next","all":false}));
    }
    #[test]
    fn staging_during_a_draft_retries_once_and_preserves_user_text() {
        let mut s = drafting();
        let staged = json!({"staged":[{"path":"file","added":1}]});
        s.update_changes(staged.clone());
        assert_eq!(s.outbox.len(), 1);
        s.receive(json!({"id":1,"reply":{"ok":true,"value":{"message":"old"}}}));
        assert_eq!(s.outbox.len(), 2);
        assert!(s.field("commit").is_empty());
        s.fields.insert("commit", "Mine".into());
        s.receive(json!({"id":2,"reply":{"ok":true,"value":{"message":"new"}}}));
        s.update_changes(json!({"staged":[]}));
        assert_eq!(s.field("commit"), "Mine");
        assert!(!s.project.changes.drafting);
    }
    #[test]
    fn discard_only_automatic_drafts_after_changes_and_ignore_old_folder_responses() {
        let mut s = drafting();
        s.receive(json!({"id":1,"reply":{"ok":true,"value":{"message":"draft"}}}));
        assert_eq!(s.field("commit"), "draft");
        s.update_changes(json!({"unstaged":[{"path":"other"}]}));
        assert!(s.field("commit").is_empty());
        s.reset_project();
        s.receive(json!({"id":2,"reply":{"ok":true,"value":{"message":"stale"}}}));
        assert!(s.field("commit").is_empty());
    }
    #[test]
    fn stale_diffs_never_overwrite_newer_changes_or_hide_errors() {
        let mut s = State::default();
        s.chat.folder = json!({"id":"a"});
        s.cache.insert("git".into(), json!({"unstaged":[{"path":"a:b"}]}));
        s.sync_diffs();
        s.sync_diffs();
        s.receive(json!({"id":2,"reply":{"ok":false,"error":"unavailable"}}));
        s.receive(json!({"id":1,"reply":{"ok":true,"value":{"diff":"old"}}}));
        assert_eq!(s.data("diff/unstaged/a:b")["error"], "unavailable");
        s.cache.insert("git".into(), json!({"staged":[{"path":"a:b"}]}));
        s.sync_diffs();
        assert!(s.diff_open("staged", "a:b"));
        assert!(s.data("diff/unstaged/a:b").is_null());
    }
    #[test]
    fn rename_unstages_both_paths_and_busy_blocks_duplicate_actions() {
        let files = [json!({"path":"new","from":"old"})];
        assert_eq!(paths(&files, true), ["new", "old"]);
        assert_eq!(paths(&files, false), ["new"]);
        let mut s = State::default();
        s.chat.folder = json!({"id":"a"});
        s.git("stage", json!({"paths":["new"]}));
        s.git("stage", json!({"paths":["new"]}));
        assert_eq!(s.outbox.len(), 1);
        s.receive(json!({"id":1,"reply":{"ok":false,"error":"busy"}}));
        assert!(!s.project.changes.busy);
        assert_eq!(s.error, "busy");
    }
    #[test]
    fn failed_history_reads_preserve_loaded_pages_and_close_unreadable_revisions() {
        let mut s = State::default();
        s.chat.folder = json!({"id":"work"});
        s.toggle_history();
        s.receive(json!({"id":1,"reply":{"ok":false,"error":"offline"}}));
        assert_eq!(s.data("history")["error"], "offline");
        assert!(!s.project.changes.loading);
        s.load_history(false);
        s.receive(json!({"id":2,"reply":{"ok":true,"value":{"commits":[{"hash":"abc"}],"more":true}}}));
        s.load_history(true);
        s.receive(json!({"id":3,"reply":{"ok":false,"error":"page failed"}}));
        assert_eq!(s.data("history")["commits"][0]["hash"], "abc");
        assert!(s.data("history")["error"].is_null());
        s.revision("abc");
        s.receive(json!({"id":4,"reply":{"ok":false,"error":"commit failed"}}));
        assert!(s.field("hash").is_empty());
        assert_eq!(s.error, "commit failed");
    }
    #[test]
    fn history_appends_pages_and_ignores_a_closed_revision() {
        let mut s = State::default();
        s.chat.folder = json!({"id":"a"});
        s.toggle_history();
        s.receive(json!({"id":1,"reply":{"ok":true,"value":{"commits":[{"hash":"one"}],"more":true}}}));
        s.load_history(true);
        assert!(text(&s.outbox[1]["args"][1]).contains("skip=1"));
        s.receive(json!({"id":2,"reply":{"ok":true,"value":{"commits":[{"hash":"two"}],"more":false}}}));
        assert_eq!(list(&s.data("history")["commits"]).len(), 2);
        s.revision("one");
        s.revision("one");
        s.receive(json!({"id":3,"reply":{"ok":true,"value":{"files":[{"path":"old"}]}}}));
        assert!(s.data("revision").is_null());
    }
}
