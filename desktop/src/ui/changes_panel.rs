use super::{shell::*, *};
use basalt_desktop::{
    changes::{diff_key, paths},
    git_actions::{enabled, remote_branches},
};
use chrono::{Local, TimeZone};

const INK: u32 = 0xe9eaec;
const DIM: u32 = 0x74777e;
const ICON: u32 = 0x5f6268;
const RAISED: u32 = 0x1e1f23;
const WARN: u32 = 0xd9a35a;

fn tip(title: impl Into<SharedString>) -> impl Fn(&mut Window, &mut App) -> AnyView {
    let title = title.into();
    move |_, cx| cx.new(|_| Tip(title.clone())).into()
}

fn chevron(open: bool) -> Svg {
    icon("chev")
        .size(px(12.))
        .text_color(rgb(DIM))
        .when(open, |i| i.with_transformation(Transformation::rotate(radians(std::f32::consts::FRAC_PI_2))))
}

fn glyph(name: &'static str, active: bool, hover: u32) -> Div {
    row()
        .size(px(28.))
        .flex_none()
        .rounded(px(7.))
        .justify_center()
        .group("git-icon")
        .when(active, |d| d.bg(rgb(CARD)))
        .hover(move |d| d.bg(rgb(hover)))
        .child(
            icon(name)
                .size(px(16.))
                .text_color(rgb(if active { INK } else { ICON }))
                .group_hover("git-icon", |d| d.text_color(rgb(INK))),
        )
}
fn link(symbol: &'static str, title: &'static str) -> Div {
    row()
        .h(px(28.))
        .px(px(8.))
        .rounded(px(7.))
        .gap(px(6.))
        .hover(|d| d.bg(rgb(HOVER)).text_color(rgb(INK)))
        .text_color(rgb(SOFT))
        .text_size(px(13.))
        .whitespace_nowrap()
        .when(!symbol.is_empty(), |d| d.child(icon(symbol).size(px(15.)).text_color(rgb(ICON))))
        .child(title)
}
fn counters(item: &V) -> Div {
    row().gap(px(6.)).flex_none().children(
        [("ahead", "↑"), ("behind", "↓")]
            .into_iter()
            .filter(|&(k, _)| number(&item[k]) > 0.)
            .map(|(k, sign)| label(format!("{sign}{}", item[k]), 12.5, DIM)),
    )
}
fn menu_entry(symbol: &'static str, name: &str, mono: bool, available: bool) -> Div {
    row()
        .w_full()
        .flex_none()
        .gap(px(10.))
        .rounded(px(7.))
        .px(px(10.))
        .py(px(8.))
        .when(available, |d| d.hover(|d| d.bg(rgb(HOVER))))
        .child(icon(symbol).size(px(16.)).text_color(rgb(DIM)))
        .child(
            label(name.to_owned(), if mono { 13. } else { 14. }, if available { INK } else { DIM })
                .flex_1()
                .truncate()
                .line_height(px(if mono { 20.15 } else { 21.7 }))
                .when(mono, |d| d.font_family("Geist Mono")),
        )
}
fn menu_label(title: &'static str) -> Div {
    label(title, 12.5, DIM).line_height(px(19.375)).px(px(10.)).pt(px(8.)).pb(px(4.)).flex_none()
}
impl Desktop {
    fn git_popup(&self, branches: bool, cx: &Cx) -> Div {
        let mut menu = col().gap(px(1.));
        if branches {
            let data = self.s.data("branches");
            if data.is_null() {
                menu = menu.child(menu_label("Reading branches…"));
            } else {
                menu = menu.child(menu_label("Branches"));
                for (i, b) in list(&data["local"]).iter().enumerate() {
                    let name = text(&b["name"]).to_owned();
                    let entry = menu_entry("branch", &name, true, true)
                        .child(counters(b).when(b["current"] == true, |d| {
                            d.child(icon("check").size(px(16.)).text_color(rgb(SOFT)))
                        }));
                    menu = menu.child(action(cx, ("branch", i), entry, move |s| s.switch_branch(&name)));
                }
                for (i, name) in remote_branches(data).enumerate() {
                    let name = name.to_owned();
                    if i == 0 {
                        menu = menu.child(menu_label("Remote"))
                    }
                    menu = menu.child(action(
                        cx,
                        ("remote-branch", i),
                        menu_entry("cloud", &name, true, true),
                        move |s| s.switch_branch(&name),
                    ));
                }
                menu = menu.child(action(cx, "new-branch", menu_entry("plus", "New branch", false, true), |s| {
                    s.new_branch(None)
                }));
            }
        } else {
            let g = self.s.data("git");
            for (op, title, symbol, key) in [
                ("fetch", "Fetch", "cloud", ""),
                ("pull", "Pull", "pull", "behind"),
                ("push", "Push", "up", "ahead"),
                ("stash", "Stash changes", "archive", ""),
            ] {
                let available = enabled(g, op);
                let entry = menu_entry(symbol, title, false, available)
                    .when(number(&g[key]) > 0., |d| d.child(label(g[key].to_string(), 12.5, DIM)));
                menu = if available {
                    menu.child(action(cx, op, entry, move |s| s.git_action(op)))
                } else {
                    menu.child(entry)
                };
            }
        }
        let content = div().child(menu.id("git-options").max_h(px(400.)).overflow_y_scroll());
        overlays::popover(content, cx)
            .measure("git-popover", cx)
            .w(px(if branches { 280. } else { 220. }))
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
    }
    pub fn git_header(&self, header: Div, cx: &Cx) -> Div {
        let s = &self.s;
        let g = s.data("git");
        if s.chat.folder.is_null() || g.is_null() {
            let (symbol, title) =
                if s.chat.folder.is_null() { ("branch", "Changes") } else { ("folder", text(&s.chat.folder["name"])) };
            return header
                .child(icon(symbol).size(px(16.)).text_color(rgb(DIM)))
                .child(label(title.to_owned(), 14., INK).font_family("BasaltMedium").truncate());
        }
        let branches = s.modal.as_deref() == Some("branches");
        let more = s.modal.as_deref() == Some("git-menu");
        let branch = row()
            .ml(px(-8.))
            .px(px(8.))
            .h(px(32.))
            .gap(px(8.))
            .min_w_0()
            .rounded(px(8.))
            .hover(|d| d.bg(rgb(CARD)))
            .when(branches, |d| d.bg(rgb(CARD)))
            .child(icon("branch").size(px(16.)).text_color(rgb(DIM)))
            .child(
                label(text(&g["branch"]).to_owned(), 13., INK)
                    .font_family("Geist Mono")
                    .font_weight(FontWeight::MEDIUM)
                    .truncate(),
            )
            .child(chevron(true));
        let history_hint = if s.project.changes.history { "Show the changes" } else { "Show the history" };
        let branch_hint =
            g["upstream"].as_str().map_or_else(|| "Switch branch".to_owned(), |name| format!("Tracking {name}"));
        let buttons = row()
            .gap(px(2.))
            .flex_none()
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .child(
                action(cx, "git-view", glyph("clock", s.project.changes.history, CARD), State::toggle_history)
                    .tooltip(tip(history_hint)),
            )
            .child(action(cx, "git-refresh", glyph("redo", false, CARD), State::refresh_panel).tooltip(tip("Refresh")))
            .child(
                overlays::menu_trigger(cx, "git-menu", glyph("dots", more, CARD), more, State::git_menu)
                    .tooltip(tip("More")),
            );
        header
            .relative()
            .child(
                overlays::menu_trigger(cx, "branch-menu", branch, branches, State::branches)
                    .tooltip(tip(branch_hint))
                    .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation()),
            )
            .when(number(&g["ahead"]) > 0. || number(&g["behind"]) > 0., |d| d.child(counters(g)))
            .child(div().flex_1())
            .child(buttons)
            .when(branches || more, |d| {
                d.child(deferred(
                    div()
                        .absolute()
                        .when(branches, |d| d.left(px(8.)).top(px(44.)).w(px(280.)))
                        .when(more, |d| d.right(px(10.)).top(px(42.)).w(px(220.)))
                        .child(self.git_popup(branches, cx)),
                ))
            })
    }
}

