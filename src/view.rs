//! What the widget looks like, styled after Control Center.
use crate::{
    heos::{Command, State},
    slider::{Drag, HasSlider, Look, slider},
};
use gpui::{
    App, Context, Div, Entity, FocusHandle, FontWeight, KeyBinding, MouseButton, Rgba, Role, SharedString, Stateful,
    Svg, Toggled, Window, WindowAppearance, WindowControlArea, actions, div, prelude::*, px, rgb, rgba, size,
};

pub const WIDTH: f32 = 320.;
const PADDING: f32 = 10.;
const GAP: f32 = 10.;
const INPUTS_PER_ROW: usize = 5;
const INPUT_ROW: f32 = 58.;
const CD_ROW: f32 = 48.;
/// Opacity of what cannot be used in standby.
const OFF: f32 = 0.4;

actions!(denon_widget, [FocusNext, FocusPrevious, Close]);

pub fn bind_keys(cx: &mut App) {
    cx.bind_keys([
        KeyBinding::new("tab", FocusNext, None),
        KeyBinding::new("shift-tab", FocusPrevious, None),
        KeyBinding::new("escape", Close, None),
        KeyBinding::new(if cfg!(target_os = "macos") { "cmd-w" } else { "ctrl-w" }, Close, None),
    ]);
}

/// The window height needed for this state.
pub fn height(state: &State) -> f32 {
    base_height(state.inputs.len()) + if state.now_playing().is_some() { GAP + CD_ROW } else { 0. }
}

/// The most it can become without being opened again.
pub fn max_height(state: &State) -> f32 {
    base_height(state.inputs.len()) + GAP + CD_ROW
}

fn base_height(inputs: usize) -> f32 {
    let rows = inputs.div_ceil(INPUTS_PER_ROW).max(1) as f32;
    let inputs = 50. + rows * INPUT_ROW + (rows - 1.) * GAP;
    2. * PADDING + 78. + GAP + inputs
}

/// What the window shows, and where its commands go.
pub struct Model {
    pub state: State,
    /// What the radio starts with.
    pub last_station: Option<String>,
    pub send: Box<dyn Fn(Command)>,
    pub open_settings: fn(&mut App),
}

pub(crate) struct Theme {
    pub background: Rgba,
    /// For windows without blur.
    pub solid: Rgba,
    pub card: Rgba,
    pub hover: Rgba,
    pub line: Rgba,
    pub track: Rgba,
    pub fill: Rgba,
    pub text: Rgba,
    pub soft: Rgba,
    /// A switched-on tile and its icon.
    pub on: Rgba,
    pub on_icon: Rgba,
}

impl Theme {
    pub fn of(window: &Window) -> Self {
        if matches!(window.appearance(), WindowAppearance::Dark | WindowAppearance::VibrantDark) {
            Self {
                background: rgba(0x16161699),
                solid: rgb(0x1e1e20),
                card: rgba(0xffffff1a),
                hover: rgba(0xffffff2b),
                line: rgba(0xffffff1f),
                track: rgba(0xffffff2e),
                fill: rgb(0xffffff),
                text: rgb(0xffffff),
                soft: rgba(0xffffffa6),
                on: rgb(0xffffff),
                on_icon: rgb(0x0a6cff),
            }
        } else {
            Self {
                background: rgba(0xf0f0f2a6),
                solid: rgb(0xe4e4e7),
                card: rgba(0xffffffa6),
                hover: rgba(0xffffffe6),
                line: rgba(0x0000001a),
                track: rgba(0x00000026),
                fill: rgb(0x0a6cff),
                text: rgb(0x1a1a1c),
                soft: rgba(0x000000a0),
                on: rgb(0x0a6cff),
                on_icon: rgb(0xffffff),
            }
        }
    }
}

macro_rules! icon {
    ($name:literal) => {
        gpui::svg().data(include_bytes!(concat!("../icons/", $name, ".svg"))).flex_none()
    };
}

pub(crate) use icon;

fn input_icon(id: &str) -> Svg {
    match id.trim_start_matches("inputs/") {
        "cd" => icon!("cd"),
        "tuner" => icon!("tuner"),
        id if id.starts_with("optical") => icon!("optical"),
        id if id.starts_with("analog") || id.starts_with("aux") => icon!("analog"),
        _ => icon!("input"),
    }
}

