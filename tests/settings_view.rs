use denon_widget::{
    heos::{Command, State, Station},
    settings::Settings,
    settings_view::{HEIGHT, SettingsView, WIDTH},
    view::Model,
};
use gpui::{App, AppContext, Entity, Global, Modifiers, MouseButton, TestAppContext, VisualTestContext, point, px, size};
use std::{cell::RefCell, rc::Rc};

type Sent = Rc<RefCell<Vec<Command>>>;

struct Applied(Settings);
impl Global for Applied {}

fn open(cx: &mut TestAppContext) -> &mut VisualTestContext {
    open_with(State::default(), cx).2
}

fn open_with(state: State, cx: &mut TestAppContext) -> (Entity<Model>, Sent, &mut VisualTestContext) {
    let sent = Sent::default();
    let log = sent.clone();
    let send = Box::new(move |command| log.borrow_mut().push(command));
    let model = cx.new(|_| Model { state, last_station: None, send, open_settings: |_| {} });
    let shared = model.clone();
    cx.update(denon_widget::view::bind_keys);
    cx.update(|cx| cx.set_global(Applied(Settings::default())));
    let apply = |settings: &Settings, cx: &mut App| cx.set_global(Applied(settings.clone()));
    let (_, cx) = cx.add_window_view(|window, cx| SettingsView::new(Settings::default(), shared, apply, window, cx));
    cx.simulate_resize(size(px(WIDTH), px(HEIGHT)));
    cx.run_until_parked();
    (model, sent, cx)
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

fn station(id: &str) -> Station {
    Station { id: id.into(), name: format!("Station {id}") }
}

fn click(id: &'static str, cx: &mut VisualTestContext) {
    let center = cx.debug_bounds(id).unwrap_or_else(|| panic!("{id} is not shown")).center();
    cx.simulate_click(center, Modifiers::default());
}

#[gpui::test]
fn stations_can_be_found_added_and_removed(cx: &mut TestAppContext) {
    let state = State { connected: true, stations: Some(vec![station("s1"), station("s2")]), ..State::default() };
    let (model, sent, cx) = open_with(state, cx);
    click("remove-s1", cx);
    click("search", cx);
    cx.simulate_input("Ö3x");
    cx.simulate_keystrokes("backspace enter");
    assert_eq!(*sent.borrow(), [Command::RemoveStation("s1".into()), Command::FindStations("Ö3".into())]);

    model.update(cx, |model, cx| {
        model.state.found = vec![station("s2"), station("s9")];
        cx.notify();
    });
    cx.run_until_parked();
    assert!(cx.debug_bounds("remove-s1").is_none());
    click("added-s2", cx); // already a favorite
    click("add-s9", cx);
    assert_eq!(sent.borrow()[2..], [Command::AddStation(station("s9"))]);
    click("clear", cx);
    cx.run_until_parked();
    assert!(cx.debug_bounds("remove-s1").is_some() && cx.debug_bounds("add-s9").is_none());
}

#[gpui::test]
fn many_stations_stay_inside_and_a_missing_account_is_no_problem(cx: &mut TestAppContext) {
    let many = (0..80).map(|index| station(&index.to_string())).collect();
    let (model, sent, cx) = open_with(State { connected: true, stations: Some(many), ..State::default() }, cx);
    assert!(cx.debug_bounds("search").unwrap().bottom() < px(HEIGHT - 150.));
    model.update(cx, |model, cx| {
        (model.state.stations, model.state.notice) = (None, Some("Sign in".into()));
        cx.notify();
    });
    cx.run_until_parked();
    click("search", cx);
    cx.simulate_input("a");
    cx.simulate_keystrokes("enter");
    assert_eq!(*sent.borrow(), [Command::FindStations("a".into())]);
}
