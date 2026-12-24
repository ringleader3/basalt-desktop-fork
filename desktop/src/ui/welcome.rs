use super::*;
use Page::*;
use basalt_desktop::checks::Blocker;
fn client() -> &'static str {
    if cfg!(target_os = "macos") { "Mac" } else { "PC" }
}
fn link(cx: &Cx, s: &'static str, a: impl Fn(&mut State) + 'static) -> Stateful<Div> {
    action(cx, s, div().py(px(10.)).child(shell::underlined_label(s, 15., SECOND)), a)
}
/// The OS keychain is locked or could not be read. The error shows as one short line, and Try again (on Linux after
/// opening the keyring prompt once more) repeats the page's work.
fn keyring(s: &State) -> bool {
    s.keyring_locked()
}
fn again(s: &State, action: fn(&mut State)) -> fn(&mut State) {
    if s.keyring_locked() { State::retry_keyring } else { action }
}
/// Where this OS keeps the pairing keys, for the keychain screens.
fn keychain() -> &'static str {
    if cfg!(target_os = "macos") {
        "this Mac's login keychain"
    } else if cfg!(windows) {
        "Credential Manager"
    } else {
        "this PC's keyring"
    }
}
fn machine_name(m: &V) -> String {
    if m["kind"] == "local" { "this PC".into() } else { format!("“{}”", text(&m["name"])) }
}
fn primary(cx: &Cx, s: impl Into<SharedString>, a: impl Fn(&mut State) + 'static) -> Stateful<Div> {
    action(cx, "primary", primary_face(s).hover(|d| d.bg(rgb(0xff8a52))), a)
}
fn primary_face(s: impl Into<SharedString>) -> Div {
    row()
        .h(px(46.))
        .px(px(22.))
        .rounded(px(8.))
        .bg(rgb(ACCENT))
        .child(label(s, 15., BG).font_weight(FontWeight::MEDIUM))
}
struct Layout {
    w: f32,
    h: f32,
}
impl Layout {
    fn intro(&self, title: impl Into<SharedString>, lede: impl Into<SharedString>) -> Div {
        let sz = (self.w * 0.036).min(self.h * 0.062).clamp(28., 44.);
        let body = (self.h * 0.022).clamp(16., 18.);
        col()
            .w_full()
            .child(
                label(title, sz, FG)
                    .font_family("BasaltDisplay")
                    .line_height(px(sz * 1.06))
                    .mb(px((self.h * 0.02).clamp(10., 18.))),
            )
            .child(label(lede, body, 0xaab3ba).max_w(px(body * 32.)).mb(px((self.h * 0.036).clamp(16., 32.))))
    }
    /// A wait with nothing to choose yet: the hex loader beside a short title, and one sentence under it.
    fn waiting(&self, title: &'static str, detail: &'static str, elapsed: f32) -> Div {
        let size = (self.w * 0.026).clamp(22., 30.);
        col()
            .w_full()
            .child(
                row()
                    .gap(px(14.))
                    .mb(px((self.h * 0.02).clamp(10., 18.)))
                    .child(steps::loading(elapsed))
                    .child(label(title, size, FG).font_family("BasaltDisplay").line_height(px(size * 1.06))),
            )
            .child(label(detail, (self.h * 0.022).clamp(16., 18.), 0xaab3ba))
    }
    fn loading(&self, note: String, detail: &'static str, elapsed: f32) -> Div {
        let size = (self.w * 0.026).clamp(22., 30.);
        let block = |w, h| div().w(px(w)).max_w_full().h(px(h)).rounded(px(4.)).bg(rgb(LINE));
        let skeleton = card()
            .debug_selector(|| "model-skeleton".into())
            .px(px(24.))
            .py(px((self.h * 0.028).clamp(14., 22.)))
            .child(col().min_w_0().gap(px(10.)).child(block(176., 20.)).child(block(256., 14.)))
            .child(block(80., 26.));
        col()
            .w_full()
            .child(
                row()
                    .gap(px(14.))
                    .mb(px((self.h * 0.02).clamp(10., 18.)))
                    .child(steps::loading(elapsed))
                    .child(label(note, size, FG).font_family("BasaltDisplay").line_height(px(size * 1.06))),
            )
            .child(label(detail, (self.h * 0.022).clamp(16., 18.), 0xaab3ba).mb(px((self.h * 0.036).clamp(16., 32.))))
            .child(skeleton)
            .child(self.actions().child(primary_face("Get started").opacity(0.45)))
    }
    fn option(
        &self,
        cx: &Cx,
        id: usize,
        title: impl Into<SharedString>,
        detail: impl Into<SharedString>,
        off: bool,
        a: impl Fn(&mut State) + 'static,
    ) -> Stateful<Div> {
        action(
            cx,
            ("choice", id),
            card()
                .group("choice")
                .px(px(18.))
                .py(px((self.h * 0.019).clamp(10., 16.)))
                .when(!off, |d| d.hover(|d| d.bg(rgba(0xff7a3d0d)).border_color(rgba(0xff7a3d73))))
                .when(off, |d| d.opacity(0.6))
                .child(
                    col()
                        .min_w_0()
                        .gap(px(2.))
                        .child(label(title, 16., FG).font_weight(FontWeight::SEMIBOLD))
                        .child(label(detail, 14., SECOND)),
                )
                .when(!off, |d| d.child(label("→", 18., MUTED).group_hover("choice", |d| d.text_color(rgb(ACCENT))))),
            a,
        )
    }
    fn actions(&self) -> Div {
        row().flex_wrap().gap(px(20.)).mt(px((self.h * 0.034).clamp(16., 28.)))
    }
}

