use super::{shell::*, *};
use base64::{Engine, engine::general_purpose::STANDARD};

const DIM: u32 = 0x74777e;

pub fn panel_width(compact: bool) -> f32 {
    if compact { 360. } else { 400. }
}

pub(super) fn preview_width(compact: bool) -> f32 {
    panel_width(compact) - 44.
}

pub fn svg_file(s: &State) -> bool {
    s.field("view-path").rsplit_once('.').is_some_and(|(_, ext)| ext.eq_ignore_ascii_case("svg"))
}

pub(super) fn file_size(bytes: f64) -> String {
    if bytes < 1e7 {
        format!("{:.1} MB", (bytes / 1e6).max(0.1))
    } else if (1e11..1e12).contains(&bytes) {
        format!("{:.0} GB", bytes / 1e9)
    } else {
        basalt_desktop::state::bytes(bytes)
    }
}

fn back(s: &mut State) {
    s.clear_project_item("viewer");
    s.fields.remove("view-path");
    s.cache.remove("view-source");
    s.focus = Some("message");
}

fn save_file(s: &State, cx: &mut Cx) {
    let viewer = s.data("viewer");
    let name = s.field("view-path").rsplit('/').next().unwrap_or_default();
    let dir = dirs::download_dir().or_else(dirs::home_dir).unwrap_or_default();
    let path = cx.prompt_for_new_path(&dir, Some(name));
    let data = if let Some(raw) = viewer["base64"].as_str() {
        STANDARD.decode(raw)
    } else {
        Ok(text(&viewer["text"]).as_bytes().to_vec())
    };
    cx.spawn(async move |this, cx| {
        let result = match path.await {
            Ok(Ok(Some(path))) => {
                cx.background_executor()
                    .spawn(async move {
                        let bytes = data.map_err(|e| e.to_string())?;
                        std::fs::write(path, bytes).map_err(|e| e.to_string())
                    })
                    .await
            }
            Ok(Err(e)) => Err(e.to_string()),
            _ => return,
        };
        if let Err(e) = result {
            let _ = this.update(cx, |ui, cx| {
                ui.s.error = format!("Could not save the file. {e}");
                ui.sync_toast(cx);
                cx.notify()
            });
        }
    })
    .detach()
}

impl Desktop {
    pub fn panel(&self, window: &Window, cx: &Cx) -> Div {
        let height = window.viewport_size().height.into();
        let compact = compact_panel(&self.s, window);
        let s = &self.s;
        let width = panel_width(compact);
        let header =
            title_drag(row()).measure("panel-heading", cx).flex_none().h(px(44.)).pl(px(16.)).pr(px(10.)).gap(px(8.));
        let (header, body) = match s.panel {
            Panel::Salty => (
                header.justify_end().when(!s.salty.turns.is_empty(), |d| {
                    d.child(panel_button(cx, "new-salty", "plus", "New conversation", false, State::reset_salty))
                }),
                self.conversation(true, window, cx),
            ),
            Panel::Files if !s.data("viewer").is_null() => {
                (self.file_header(header, cx), self.viewer(compact, height, cx))
            }
            Panel::Files => {
                let folder = text(&s.chat.folder["name"]);
                let h = header
                    .child(icon("folder").size(px(16.)).text_color(rgb(DIM)))
                    .child(
                        label(if folder.is_empty() { "Files".into() } else { folder.to_owned() }, 14., 0xe9eaec)
                            .font_family("BasaltMedium")
                            .truncate(),
                    )
                    .when_some(s.data("git")["branch"].as_str(), |d, b| {
                        d.child(icon("branch").size(px(16.)).text_color(rgb(DIM)))
                            .child(label(b.to_owned(), 14., SOFT).truncate())
                    });
                (h, self.files(width, cx))
            }
            Panel::Changes => (self.git_header(header, cx), self.changes(width, cx)),
            Panel::Closed => unreachable!(),
        };
        col().measure("panel", cx).w(px(width)).h_full().min_h_0().flex_none().bg(rgb(SIDE)).child(header).child(body)
    }

