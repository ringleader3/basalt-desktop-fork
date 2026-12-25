use super::*;
use Page::*;
pub const SIDE: u32 = 0x141517;
pub const CARD: u32 = 0x18191c;
pub const HOVER: u32 = 0x26272c;
pub const SOFT: u32 = 0x9c9fa6;
pub const GREEN: u32 = 0x7fbf8e;
pub const RED: u32 = 0xe0786c;
pub const WARN: u32 = 0xd9a35a;
pub fn icon(name: &'static str) -> Svg {
    svg().path(name).size(px(17.)).flex_none().text_color(rgb(0x676a71))
}
// Measure against the final flex allocation so a long line ends with a complete ellipsis.
pub(super) fn ellipsized(value: String, family: &'static str, size: f32, color: u32) -> impl IntoElement {
    fitted(value, family, size, color, Cut::End)
}
/// For paths: both ends stay and the middle gives way to "…".
pub(super) fn ellipsized_middle(value: String, family: &'static str, size: f32, color: u32) -> impl IntoElement {
    fitted(value, family, size, color, Cut::Middle)
}
/// For names in a list: the end gives way to "…", unless the part left would also start one of `others`;
/// then the middle gives way, so the ends that tell them apart stay.
pub(super) fn ellipsized_apart(
    value: String,
    others: Vec<String>,
    family: &'static str,
    size: f32,
    color: u32,
) -> impl IntoElement {
    // the line height of `label`, so the name sits on the same line as a label beside an icon
    fitted(value, family, size, color, Cut::Apart(others)).h(px(size * 1.5))
}
pub(super) enum Cut {
    End,
    Middle,
    Apart(Vec<String>),
}
/// `value` as one line: GPUI aborts on a line break in a shaped line (a command or a pasted name can hold several).
fn one_line(value: &str) -> String {
    value.split(['\r', '\n']).filter(|l| !l.trim().is_empty()).map(str::trim).collect::<Vec<_>>().join(" ")
}

fn fitted(value: String, family: &'static str, size: f32, color: u32, cut: Cut) -> Canvas<ShapedLine> {
    let value = if value.contains(['\r', '\n']) { one_line(&value) } else { value };
    canvas(
        move |bounds, window, _| {
            let shape = |text: SharedString| {
                let mut run = window.text_style().to_run(text.len());
                run.font = font(family);
                run.color = rgb(color).into();
                window.text_system().shape_line(text, px(size), &[run], None)
            };
            let line = shape(value.into());
            if line.width <= bounds.size.width {
                return line;
            }
            let dots = shape("…".into()).width;
            shape(cut_to_fit(&line.text, &cut, bounds.size.width - dots, &line).into())
        },
        |bounds, line, window, cx| {
            let _ = line.paint(bounds.origin, bounds.size.height, TextAlign::Left, None, window, cx);
        },
    )
    .min_w_0()
    .flex_1()
    .h(px(size * 1.55))
}
/// `text` cut with "…" to fit `room` (the width less the "…").
pub(super) fn cut_to_fit(text: &str, cut: &Cut, room: Pixels, line: &ShapedLine) -> String {
    let end = line.index_for_x(room).unwrap_or(0);
    let middle = match cut {
        Cut::End => false,
        Cut::Middle => true,
        Cut::Apart(others) => others.iter().any(|o| o != text && o.starts_with(&text[..end])),
    };
    if !middle {
        return format!("{}…", &text[..end]);
    }
    // the tail (the folder's own name, "on <box>", a model's quant) gets a little more than half
    let split = line.index_for_x(line.width - room * 0.55).unwrap_or(0);
    let tail = text[split..].char_indices().nth(1).map_or(text.len(), |(i, _)| split + i);
    let head = line.index_for_x(room - (line.width - line.x_for_index(tail))).unwrap_or(0);
    let (mut head, mut tail) = (&text[..head], &text[tail..]);
    if matches!(cut, Cut::Apart(_)) {
        // names lose whole words: "Llama 4 Scout…Long Context Text"
        if !text[head.len()..].starts_with(' ') {
            head = head.rsplit_once(' ').map_or(head, |(h, _)| h);
        }
        if !text[..text.len() - tail.len()].ends_with(' ') {
            tail = tail.split_once(' ').map_or(tail, |(_, t)| t);
        }
        (head, tail) = (head.trim_end(), tail.trim_start());
    }
    format!("{head}…{tail}")
}
pub fn control(name: &'static str, title: impl Into<SharedString>) -> Div {
    let title = title.into();
    row()
        .gap(px(9.))
        .px(px(9.))
        .h(px(32.))
        .rounded(px(7.))
        .hover(|d| d.bg(rgb(HOVER)))
        .when(!name.is_empty(), |d| d.child(icon(name)))
        .when(!title.is_empty(), |d| d.child(label(title, 14., FG).truncate()))
}
pub fn button(cx: &Cx, title: &'static str, f: impl Fn(&mut State) + 'static) -> Stateful<Div> {
    action(cx, title, control("", title).border_1().border_color(rgb(0x333539)), f)
}
pub fn compact_button(title: &'static str, primary: bool) -> Div {
    let face = row()
        .flex_none()
        .justify_center()
        .h(px(32.))
        .rounded(px(8.))
        .font_family("BasaltMedium")
        .text_size(px(13.))
        .line_height(px(20.))
        .child(title);
    if primary {
        face.px(px(12.75))
            .bg(rgb(ACCENT))
            .text_color(rgb(0x111111))
            .hover(|d| d.bg(rgb(0xff8645)).text_color(rgb(0x131313)))
    } else {
        face.px(px(11.75))
            .border_1()
            .border_color(rgb(0x3a3b40))
            .text_color(rgb(0xe9eaec))
            .hover(|d| d.border_color(rgb(0x404146)).text_color(rgb(0xffffff)))
    }
}
pub(super) fn underlined_label(title: &'static str, size: f32, color: u32) -> Div {
    label(title, size, color)
        .border_b_1()
        .border_color(rgb(0x343e48))
        .hover(|d| d.text_color(rgb(FG)).border_color(rgb(MUTED)))
}

