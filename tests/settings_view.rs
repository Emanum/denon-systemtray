use denon_widget::{
    settings::Settings,
    settings_view::{HEIGHT, SettingsView, WIDTH},
};
use gpui::{App, Global, Modifiers, MouseButton, TestAppContext, VisualTestContext, point, px, size};

struct Applied(Settings);
impl Global for Applied {}

fn open(cx: &mut TestAppContext) -> &mut VisualTestContext {
    cx.update(denon_widget::view::bind_keys);
    cx.update(|cx| cx.set_global(Applied(Settings::default())));
    let apply = |settings: &Settings, cx: &mut App| cx.set_global(Applied(settings.clone()));
    let (_, cx) = cx.add_window_view(|window, cx| SettingsView::new(Settings::default(), apply, window, cx));
    cx.simulate_resize(size(px(WIDTH), px(HEIGHT)));
    cx.run_until_parked();
    cx
}

fn applied(cx: &mut VisualTestContext) -> Settings {
    cx.update(|_, cx| cx.global::<Applied>().0.clone())
}

#[gpui::test]
fn the_limit_can_be_dragged_from_10_to_100(cx: &mut TestAppContext) {
    let cx = open(cx);
    let slider = cx.debug_bounds("slider").unwrap();
    let none = Modifiers::default();
    cx.simulate_mouse_down(slider.center(), MouseButton::Left, none);
    assert_eq!(applied(cx).limit, 55);
    cx.simulate_mouse_move(point(px(-5000.), px(0.)), MouseButton::Left, none);
    assert_eq!(applied(cx).limit, 10);
    cx.simulate_mouse_move(point(px(5000.), px(0.)), MouseButton::Left, none);
    assert_eq!(applied(cx).limit, 100);
}

#[gpui::test]
fn switches_work_and_fit(cx: &mut TestAppContext) {
    let cx = open(cx);
    for id in ["on_top", "floating", "on_top"] {
        let bounds = cx.debug_bounds(id).unwrap();
        assert!(bounds.bottom() <= px(HEIGHT - 20.), "{id}: {bounds:?}");
        cx.simulate_click(bounds.center(), Modifiers::default());
    }
    // The first click did nothing: without a floating window there is nothing to keep on top.
    assert_eq!(applied(cx), Settings { floating: true, on_top: false, ..Settings::default() });
}
