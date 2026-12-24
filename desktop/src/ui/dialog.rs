//! Dialog surfaces, action rows and confirmation prompts.
use super::{shell::*, *};

pub(super) fn dismiss_dialog(s: &mut State) {
    match s.modal.take().as_deref() {
        Some("remove-setting") => s.removal = None,
        Some("cancel-pack") => {
            s.cache.remove("cancel-pack");
        }
        Some("update-stop") => {
            s.cache.remove("confirm-update-stop");
        }
        Some("picture") => {
            s.cache.remove("picture");
        }
        Some("versions") => s.stop_versions(),
        _ => {}
    }
    s.error.clear();
}

pub(super) fn dialog_layer(card: Div) -> Div {
    row()
        .absolute()
        .inset_0()
        .occlude()
        .justify_center()
        .bg(rgba(0x070708b8))
        .on_scroll(|_, _, cx| cx.stop_propagation())
        .child(card)
}

pub(super) fn dialog_frame(width: f32) -> Div {
    col().w(px(width)).max_w(relative(0.94)).max_h(relative(0.9)).rounded(px(12.)).bg(rgb(CARD)).occlude()
}

pub(super) fn dialog_card() -> Div {
    dialog_frame(520.).p(px(24.)).gap(px(10.))
}

pub(super) fn dialog_summary(text: impl Into<SharedString>) -> Div {
    label(text, 14., SOFT).line_height(px(21.7))
}

pub(super) fn dialog_header(title: impl Into<SharedString>, id: &'static str, close: fn(&mut State), cx: &Cx) -> Div {
    row()
        .flex_none()
        .gap(px(12.))
        .child(dialog_heading(title).flex_1().min_w_0().truncate())
        .child(icon_button(cx, id, "x", "Close", close).mr(px(-8.)))
}

pub(super) fn dialog_heading(title: impl Into<SharedString>) -> Div {
    label(title, 17., 0xe9eaec).line_height(px(22.1)).font_family("BasaltSemibold")
}

pub(super) fn dialog_actions() -> Div {
    dialog_footer().mt(px(12.))
}

pub(super) fn dialog_footer() -> Div {
    row().w_full().flex_none().justify_end().gap(px(8.))
}

pub(super) fn dialog_accept(title: &'static str) -> Div {
    page_button(title, 0x111111)
        .bg(rgb(ACCENT))
        .border_color(rgb(ACCENT))
        .hover(|d| d.bg(rgb(0xff8643)).border_color(rgb(0xff8643)))
}

pub(super) fn dialog_cancel() -> Div {
    dialog_cancel_style("Cancel")
}
pub(super) fn dialog_cancel_style(word: &'static str) -> Div {
    page_button(word, 0xe9eaec).hover(|d| d.border_color(rgb(0x404146)))
}

pub(super) fn dialog_danger(title: &'static str) -> Div {
    page_button(title, 0x111111)
        .bg(rgb(RED))
        .border_color(rgb(RED))
        .hover(|d| d.bg(rgb(0xf28275)).border_color(rgb(0xf28275)))
}

pub(super) fn dialog_disabled(title: &'static str) -> Div {
    page_button(title, 0x74777e).bg(rgb(0x26272c)).border_color(rgb(0x26272c))
}

pub(super) fn prompt_card() -> Div {
    dialog_card().w(px(438.)).p(px(22.))
}

pub(super) fn dialog_body() -> Div {
    col().w_full().flex_none().gap(px(10.))
}

// Keep the footer outside the scroll region, including when validation adds lines.
pub(super) fn action_dialog(card: Div, body: Div, actions: Div, cx: &Cx) -> Div {
    dialog_layer(
        card.child(scroll("prompt-scroll").flex_initial().measure("prompt-body", cx).child(body)).child(actions),
    )
}

pub(super) struct DialogPrompt {
    body: Div,
    cancel: &'static str,
    confirm: &'static str,
    submit: fn(&mut State),
    destructive: bool,
    saving: bool,
}

