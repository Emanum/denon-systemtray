use denon_widget::{
    heos::{Command, Input, State, Station, Stream},
    view::{Model, WIDTH, Widget, bind_keys, height},
};
use gpui::{AppContext, Entity, Global, Modifiers, MouseButton, TestAppContext, VisualTestContext, point, px, size};
use std::{cell::RefCell, rc::Rc};

struct SettingsOpened;
impl Global for SettingsOpened {}

type Sent = Rc<RefCell<Vec<Command>>>;

fn open(connected: bool, cx: &mut TestAppContext) -> (Entity<Model>, Sent, &mut VisualTestContext) {
    let sent = Sent::default();
    let log = sent.clone();
    let inputs = ["cd", "tuner", "optical_in_1", "optical_in_2", "analog_in_1"];
    let model = cx.new(|_| Model {
        state: State {
            connected,
            power: Some(true),
            name: "Room".into(),
            volume: 20,
            muted: false,
            inputs: inputs.map(|id| Input { id: format!("inputs/{id}"), name: id.into() }).into(),
            current_input: None,
            limit: 40,
            ..State::default()
        },
        last_station: Some("s2".into()),
        send: Box::new(move |command| log.borrow_mut().push(command)),
        open_settings: |cx| cx.set_global(SettingsOpened),
    });
    cx.update(bind_keys);
    let shared = model.clone();
    let shown = model.read_with(cx, |model, _| model.state.clone());
    let (_, cx) = cx.add_window_view(|window, cx| Widget::new(shared, true, window, cx));
    cx.simulate_resize(size(px(WIDTH), px(height(&shown))));
    cx.run_until_parked();
    (model, sent, cx)
}

fn click(id: &'static str, cx: &mut VisualTestContext) {
    let center = cx.debug_bounds(id).unwrap_or_else(|| panic!("{id} is not shown")).center();
    cx.simulate_click(center, Modifiers::default());
}

#[gpui::test]
fn buttons_send_their_command(cx: &mut TestAppContext) {
    let (_, sent, cx) = open(true, cx);
    for id in ["mute", "inputs/optical_in_2", "inputs/cd"] {
        click(id, cx);
    }
    assert_eq!(*sent.borrow(), [
        Command::Mute(true),
        Command::Input("inputs/optical_in_2".into()), Command::Input("inputs/cd".into()),
    ]);
}

#[gpui::test]
fn everything_fits_in_the_window(cx: &mut TestAppContext) {
    let (model, _, cx) = open(true, cx);
    for id in ["power", "hide", "mute", "slider", "settings", "inputs/cd", "inputs/optical_in_1", "inputs/analog_in_1"] {
        let bounds = cx.debug_bounds(id).unwrap();
        assert!(bounds.right() <= px(WIDTH - 8.) && bounds.bottom() <= px(height(&model.read_with(cx, |model, _| model.state.clone())) - 12.), "{id}: {bounds:?}");
    }
}

#[gpui::test]
fn dragging_stays_within_the_limit_and_ends_on_release(cx: &mut TestAppContext) {
    let (_, sent, cx) = open(true, cx);
    let slider = cx.debug_bounds("slider").unwrap();
    let none = Modifiers::default();
    cx.simulate_mouse_down(slider.center(), MouseButton::Left, none);
    cx.simulate_mouse_move(point(px(5000.), px(-300.)), MouseButton::Left, none);
    cx.simulate_mouse_move(point(px(-5000.), px(0.)), MouseButton::Left, none);
    cx.simulate_mouse_up(point(px(-5000.), px(0.)), MouseButton::Left, none);
    cx.simulate_mouse_move(slider.center(), None, none);
    assert_eq!(*sent.borrow(), [Command::Volume(20), Command::Volume(40), Command::Volume(0)]);
}

#[gpui::test]
fn muting_again_unmutes(cx: &mut TestAppContext) {
    let (model, sent, cx) = open(true, cx);
    model.update(cx, |model, cx| {
        model.state.muted = true;
        cx.notify();
    });
    cx.run_until_parked();
    click("mute", cx);
    assert_eq!(*sent.borrow(), [Command::Mute(false)]);
}

#[gpui::test]
fn sends_nothing_while_disconnected(cx: &mut TestAppContext) {
    let (_, sent, cx) = open(false, cx);
    for id in ["mute", "slider", "inputs/cd"] {
        click(id, cx);
    }
    assert!(cx.debug_bounds("power").is_none());
    assert!(sent.borrow().is_empty(), "{:?}", sent.borrow());
}

#[gpui::test]
fn the_gear_opens_the_settings_even_without_a_speaker(cx: &mut TestAppContext) {
    let (_, _, cx) = open(false, cx);
    click("settings", cx);
    assert!(cx.update(|_, cx| cx.has_global::<SettingsOpened>()));
}

#[gpui::test]
fn in_standby_only_the_power_button_works(cx: &mut TestAppContext) {
    let (model, sent, cx) = open(true, cx);
    click("power", cx);
    model.update(cx, |model, cx| {
        model.state.power = Some(false);
        cx.notify();
    });
    cx.run_until_parked();
    for id in ["mute", "slider", "inputs/cd", "power"] {
        click(id, cx);
    }
    assert_eq!(*sent.borrow(), [Command::Power(false), Command::Power(true)]);
}

#[gpui::test]
fn speakers_without_power_control_have_no_power_button(cx: &mut TestAppContext) {
    let (model, _, cx) = open(true, cx);
    model.update(cx, |model, cx| {
        model.state.power = None;
        cx.notify();
    });
    cx.run_until_parked();
    assert!(cx.debug_bounds("power").is_none());
}