    fn file_header(&self, header: Div, cx: &Cx) -> Div {
        let s = &self.s;
        let viewer = s.data("viewer");
        let loaded = viewer["too_large"] != true && !viewer["error"].is_string();
        let source = s.data("view-source") == true;
        let image = viewer["base64"].is_string();
        let svg = image && svg_file(s);
        let html = cfg!(target_os = "macos") && basalt_desktop::html::page(s.field("view-path"));
        let path = s.field("view-path");
        let mut parts = path.split('/').collect::<Vec<_>>();
        let name = parts.pop().unwrap_or_default();
        parts.insert(0, text(&s.chat.folder["name"]));
        let dir = parts.join(" / ");
        let full = format!("{dir} / {name}");
        let crumb = row()
            .flex_1()
            .min_w_0()
            .overflow_hidden()
            .measure("file-path", cx)
            .child(label(dir, 13., DIM).line_height(px(20.15)).min_w_0().truncate())
            .child(label(" / ", 13., DIM).line_height(px(20.15)).flex_none())
            .child(
                label(name.to_owned(), 13., 0xe9eaec)
                    .font_family("BasaltMedium")
                    .line_height(px(20.15))
                    .flex_none()
                    .max_w(relative(1.))
                    .truncate(),
            )
            .id("breadcrumb")
            .tooltip(move |_, cx| cx.new(|_| Tip(full.clone().into())).into());
        let mut tools = row().flex_none().gap(px(2.));
        if loaded && (svg || html) {
            let (symbol, title) = if !source {
                ("code", "Show the code")
            } else if svg {
                ("image", "Show the image")
            } else {
                ("eye", "Show the preview")
            };
            tools = tools.child(panel_button(cx, "view-source", symbol, title, false, move |s| {
                s.cache.insert("view-source".into(), json!(!source));
            }));
        }
        if loaded && html && !source {
            tools = tools.child(panel_button(cx, "reload-preview", "redo", "Reload", false, |s| {
                s.open_file(s.field("view-path").into())
            }));
        }
        if loaded && (!image || svg) {
            tools = tools.child(panel_tool(cx, "file-copy", "copy", "Copy contents", false, |ui, cx| {
                ui.copy_text(text(&ui.s.data("viewer")["text"]).to_owned(), "Copied.", cx)
            }));
        }
        if loaded {
            tools = tools.child(panel_tool(cx, "file-save", "dl", "Save a copy", false, |ui, cx| save_file(&ui.s, cx)));
        }
        header
            .pl(px(8.))
            .child(panel_button(cx, "files-back", "back", "Back to files", false, back))
            .child(crumb)
            .child(tools)
            .when(loaded && (source || (!image && !html)), |d| {
                d.child(div().ml(px(-4.)).child(panel_button(
                    cx,
                    "file-attach",
                    "plus",
                    "Add to chat",
                    false,
                    State::attach_viewer,
                )))
            })
    }

    fn viewer(&self, compact: bool, height: f32, cx: &Cx) -> Div {
        let s = &self.s;
        let v = s.data("viewer");
        let area = col().flex_1().min_h_0().px(px(10.)).pb(px(12.));
        let message = |body: Div, message: String| {
            body.items_center().justify_center().child(label(message, 14., DIM).text_center().px(px(20.)))
        };
        if let Some(e) = v["error"].as_str() {
            return message(area, e.into());
        }
        if v["too_large"] == true {
            return message(area, format!("Too large to preview, {}", file_size(number(&v["size"]))));
        }
        if s.data("view-source") != true {
            #[cfg(target_os = "macos")]
            if preview::html(s) {
                return area.child(self.preview_area(cx).measure("html-preview", cx));
            }
            if v["base64"].is_string() {
                let picture = match self.file_image.result.as_ref() {
                    Some(Ok(image)) => image,
                    Some(Err(e)) => return message(area, format!("Could not preview this image. {e}")),
                    None => return area,
                };
                let fitted = picture.fitted(preview_width(compact), height - 52. - 44. - 12. - 24. - 19.375 - 8., 2.);
                let meta = format!("{} × {} px · {}", picture.width, picture.height, file_size(picture.bytes as f64));
                let tile = div()
                    .relative()
                    .flex_none()
                    .overflow_hidden()
                    .w(fitted.width)
                    .h(fitted.height)
                    .child(file_image::checks())
                    .child(picture.display(fitted));
                return area
                    .items_center()
                    .justify_center()
                    .gap(px(8.))
                    .child(
                        action(cx, "project-image", tile, |s| s.modal = Some("file-zoom".into()))
                            .tooltip(|_, cx| cx.new(|_| Tip("Open full size".into())).into()),
                    )
                    .child(label(meta, 12.5, DIM).line_height(px(19.375)).measure("file-meta", cx));
            }
        }
        area.child(
            div()
                .measure("file-code", cx)
                .flex_1()
                .min_h_0()
                .rounded(px(8.))
                .overflow_hidden()
                .bg(rgb(CARD))
                .py(px(10.))
                .child(self.source.clone()),
        )
    }