pub fn head(s: impl Into<SharedString>) -> Div {
    label(s, 19., FG).font_family("BasaltSemibold")
}
pub fn scroll(id: &'static str) -> Stateful<Div> {
    col().flex_1().min_h_0().min_w_0().id(id).overflow_y_scroll()
}
pub(super) fn diff_rows(source: &str) -> impl Iterator<Item = &str> {
    source.split_terminator('\n').filter(|line| {
        !["---", "+++", "\\", "diff --git", "index ", "new file mode"].iter().any(|prefix| line.starts_with(prefix))
    })
}
pub(super) fn diff_line(line: &str) -> Div {
    let (color, tint) = if line.starts_with('+') {
        (GREEN, 0x7fbf8e14)
    } else if line.starts_with('-') {
        (RED, 0xe0786c14)
    } else if line.starts_with("@@") {
        (0x74777e, 0)
    } else {
        (SOFT, 0)
    };
    label(if line.is_empty() { " " } else { line }.to_owned(), 12.5, color)
        .line_height(px(21.25))
        .flex_none()
        .px(px(16.))
        .bg(rgba(tint))
}

/// A diff or a command, as one text: lines of a diff have their color.
pub fn code_block(body: &str) -> Div {
    let mut text = String::with_capacity(body.len());
    let mut colors = vec![];
    for (i, line) in body.lines().enumerate() {
        if i > 0 {
            text.push('\n');
        }
        let start = text.len();
        text.push_str(line);
        if let Some(color) = [('+', GREEN), ('-', RED)].iter().find(|(c, _)| line.starts_with(*c)).map(|(_, c)| *c) {
            colors.push((start..text.len(), HighlightStyle { color: Some(rgb(color).into()), ..Default::default() }));
        }
    }
    div().w_full().bg(rgb(0x121315)).rounded_md().p(px(10.)).when(!text.is_empty(), |d| {
        d.font_family("Geist Mono")
            .text_size(px(13.))
            .line_height(px(19.5))
            .text_color(rgb(FG))
            .child(StyledText::new(text).with_highlights(colors))
    })
}
/// Dragging moves the window. On macOS a double-click does what the system settings say (zoom, minimize or nothing).
pub(super) fn title_drag(d: Div) -> Div {
    d.on_mouse_down(MouseButton::Left, |e, w, _| {
        if cfg!(target_os = "macos") && e.click_count == 2 { w.titlebar_double_click() } else { w.start_window_move() }
    })
}
#[cfg(not(target_os = "linux"))]
pub(super) fn drag() -> Div {
    title_drag(row().h(px(52.)).flex_none())
}
/// Linux: drag moves, double-click maximizes or restores, right-click opens the window menu.
#[cfg(target_os = "linux")]
pub(super) fn drag() -> Div {
    super::linux_frame::drag(row().h(px(52.)).flex_none())
}
impl Desktop {
    pub fn shell(&self, window: &Window, cx: &Cx) -> Div {
        let s = &self.s;
        let title = if s.page != Chat || s.chat.turns.is_empty() {
            String::new()
        } else if !s.chat.title.is_empty() {
            s.chat.title.clone()
        } else {
            s.chat
                .turns
                .iter()
                .find(|t| t["role"] == "user")
                .and_then(|t| t["content"].as_str())
                .filter(|t| !t.is_empty())
                .unwrap_or("New chat")
                .split_whitespace()
                .collect::<Vec<_>>()
                .join(" ")
                .chars()
                .take(60)
                .collect()
        };
        // a chat that has not begun says its project in the composer
        let folder = if title.is_empty() { "" } else { text(&s.chat.folder["name"]) };
        let heading = row()
            .flex_1()
            .min_w_0()
            .overflow_hidden()
            .gap(px(8.))
            .when(!title.is_empty(), |d| {
                d.child(
                    label(title, 15., 0xe9eaec)
                        .font_family("BasaltMedium")
                        .line_height(px(19.5))
                        .measure("chat-title", cx)
                        .truncate(),
                )
            })
            .when(!folder.is_empty(), |d| {
                d.child(
                    label(folder.to_owned(), 15., 0x74777e).line_height(px(19.5)).measure("chat-folder", cx).truncate(),
                )
            });
        let bar = drag()
            .measure("top", cx)
            .relative()
            .child(div().absolute().bottom_0().w_full().left_0().h(px(1.)).bg(rgb(0x1c1d20)))
            .pl(px(28.))
            .pr(px(if cfg!(windows) || linux_csd(window) { 0. } else { 12. }))
            .gap(px(12.))
            .when(s.side_off, |d| {
                d.pl(px(if cfg!(target_os = "macos") && !window.is_fullscreen() { 92. } else { 12. }))
                    .child(self.side_toggle(true, cx))
            })
            // Full bar height: an empty heading (pages without a title) would otherwise collapse to nothing.
            .child(heading.when(cfg!(windows), |d| d.h_full().occlude().window_control_area(WindowControlArea::Drag)))
            .child(
                row().flex_none().gap(px(2.)).measure("chat-tools", cx).children(
                    [
                        (Panel::Files, "folder", "Files"),
                        (Panel::Changes, "branch", "Changes"),
                        (Panel::Salty, "hex", "Salty"),
                    ]
                    .into_iter()
                    .filter(|(p, _, _)| *p == Panel::Salty || s.page == Chat)
                    .map(|(p, i, t)| {
                        let count = if p == Panel::Changes { basalt_desktop::changes::count(s.data("git")) } else { 0 };
                        counted_panel_tool(cx, t, i, t, s.panel == p, count, move |ui, _| ui.s.show_panel(p))
                    }),
                ),
            )
            .when(cfg!(windows) || linux_csd(window), |d| {
                d.child(caption::divider()).child(caption::buttons(window.is_maximized(), 52.))
            });
        let body = if s.page == Chat { self.conversation(false, window, cx) } else { self.server_page(window, cx) };
        let mut root = row()
            .size_full()
            .relative()
            .bg(rgb(0x0f1011))
            .when(!s.side_off, |d| d.child(self.sidebar(window, cx)))
            .child(
                col().size_full().min_w_0().child(bar).child(
                    row()
                        .flex_1()
                        .min_h_0()
                        .child(body)
                        .when(s.panel != Panel::Closed, |d| d.child(self.panel(window, cx))),
                ),
            );
        if s.menu && !s.side_off {
            root = root.child(self.servers(window, cx));
        }
        if let Some(mode) = s.modal.as_deref() {
            if matches!(
                mode,
                "mode"
                    | "think"
                    | "plus"
                    | "branches"
                    | "git-menu"
                    | "chat-options"
                    | "project-options"
                    | "project-menu"
                    | "engine-model-menu"
            ) {
                return root;
            }
            if matches!(mode, "rename-chat" | "delete-chat") {
                return root.child(self.history_dialog(mode, cx));
            }
            if mode == "remove-project" {
                return root.child(self.remove_project_dialog(cx));
            }
            if matches!(mode, "server-folder" | "server-pack" | "folder" | "project" | "attach") {
                return root.child(self.picker_view(mode, window, cx));
            }
            if mode == "file-zoom" {
                let view = window.viewport_size();
                let mut cover = row().absolute().inset_0().occlude().bg(rgb(0x070708)).justify_center();
                if let Some(Ok(image)) = &self.file_image.result {
                    let fitted = image.fitted(f32::from(view.width) * 0.9, f32::from(view.height) * 0.86, 1.);
                    cover =
                        cover.child(image.display(fitted).rounded(px(10.)).overflow_hidden().measure("zoom-image", cx));
                }
                return root.child(action(cx, "exit-zoom", cover, |s| s.modal = None));
            }
            if mode == "bench-result" {
                return root.child(self.card_dialog(window, cx));
            }
            if mode.starts_with("bench-") {
                return root.child(self.bench_dialog(mode, cx));
            }
            if mode == "engine-confirm" {
                return root.child(self.engine_confirmation(cx));
            }
            if mode == "engine-checks" {
                return root.child(engine_view::checks(s, window, cx));
            }
            if mode == "switch" {
                return root.child(self.switch_dialog(cx));
            }
            if mode == "uninstall" {
                return root.child(self.uninstall_dialog(window, cx));
            }
            let dialog = match mode {
                "model-fit" => self.fit_dialog(window, cx),
                "versions" => self.version_picker(window, cx),
                "model-settings" => self.model_editor(window, cx),
                "agent-settings" | "agent-edit" => self.agent_dialog(mode, window, cx),
                "new-branch" | "discard" | "switch-branch" | "undo-commit" | "commit-now" => {
                    self.git_dialog(mode).show(s, cx)
                }
                "share-port" | "share-regenerate" => self.share_dialog(mode).show(s, cx),
                "picture" => self.detail_dialog(attachments::preview(s), cx),
                "switcher" => self.detail_dialog(self.switcher_view(cx), cx),
                _ => self.server_dialog(mode, cx),
            };
            root = root.child(dialog);
        }
        root.child(self.toast_layer(window, cx))
    }
}

