use super::super::{Desktop, Page, Panel, frames, input};
use super::{Buddy, Mood, Place, Root};
use gpui::{
    AppContext as _, Entity, Focusable as _, Modifiers, MouseButton, Pixels, Point, TestAppContext, VisualTestContext,
    point, px, size,
};
use serde_json::json;
use std::{cell::Cell, rc::Rc, time::Duration};

/// An open chat in a window that is in front.
fn window(cx: &mut TestAppContext) -> (Entity<Desktop>, Entity<Buddy>, &mut VisualTestContext) {
    cx.update(input::bindings);
    let (root, cx) = cx.add_window_view(|w, cx| {
        let desktop = cx.new(|cx| {
            let mut ui = Desktop::build(w, cx);
            ui.s.go(Page::Chat);
            ui.s.chat.folder = json!({"path":"/work/demo","name":"demo"});
            ui.s.buddy.met = true;
            ui.s.focus = Some("message");
            ui.s.outbox.clear();
            ui.sync(w, cx);
            ui
        });
        Root::new(desktop, w, cx)
    });
    cx.update(|w, _| w.activate_window());
    let (desktop, buddy) = cx.update(|_, app| (root.read(app).desktop.clone(), root.read(app).buddy.clone()));
    pass(cx, 200);
    (desktop, buddy, cx)
}
/// Time passes, one frame after the other.
fn pass(cx: &mut VisualTestContext, ms: u64) {
    for _ in 0..ms / 10 {
        cx.executor().advance_clock(Duration::from_millis(10));
        cx.update(|w, _| w.refresh());
        cx.run_until_parked();
    }
}
/// The middle of him.
fn him(buddy: &Entity<Buddy>, cx: &mut VisualTestContext) -> Point<Pixels> {
    cx.update(|w, app| {
        let (b, scale) = (buddy.read(app), w.scale_factor());
        assert!(b.there());
        point(px(b.x / scale), px((b.y - 20. * b.k as f32) / scale))
    })
}

