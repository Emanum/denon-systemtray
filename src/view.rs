//! The widget window.
use crate::heos::{Command, State};
use gpui::{
    AccessibleAction, App, Bounds, Context, Div, DispatchPhase, Entity, FocusHandle, FontWeight, KeyBinding,
    KeyDownEvent, MouseButton, MouseDownEvent, MouseMoveEvent, MouseUpEvent, Pixels, Rgba, Role, SharedString,
    Stateful, Toggled, Window, WindowAppearance, WindowControlArea, actions, canvas, div, prelude::*, px, rgb,
};
use std::{cell::Cell, rc::Rc};

pub const WIDTH: f32 = 300.;
pub const HEIGHT: f32 = 258.;
const KNOB: f32 = 20.;

actions!(denon_widget, [FocusNext, FocusPrevious]);

pub fn bind_keys(cx: &mut App) {
    cx.bind_keys([KeyBinding::new("tab", FocusNext, None), KeyBinding::new("shift-tab", FocusPrevious, None)]);
}

/// What the window shows, and where its commands go.
pub struct Model {
    pub state: State,
    pub send: Box<dyn Fn(Command)>,
}

struct Theme {
    background: Rgba,
    key: Rgba,
    key_hover: Rgba,
    line: Rgba,
    text: Rgba,
    soft: Rgba,
    accent: Rgba,
    on_accent: Rgba,
}

impl Theme {
    fn of(window: &Window) -> Self {
        let dark = matches!(window.appearance(), WindowAppearance::Dark | WindowAppearance::VibrantDark);
        let [background, key, key_hover, line, text, soft, accent, on_accent] = if dark {
            [0x1b1e20, 0x2a2e31, 0x34393d, 0x3b4145, 0xeef0f0, 0x9ba4a8, 0x5cc9b8, 0x0e1f1c]
        } else {
            [0xeceeef, 0xffffff, 0xf6f7f7, 0xcfd4d6, 0x1b1e20, 0x5a6367, 0x0b6e63, 0xffffff]
        }
        .map(rgb);
        Self { background, key, key_hover, line, text, soft, accent, on_accent }
    }
}

pub struct Widget {
    model: Entity<Model>,
    focus: FocusHandle,
    /// The value under the mouse while dragging.
    dragging: Option<u8>,
    track: Rc<Cell<Bounds<Pixels>>>,
}

impl Widget {
    pub fn new(model: Entity<Model>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        cx.observe(&model, |_, _, cx| cx.notify()).detach();
        cx.observe_window_appearance(window, |_, _, cx| cx.notify()).detach();
        let focus = cx.focus_handle();
        window.focus(&focus, cx);
        Self { model, focus, dragging: None, track: Rc::default() }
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
        let share = (x - track.left() - px(KNOB / 2.)) / (track.size.width - px(KNOB));
        let level = (share.clamp(0., 1.) * limit).round() as u8;
        if self.dragging != Some(level) {
            self.dragging = Some(level);
            self.send(Command::Volume(level), cx);
            cx.notify();
        }
    }

    fn button(&self, id: impl Into<SharedString>, on: bool, enabled: bool, theme: &Theme) -> Stateful<Div> {
        let id = id.into();
        let hover = theme.key_hover;
        div()
            .id(id.clone())
            .debug_selector(move || id.to_string())
            .role(Role::Button)
            .flex()
            .items_center()
            .justify_center()
            .h(px(34.))
            .rounded(px(7.))
            .border_1()
            .border_color(if on { theme.accent } else { theme.line })
            .bg(if on { theme.accent } else { theme.key })
            .text_color(if on { theme.on_accent } else { theme.text })
            .when(enabled, |button| {
                button
                    .tab_stop(true)
                    .cursor_pointer()
                    .when(!on, |button| button.hover(move |style| style.bg(hover)))
                    .active(|style| style.opacity(0.7))
                    .focus_visible({
                        let ring = theme.accent;
                        move |style| style.border_2().border_color(ring)
                    })
            })
            .when(!enabled, |button| button.opacity(0.45))
    }