pub struct Widget {
    model: Entity<Model>,
    /// A free window can be moved and has a close button.
    floating: bool,
    focus: FocusHandle,
    drag: Drag,
}

impl Widget {
    pub fn new(model: Entity<Model>, floating: bool, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let mut shown = height(&model.read(cx).state);
        cx.observe_in(&model, window, move |_, model, window, cx| {
            let wanted = height(&model.read(cx).state);
            if wanted != shown {
                shown = wanted;
                window.resize(size(px(WIDTH), px(wanted)));
            }
            cx.notify();
        })
        .detach();
        cx.observe_window_appearance(window, |_, _, cx| cx.notify()).detach();
        let focus = cx.focus_handle();
        window.focus(&focus, cx);
        Self { model, floating, focus, drag: Drag::default() }
    }

    fn send(&self, command: Command, cx: &App) {
        let model = self.model.read(cx);
        let usable = if matches!(command, Command::Power(_)) { model.state.connected } else { model.state.ready() };
        if usable {
            (model.send)(command);
        }
    }

    fn sound(&self, state: &State, theme: &Theme, cx: &mut Context<Self>) -> impl IntoElement {
        let shown = self.drag.value.unwrap_or(state.volume);
        let name = if state.name.is_empty() { "Denon".to_owned() } else { state.name.clone() };
        let header = div()
            .flex()
            .items_center()
            .h(px(24.))
            .child(
                div()
                    .window_control_area(WindowControlArea::Drag)
                    .min_w_0()
                    .font_weight(FontWeight::SEMIBOLD)
                    .truncate()
                    .child(name),
            )
            // Not inside a drag area: Windows would take its clicks for moving the window.
            .children(state.power.filter(|_| state.connected).map(|on| self.power(on, theme, cx).ml_1()))
            .child(div().window_control_area(WindowControlArea::Drag).flex_1().h_full())
            .child(if state.connected && state.standby() {
                div().text_size(px(12.)).text_color(theme.soft).child("Off")
            } else if state.connected {
                div().text_size(px(20.)).font_weight(FontWeight::SEMIBOLD).child(shown.to_string())
            } else {
                div().text_size(px(12.)).text_color(theme.soft).child("Searching…")
            })
            .when(self.floating, |header| {
                let text = theme.text;
                header.child(
                    div()
                        .id("hide")
                        .debug_selector(|| "hide".into())
                        .role(Role::Button)
                        .aria_label("Hide widget")
                        .tab_stop(true)
                        .ml_2()
                        .p(px(2.))
                        .rounded_full()
                        .cursor_pointer()
                        .hover(|style| style.bg(theme.hover))
                        .focus_visible(move |style| style.border_1().border_color(text))
                        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                        .on_click(|_, window, _| window.remove_window())
                        .child(icon!("close").size(px(16.)).text_color(theme.soft)),
                )
            });
        card(theme)
            .h(px(78.))
            .flex_none()
            .justify_between()
            .child(header)
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .when(state.standby(), |row| row.opacity(OFF))
                    .child(self.mute(state, theme, cx))
                    .child(slider(
                        &self.drag,
                        Look { label: "Volume", shown, range: 0..=state.limit, enabled: state.ready(), pale: state.muted },
                        theme,
                        cx,
                    ))
                    .child(icon!("high").size(px(20.)).text_color(theme.text)),
            )
    }

    fn power(&self, on: bool, theme: &Theme, cx: &mut Context<Self>) -> Stateful<Div> {
        round("power".into(), 24., rgba(0x00000000), true, theme)
            .border_color(rgba(0x00000000))
            .aria_label("Power")
            .aria_toggled(if on { Toggled::True } else { Toggled::False })
            .on_click(cx.listener(move |widget, _, _, cx| widget.send(Command::Power(!on), cx)))
            .child(icon!("power").size(px(15.)).text_color(if on { theme.soft } else { theme.text }))
    }

    /// The speaker icon in front of the slider.
    fn mute(&self, state: &State, theme: &Theme, cx: &mut Context<Self>) -> impl IntoElement {
        let muted = state.muted && state.ready();
        let background = if muted { theme.on } else { rgba(0x00000000) };
        let icon = if muted { icon!("mute") } else { icon!("low") };
        round("mute".into(), 28., background, state.ready(), theme)
            .border_color(rgba(0x00000000))
            // Lines the icon up with the text above it.
            .ml(px(-5.))
            .aria_label("Mute")
            .aria_toggled(if muted { Toggled::True } else { Toggled::False })
            .on_click(cx.listener(|widget, _, _, cx| {
                let muted = widget.model.read(cx).state.muted;
                widget.send(Command::Mute(!muted), cx);
            }))
            .child(icon.size(px(18.)).text_color(if muted { theme.on_icon } else { theme.text }))
    }

    fn inputs(&self, state: &State, theme: &Theme, cx: &mut Context<Self>) -> impl IntoElement {
        let radio = state.connected.then(|| self.radio(state, theme, cx));
        let rows = state.inputs.chunks(INPUTS_PER_ROW).map(|row| {
            let tiles = row.iter().map(|input| {
                let selected = state.ready() && state.current_input.as_ref() == Some(&input.id);
                let id = input.id.clone();
                let circle = round(id.clone().into(), 40., if selected { theme.on } else { theme.track }, state.ready(), theme)
                    .aria_label(input.name.clone())
                    .aria_toggled(if selected { Toggled::True } else { Toggled::False })
                    .when(selected, |circle| circle.hover(|style| style.opacity(0.9)))
                    .on_click(cx.listener(move |widget, _, _, cx| widget.send(Command::Input(id.clone()), cx)))
                    .child(input_icon(&input.id).size(px(21.)).text_color(if selected { theme.on_icon } else { theme.text }));
                div()
                    .w(px(50.))
                    .h(px(INPUT_ROW))
                    .flex()
                    .flex_col()
                    .items_center()
                    .justify_between()
                    .child(circle)
                    .child(
                        div()
                            .text_size(px(11.))
                            .line_height(px(14.))
                            .whitespace_nowrap()
                            .text_color(if selected { theme.text } else { theme.soft })
                            .child(input.name.clone()),
                    )
            });
            div().flex().justify_between().when(state.standby(), |row| row.opacity(OFF)).children(tiles)
        });
        card(theme)
            .flex_1()
            .gap(px(GAP))
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .h(px(16.))
                    .font_weight(FontWeight::SEMIBOLD)
                    .child("Input")
                    .child(div().flex_1())
                    .children(radio)
                    .child(
                        round("settings".into(), 26., rgba(0x00000000), true, theme)
                            .border_color(rgba(0x00000000))
                            .mr(px(-4.))
                            .aria_label("Settings")
                            .on_click(cx.listener(|widget, _, _, cx| (widget.model.read(cx).open_settings)(cx)))
                            .child(icon!("gear").size(px(17.)).text_color(theme.soft)),
                    ),
            )
            .children(rows)
    }

    fn radio(&self, state: &State, theme: &Theme, cx: &mut Context<Self>) -> Stateful<Div> {
        let on = state.on_radio();
        let color = if on { theme.on_icon } else { theme.text };
        round("radio".into(), 26., if on { theme.on } else { theme.track }, state.ready(), theme)
            .w_auto()
            .gap_1()
            .pl(px(7.))
            .pr(px(10.))
            .mr_1()
            .when(state.standby(), |button| button.opacity(OFF))
            .text_size(px(11.))
            .text_color(color)
            .aria_label("Radio")
            .aria_toggled(if on { Toggled::True } else { Toggled::False })
            .on_click(cx.listener(|widget, _, _, cx| {
                let model = widget.model.read(cx);
                let state = &model.state;
                if !state.ready() {
                    return;
                }
                if state.on_radio() {
                    if !state.playing {
                        widget.send(Command::Play(true), cx);
                    }
                } else if let Some(station) = state.first_station(model.last_station.as_deref()) {
                    let id = station.id.clone();
                    widget.send(Command::Station(id), cx);
                } else {
                    (model.open_settings)(cx); // to choose stations
                }
            }))
            .child(icon!("radio").size(px(16.)).text_color(color))
            .child("Radio")
    }

    /// The title or station, then previous, play or pause, next.
    fn cd(&self, state: &State, theme: &Theme, cx: &mut Context<Self>) -> impl IntoElement {
        let button = |id: &'static str, label: &'static str, icon: Svg, command: Command, cx: &mut Context<Self>| {
            round(id.into(), 34., rgba(0x00000000), true, theme)
                .border_color(rgba(0x00000000))
                .aria_label(label)
                .on_click(cx.listener(move |widget, _, _, cx| widget.send(command.clone(), cx)))
                .child(icon.size(px(22.)).text_color(theme.text))
        };
        let playing = state.playing;
        let (label, icon) = if playing { ("Pause", icon!("pause")) } else { ("Play", icon!("play")) };
        card(theme)
            .h(px(CD_ROW))
            .flex_none()
            .py_0()
            .flex_row()
            .items_center()
            .gap(px(12.))
            // The last icon lines up with the edge of the cards above.
            .pr(px(8.))
            .child(
                div()
                    .debug_selector(|| "title".into())
                    .flex_1()
                    .min_w_0()
                    .font_weight(FontWeight::SEMIBOLD)
                    .truncate()
                    .child(state.now_playing().unwrap_or_default().to_owned()),
            )
            .child(button("previous", if state.on_cd() { "Previous track" } else { "Previous station" }, icon!("previous"), Command::Skip { next: false }, cx))
            .child(button("play", label, icon, Command::Play(!playing), cx))
            .child(button("next", if state.on_cd() { "Next track" } else { "Next station" }, icon!("next"), Command::Skip { next: true }, cx))
    }
}

