use crate::{changes::paths, state::*};
use serde_json::{Value as V, json};

pub fn branch_problem(name: &str) -> Option<&'static str> {
    if name.is_empty() {
        return Some("Give it a name.");
    }
    if name.starts_with(['-', '/', '.'])
        || name.ends_with(['.', '/'])
        || name.contains("..")
        || name.contains("@{")
        || name.contains("//")
        || name.split('/').any(|p| p.starts_with('.') || p.ends_with(".lock"))
        || name.chars().any(|c| c.is_whitespace() || c.is_control() || "~^:?*[\\".contains(c))
    {
        return Some("Git does not take that name.");
    }
    None
}
pub fn enabled(g: &V, op: &str) -> bool {
    match op {
        "fetch" => g["remote"] == true,
        "pull" => !text(&g["upstream"]).is_empty(),
        "push" => g["remote"] == true && g["head"] == true,
        "stash" => !list(&g["staged"]).is_empty() || !list(&g["unstaged"]).is_empty(),
        _ => false,
    }
}
pub fn remote_branches(branches: &V) -> impl Iterator<Item = &str> {
    let local = list(&branches["local"]);
    list(&branches["remote"]).iter().filter_map(V::as_str).filter(move |name| {
        let short = name.split_once('/').map_or(*name, |(_, tail)| tail);
        !local.iter().any(|b| b["name"] == short)
    })
}
impl State {
    fn git_dialog(&mut self, mode: &str, detail: V) {
        if self.project.changes.busy
            || self.panel != Panel::Changes
            || self.chat.folder["id"].is_null()
            || self.data("git").is_null()
        {
            return;
        }
        self.error.clear();
        self.cache.insert(
            "git-target".into(),
            json!({"folder":self.chat.folder["id"],"status":self.data("git"),"detail":detail}),
        );
        self.modal = Some(mode.into());
    }
    fn git_target(&mut self, mode: &str) -> Option<V> {
        if self.modal.as_deref() != Some(mode) || self.project.changes.busy {
            return None;
        }
        let target = self.data("git-target");
        if self.panel != Panel::Changes
            || target["folder"] != self.chat.folder["id"]
            || target["status"] != *self.data("git")
        {
            self.modal = None;
            self.error = "The project changed. Check Changes and try again.".into();
            return None;
        }
        Some(target["detail"].clone())
    }
    pub fn branches(&mut self) {
        self.clear_project_item("branches");
        self.git_dialog("branches", V::Null);
        if self.modal.as_deref() == Some("branches") {
            self.project_read("git/branches", "branches", |s, r| match r {
                Ok(v) => {
                    s.cache.insert("branches".into(), v);
                }
                Err(e) => {
                    if s.modal.as_deref() == Some("branches") {
                        s.modal = None;
                        s.error = e;
                    }
                }
            })
        }
    }
    pub fn switch_branch(&mut self, name: &str) {
        if self.git_target("branches").is_none()
            || name.is_empty()
            || !(list(&self.data("branches")["local"]).iter().any(|b| b["name"] == name)
                || remote_branches(self.data("branches")).any(|b| b == name))
        {
            return;
        }
        self.modal = None;
        if self.data("git")["branch"] == name {
            return;
        }
        if enabled(self.data("git"), "stash") {
            self.git_dialog("switch-branch", json!(name))
        } else {
            self.git("switch", json!({"branch":name}))
        }
    }
    pub fn new_branch(&mut self, from: Option<&str>) {
        if let Some(hash) = from {
            if !list(&self.data("history")["commits"]).iter().any(|c| c["hash"] == hash) {
                return;
            }
        } else if self.git_target("branches").is_none() {
            return;
        }
        self.git_dialog("new-branch", json!(from));
        self.fields.remove("branch-name");
        self.focus = Some("branch-name");
    }
    pub fn create_branch(&mut self) {
        let Some(start) = self.git_target("new-branch") else { return };
        let branch = self.field("branch-name").trim();
        if let Some(e) = branch_problem(branch) {
            self.error = e.into();
            return;
        }
        let body = json!({"branch":branch,"create":true,"start":start});
        self.modal = None;
        self.git("switch", body);
    }
    pub fn git_menu(&mut self) {
        self.git_dialog("git-menu", V::Null)
    }
    pub fn git_action(&mut self, op: &str) {
        if self.git_target("git-menu").is_none() || !enabled(self.data("git"), op) {
            return;
        }
        self.modal = None;
        self.git(op, V::Null);
    }
    pub fn ask_discard(&mut self, only: Option<&str>) {
        let files: Vec<_> = list(&self.data("git")["unstaged"])
            .iter()
            .filter(|f| only.is_none_or(|p| f["path"] == p))
            .cloned()
            .collect();
        if !files.is_empty() {
            self.git_dialog("discard", V::Array(files))
        }
    }
    pub fn ask_undo(&mut self) {
        let top = &self.data("history")["commits"][0];
        if top["hash"].is_string() && (top["unpushed"] == true || self.data("git")["remote"] == false) {
            self.git_dialog("undo-commit", top.clone());
        }
    }
    /// Commit. During a reply the model may be in the middle of an edit, so that asks first.
    pub fn ask_commit(&mut self) {
        if self.field("commit").trim().is_empty() {
            return;
        }
        if self.chat.streaming { self.git_dialog("commit-now", V::Null) } else { self.commit() }
    }
    pub fn confirm_git(&mut self) {
        let Some(mode) = self.modal.clone() else { return };
        let Some(detail) = self.git_target(&mode) else { return };
        self.modal = None;
        match mode.as_str() {
            "switch-branch" => self.git("switch", json!({"branch":detail})),
            "commit-now" => self.commit(),
            "discard" if !list(&detail).is_empty() => self.git("discard", json!({"paths":paths(list(&detail),false)})),
            "undo-commit" if detail["hash"].is_string() && detail == self.data("history")["commits"][0] => {
                self.git("undo", V::Null)
            }
            _ => {}
        }
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    fn project() -> State {
        let mut s = State::default();
        s.panel = Panel::Changes;
        s.chat.folder = json!({"id":"work"});
        s.cache.insert("git".into(),json!({"branch":"main","head":true,"remote":false,"unstaged":[{"path":"one","code":"U"},{"path":"two","code":"M"}]}));
        s
    }
    #[test]
    fn branch_read_failure_closes_only_its_own_menu() {
        let mut s = project();
        s.branches();
        s.receive(json!({"id":1,"reply":{"ok":false,"error":"offline"}}));
        assert!(s.modal.is_none());
        assert_eq!(s.error, "offline");
        s.branches();
        s.git_menu();
        s.receive(json!({"id":2,"reply":{"ok":false,"error":"late"}}));
        assert_eq!(s.modal.as_deref(), Some("git-menu"));
        assert!(s.error.is_empty());
    }
    #[test]
    fn only_offered_remote_branches_can_be_selected() {
        let mut s = project();
        s.branches();
        s.receive(json!({"id":1,"reply":{"ok":true,"value":{"local":[{"name":"main"}],"remote":["origin/main","origin/topic/x"]}}}));
        assert_eq!(remote_branches(s.data("branches")).collect::<Vec<_>>(), ["origin/topic/x"]);
        s.switch_branch("origin/main");
        s.switch_branch("origin/invented");
        assert_eq!(s.modal.as_deref(), Some("branches"));
        s.switch_branch("origin/topic/x");
        assert_eq!(s.modal.as_deref(), Some("switch-branch"));
        s.confirm_git();
        assert_eq!(s.outbox.last().unwrap()["args"][2], json!({"branch":"origin/topic/x"}));
    }
    #[test]
    fn branch_names_exclude_git_ref_syntax() {
        for invalid in ["", "a..b", "topic.lock", "-x", "a\\b", "a/", "a//b", "a/.x", "a@{b", "a b"] {
            assert!(branch_problem(invalid).is_some(), "{invalid}")
        }
        assert!(branch_problem("topic/check").is_none());
    }
    #[test]
    fn discard_is_scoped_and_rejects_a_changed_worktree() {
        let mut s = project();
        s.ask_discard(None);
        assert!(s.outbox.is_empty());
        s.cache.get_mut("git").unwrap()["branch"] = json!("other");
        s.confirm_git();
        assert!(s.outbox.is_empty());
        s.ask_discard(Some("two"));
        s.confirm_git();
        s.confirm_git();
        assert_eq!(s.outbox.len(), 1);
        assert_eq!(s.outbox[0]["args"], json!(["POST","/a/v1/folders/work/git/discard",{"paths":["two"]}]));
    }
    #[test]
    fn remote_actions_require_matching_status() {
        let mut s = project();
        s.git_menu();
        for op in ["fetch", "pull", "push"] {
            s.git_action(op)
        }
        assert!(s.outbox.is_empty());
        s.git_action("stash");
        assert_eq!(s.outbox[0]["args"][1], "/a/v1/folders/work/git/stash");
        let g = json!({"remote":true,"head":true,"upstream":"origin/topic"});
        for op in ["fetch", "pull", "push"] {
            assert!(enabled(&g, op))
        }
    }
    #[test]
    fn undo_only_the_reviewed_local_tip_and_restore_its_message() {
        let mut s = project();
        s.cache.insert("history".into(), json!({"commits":[{"hash":"first","subject":"Title","body":"Detail"}]}));
        s.ask_undo();
        s.confirm_git();
        assert_eq!(s.outbox[0]["args"][1], "/a/v1/folders/work/git/undo");
        s.receive(json!({"id":1,"reply":{"ok":true}}));
        assert_eq!(s.field("commit"), "Title\n\nDetail");
    }
}
