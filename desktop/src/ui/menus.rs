//! The macOS menu bar and its shortcuts. An item without a handler on the page in front is greyed out by the system.
use super::{Cx, Desktop, input};
use basalt_desktop::state::{Page, ServerTab, State};
use gpui::{prelude::*, *};

actions!(basalt_menu, [About, Settings, Hide, HideOthers, ShowAll, Quit, Minimize, Zoom]);

/// Bind the shortcuts and the items that need no window. Runs before `bar`, which shows the bound shortcuts.
pub fn install(cx: &mut App) {
    cx.bind_keys([
        KeyBinding::new("cmd-,", Settings, None),
        KeyBinding::new("cmd-h", Hide, None),
        KeyBinding::new("alt-cmd-h", HideOthers, None),
        KeyBinding::new("cmd-q", Quit, None),
        KeyBinding::new("cmd-m", Minimize, None),
    ]);
    cx.on_action(|_: &Hide, cx| cx.hide());
    cx.on_action(|_: &HideOthers, cx| cx.hide_other_apps());
    cx.on_action(|_: &ShowAll, cx| cx.unhide_other_apps());
    cx.on_action(|_: &Quit, cx| cx.quit());
}

pub fn bar() -> Vec<Menu> {
    vec![
        Menu::new("Basalt").items([
            MenuItem::action("About Basalt", About),
            MenuItem::separator(),
            MenuItem::action("Settings…", Settings),
            MenuItem::separator(),
            MenuItem::os_submenu("Services", SystemMenuType::Services),
            MenuItem::separator(),
            MenuItem::action("Hide Basalt", Hide),
            MenuItem::action("Hide Others", HideOthers),
            MenuItem::action("Show All", ShowAll),
            MenuItem::separator(),
            MenuItem::action("Quit Basalt", Quit),
        ]),
        Menu::new("Edit").items([
            MenuItem::os_action("Undo", input::Undo, OsAction::Undo),
            MenuItem::os_action("Redo", input::Redo, OsAction::Redo),
            MenuItem::separator(),
            MenuItem::os_action("Cut", input::Cut, OsAction::Cut),
            MenuItem::os_action("Copy", input::Copy, OsAction::Copy),
            MenuItem::os_action("Paste", input::Paste, OsAction::Paste),
            MenuItem::os_action("Select All", input::SelectAll, OsAction::SelectAll),
        ]),
        Menu::new("Window").items([MenuItem::action("Minimize", Minimize), MenuItem::action("Zoom", Zoom)]),
    ]
}

impl Desktop {
    /// Handle the items that act on the window. About and Settings need the main pages with no dialog open.
    pub(super) fn menu_actions(&self, root: Div, cx: &Cx) -> Div {
        root.on_action(|_: &Minimize, w, _| w.minimize_window()).on_action(|_: &Zoom, w, _| w.zoom_window()).when(
            self.shortcuts(),
            |root| {
                root.on_action(
                    cx.listener(|ui, _: &About, w, cx| ui.menu_page(|s| s.open_tab(ServerTab::About), w, cx)),
                )
                .on_action(cx.listener(|ui, _: &Settings, w, cx| ui.menu_page(|s| s.go(Page::Settings), w, cx)))
            },
        )
    }
    fn menu_page(&mut self, open: impl FnOnce(&mut State), w: &mut Window, cx: &mut Cx) {
        open(&mut self.s);
        self.sync(w, cx)
    }
}

#[cfg(test)]
mod tests {
    use super::{About, Page, ServerTab, Settings, input, install};
    use crate::ui::window_tests::window;
    use gpui::{TestAppContext, VisualTestContext};

    #[gpui::test]
    fn settings_and_about_open_from_the_main_pages_only(cx: &mut TestAppContext) {
        cx.update(install);
        let (view, win) = window(cx, Page::Chat);
        let offered = |win: &mut VisualTestContext| {
            win.run_until_parked();
            win.update(|w, cx| [w.is_action_available(&Settings, cx), w.is_action_available(&About, cx)])
        };
        assert_eq!(offered(win), [true; 2]);
        win.simulate_keystrokes("cmd-,");
        win.update(|_, cx| assert_eq!(view.read(cx).s.page, Page::Settings));
        win.dispatch_action(About);
        win.update(|_, cx| assert_eq!(view.read(cx).s.tab(), ServerTab::About));
        for (page, modal) in [(Page::Settings, Some("agent-settings")), (Page::Welcome, None)] {
            win.update(|w, cx| {
                view.update(cx, |ui, cx| {
                    ui.s.go(page);
                    ui.s.modal = modal.map(str::to_owned);
                    ui.sync(w, cx)
                })
            });
            assert_eq!(offered(win), [false; 2], "{page:?}");
        }
    }

    #[gpui::test]
    fn the_edit_menu_follows_the_focused_field(cx: &mut TestAppContext) {
        cx.update(install);
        let (view, win) = window(cx, Page::Ssh);
        let paste = |win: &mut VisualTestContext| win.update(|w, cx| w.is_action_available(&input::Paste, cx));
        assert!(paste(win));
        win.update(|w, cx| view.update(cx, |ui, cx| ui.focus.clone().focus(w, cx)));
        win.run_until_parked();
        assert!(!paste(win));
    }
}