pub(super) fn number_field(input: Entity<Input>, width: f32, bg: u32) -> Div {
    row().w(px(width)).flex_none().h(px(28.)).px(px(8.)).rounded(px(6.)).bg(rgb(bg)).child(input)
}

pub(super) fn toggle_switch(on: bool, saving: bool) -> Div {
    row()
        .w(px(34.))
        .h(px(20.))
        .p(px(3.))
        .rounded(px(10.))
        .flex_none()
        .bg(rgb(if on { ACCENT } else { 0x2c2e33 }))
        .when(on, |d| d.justify_end())
        .child(
            div()
                .size(px(14.))
                .rounded_full()
                .bg(rgb(if on { 0xffffff } else { 0x9a9ca3 }))
                .when(saving, |d| d.debug_selector(|| "saving-switch".into()).child(steps::save_indicator(0x26272c))),
        )
}

pub(super) fn page_button(title: impl Into<SharedString>, ink: u32) -> Div {
    page_button_frame(ink).child(title.into())
}

pub(super) fn page_button_frame(ink: u32) -> Div {
    row()
        .flex_none()
        .justify_center()
        .px(px(17.75))
        .h(px(38.))
        .border_1()
        .rounded(px(8.))
        .border_color(rgb(0x3a3b40))
        .text_color(rgb(ink))
        .font_family("BasaltMedium")
        .text_size(px(15.))
        .line_height(px(23.25))
}