#[gpui::test]
fn a_click_on_him_opens_the_panel_once_he_is_gone_and_typing_goes_there(cx: &mut TestAppContext) {
    let (desktop, buddy, cx) = window(cx);
    cx.simulate_keystrokes("a");
    let at = him(&buddy, cx);
    cx.simulate_click(at, Modifiers::none());
    cx.simulate_keystrokes("h i");
    cx.update(|_, app| {
        let s = &desktop.read(app).s;
        assert_eq!((s.panel, s.buddy.opening), (Panel::Closed, true));
    });
    pass(cx, 400);
    cx.simulate_keystrokes("!");
    cx.update(|_, app| {
        let s = &desktop.read(app).s;
        assert_eq!((s.panel, s.field("message"), s.field("salty")), (Panel::Salty, "a", "hi!"));
        assert_eq!(buddy.read(app).place, Some(Place::Panel));
    });
}
#[gpui::test]
fn dropped_from_high_up_he_shakes_the_text_field_and_the_caret_stays(cx: &mut TestAppContext) {
    let (desktop, buddy, cx) = window(cx);
    let from = him(&buddy, cx);
    let to = from - point(px(120.), px(300.));
    cx.simulate_mouse_down(from, MouseButton::Left, Modifiers::none());
    cx.simulate_mouse_move(to, MouseButton::Left, Modifiers::none());
    cx.simulate_mouse_move(to, MouseButton::Left, Modifiers::none());
    pass(cx, 50);
    cx.simulate_mouse_up(to, MouseButton::Left, Modifiers::none());
    let mut most = px(0.);
    for _ in 0..80 {
        pass(cx, 10);
        let push = cx.update(|_, app| buddy.read(app).stage.push.get());
        most = most.max(push.map_or(px(0.), |(_, by)| by));
    }
    assert!((px(2.)..=px(8.)).contains(&most), "{most:?}");
    let landed = him(&buddy, cx);
    assert!((landed.x - to.x).abs() < px(3.) && (landed.y - from.y).abs() < px(3.), "{from:?} {to:?} {landed:?}");
    cx.simulate_keystrokes("o k");
    cx.update(|_, app| {
        let s = &desktop.read(app).s;
        assert_eq!((s.panel, s.field("message")), (Panel::Closed, "ok"));
        assert_eq!(buddy.read(app).stage.push.get(), None);
    });
}
#[gpui::test]
fn only_a_click_beside_him_focuses_the_message_box(cx: &mut TestAppContext) {
    let (desktop, buddy, cx) = window(cx);
    let blur = |cx: &mut VisualTestContext| {
        cx.update(|w, app| w.blur(app));
        cx.run_until_parked();
    };
    let focused = |cx: &mut VisualTestContext| {
        cx.run_until_parked();
        cx.update(|w, app| desktop.read(app).inputs["message"].read(app).focus_handle(app).is_focused(w))
    };
    let from = him(&buddy, cx);
    let beside = from - point(px(120.), px(0.));
    // a press on the chat that is let go somewhere else
    cx.simulate_mouse_down(from - point(px(30.), px(0.)), MouseButton::Left, Modifiers::none());
    cx.simulate_mouse_up(point(px(5.), px(5.)), MouseButton::Left, Modifiers::none());
    blur(cx);
    // picked up, and dropped where that press was
    cx.simulate_mouse_down(from, MouseButton::Left, Modifiers::none());
    for to in [from - point(px(0.), px(200.)), from - point(px(30.), px(0.))] {
        cx.simulate_mouse_move(to, MouseButton::Left, Modifiers::none());
        pass(cx, 50);
    }
    cx.update(|_, app| assert!(buddy.read(app).press.held));
    cx.simulate_mouse_up(from - point(px(30.), px(0.)), MouseButton::Left, Modifiers::none());
    pass(cx, 1500);
    assert!(!focused(cx));
    cx.simulate_click(beside, Modifiers::none());
    assert!(focused(cx));
}
#[gpui::test]
fn asleep_or_in_a_window_behind_others_he_asks_for_no_frames(cx: &mut TestAppContext) {
    let (desktop, buddy, cx) = window(cx);
    let count = Rc::new(Cell::new(0));
    let seen = count.clone();
    cx.update(|_, app| app.observe(&buddy, move |_, _| seen.set(seen.get() + 1)).detach());
    let asked = |cx: &mut VisualTestContext, seconds: u64| {
        count.set(0);
        for _ in 0..seconds * 10 {
            cx.executor().advance_clock(Duration::from_millis(100));
            cx.run_until_parked();
        }
        count.get()
    };
    // the caret blinks by itself
    cx.update(|w, app| w.blur(app));
    cx.run_until_parked();
    frames::take();
    assert!(asked(cx, 300) > 100);
    assert_eq!(frames::take().2.get("draws"), None, "his frames do not draw the rest of the window");
    assert_eq!(cx.update(|_, app| buddy.read(app).mind.mood()), Mood::Sleep);
    assert_eq!(asked(cx, 60), 0);
    let at = him(&buddy, cx);
    cx.simulate_mouse_move(at, None, Modifiers::none());
    // not by a click near him: he may have gone to sleep beside the message box
    cx.update(|w, app| desktop.read(app).inputs["message"].read(app).focus_handle(app).focus(w, app));
    cx.simulate_keystrokes("a");
    assert!(asked(cx, 20) > 0, "typing wakes him");
    cx.deactivate_window();
    asked(cx, 1);
    assert_eq!(asked(cx, 60), 0);
}
#[gpui::test]
fn he_survives_a_tiny_window_a_new_page_and_a_button_let_go_elsewhere(cx: &mut TestAppContext) {
    let (desktop, buddy, cx) = window(cx);
    let from = him(&buddy, cx);
    let to = from - point(px(60.), px(200.));
    // text that is selected across him is no stroke
    for i in 0..60 {
        let at = from + point(px(if i % 2 == 0 { 14. } else { -14. }), px(0.));
        cx.simulate_mouse_move(at, MouseButton::Left, Modifiers::none());
    }
    cx.update(|_, app| assert!(buddy.read(app).press.strokes.is_empty()));
    // held while the window shrinks to less than he needs
    cx.simulate_mouse_down(from, MouseButton::Left, Modifiers::none());
    cx.simulate_mouse_move(to, MouseButton::Left, Modifiers::none());
    cx.simulate_mouse_move(to, MouseButton::Left, Modifiers::none());
    cx.update(|_, app| assert!(buddy.read(app).press.held));
    let wide = cx.update(|w, _| w.viewport_size());
    cx.simulate_resize(size(px(300.), px(200.)));
    pass(cx, 100);
    cx.simulate_mouse_move(from, None, Modifiers::none());
    pass(cx, 1500);
    cx.update(|_, app| assert!(!buddy.read(app).press.held));
    cx.simulate_resize(wide);
    // another page and back: he simply stands there
    for page in [Page::Settings, Page::Chat] {
        cx.update(|w, app| {
            desktop.update(app, |ui, cx| {
                ui.s.go(page);
                ui.sync(w, cx);
            })
        });
        pass(cx, 100);
    }
    assert!((him(&buddy, cx).y - from.y).abs() < px(3.));
}