impl DialogPrompt {
    pub(super) fn new(
        title: impl Into<SharedString>,
        summary: impl Into<SharedString>,
        confirm: &'static str,
        submit: fn(&mut State),
    ) -> Self {
        Self {
            body: dialog_body().child(dialog_heading(title)).child(dialog_summary(summary)),
            cancel: "Cancel",
            confirm,
            submit,
            destructive: false,
            saving: false,
        }
    }
    pub(super) fn child(mut self, item: impl IntoElement) -> Self {
        self.body = self.body.child(item);
        self
    }
    pub(super) fn destructive(mut self) -> Self {
        self.destructive = true;
        self
    }
    pub(super) fn cancel_label(mut self, label: &'static str) -> Self {
        self.cancel = label;
        self
    }
    pub(super) fn saving(mut self, saving: bool) -> Self {
        self.saving = saving;
        self
    }
    pub(super) fn show(self, s: &State, cx: &Cx) -> Div {
        let body = self
            .body
            .when(!s.error.is_empty(), |d| d.child(label(s.error.clone(), 14., RED).measure("prompt-error", cx)));
        let accept = if self.destructive { dialog_danger(self.confirm) } else { dialog_accept(self.confirm) };
        let footer = dialog_actions()
            .measure("prompt-actions", cx)
            .child(action(
                cx,
                "prompt-cancel",
                dialog_cancel_style(self.cancel).measure("prompt-cancel", cx),
                dismiss_dialog,
            ))
            .when(self.saving, |d| d.child(dialog_disabled("Saving…")))
            .when(!self.saving, |d| {
                d.child(action(cx, "prompt-accept", accept.measure("prompt-accept", cx), self.submit))
            });
        action_dialog(prompt_card().measure("prompt-card", cx), body, footer, cx)
    }
}

impl Desktop {
    pub(super) fn detail_dialog(&self, (title, content): (String, Div), cx: &Cx) -> Div {
        dialog_layer(
            dialog_card()
                .w(px(680.))
                .gap(px(16.))
                .child(dialog_header(title, "close-modal", dismiss_dialog, cx))
                .when(!self.s.error.is_empty() && !self.s.config_dialog_open(), |d| {
                    d.child(
                        scroll("dialog-error")
                            .flex_initial()
                            .max_h(px(84.))
                            .child(label(self.s.error.clone(), 14., RED).flex_none()),
                    )
                })
                .child(content.min_h_0()),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::super::{Page, json, window_tests::window};
    use basalt_desktop::preferences::Removal;
    use gpui::{TestAppContext, px, size};

    #[gpui::test]
    fn prompts_align_actions_and_keep_them_visible_after_validation(cx: &mut TestAppContext) {
        let (view, win) = window(cx, Page::Settings);
        for (width, height) in [(1280., 800.), (1000., 680.)] {
            win.simulate_resize(size(px(width), px(height)));
            for mode in [
                "remove-setting",
                "engine-keep",
                "clear-cache",
                "cache-limit",
                "rollback",
                "cancel-pack",
                "share-regenerate",
                "share-port",
                "new-branch",
                "switch-branch",
                "undo-commit",
                "commit-now",
                "discard",
            ] {
                win.update(|w, app| {
                    view.update(app, |ui, cx| {
                        ui.s.modal = Some(mode.into());
                        match mode {
                            "remove-setting" => {
                                ui.s.removal = Some(Removal::Device(json!({"name":"Example computer.local"})))
                            }
                            "cancel-pack" => {
                                ui.s.cache.insert(mode.into(), json!({"file":"weights.basalt"}));
                            }
                            "share-port" => ui.s.error = "Port unavailable. ".repeat(250),
                            _ => {}
                        }
                        ui.sync(w, cx);
                    })
                });
                win.run_until_parked();
                let card = win.debug_bounds("prompt-card").unwrap();
                let body = win.debug_bounds("prompt-body").unwrap();
                let footer = win.debug_bounds("prompt-actions").unwrap();
                let cancel = win.debug_bounds("prompt-cancel").unwrap();
                let accept = win.debug_bounds("prompt-accept").unwrap();
                assert!(card.top() > px(0.) && card.bottom() < px(height), "{mode}");
                assert_eq!(body.left() - card.left(), px(22.), "{mode}");
                assert_eq!(footer.top() - body.bottom(), px(22.), "{mode}");
                assert_eq!(card.right() - accept.right(), px(22.), "{mode}");
                assert_eq!(card.bottom() - accept.bottom(), px(22.), "{mode}");
                assert_eq!(cancel.top(), accept.top(), "{mode}");
                assert_eq!(cancel.size.height, px(38.), "{mode}");
                assert_eq!(accept.left() - cancel.right(), px(8.), "{mode}");
                if mode == "share-port" {
                    assert!(win.debug_bounds("prompt-error").unwrap().bottom() > body.bottom());
                }
                win.simulate_click(cancel.center(), Default::default());
                win.run_until_parked();
                win.update(|_, app| {
                    let s = &view.read(app).s;
                    assert!(s.modal.is_none() && s.removal.is_none() && s.error.is_empty(), "{mode}");
                    assert!(s.data("cancel-pack").is_null() && s.outbox.is_empty(), "{mode}");
                });
            }
        }
    }
}