    fn slider(&self, state: &State, shown: u8, theme: &Theme, cx: &mut Context<Self>) -> impl IntoElement {
        let share = (f32::from(shown) / f32::from(state.limit.max(1))).min(1.);
        let travel = WIDTH - 36. - KNOB;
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
            .debug_selector(|| "slider".into())
            .role(Role::Slider)
            .aria_label("Volume")
            .aria_numeric_value(shown.into())
            .aria_min_numeric_value(0.)
            .aria_max_numeric_value(state.limit.into())
            .on_a11y_action(AccessibleAction::Increment, up)
            .on_a11y_action(AccessibleAction::Decrement, down)
            .relative()
            .w_full()
            .h(px(KNOB + 4.))
            .flex()
            .items_center()
            .when(!state.connected, |slider| slider.opacity(0.45))
            // Controls never move the window.
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .when(state.connected, |slider| {
                let ring = theme.text;
                slider
                    .tab_stop(true)
                    .rounded_full()
                    .focus_visible(move |style| style.border_1().border_color(ring))
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(|widget, event: &MouseDownEvent, _, cx| {
                            widget.drag_to(event.position.x, cx);
                        }),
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
            .child(div().absolute().w_full().h(px(6.)).rounded_full().bg(theme.line))
            .child(
                div()
                    .absolute()
                    .h(px(6.))
                    .w(px(share * travel + KNOB / 2.))
                    .rounded_full()
                    .bg(if state.muted { theme.soft } else { theme.accent }),
            )
            .child(
                div()
                    .absolute()
                    .left(px(share * travel))
                    .size(px(KNOB))
                    .rounded_full()
                    .border_2()
                    .border_color(theme.accent)
                    .bg(theme.key),
            )
    }
}

impl Render for Widget {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = Theme::of(window);
        let state = self.model.read(cx).state.clone();
        let on = state.connected;
        let shown = self.dragging.unwrap_or(state.volume);
        let status: SharedString = match (on, state.muted) {
            (false, _) => "Searching for speaker…".into(),
            (true, true) => "Muted".into(),
            (true, false) => format!("Limit {}", state.limit).into(),
        };
        let name = if state.name.is_empty() { "Denon".to_owned() } else { state.name.clone() };

        let move_window = || div().window_control_area(WindowControlArea::Drag);
        let header = div()
            .flex()
            .items_center()
            .child(move_window().flex_1().py_1().font_weight(FontWeight::SEMIBOLD).truncate().child(name))
            .child(
                div()
                    .id("hide")
                    .debug_selector(|| "hide".into())
                    .role(Role::Button)
                    .aria_label("Hide widget")
                    .tab_stop(true)
                    .px_2()
                    .text_size(px(18.))
                    .text_color(theme.soft)
                    .cursor_pointer()
                    .hover(|style| style.text_color(theme.text))
                    .focus_visible(|style| style.text_color(theme.accent))
                    .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                    .on_click(|_, window, _| window.remove_window())
                    .child("×"),
            );

        let keep = |_: &MouseDownEvent, _: &mut Window, cx: &mut App| cx.stop_propagation();
        let mute = self
            .button("mute", state.muted && on, on, &theme)
            .px_3()
            .aria_label("Mute")
            .aria_toggled(if state.muted { Toggled::True } else { Toggled::False })
            .on_mouse_down(MouseButton::Left, keep)
            .on_click(cx.listener(|widget, _, _, cx| {
                let muted = widget.model.read(cx).state.muted;
                widget.send(Command::Mute(!muted), cx);
            }))
            .child("Mute");
        let step = |id: &'static str, label: &'static str, sign: &'static str, by: i8, enabled: bool| {
            self.button(id, false, enabled, &theme)
                .w(px(36.))
                .text_size(px(18.))
                .aria_label(label)
                .on_mouse_down(MouseButton::Left, keep)
                .when(enabled, |button| {
                    button.on_click(cx.listener(move |widget, _, _, cx| widget.send(Command::Step(by), cx)))
                })
                .child(sign)
        };
        let level = div()
            .flex()
            .items_end()
            .justify_between()
            .child(
                move_window()
                    .text_size(px(68.))
                    .line_height(px(62.))
                    .font_weight(FontWeight::LIGHT)
                    .text_color(if on && !state.muted { theme.text } else { theme.soft })
                    .child(if on { shown.to_string() } else { "–".into() }),
            )
            .child(
                div()
                    .flex()
                    .flex_col()
                    .items_end()
                    .gap_2()
                    .child(div().text_size(px(12.)).text_color(theme.soft).child(status))
                    .child(
                        div()
                            .flex()
                            .gap(px(6.))
                            .child(mute)
                            .child(step("down", "Volume down", "−", -1, on && state.volume > 0))
                            .child(step("up", "Volume up", "+", 1, on && state.volume < state.limit)),
                    ),
            );

        let rows = state.inputs.chunks(3).map(|row| {
            div().flex().gap(px(6.)).children(row.iter().map(|input| {
                let id = input.id.clone();
                let selected = state.current_input.as_ref() == Some(&id);
                self.button(id.clone(), selected && on, on, &theme)
                    .flex_1()
                    .aria_label(input.name.clone())
                    .aria_toggled(if selected { Toggled::True } else { Toggled::False })
                    .on_mouse_down(MouseButton::Left, keep)
                    .on_click(cx.listener(move |widget, _, _, cx| widget.send(Command::Input(id.clone()), cx)))
                    .child(input.name.clone())
            }))
        });
        let inputs = div().mt_auto().flex().flex_col().gap(px(6.)).children(rows);

        div()
            .id("widget")
            .track_focus(&self.focus)
            .on_action(cx.listener(|_, _: &FocusNext, window, cx| window.focus_next(cx)))
            .on_action(cx.listener(|_, _: &FocusPrevious, window, cx| window.focus_prev(cx)))
            // macOS moves the window from any free spot; Windows uses the areas marked above.
            .when(cfg!(target_os = "macos"), |root| {
                root.on_mouse_down(MouseButton::Left, |_, window, _| window.start_window_move())
            })
            .size_full()
            .flex()
            .flex_col()
            .gap(px(12.))
            .px(px(17.))
            .pt(px(10.))
            .pb(px(17.))
            .rounded(px(if cfg!(target_os = "macos") { 14. } else { 0. }))
            .border_1()
            .border_color(theme.line)
            .bg(theme.background)
            .text_color(theme.text)
            .text_size(px(13.))
            .child(header)
            .child(level)
            .child(self.slider(&state, shown, &theme, cx))
            .child(inputs)
    }
}