impl Desktop {
    fn content(&self, l: &Layout, cx: &Cx) -> Div {
        let s = &self.s;
        let t = &s.setup;
        let name =
            if matches!(s.page, Paired | Install) && t.paired.is_object() { text(&t.paired["name"]) } else { &t.name };
        let form = |d: Div, button, back| {
            d.child(l.actions().child(primary(cx, button, State::advance)).child(link(cx, "Back", move |s| s.go(back))))
        };
        let field = |k, title: &'static str| {
            col().gap(px(6.)).mb(px(14.)).max_w(px(440.)).child(label(title, 14., SECOND)).child(self.field(k))
        };
        let ssh = || {
            l.intro("Set up Basalt on a computer over SSH.",format!("Basalt signs in with your SSH keys, installs itself on that computer and pairs with this {}. No pairing code needed.",client()))
        };
        match s.page {
            Machines => self.machines(l, cx),
            Address => {
                let d =
                    l.intro("Connect by address.", "For a computer that isn't on this network, or doesn't show up.");
                form(d.child(field("address", "Address")), "Continue", Machines)
            }
            Ssh => {
                let d =
                    ssh().child(field("target", "SSH target")).child(field("options", "SSH options, if you need any"));
                form(d, "Install and connect", Machines)
            }
            Pair => {
                let d=l.intro(format!("Enter the code from {name}."),
                    "On that computer, run basalt-manager pair and type the code it prints. Or pair over SSH, which needs no code.");
                let codes = row().gap(px(10.)).children(CODES.iter().enumerate().map(|(i, k)| {
                    row()
                        .gap(px(10.))
                        .when(i > 0, |d| d.child(label("–", 16., MUTED)))
                        .child(div().w(px(92.)).child(self.field(k)))
                }));
                form(
                    d.child(codes),
                    if t.busy { "Connecting" } else { "Connect" },
                    if t.manual { Address } else { Machines },
                )
            }
            Paired => {
                let title = format!("Paired with “{name}”.");
                let lead = format!(
                    "This {} and “{name}” trust each other now. Next, Basalt checks what that computer can run.",
                    client()
                );
                l.intro(title, lead).child(l.actions().child(primary(cx, "Continue", State::advance)))
            }
            Install => {
                let done = t.paired.is_object();
                let header = if done {
                    l.intro(
                        "Basalt is installed.",
                        format!("Basalt is installed on “{name}” and paired with this {}.", client()),
                    )
                } else {
                    ssh()
                };
                let elapsed = self.started.elapsed().as_secs_f32();
                let retry = again(s, State::install);
                let actions = l
                    .actions()
                    .when(t.busy, |d| d.child(steps::installing(elapsed)))
                    .when(done, |d| d.child(primary(cx, "Continue", State::advance)))
                    .when(!t.busy && !done, |d| {
                        d.child(primary(cx, "Try again", retry)).child(link(cx, "Change the SSH target", |s| {
                            s.go(Ssh);
                            s.focus = Some("target")
                        }))
                    })
                    .when(!done, |d| d.child(link(cx, "Back", |s| s.go(Machines))));
                header
                    .child(steps::checklist(&t.steps, elapsed))
                    .child(actions.debug_selector(|| "install-actions".into()))
            }
            Repair => {
                let m = s.machine.clone();
                let id = text(&m["id"]).to_owned();
                let lead = format!(
                    "The pairing key is no longer in {}, so Basalt can't connect. Pair again, or remove this machine from your list.",
                    keychain()
                );
                l.intro(format!("Pair {} again.", machine_name(&m)), lead).child(
                    l.actions()
                        .debug_selector(|| "repair-actions".into())
                        .child(primary(cx, "Pair again", move |s| s.repair(&m)).debug_selector(|| "repair-pair".into()))
                        .child(
                            link(cx, "Remove this machine", move |s| s.forget_machine(&id))
                                .debug_selector(|| "repair-remove".into()),
                        )
                        .child(link(cx, "Other machines", |s| s.go(Machines))),
                )
            }
            Checking if keyring(s) => {
                let title = if cfg!(target_os = "macos") {
                    "Unlock your login keychain."
                } else if cfg!(windows) {
                    "Credential Manager can't be read."
                } else {
                    "Unlock or set up your keyring."
                };
                let lead = if s.data("pairing-here") == true {
                    format!("Basalt needs {} to save the pairing key.", keychain())
                } else if s.machine["kind"] == "local" {
                    format!("Basalt keeps the pairing key in {}.", keychain())
                } else {
                    format!("Basalt keeps the pairing key for {} in {}.", machine_name(&s.machine), keychain())
                };
                l.intro(title, lead).child(
                    l.actions()
                        .child(primary(cx, "Try again", State::retry_keyring))
                        .child(link(cx, "Back", |s| s.go(Machines))),
                )
            }
            Checking => {
                if let Some(stage @ ("blocked" | "busy" | "updating")) = s.manager_updating() {
                    let back = link(cx, "Back", |s| s.go(Machines));
                    if stage == "blocked" && s.data("stopping-for-update") != true {
                        return l
                            .intro(
                                "Update required",
                                "The engine is running. Basalt will update the Manager when the engine stops.",
                            )
                            .child(
                                l.actions().child(primary(cx, "Stop engine", State::ask_stop_for_update)).child(back),
                            );
                    }
                    let (title, detail) = match stage {
                        "blocked" => ("Stopping engine", "The update starts when the engine stops."),
                        "busy" => ("Machine busy", "The update starts when the machine is idle."),
                        _ => ("Updating Manager", "Basalt continues when the update finishes."),
                    };
                    return l
                        .waiting(title, detail, self.started.elapsed().as_secs_f32())
                        .child(l.actions().child(back));
                }
                let local = s.data("pairing-here") == true;
                let note = if local || s.machine.is_null() && s.gpu_here {
                    "Setting up this PC.".into()
                } else if t.machine.is_null() {
                    "Reading the machine.".into()
                } else {
                    format!("Finding the fastest model for your {}.", t.card())
                };
                if !s.error.is_empty() {
                    let retry = again(s, if local { State::local } else { State::inspect_machine });
                    return l.intro(note, "").child(l.actions().child(link(cx, "Try again", retry)).child(link(
                        cx,
                        "Back",
                        |s| s.go(Machines),
                    )));
                }
                let detail = if local && cfg!(target_os = "linux") {
                    "Your keyring may ask you to unlock or set it up so Basalt can save this PC’s pairing key."
                } else {
                    "Checking the hardware and installed models."
                };
                l.loading(note, detail, self.started.elapsed().as_secs_f32())
            }
            Welcome | Choose => self.recommendation(l, cx),
            Progress => self.progress(l, cx),
            Ready => {
                let size = (l.w * 0.074).min(l.h * 0.14).clamp(44., 96.);
                let rate = label(format!("{:.0} tok/s", t.demo.rate), size, FG)
                    .line_height(px(size * 1.06))
                    .mb(px((l.h * 0.026).clamp(12., 26.)));
                let demo = card()
                    .flex_col()
                    .items_start()
                    .justify_start()
                    .overflow_hidden()
                    .h(px((l.h * 0.34).clamp(150., 260.)))
                    .py(px((l.h * 0.026).clamp(14., 22.)))
                    .px(px(24.))
                    .child(label(ASK, 15., SECOND).mb(px(12.)))
                    .child(label(t.demo.output.clone(), 17., 0xd6dbdf).line_height(px(27.2)));
                let actions = l
                    .actions()
                    .child(primary(cx, "Start chatting", State::advance))
                    .when(!t.demo.active, |d| d.child(link(cx, "Run it again", State::demo)))
                    .when(t.demo.active, |d| d.child(label("Run it again", 15., MUTED)));
                col()
                    .child(label(
                        format!(
                            "{} is ready on {}",
                            s.catalog(text(&t.progress["model"]))["name"]
                                .as_str()
                                .or(t.progress["model"].as_str())
                                .unwrap_or_else(|| s.model()),
                            s.location()
                        ),
                        14.,
                        SECOND,
                    ))
                    .child(rate.font_family("BasaltDisplay"))
                    .child(demo)
                    .child(actions)
            }
            _ => unreachable!(),
        }
    }
    pub fn welcome(&self, window: &mut Window, cx: &Cx) -> Div {
        let mut size = window.viewport_size();
        if cfg!(windows) || linux_csd(window) {
            size.height -= px(caption::STRIP_HEIGHT);
        }
        let l = Layout { w: size.width.into(), h: size.height.into() };
        if (self.s.page == Checking && self.s.error.is_empty())
            || (self.s.page == Install && self.s.setup.busy)
            || (self.s.page == Progress && self.s.setup.loading())
        {
            window.request_animation_frame()
        }
        let cover = (l.w / 1600.).max(l.h / 900.);
        let wide = self.s.page == Choose && list(&self.s.setup.choices["setups"]).len() > 4;
        let fade = |left: f32, width: f32, alpha: u32, beta: u32| {
            div().absolute().top_0().left(relative(left)).w(relative(width)).h_full().bg(linear_gradient(
                90.,
                linear_color_stop(rgba((BG << 8) | alpha), 0.),
                linear_color_stop(rgba((BG << 8) | beta), 1.),
            ))
        };
        div()
            .size_full()
            .relative()
            .overflow_hidden()
            .bg(rgb(BG))
            .font_family("Geist")
            .text_color(rgb(FG))
            .child(img(self.art.clone()).absolute().right_0().bottom_0().w(px(1600. * cover)).h(px(900. * cover)))
            .child(fade(0., 0.38, 255, 230))
            .child(fade(0.38, 0.4, 230, 38))
            .child(fade(0.78, 0.22, 38, 38))
            .child(
                row()
                    .id("onboarding")
                    .overflow_y_scroll()
                    .size_full()
                    .pt(px(52.))
                    .px(px((l.w * 0.07).clamp(24., 96.)))
                    .pb(px((l.h * 0.04).clamp(12., 40.)))
                    .child(
                        col()
                            .w_full()
                            .max_w(px(if wide || self.s.page == Ready { 820. } else { 700. }))
                            .flex_none()
                            .child(self.content(&l, cx))
                            .when(!self.s.error.is_empty() && !keyring(&self.s), |d| {
                                d.child(
                                    label(self.s.error.clone(), 15., 0xff9b78)
                                        .mt(px(18.))
                                        .debug_selector(|| "setup-error".into()),
                                )
                            })
                            .when(keyring(&self.s), |d| d.child(self.keyring_error(cx))),
                    ),
            )
            .child(shell::title_drag(div()).absolute().top_0().left_0().right_0().h(px(52.)))
            .when(self.s.modal.as_deref() == Some("update-stop"), |d| {
                d.child(
                    DialogPrompt::new(
                        "Stop the engine?",
                        "This interrupts active requests and unloads all models on this machine.",
                        "Stop",
                        State::stop_for_update,
                    )
                    .destructive()
                    .show(&self.s, cx),
                )
            })
    }
    /// The keychain line. Checking and Install have Try again among their actions; elsewhere it follows the line.
    fn keyring_error(&self, cx: &Cx) -> Div {
        row()
            .gap(px(20.))
            .mt(px(18.))
            .child(label(self.s.error.clone(), 15., 0xff9b78).debug_selector(|| "setup-error".into()))
            .when(!matches!(self.s.page, Checking | Install), |d| {
                d.child(link(cx, "Try again", State::retry_keyring).mt(px(-10.)).mb(px(-10.)))
            })
    }
    fn machines(&self, l: &Layout, cx: &Cx) -> Div {
        let s = &self.s;
        let t = &s.setup;
        let mut cards = col().gap(px(8.));
        let mut count = 0;
        for m in list(&s.machines).iter().filter(|m| m["kind"] != "local") {
            let v = m.clone();
            count += 1;
            cards = cards.child(l.option(
                cx,
                count,
                text(&m["name"]).to_owned(),
                format!(
                    "{} · {}",
                    if m["needsPairing"] == true { "Pair again" } else { "Paired" },
                    if m["kind"] == "ssh" {
                        format!("ssh {}", text(&m["sshTarget"]))
                    } else {
                        text(&m["host"]).to_owned()
                    }
                ),
                false,
                move |s| if v["needsPairing"] != true { s.select(v.clone()) } else { s.repair(&v) },
            ));
        }
        let mut fresh = false;
        for m in
            list(&t.found).iter().filter(|m| !list(&s.machines).iter().any(|p| p["fingerprint"] == m["fingerprint"]))
        {
            let v = m.clone();
            count += 1;
            fresh = true;
            let gpus = list(&m["gpus"]).iter().map(text).collect::<Vec<_>>().join(" and ");
            let detail =
                [gpus.as_str(), text(&m["host"])].into_iter().filter(|x| !x.is_empty()).collect::<Vec<_>>().join(" · ");
            cards = cards.child(l.option(cx, count, text(&m["name"]).to_owned(), detail, false, move |s| s.found(&v)));
        }
        l.intro(
            "Connect to the computer with your NVIDIA GPU.",
            format!("Basalt runs on NVIDIA GPUs, so this {} drives one on your network. Pick it below.", client()),
        )
        .child(label("On your network", 14., SECOND).mb(px(10.)))
        .child(cards.child(l.option(
            cx,
            0,
            "A computer without Basalt yet",
            "Set it up over SSH with your keys",
            false,
            |s| s.go(Ssh),
        )))
        .when(t.searching || !fresh, |d| {
            d.child(
                label(
                    if t.searching {
                        "Looking for computers on your network."
                    } else {
                        "No computer with Basalt found on your network yet."
                    },
                    14.,
                    MUTED,
                )
                .mt(px(16.)),
            )
        })
        .child(
            row()
                .mt(px(10.))
                .gap(px(24.))
                .child(link(cx, "Connect by address", |s| s.go(Address)))
                .when(!t.searching, |d| d.child(link(cx, "Look again", |s| s.go(Machines))))
                .when(t.return_page.is_some(), |d| d.child(link(cx, "Back", State::leave_machines))),
        )
    }
    fn recommendation(&self, l: &Layout, cx: &Cx) -> Div {
        let s = &self.s;
        let t = &s.setup;
        let choices = list(&t.choices["setups"]);
        let other = if t.busy || (!t.ready && s.error.is_empty()) {
            label("Set up without a model", 15., MUTED).into_any_element()
        } else {
            link(cx, "Set up without a model", |s| s.start_setup(true)).into_any_element()
        };
        if s.page == Welcome
            && let Some(block) = s.blocker()
        {
            let again = link(cx, "Check again", State::inspect_machine);
            let change = primary(cx, "Connect to another computer", |s| s.go(Machines));
            let elsewhere = link(cx, "Connect to another computer", |s| s.go(Machines));
            let name = if s.machine["kind"] == "local" { "This PC".into() } else { format!("“{}”", s.name()) };
            return match block {
                Blocker::NoGpu => l
                    .intro(
                        format!("{name} has no NVIDIA GPU."),
                        "Basalt runs on NVIDIA GPUs. Connect to a computer that has one.",
                    )
                    .child(l.actions().child(change)),
                Blocker::Machine(message) => l
                    .intro(format!("Basalt cannot run on {name} yet."), message)
                    .child(l.actions().child(change).child(again)),
                Blocker::Driver { loops, installed, need } => {
                    let title = if loops {
                        "This NVIDIA driver makes every reply loop."
                    } else {
                        "The NVIDIA driver is too old."
                    };
                    let action = label("Get the driver from nvidia.com", 15., ACCENT)
                        .id("driver")
                        .cursor_pointer()
                        .on_click(|_, _, cx| cx.open_url("https://www.nvidia.com/en-us/drivers/"));
                    l.intro(title, format!("{name} has driver {installed} and Basalt needs {need}."))
                        .child(l.actions().child(action).child(again).child(elsewhere))
                }
                Blocker::Storage { dir, available, required } => {
                    let lead = format!(
                        "The model goes to {dir}, which has {available} free and needs {required}. Free some space, or choose a smaller model."
                    );
                    l.intro("There is not enough disk space.", lead).child(
                        l.actions()
                            .child(again)
                            .child(link(cx, "Choose another model", |s| s.go(Choose)))
                            .child(elsewhere),
                    )
                }
            };
        }
        let multiple = list(&t.machine["gpus"]).len() > 1;
        if choices.is_empty() || (s.page == Welcome && t.choice()["fit"] == "no") {
            return l
                .intro(
                    if multiple {
                        "No single-card setup fits yet.".to_string()
                    } else {
                        format!("No measured model fits “{}” yet.", s.name())
                    },
                    if multiple {
                        "Set up without a model, then check multi-GPU plans in Models."
                    } else {
                        "Another computer with a bigger card can run a model for this one."
                    },
                )
                .child(
                    l.actions()
                        .when(!choices.is_empty(), |d| d.child(primary(cx, "See the models", |s| s.go(Choose))))
                        .child(other)
                        .child(link(cx, "Connect to another computer", |s| s.go(Machines))),
                );
        }
        let model = |v: &V| {
            let id = text(&v["model"]);
            s.catalog(id)["name"].as_str().unwrap_or(id).to_string()
        };
        if s.page == Choose {
            let mut options = choices.iter().enumerate().collect::<Vec<_>>();
            options.sort_by(|(_, a), (_, b)| {
                (a["fit"] == "no")
                    .cmp(&(b["fit"] == "no"))
                    .then_with(|| number(&b["speed_tps"]).total_cmp(&number(&a["speed_tps"])))
                    .then_with(|| (b["recommended"] == true).cmp(&(a["recommended"] == true)))
            });
            let columns = if options.len() > 4 { 2 } else { 1 };
            let rows = options.chunks(columns).map(|pair| {
                div()
                    .flex()
                    .w_full()
                    .gap(px(8.))
                    .children(pair.iter().map(|&(i, v)| {
                        let mut detail = vec![];
                        if v["fit"] == "no" {
                            let scope = if multiple { "Too large for one GPU" } else { "Does not fit" };
                            detail.push(format!("{scope}. {}", text(&v["fit_note"])))
                        } else {
                            if let Some(n) = v["speed_tps"].as_f64() {
                                detail.push(format!("up to {n} tok/s"))
                            }
                            if let Some(n) = v["pack_gib"].as_f64() {
                                detail.push(bytes(n * 1073741824.))
                            }
                            if v["fit"] == "ram" {
                                detail.push("experts in RAM".into())
                            }
                        }
                        let mut title = model(v);
                        if text(&v["title"]).contains("peer expert tier") {
                            title.push_str(" with a second card")
                        }
                        let off = v["fit"] == "no";
                        div()
                            .flex_1()
                            .min_w_0()
                            .debug_selector(move || format!("choice-{i}"))
                            .child(l.option(cx, i, title, detail.join(" · "), off, move |s| s.choose(i)).h_full())
                    }))
                    .when(pair.len() < columns, |d| d.child(div().flex_1().min_w_0()))
            });
            let lead = if multiple {
                "Estimates are for one GPU. Check multi-GPU fits in Models after setup."
            } else {
                "Fastest first, the ones that do not fit at the end. Pick one to start. You can download more models any time later."
            };
            return l
                .intro("Choose a model.", lead)
                .child(col().gap(px(8.)).children(rows))
                .child(l.actions().child(link(cx, "Back", |s| s.go(Welcome))).child(other));
        }
        let model = s.recommendation();
        let facts = col()
            .min_w_0()
            .flex_1()
            .child(label(model.title, 22., FG).font_weight(FontWeight::SEMIBOLD))
            .child(label(model.facts, 14., SECOND));
        let size = col().items_end().child(label(model.size, 30., FG).font_family("BasaltDisplay")).child(label(
            if model.parts.is_empty() && !model.installed { "to download".into() } else { model.parts.clone() },
            14.,
            SECOND,
        ));
        let title = if t.busy { "Starting".into() } else { format!("Get {} and start", model.short) };
        let actions = l
            .actions()
            .when(t.ready && !t.busy, |d| d.child(primary(cx, title.clone(), State::advance)))
            .when(!t.ready || t.busy, |d| {
                d.child(
                    row()
                        .h(px(46.))
                        .px(px(22.))
                        .rounded(px(8.))
                        .bg(rgb(ACCENT))
                        .opacity(0.55)
                        .child(label(title, 15., BG)),
                )
            })
            .when(!t.ready && !s.error.is_empty(), |d| d.child(link(cx, "Try again", |s| s.choose(s.setup.pick))))
            .child(link(cx, "Choose another model", |s| s.go(Choose)))
            .child(other);
        l.intro(model.headline, model.lead)
            .child(card().gap(px(12.)).px(px(24.)).py(px(20.)).child(facts).child(size))
            .child(actions)
    }
    fn progress(&self, l: &Layout, cx: &Cx) -> Div {
        let s = &self.s;
        let t = &s.setup;
        let p = &t.progress;
        let done = p["state"] == "done";
        let failed = p["state"] == "failed";
        let (title, lead) = s.progress_copy();
        let elapsed = self.started.elapsed().as_secs_f32();
        let rows = t.parts().into_iter().map(|part| {
            let detail = row().gap(px(8.)).when(part.loading, |d| d.child(steps::spinner(elapsed))).child(label(
                part.detail,
                15.,
                if part.done { 0x8fc79a } else { SECOND },
            ));
            let bar = div().bg(rgb(if part.done { 0x5c8a66 } else { ACCENT })).h_full().w(relative(part.fraction));
            col()
                .gap(px(6.))
                .when(part.waiting, |d| d.opacity(0.6))
                .child(row().justify_between().child(label(part.label, 15., FG)).child(detail))
                .child(div().bg(rgb(LINE)).h(px(3.)).rounded(px(2.)).overflow_hidden().child(bar))
        });
        l.intro(title, lead)
            .child(col().gap(px((l.h * 0.024).clamp(10., 16.))).mt(px(4.)).children(rows))
            .when(failed, |d| {
                d.child(
                    label(
                        p["error"].as_str().filter(|e| !e.is_empty()).unwrap_or("The setup stopped.").to_owned(),
                        15.,
                        0xff9b78,
                    )
                    .mt(px(12.)),
                )
            })
            .when(failed || done, |d| {
                d.child(
                    l.actions()
                        .mt(px(36.))
                        .child(primary(cx, if done { "Continue" } else { "Try again" }, State::advance))
                        .when(failed, |d| {
                            d.child(label(
                                if list(&p["lanes"]).iter().any(|lane| lane["damaged"] == true) {
                                    "The damaged file will download again."
                                } else {
                                    "Finished parts are kept, and downloads resume where they stopped."
                                },
                                14.,
                                MUTED,
                            ))
                        }),
                )
            })
    }
}