pub(super) fn quiet_button(title: impl Into<SharedString>) -> Div {
    page_button(title, SOFT).border_color(rgba(0)).text_color(rgb(SOFT)).hover(|d| d.text_color(rgb(0xe9eaec)))
}

pub fn primary_button(cx: &Cx, title: &'static str, f: impl Fn(&mut State) + 'static) -> Stateful<Div> {
    action(
        cx,
        title,
        row()
            .h(px(38.))
            .px(px(19.))
            .rounded(px(8.))
            .bg(rgb(ACCENT))
            .hover(|d| d.bg(rgb(0xff8a52)))
            .child(label(title, 15., BG).font_family("BasaltMedium")),
        f,
    )
}
pub struct Tip(pub SharedString);
impl Render for Tip {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        // Tooltips are laid out as independent roots. Give the text a wrap
        // width before GPUI decides which side of the pointer it will fit on.
        let view = window.viewport_size();
        let limit = (view.width - px(24.)).clamp(px(24.), px(380.));
        let lines = ((f32::from(view.height) - 34.) / 19.5).floor().max(1.) as usize;
        label(self.0.clone(), 13., FG)
            .font_family("Geist")
            .max_w(limit)
            .whitespace_normal()
            .line_clamp(lines)
            .px(px(10.))
            .py(px(5.))
            .bg(rgb(HOVER))
            .rounded_md()
            .measure("tooltip", cx)
    }
}
pub fn icon_button(
    cx: &Cx,
    id: impl Into<ElementId>,
    symbol: &'static str,
    title: impl Into<SharedString>,
    f: impl Fn(&mut State) + 'static,
) -> Stateful<Div> {
    let title = title.into();
    action(
        cx,
        id,
        row()
            .flex_none()
            .size(px(32.))
            .justify_center()
            .rounded(px(7.))
            .hover(|d| d.bg(rgb(HOVER)))
            .child(icon(symbol)),
        f,
    )
    .tooltip(move |_, cx| cx.new(|_| Tip(title.clone())).into())
}