const DIFF_LINE: f32 = 21.25;
fn git_line(line: &str) -> Div {
    diff_line(line).h(px(DIFF_LINE)).whitespace_nowrap()
}
/// The lines of a diff that the panel shows.
pub(super) struct Diff {
    rows: Vec<String>,
    longest: Option<usize>,
}
impl Diff {
    fn new(source: &str) -> Self {
        let rows: Vec<_> = diff_rows(source).map(str::to_owned).collect();
        Self { longest: rows::longest(rows.iter().map(String::as_str)), rows }
    }
}

fn age(when: i64, now: i64) -> String {
    let min = ((now as f64 - when as f64) / 60.).round() as i64;
    let hours = (min as f64 / 60.).round() as i64;
    let days = (hours as f64 / 24.).round() as i64;
    if min < 1 {
        "Just now".into()
    } else if min < 60 {
        format!("{min} min ago")
    } else if hours < 24 {
        format!("{hours} h ago")
    } else if days == 1 {
        "Yesterday".into()
    } else if days < 30 {
        format!("{days} days ago")
    } else {
        Local
            .timestamp_opt(when, 0)
            .single()
            .map_or_else(|| "Unknown date".to_owned(), |date| date.format("%b %-d, %Y").to_string())
    }
}
const BODY_INSET: f32 = 10.;
fn body_scroll(id: &'static str) -> Stateful<Div> {
    scroll(id).px(px(BODY_INSET)).pb(px(12.))
}
fn git_card() -> Div {
    col().flex_none().min_w_0().bg(rgb(CARD)).rounded(px(8.)).overflow_hidden()
}
impl Desktop {
    fn git_empty(&self, title: &str, loading: bool, cx: &Cx) -> Div {
        col()
            .measure("git-empty", cx)
            .flex_none()
            .mt(relative(0.4))
            .px(px(20.))
            .items_center()
            .gap(px(10.))
            .text_center()
            .when(loading, |d| d.child(steps::loading(self.started.elapsed().as_secs_f32())))
            .child(label(title.to_owned(), 14., DIM).line_height(px(21.7)))
    }
    fn changed_file(&self, side: &str, f: &V, first: bool, cx: &Cx) -> Div {
        let path = text(&f["path"]).to_owned();
        let key = diff_key(side, &path);
        let open = self.s.diff_open(side, &path);
        let staged = side == "staged";
        let working = matches!(side, "staged" | "unstaged");
        let code = text(&f["code"]);
        let color = match code {
            "M" => WARN,
            "A" | "U" => GREEN,
            "D" | "C" => RED,
            _ => SOFT,
        };
        let dir = path.rfind('/').map_or(0, |i| i + 1);
        let path_label = StyledText::new(path.clone()).with_highlights(
            (dir > 0).then_some((0..dir, HighlightStyle { color: Some(rgb(DIM).into()), ..Default::default() })),
        );
        let mut title = row()
            .when(first, |d| d.measure("first-change", cx))
            .flex_1()
            .min_w_0()
            .px(px(12.))
            .py(px(10.))
            .gap(px(8.))
            .child(chevron(open))
            .child(
                label(code.to_owned(), 11.5, color)
                    .line_height(px(15.))
                    .font_family("BasaltSemibold")
                    .text_center()
                    .w(px(12.))
                    .flex_none(),
            )
            .child(
                div()
                    .font_family("Geist Mono")
                    .text_size(px(13.))
                    .line_height(px(17.))
                    .text_color(rgb(INK))
                    .flex_1()
                    .min_w_0()
                    .truncate()
                    .child(path_label),
            );
        if let Some(added) = f["added"].as_u64() {
            let removed = f["removed"].as_u64().unwrap_or(0);
            title = title.child(
                row()
                    .gap(px(3.))
                    .flex_none()
                    .child(label(format!("+{added}"), 12., GREEN).line_height(px(16.)))
                    .when(removed > 0, |d| d.child(label(format!("−{removed}"), 12., RED).line_height(px(16.)))),
            );
        }
        let path_hint = f["from"].as_str().map_or_else(|| path.clone(), |from| format!("{from} → {path}"));
        let mut line = row().relative().group("change-file").child(
            action(cx, SharedString::from(key.clone()), title, {
                let side = side.to_owned();
                let path = path.clone();
                move |s| s.toggle_diff(&side, &path)
            })
            .tooltip(tip(path_hint)),
        );
        if working {
            let op = if staged { "unstage" } else { "stage" };
            let payload = json!({"paths":paths(std::slice::from_ref(f),staged)});
            let discard_hint = format!("{} {path}", if code == "U" { "Delete" } else { "Discard changes to" });
            let stage_hint = format!("{} {path}", if staged { "Unstage" } else { "Stage" });
            let actions = row()
                .absolute()
                .right(px(6.))
                .pl(px(8.))
                .gap(px(2.))
                .bg(rgb(CARD))
                .opacity(0.)
                .group_hover("change-file", |d| d.opacity(1.))
                .when(!staged, |d| {
                    d.child(
                        action(
                            cx,
                            SharedString::from(format!("discard/{key}")),
                            glyph("undo", false, HOVER),
                            move |s| s.ask_discard(Some(&path)),
                        )
                        .tooltip(tip(discard_hint)),
                    )
                })
                .child(
                    action(
                        cx,
                        SharedString::from(format!("{op}/{key}")),
                        glyph(if staged { "min" } else { "plus" }, false, HOVER),
                        move |s| s.git(op, payload.clone()),
                    )
                    .tooltip(tip(stage_hint)),
                );
            line = line.child(actions);
        }
        git_card().when(!working, |d| d.bg(rgb(RAISED))).child(line).when(open, |d| {
            let v = self.s.data(&key);
            let mut diff = col()
                .id(SharedString::from(format!("git-scroll/{key}")))
                .overflow_x_scroll()
                .py(px(8.))
                .bg(rgb(0x121315))
                .font_family("Geist Mono");
            if v.is_null() {
                diff = diff.child(
                    row()
                        .px(px(16.))
                        .gap(px(8.))
                        .child(steps::spinner(self.started.elapsed().as_secs_f32()))
                        .child(label("Reading the diff", 12.5, SOFT)),
                );
            } else if let Some(error) = v["error"].as_str() {
                diff = diff.child(git_line(&format!("@@ {error}")));
            } else {
                let lines = self.diffs.get(&key, kept::fingerprint(&v["diff"]), || Diff::new(text(&v["diff"])));
                diff = if lines.rows.is_empty() {
                    diff.child(git_line("No difference"))
                } else {
                    let (count, longest) = (lines.rows.len(), lines.longest);
                    diff.child(
                        rows::even(count, DIFF_LINE, move |i, _, _| git_line(&lines.rows[i]).into_any_element())
                            .widest(longest),
                    )
                };
            }
            d.child(diff)
        })
    }
    fn commit_card(&self, i: usize, c: &V, cx: &Cx) -> Div {
        let s = &self.s;
        let now = Local::now().timestamp();
        let hash = text(&c["hash"]).to_owned();
        let open = s.field("hash") == hash;
        let meta = row()
            .gap(px(8.))
            .overflow_hidden()
            .whitespace_nowrap()
            .child(label(text(&c["short"]).to_owned(), 12., SOFT).font_family("Geist Mono").flex_none())
            .child(label(text(&c["author"]).to_owned(), 12.5, DIM).line_height(px(19.375)).truncate())
            .child(label(age(c["when"].as_i64().unwrap_or(0), now), 12.5, DIM).line_height(px(19.375)).flex_none())
            .when(c["unpushed"] == true, |d| {
                d.child(
                    label("Not pushed", 12.5, WARN).line_height(px(19.375)).flex_grow_1().flex_shrink_0().text_right(),
                )
            });
        let top = col()
            .when(i == 0, |d| d.measure("git-revision", cx))
            .w_full()
            .gap(px(2.))
            .py(px(10.))
            .px(px(12.))
            .hover(|d| d.bg(rgb(RAISED)))
            .when(open, |d| d.bg(rgb(RAISED)))
            .child(row().w_full().min_w_0().child(
                label(text(&c["subject"]).to_owned(), 14., INK).min_w_0().flex_1().line_height(px(21.7)).truncate(),
            ))
            .child(meta);
        let mut card = git_card().child(action(cx, ("revision", i), top, move |s| s.revision(&hash)));
        if open {
            let revision = s.data("revision");
            let files = list(&revision["files"]);
            let mut detail = col().pt(px(4.)).px(px(8.)).pb(px(8.)).gap(px(6.));
            if let Some(message) = c["body"].as_str().filter(|v| !v.is_empty()) {
                detail = detail.child(
                    label(message.to_owned(), 13., SOFT).line_height(px(20.15)).pt(px(4.)).px(px(4.)).pb(px(2.)),
                );
            }
            if files.is_empty() {
                let loading = revision.is_null();
                detail = detail.child(
                    row()
                        .p(px(4.))
                        .gap(px(6.))
                        .when(loading, |d| d.child(steps::spinner(self.started.elapsed().as_secs_f32())))
                        .child(label(if loading { "Reading the commit" } else { "No files of this folder" }, 13., DIM)),
                );
            } else {
                detail = detail
                    .children(files.iter().enumerate().map(|(i, f)| self.changed_file(s.field("hash"), f, i == 0, cx)));
            }
            let copy = s.field("hash").to_owned();
            let from = copy.clone();
            let actions = row()
                .gap(px(4.))
                .child(
                    glyph("copy", false, CARD)
                        .id(("copy-hash", i))
                        .tooltip(tip("Copy the hash"))
                        .cursor_pointer()
                        .on_click(cx.listener(move |ui, _, _, cx| {
                            ui.copy_text(copy.clone(), "Copied the hash", cx);
                        })),
                )
                .when(i == 0 && (c["unpushed"] == true || s.data("git")["remote"] == false), |d| {
                    d.child(action(cx, "Undo commit", link("undo", "Undo commit"), State::ask_undo))
                })
                .child(action(cx, ("branch-from", i), link("branch", "Branch from here"), move |s| {
                    s.new_branch(Some(&from))
                }));
            card = card.child(detail.child(actions));
        }
        card
    }
    fn git_history(&self, width: f32, cx: &Cx) -> Stateful<Div> {
        let s = &self.s;
        let h = s.data("history");
        let mut body = body_scroll("git-history");
        let commits = list(&h["commits"]);
        if commits.is_empty() {
            if !s.project.changes.loading
                && let Some(error) = h["error"].as_str()
            {
                return body.child(self.git_empty(error, false, cx));
            }
            let head = s.data("git")["head"] == true;
            return body.child(self.git_empty(if head { "Reading the history" } else { "No commits yet" }, head, cx));
        }
        // what an open commit shows can change while it is off screen
        let open = |c: &V| if s.field("hash") == text(&c["hash"]) { self.changes } else { 0 };
        let keys: Vec<_> = commits.iter().map(open).collect();
        let build =
            cx.processor(|ui: &mut Desktop, i: usize, _, cx| match list(&ui.s.data("history")["commits"]).get(i) {
                Some(c) => ui.commit_card(i, c, cx).into_any_element(),
                None => Empty.into_any_element(),
            });
        body = body.child(rows::measured(&self.git_heights[2], width, keys.into_iter(), build).gap(6.));
        body.when(h["more"] == true, |d| {
            d.child(
                row()
                    .mt(px(8.))
                    .justify_center()
                    .child(action(cx, "git-more", link("", "Older commits"), |s| s.load_history(true))),
            )
        })
    }
}