    fn files(&self, width: f32, cx: &Cx) -> Div {
        let s = &self.s;
        let rows = self.tree.get("", self.changes, || {
            let git = s.data("git");
            let changed: HashMap<_, _> =
                list(&git["staged"]).iter().chain(list(&git["unstaged"])).map(|c| (text(&c["path"]), c)).collect();
            let row = |(e, depth, open): (&V, usize, bool)| {
                let path = text(&e["path"]).to_owned();
                let change = changed.get(path.as_str()).map(|c| (*c).clone());
                TreeRow { dir: e["dir"] == true, path, depth, open, change }
            };
            s.file_rows().into_iter().map(row).collect()
        });
        let mut body = scroll("project-files").px(px(10.)).pb(px(12.));
        if rows.is_empty() && (s.chat.folder.is_null() || !s.data("tree").is_null()) {
            body = body.child(
                label(
                    if s.chat.folder.is_null() { "Pick the chat's folder first" } else { "This folder is empty" },
                    14.,
                    DIM,
                )
                .text_center()
                .mt(px((width - 20.) * 0.4)),
            );
        }
        let count = rows.len();
        let build = cx.processor(move |_: &mut Desktop, i: usize, _, cx| tree_row(i, &rows[i], cx).into_any_element());
        col().flex_1().min_h_0().child(body.child(rows::even(count, 31.7, build).gap(1.)))
    }
}

/// A file or folder of the tree as it is drawn.
pub(super) struct TreeRow {
    path: String,
    dir: bool,
    depth: usize,
    open: bool,
    change: Option<V>,
}
fn tree_row(i: usize, entry: &TreeRow, cx: &Cx) -> Stateful<Div> {
    let &TreeRow { dir, depth, open, .. } = entry;
    let path = entry.path.clone();
    let name = path.rsplit('/').next().unwrap_or_default().to_owned();
    let change = entry.change.as_ref();
    let line = row()
        .group("tree-line")
        .flex_none()
        .h(px(31.7))
        .pl(px(8. + 16. * depth as f32))
        .pr(px(8.))
        .gap(px(8.))
        .rounded(px(6.))
        .hover(|d| d.bg(rgb(CARD)))
        .when(i == 0, |d| d.measure("first-file", cx))
        .child(
            row()
                .w(px(12.))
                .flex_none()
                .when(dir, |d| d.child(icon(if open { "down" } else { "chev" }).size(px(12.)).text_color(rgb(DIM)))),
        )
        .child(icon(if dir { "folder" } else { "file" }).size(px(15.)).text_color(rgb(DIM)))
        .child(
            label(name, 14., if change.is_some() { 0xe9eaec } else { SOFT })
                .line_height(px(21.7))
                .group_hover("tree-line", |d| d.text_color(rgb(0xe9eaec)))
                .min_w_0()
                .flex_1()
                .truncate(),
        )
        .when_some(change, |d, c| {
            if let Some(n) = c["added"].as_u64() {
                let removed = c["removed"].as_u64().unwrap_or_default();
                d.child(
                    row()
                        .gap(px(3.))
                        .child(label(format!("+{n}"), 12., 0xe9eaec))
                        .when(removed > 0, |d| d.child(label(format!("−{removed}"), 12., 0xe9eaec))),
                )
            } else {
                d.child(label(if c["code"] == "U" { "new" } else { "changed" }, 12., 0xe9eaec))
            }
        });
    action(cx, ("file", i), line, move |s| if dir { s.toggle_dir(path.clone()) } else { s.open_file(path.clone()) })
}
