//! What the widget looks like, styled after Control Center.
use crate::heos::{Command, State};
use gpui::{
    AccessibleAction, App, Bounds, Context, Div, DispatchPhase, Entity, FocusHandle, FontWeight, KeyBinding,
    KeyDownEvent, MouseButton, MouseDownEvent, MouseMoveEvent, MouseUpEvent, Pixels, Rgba, Role, SharedString,
    Stateful, Svg, Toggled, Window, WindowAppearance, WindowControlArea, actions, canvas, div, prelude::*, px,
    relative, rgb, rgba, svg,
};
use std::{cell::Cell, rc::Rc};

pub const WIDTH: f32 = 320.;
const PADDING: f32 = 10.;
const GAP: f32 = 10.;
const TILE: f32 = 52.;
const INPUTS_PER_ROW: usize = 5;
const INPUT_ROW: f32 = 58.;

actions!(denon_widget, [FocusNext, FocusPrevious, Close]);

pub fn bind_keys(cx: &mut App) {
    cx.bind_keys([
        KeyBinding::new("tab", FocusNext, None),
        KeyBinding::new("shift-tab", FocusPrevious, None),
        KeyBinding::new("escape", Close, None),
    ]);
}

/// The window height needed for this many inputs.
pub fn height(inputs: usize) -> f32 {
    let rows = inputs.div_ceil(INPUTS_PER_ROW).max(1) as f32;
    let inputs = 50. + rows * INPUT_ROW + (rows - 1.) * GAP;
    2. * PADDING + 78. + GAP + TILE + GAP + inputs
}

/// What the window shows, and where its commands go.
pub struct Model {
    pub state: State,
    pub send: Box<dyn Fn(Command)>,
}

struct Theme {
    background: Rgba,
    card: Rgba,
    hover: Rgba,
    line: Rgba,
    track: Rgba,
    fill: Rgba,
    text: Rgba,
    soft: Rgba,
    /// A switched-on tile and its icon.
    on: Rgba,
    on_icon: Rgba,
}

impl Theme {
    fn of(window: &Window) -> Self {
        if matches!(window.appearance(), WindowAppearance::Dark | WindowAppearance::VibrantDark) {
            Self {
                background: rgba(0x16161699),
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
        svg().data(include_bytes!(concat!("../icons/", $name, ".svg"))).flex_none()
    };
}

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
    /// The value under the mouse while dragging.
    dragging: Option<u8>,
    track: Rc<Cell<Bounds<Pixels>>>,
}

impl Widget {
    pub fn new(model: Entity<Model>, floating: bool, window: &mut Window, cx: &mut Context<Self>) -> Self {
        cx.observe(&model, |_, _, cx| cx.notify()).detach();
        cx.observe_window_appearance(window, |_, _, cx| cx.notify()).detach();
        let focus = cx.focus_handle();
        window.focus(&focus, cx);
        Self { model, floating, focus, dragging: None, track: Rc::default() }
    }

    fn send(&self, command: Command, cx: &App) {
        let model = self.model.read(cx);
        if model.state.connected {
            (model.send)(command);
        }
    }

    fn drag_to(&mut self, x: Pixels, cx: &mut Context<Self>) {
        let track = self.track.get();
        let limit = f32::from(self.model.read(cx).state.limit);
        let share = (x - track.left()) / track.size.width;
        let level = (share.clamp(0., 1.) * limit).round() as u8;
        if self.dragging != Some(level) {
            self.dragging = Some(level);
            self.send(Command::Volume(level), cx);
            cx.notify();
        }
    }

    fn slider(&self, state: &State, shown: u8, theme: &Theme, cx: &mut Context<Self>) -> impl IntoElement {
        let share = (f32::from(shown) / f32::from(state.limit.max(1))).min(1.);
        let step = |by: i8| {
            let widget = cx.entity().downgrade();
            move |_: Option<&_>, _: &mut Window, cx: &mut App| {
                let _ = widget.update(cx, |widget, cx| widget.send(Command::Step(by), cx));
            }
        };
        let (up, down) = (step(1), step(-1));
        let track = self.track.clone();
        let widget = cx.entity().downgrade();
        let dragging = self.dragging.is_some();
        let listeners = canvas(
            move |bounds, _, _| track.set(bounds),
            move |_, _, window, _| {
                if !dragging {
                    return;
                }
                // Window-wide, so the drag goes on when the mouse leaves the slider.
                window.on_mouse_event({
                    let widget = widget.clone();
                    move |event: &MouseMoveEvent, phase, _, cx| {
                        if phase == DispatchPhase::Capture {
                            let _ = widget.update(cx, |widget, cx| widget.drag_to(event.position.x, cx));
                        }
                    }
                });
                window.on_mouse_event(move |_: &MouseUpEvent, phase, _, cx| {
                    if phase == DispatchPhase::Capture {
                        let _ = widget.update(cx, |widget, cx| {
                            widget.dragging = None;
                            cx.notify();
                        });
                    }
                });
            },
        )
        .absolute()
        .size_full();

        div()
            .id("slider")
            .group("slider")
            .debug_selector(|| "slider".into())
            .role(Role::Slider)
            .aria_label("Volume")
            .aria_numeric_value(shown.into())
            .aria_min_numeric_value(0.)
            .aria_max_numeric_value(state.limit.into())
            .on_a11y_action(AccessibleAction::Increment, up)
            .on_a11y_action(AccessibleAction::Decrement, down)
            .relative()
            .flex_1()
            .h(px(22.))
            .flex()
            .items_center()
            // Controls never move the window.
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .when(state.connected, |slider| {
                let ring = theme.soft;
                slider
                    .tab_stop(true)
                    .rounded_full()
                    .focus_visible(move |style| style.border_1().border_color(ring))
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(|widget, event: &MouseDownEvent, _, cx| widget.drag_to(event.position.x, cx)),
                    )
                    .on_key_down(cx.listener(|widget, event: &KeyDownEvent, _, cx| {
                        match event.keystroke.key.as_str() {
                            "up" | "right" => widget.send(Command::Step(1), cx),
                            "down" | "left" => widget.send(Command::Step(-1), cx),
                            _ => {}
                        }
                    }))
            })
            .child(listeners)
            .child(div().absolute().w_full().h(px(6.)).rounded_full().bg(theme.track))
            .child(
                div()
                    .absolute()
                    .h(px(6.))
                    .w(relative(share))
                    .rounded_full()
                    .bg(if state.muted { theme.soft } else { theme.fill }),
            )
            // Like in Control Center, the knob only shows when it is needed.
            .child(
                div()
                    .absolute()
                    .left(relative(share))
                    .ml(px(-11.))
                    .w(px(22.))
                    .h(px(16.))
                    .rounded_full()
                    .bg(rgb(0xffffff))
                    .border_1()
                    .border_color(rgba(0x00000026))
                    .when(!dragging, |knob| knob.opacity(0.))
                    .when(state.connected, |knob| knob.group_hover("slider", |style| style.opacity(1.))),
            )
    }