pub(super) fn workspace_width(s: &State, window: &Window) -> f32 {
    let side = if s.side_off { 0. } else { f32::from(sidebar::sidebar_width(s, window)) };
    let panel = if s.panel == Panel::Closed { 0. } else { panels::panel_width(compact_panel(s, window)) };
    f32::from(window.viewport_size().width) - side - panel
}
pub(super) fn compact_panel(s: &State, window: &Window) -> bool {
    s.panel != Panel::Closed && window.viewport_size().width <= px(1100.)
}
pub fn panel_button(
    cx: &Cx,
    id: &'static str,
    symbol: &'static str,
    title: &'static str,
    active: bool,
    f: impl Fn(&mut State) + 'static,
) -> Stateful<Div> {
    panel_tool(cx, id, symbol, title, active, move |ui, _| f(&mut ui.s))
}
pub fn panel_tool(
    cx: &Cx,
    id: &'static str,
    symbol: &'static str,
    title: &'static str,
    active: bool,
    f: impl Fn(&mut Desktop, &mut Cx) + 'static,
) -> Stateful<Div> {
    counted_panel_tool(cx, id, symbol, title, active, 0, f)
}
fn counted_panel_tool(
    cx: &Cx,
    id: &'static str,
    symbol: &'static str,
    title: &'static str,
    active: bool,
    count: usize,
    f: impl Fn(&mut Desktop, &mut Cx) + 'static,
) -> Stateful<Div> {
    let body = row()
        .h(px(36.))
        .min_w(px(36.))
        .px(px(8.))
        .gap(px(6.))
        .flex_none()
        .rounded(px(8.))
        .justify_center()
        .group("panel-button")
        .hover(|d| d.bg(rgb(if active { 0x1e1f23 } else { CARD })).text_color(rgb(0xe9eaec)))
        .when(active, |d| d.bg(rgb(0x1e1f23)))
        .child(
            icon(symbol)
                .size(px(20.))
                .text_color(rgb(if active { 0xe9eaec } else { 0x5f6268 }))
                .group_hover("panel-button", |d| d.text_color(rgb(0xe9eaec))),
        );
    let body = body.when(count > 0, |d| {
        d.child(
            label(count.to_string(), 13., if active { 0xe9eaec } else { 0x5f6268 })
                .group_hover("panel-button", |d| d.text_color(rgb(0xe9eaec))),
        )
    });
    body.measure(id, cx)
        .id(id)
        .cursor_pointer()
        .on_click(cx.listener(move |ui, _, w, cx| {
            f(ui, cx);
            ui.sync(w, cx)
        }))
        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
        .tooltip(move |_, cx| cx.new(|_| Tip(title.into())).into())
}

pub(super) use basalt_desktop::fit::grouped;

#[cfg(test)]
mod one_line_tests {
    #[test]
    fn line_breaks_become_one_line() {
        assert_eq!(
            super::one_line("cargo build \\\n  --release\r\n\ncargo test"),
            "cargo build \\ --release cargo test"
        );
        assert_eq!(super::one_line("plain"), "plain");
    }
}