impl Desktop {
    fn git_footer(&self, push: bool, staged: usize, cx: &Cx) -> Div {
        let s = &self.s;
        let changes = &s.project.changes;
        let busy = changes.pending == if push { "push" } else { "commit" };
        let ready = !changes.busy && (push || !s.field("commit").trim().is_empty());
        let title = if busy {
            if push { "Pushing" } else { "Committing" }.to_owned()
        } else if push {
            "Push to origin".to_owned()
        } else if staged == 0 {
            "Commit all".to_owned()
        } else {
            format!("Commit {staged} staged")
        };
        let button = row()
            .w_full()
            .h(px(38.))
            .justify_center()
            .gap(px(8.))
            .rounded(px(8.))
            .bg(rgb(if ready { ACCENT } else { RAISED }))
            .when(ready, |d| d.hover(|d| d.bg(rgb(0xff8a52))))
            .when(busy, |d| d.child(steps::spinner(self.started.elapsed().as_secs_f32())))
            .child(label(title, 15., if ready { 0x111111 } else { DIM }).font_family("BasaltMedium"));
        let mut footer = col().flex_none().gap(px(8.)).pt(px(10.)).px(px(12.)).pb(px(12.));
        if !push {
            footer = footer.child(
                div()
                    .measure("git-message", cx)
                    .h(px(66.))
                    .bg(rgb(CARD))
                    .rounded(px(8.))
                    .px(px(12.))
                    .py(px(10.))
                    .overflow_hidden()
                    .child(self.inputs["commit"].clone()),
            );
        }
        let id = if push { "git-push" } else { "git-commit" };
        footer = if ready {
            footer.child(action(cx, id, button, move |s| if push { s.git("push", V::Null) } else { s.ask_commit() }))
        } else {
            footer.child(button.measure(id, cx))
        };
        footer.when(
            !push && !changes.drafted.is_empty() && changes.drafted == s.field("commit") && !s.model().is_empty(),
            |d| {
                d.child(
                    label(format!("Message written by {}", s.model()), 12.5, DIM).line_height(px(19.375)).text_center(),
                )
            },
        )
    }
    /// The cards of one side's files; the first of them may be the first of the panel.
    fn changed_files(&self, side: &'static str, files: &[V], width: f32, leads: bool, cx: &Cx) -> rows::Rows {
        let keys: Vec<_> = files
            .iter()
            .map(|f| {
                let path = text(&f["path"]);
                if self.s.diff_open(side, path) {
                    1 + kept::fingerprint(self.s.data(&diff_key(side, path))) / 2
                } else {
                    0
                }
            })
            .collect();
        let build = cx.processor(move |ui: &mut Desktop, i: usize, _, cx| match list(&ui.s.data("git")[side]).get(i) {
            Some(f) => ui.changed_file(side, f, i == 0 && leads, cx).into_any_element(),
            None => Empty.into_any_element(),
        });
        rows::measured(&self.git_heights[usize::from(side == "unstaged")], width, keys.into_iter(), build).gap(6.)
    }
    pub fn changes(&self, width: f32, cx: &Cx) -> Div {
        let s = &self.s;
        let g = s.data("git");
        let container = col().flex_1().min_h_0().min_w_0();
        let width = width - 2. * BODY_INSET;
        let mut body = body_scroll("git-panel");
        if s.chat.folder.is_null() {
            return container.child(body.child(self.git_empty("Pick the chat's folder first", false, cx)));
        }
        if g.is_null() {
            let error = text(s.data("git-error"));
            let title = if error.is_empty() {
                "Reading Git"
            } else if error.to_ascii_lowercase().contains("not a git repository") {
                "This folder is not a Git repository."
            } else {
                error
            };
            return container.child(body.child(self.git_empty(title, error.is_empty(), cx)));
        }
        let changes = &s.project.changes;
        if changes.history {
            return container.child(self.git_history(width, cx));
        }
        let staged = list(&g["staged"]).len();
        let dirty = staged > 0 || !list(&g["unstaged"]).is_empty();
        let mut push = false;
        if dirty {
            for (side, title, op, all) in
                [("staged", "Staged", "unstage", "Unstage all"), ("unstaged", "Changes", "stage", "Stage all")]
            {
                let files = list(&g[side]);
                if files.is_empty() {
                    continue;
                }
                let payload = json!({"paths":paths(files,side=="staged")});
                let actions = row()
                    .flex_none()
                    .gap(px(2.))
                    .when(side == "unstaged", |d| {
                        d.child(
                            action(cx, "discard-all", glyph("undo", false, CARD), |s| s.ask_discard(None))
                                .tooltip(tip("Discard all")),
                        )
                    })
                    .child(
                        action(cx, all, glyph(if side == "staged" { "min" } else { "plus" }, false, CARD), move |s| {
                            s.git(op, payload.clone())
                        })
                        .tooltip(tip(all)),
                    );
                body = body
                    .child(
                        row()
                            .flex_none()
                            .h(px(36.))
                            .pl(px(6.))
                            .pr(px(2.))
                            .gap(px(8.))
                            .when(side == "unstaged" && staged > 0, |d| d.mt(px(6.)))
                            .child(label(title, 13., INK).line_height(px(20.15)).font_family("BasaltMedium"))
                            .child(label(files.len().to_string(), 13., DIM).flex_1())
                            .child(actions),
                    )
                    .child(self.changed_files(side, files, width, side == "staged" || staged == 0, cx));
            }
        } else if changes.committed.is_some() || (number(&g["ahead"]) > 0. && g["remote"] == true) {
            if let Some((hash, message)) = &changes.committed {
                body = body.child(
                    git_card()
                        .py(px(14.))
                        .px(px(16.))
                        .gap(px(4.))
                        .child(
                            row()
                                .gap(px(8.))
                                .child(icon("check").size(px(16.)).text_color(rgb(GREEN)))
                                .child(label("Committed", 15., INK))
                                .child(
                                    label(hash.chars().take(7).collect::<String>(), 13., INK).font_family("Geist Mono"),
                                ),
                        )
                        .child(label(message.lines().next().unwrap_or_default().to_owned(), 14., SOFT)),
                );
            }
            push = g["remote"] == true && (number(&g["ahead"]) > 0. || text(&g["upstream"]).is_empty());
        } else {
            body = body.child(self.git_empty("No changes", false, cx));
        }
        if !changes.draft_error.is_empty() && s.field("commit").is_empty() {
            body = body.child(label(changes.draft_error.clone(), 13., DIM).pt(px(10.)).px(px(6.)));
        }
        container.child(body).when(dirty || push, |d| d.child(self.git_footer(push, staged, cx)))
    }
}