    fn sound(&self, state: &State, theme: &Theme, cx: &mut Context<Self>) -> impl IntoElement {
        let shown = self.dragging.unwrap_or(state.volume);
        let name = if state.name.is_empty() { "Denon".to_owned() } else { state.name.clone() };
        let header = div()
            .flex()
            .items_center()
            .h(px(24.))
            .child(
                div()
                    .window_control_area(WindowControlArea::Drag)
                    .flex_1()
                    .font_weight(FontWeight::SEMIBOLD)
                    .truncate()
                    .child(name),
            )
            .child(if state.connected {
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
            .justify_between()
            .child(header)
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .child(icon!("low").size(px(18.)).text_color(theme.text))
                    .child(self.slider(state, shown, theme, cx))
                    .child(icon!("high").size(px(20.)).text_color(theme.text)),
            )
    }

    fn mute(&self, state: &State, theme: &Theme, cx: &mut Context<Self>) -> impl IntoElement {
        let (muted, hover, ring) = (state.muted && state.connected, theme.hover, theme.text);
        div()
            .id("mute")
            .debug_selector(|| "mute".into())
            .role(Role::Button)
            .aria_label("Mute")
            .aria_toggled(if muted { Toggled::True } else { Toggled::False })
            .flex_1()
            .h(px(TILE))
            .px(px(9.))
            .flex()
            .items_center()
            .gap(px(9.))
            .rounded_full()
            .bg(theme.card)
            .border_1()
            .border_color(theme.line)
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .when(state.connected, |tile| {
                tile.tab_stop(true)
                    .cursor_pointer()
                    .hover(move |style| style.bg(hover))
                    .focus_visible(move |style| style.border_2().border_color(ring))
                    .on_click(cx.listener(|widget, _, _, cx| {
                        let muted = widget.model.read(cx).state.muted;
                        widget.send(Command::Mute(!muted), cx);
                    }))
            })
            .child(
                div()
                    .size(px(34.))
                    .flex()
                    .items_center()
                    .justify_center()
                    .rounded_full()
                    .bg(if muted { theme.on } else { theme.track })
                    .child(icon!("mute").size(px(19.)).text_color(if muted { theme.on_icon } else { theme.text })),
            )
            .child(
                div()
                    .line_height(px(16.))
                    .child(div().font_weight(FontWeight::SEMIBOLD).child("Mute"))
                    .child(div().text_size(px(12.)).text_color(theme.soft).child(if muted { "On" } else { "Off" })),
            )
    }

    fn step(&self, by: i8, enabled: bool, theme: &Theme, cx: &mut Context<Self>) -> impl IntoElement {
        let (id, label, icon) = if by < 0 {
            ("down", "Volume down", icon!("minus"))
        } else {
            ("up", "Volume up", icon!("plus"))
        };
        round(id.into(), TILE, theme.card, enabled, theme)
            .aria_label(label)
            .when(enabled, |button| {
                button.on_click(cx.listener(move |widget, _, _, cx| widget.send(Command::Step(by), cx)))
            })
            .child(icon.size(px(22.)).text_color(if enabled { theme.text } else { theme.track }))
    }

    fn inputs(&self, state: &State, theme: &Theme, cx: &mut Context<Self>) -> impl IntoElement {
        let rows = state.inputs.chunks(INPUTS_PER_ROW).map(|row| {
            let tiles = row.iter().map(|input| {
                let selected = state.connected && state.current_input.as_ref() == Some(&input.id);
                let id = input.id.clone();
                let circle = round(id.clone().into(), 40., if selected { theme.on } else { theme.track }, state.connected, theme)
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
            div().flex().justify_between().children(tiles)
        });
        card(theme)
            .flex_1()
            .gap(px(GAP))
            .child(div().line_height(px(16.)).font_weight(FontWeight::SEMIBOLD).child("Input"))
            .children(rows)
    }
}

fn card(theme: &Theme) -> Div {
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

fn round(id: SharedString, size: f32, background: Rgba, enabled: bool, theme: &Theme) -> Stateful<Div> {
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
        let (on, volume, limit) = (state.connected, state.volume, state.limit);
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
            .child(
                div()
                    .flex()
                    .gap(px(GAP))
                    .child(self.mute(&state, &theme, cx))
                    .child(self.step(-1, on && volume > 0, &theme, cx))
                    .child(self.step(1, on && volume < limit, &theme, cx)),
            )
            .child(self.inputs(&state, &theme, cx))
    }
}