impl HasSlider for Widget {
    fn drag(&mut self) -> &mut Drag {
        &mut self.drag
    }

    fn set(&mut self, level: u8, cx: &mut Context<Self>) {
        self.send(Command::Volume(level), cx);
    }

    fn step(&mut self, by: i8, cx: &mut Context<Self>) {
        self.send(Command::Step(by), cx);
    }
}

pub(crate) fn card(theme: &Theme) -> Div {
    div()
        .flex()
        .flex_col()
        .px(px(14.))
        .py(px(11.))
        .rounded(px(12.))
        .bg(theme.card)
        .border_1()
        .border_color(theme.line)
}

pub(crate) fn round(id: SharedString, size: f32, background: Rgba, enabled: bool, theme: &Theme) -> Stateful<Div> {
    let (hover, ring) = (theme.hover, theme.text);
    div()
        .id(id.clone())
        .debug_selector(move || id.to_string())
        .role(Role::Button)
        .size(px(size))
        .flex_none()
        .flex()
        .items_center()
        .justify_center()
        .rounded_full()
        .bg(background)
        .border_1()
        .border_color(theme.line)
        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
        .when(enabled, |button| {
            button
                .tab_stop(true)
                .cursor_pointer()
                .when(background != theme.on, |button| button.hover(move |style| style.bg(hover)))
                .active(|style| style.opacity(0.7))
                .focus_visible(move |style| style.border_2().border_color(ring))
        })
}

impl Render for Widget {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = Theme::of(window);
        let state = self.model.read(cx).state.clone();
        div()
            .id("widget")
            .track_focus(&self.focus)
            .on_action(cx.listener(|_, _: &FocusNext, window, cx| window.focus_next(cx)))
            .on_action(cx.listener(|_, _: &FocusPrevious, window, cx| window.focus_prev(cx)))
            .on_action(cx.listener(|_, _: &Close, window, _| window.remove_window()))
            // macOS moves the window from any free spot; Windows uses the area marked above.
            .when(self.floating && cfg!(target_os = "macos"), |root| {
                root.on_mouse_down(MouseButton::Left, |_, window, _| window.start_window_move())
            })
            .size_full()
            .flex()
            .flex_col()
            .gap(px(GAP))
            .p(px(PADDING))
            .bg(theme.background)
            .text_color(theme.text)
            .text_size(px(13.))
            .child(self.sound(&state, &theme, cx))
            .child(self.inputs(&state, &theme, cx))
            .when(state.now_playing().is_some(), |root| root.child(self.cd(&state, &theme, cx)))
    }
}