impl Desktop {
    pub(super) fn git_dialog(&self, mode: &str) -> DialogPrompt {
        let s = &self.s;
        let g = s.data("git");
        let detail = &s.data("git-target")["detail"];
        if mode == "new-branch" {
            let from =
                detail.as_str().and_then(|hash| list(&s.data("history")["commits"]).iter().find(|c| c["hash"] == hash));
            let title =
                from.map_or_else(|| "New branch".to_owned(), |c| format!("New branch from {}", text(&c["short"])));
            let start = from.map_or_else(|| text(&g["branch"]).to_owned(), |c| format!("\"{}\"", text(&c["subject"])));
            return DialogPrompt::new(
                title,
                format!("It starts from {start} and becomes the current branch."),
                "Create",
                State::create_branch,
            )
            .child(label("Name", 13., SOFT))
            .child(self.field("branch-name"));
        }
        let count = basalt_desktop::changes::count(g);
        let (title, message, yes) = match mode {
            "switch-branch" => (
                format!("Switch to {}?", text(detail)),
                format!(
                    "{count} changed {} along to {}.",
                    if count == 1 { "file comes" } else { "files come" },
                    text(detail)
                ),
                "Switch",
            ),
            "commit-now" => (
                format!("Commit while {} is working?", if s.model().is_empty() { "the model" } else { s.model() }),
                "It may still be changing files, so the commit could catch a half-finished edit.".into(),
                "Commit",
            ),
            "undo-commit" => (
                "Undo this commit?".into(),
                format!("\"{}\" comes off {}. Its changes stay, staged.", text(&detail["subject"]), text(&g["branch"])),
                "Undo commit",
            ),
            _ => {
                let files = list(detail);
                let fresh = files.iter().filter(|f| f["code"] == "U").count();
                let deleting = files.len() == 1 && fresh == 1;
                let title = if files.len() == 1 {
                    format!(
                        "{} {}?",
                        if deleting { "Delete" } else { "Discard changes to" },
                        text(&files[0]["path"]).rsplit('/').next().unwrap_or_default()
                    )
                } else {
                    format!("Discard {} changes?", files.len())
                };
                let message = if deleting {
                    "Git does not track this file yet, so discarding it deletes it. This can't be undone.".into()
                } else if fresh > 0 {
                    format!(
                        "{fresh} {} new to git {} deleted, and the rest go back to how they were staged or committed. This can't be undone.",
                        if fresh == 1 { "file" } else { "files" },
                        if fresh == 1 { "is" } else { "are" }
                    )
                } else {
                    "The changes go back to how they were staged or committed. This can't be undone.".into()
                };
                (title, message, if deleting { "Delete" } else { "Discard" })
            }
        };
        let prompt = DialogPrompt::new(title, message, yes, State::confirm_git);
        if mode == "discard" { prompt.destructive() } else { prompt }
    }
}

#[cfg(test)]
mod tests {
    use super::{age, diff_rows};
    #[test]
    fn diff_hides_metadata_without_losing_blank_lines() {
        let diff = "diff --git a/file b/file\nindex 111..222\n--- a/file\n+++ b/file\n@@ hunk\n-old\n\n+new\n\\ No newline at end of file\n";
        assert_eq!(diff_rows(diff).collect::<Vec<_>>(), ["@@ hunk", "-old", "", "+new"]);
    }
    #[test]
    fn commit_ages_round_like_the_history_list() {
        for (seconds, label) in
            [(29, "Just now"), (30, "1 min ago"), (3600, "1 h ago"), (86400, "Yesterday"), (172800, "2 days ago")]
        {
            assert_eq!(age(0, seconds), label);
        }
    }
}