#[gpui::test]
fn the_cd_row_shows_only_for_cd(cx: &mut TestAppContext) {
    let (model, sent, cx) = open(true, cx);
    let set = |input: &str, playing: bool, cx: &mut VisualTestContext| {
        model.update(cx, |model, cx| {
            (model.state.current_input, model.state.playing) = (Some(input.into()), playing);
            cx.notify();
        });
        cx.run_until_parked();
        // The simulated window only reports a resize when told to.
        let size = cx.update(|window, _| window.bounds().size);
        cx.simulate_resize(size);
        cx.run_until_parked();
    };
    let tall = |cx: &mut VisualTestContext| cx.update(|window, _| window.bounds().size.height);
    set("inputs/tuner", true, cx);
    let (small, input) = (tall(cx), cx.debug_bounds("inputs/cd").unwrap());
    assert!(cx.debug_bounds("play").is_none());

    set("inputs/cd", false, cx);
    assert!(tall(cx) > small);
    assert_eq!(cx.debug_bounds("inputs/cd").unwrap(), input, "the inputs must not move");
    for id in ["previous", "play", "next"] {
        let bounds = cx.debug_bounds(id).unwrap();
        assert!(bounds.top() > input.bottom() && bounds.bottom() <= tall(cx) - px(12.), "{id}: {bounds:?}");
        click(id, cx);
    }
    let previous = cx.debug_bounds("previous").unwrap();
    model.update(cx, |model, _| model.state.title = Some("A very long title that cannot possibly fit next to the buttons".into()));
    set("inputs/cd", true, cx);
    assert_eq!(cx.debug_bounds("previous").unwrap(), previous, "a long title must not push the buttons");
    assert!(cx.debug_bounds("title").unwrap().right() <= previous.left());
    click("play", cx);
    assert_eq!(*sent.borrow(), [Command::Skip { next: false }, Command::Play(true), Command::Skip { next: true }, Command::Play(false)]);

    set("inputs/optical_in_1", true, cx);
    assert!(cx.debug_bounds("play").is_none());
    assert_eq!(tall(cx), small);
}

#[gpui::test]
fn airplay_has_the_same_row_with_its_icon(cx: &mut TestAppContext) {
    let (model, sent, cx) = open(true, cx);
    model.update(cx, |model, cx| {
        let title = "A very long title that cannot possibly fit next to the buttons".into();
        (model.state.stream, model.state.current_input, model.state.playing) = (Some(Stream { title, airplay: true }), None, true);
        cx.notify();
    });
    cx.run_until_parked();
    let size = cx.update(|window, _| window.bounds().size);
    cx.simulate_resize(size);
    cx.run_until_parked();
    let (icon, title) = (cx.debug_bounds("airplay").unwrap(), cx.debug_bounds("title").unwrap());
    assert!(icon.right() < title.left() && title.right() <= cx.debug_bounds("previous").unwrap().left());
    for id in ["previous", "play", "next"] {
        click(id, cx);
    }
    assert_eq!(*sent.borrow(), [Command::Skip { next: false }, Command::Play(false), Command::Skip { next: true }]);
}

#[gpui::test]
fn the_radio_starts_with_the_last_station_and_shows_its_row(cx: &mut TestAppContext) {
    let (model, sent, cx) = open(true, cx);
    let station = |id: &str| Station { id: id.into(), name: format!("Station {id}") };
    model.update(cx, |model, _| model.state.stations = Some(vec![station("s1"), station("s2")]));
    click("radio", cx);
    assert_eq!(*sent.borrow(), [Command::Station("s2".into())]);
    // It has the place of the tuner.
    assert!(cx.debug_bounds("inputs/tuner").is_none());
    let (cd, radio, optical) = (cx.debug_bounds("inputs/cd").unwrap(), cx.debug_bounds("radio").unwrap(), cx.debug_bounds("inputs/optical_in_1").unwrap());
    assert!(cd.right() < radio.left() && radio.right() < optical.left() && cd.top() == radio.top());

    model.update(cx, |model, cx| {
        (model.state.station, model.state.playing) = (Some(station("s2")), true);
        cx.notify();
    });
    cx.run_until_parked();
    let size = cx.update(|window, _| window.bounds().size);
    cx.simulate_resize(size);
    cx.run_until_parked();
    for id in ["next", "play", "radio"] {
        click(id, cx); // the radio is on already, so its button does nothing
    }
    assert_eq!(sent.borrow()[1..], [Command::Skip { next: true }, Command::Play(false)]);
}

#[gpui::test]
fn without_stations_the_radio_opens_the_settings(cx: &mut TestAppContext) {
    for stations in [None, Some(Vec::new())] {
        let (model, sent, cx) = open(true, cx);
        model.update(cx, |model, _| model.state.stations = stations);
        click("radio", cx);
        assert!(sent.borrow().is_empty());
        assert!(cx.update(|_, cx| cx.has_global::<SettingsOpened>()));
    }
}

#[gpui::test]
fn speakers_without_a_tuner_have_the_radio_too(cx: &mut TestAppContext) {
    let (model, _, cx) = open(true, cx);
    model.update(cx, |model, cx| {
        model.state.inputs.retain(|input| input.id != "inputs/tuner");
        cx.notify();
    });
    cx.run_until_parked();
    assert!(cx.debug_bounds("radio").unwrap().left() > cx.debug_bounds("inputs/analog_in_1").unwrap().right());
}
