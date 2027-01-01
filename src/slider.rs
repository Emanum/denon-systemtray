//! A slider like the ones in Control Center.
use crate::view::Theme;
use gpui::{
    AccessibleAction, App, Bounds, Context, DispatchPhase, KeyDownEvent, MouseButton, MouseDownEvent, MouseMoveEvent,
    MouseUpEvent, Pixels, Role, Window, canvas, div, prelude::*, px, relative, rgb, rgba,
};
use std::{cell::Cell, ops::RangeInclusive, rc::Rc};

#[derive(Default)]
pub(crate) struct Drag {
    /// The value under the mouse while dragging.
    pub value: Option<u8>,
    track: Rc<Cell<Bounds<Pixels>>>,
}

pub(crate) struct Look {
    pub label: &'static str,
    pub shown: u8,
    pub range: RangeInclusive<u8>,
    pub enabled: bool,
    pub pale: bool,
}

/// A view with one slider.
pub(crate) trait HasSlider: Sized + 'static {
    fn drag(&mut self) -> &mut Drag;
    fn set(&mut self, value: u8, cx: &mut Context<Self>);
    fn step(&mut self, by: i8, cx: &mut Context<Self>);
}

pub(crate) fn slider<V: HasSlider>(drag: &Drag, look: Look, theme: &Theme, cx: &mut Context<V>) -> impl IntoElement + use<V> {
    let Look { label, shown, range, enabled, pale } = look;
    let (min, max) = (*range.start(), *range.end());
    let share = f32::from(shown.saturating_sub(min)) / f32::from(max.saturating_sub(min).max(1));
    let share = share.min(1.);
    let drag_to = move |view: &mut V, x: Pixels, cx: &mut Context<V>| {
        let track = view.drag().track.get();
        let share = ((x - track.left()) / track.size.width).clamp(0., 1.);
        let value = min + (share * f32::from(max.saturating_sub(min))).round() as u8;
        if view.drag().value != Some(value) {
            view.drag().value = Some(value);
            view.set(value, cx);
            cx.notify();
        }
    };
    let step = |by: i8| {
        let view = cx.entity().downgrade();
        move |_: Option<&_>, _: &mut Window, cx: &mut App| {
            let _ = view.update(cx, |view, cx| view.step(by, cx));
        }
    };
    let (up, down) = (step(1), step(-1));
    let track = drag.track.clone();
    let view = cx.entity().downgrade();
    let dragging = drag.value.is_some();
    let listeners = canvas(
        move |bounds, _, _| track.set(bounds),
        move |_, _, window, _| {
            if !dragging {
                return;
            }
            // Window-wide, so the drag goes on when the mouse leaves the slider.
            window.on_mouse_event({
                let view = view.clone();
                move |event: &MouseMoveEvent, phase, _, cx| {
                    if phase == DispatchPhase::Capture {
                        let _ = view.update(cx, |view, cx| drag_to(view, event.position.x, cx));
                    }
                }
            });
            window.on_mouse_event(move |_: &MouseUpEvent, phase, _, cx| {
                if phase == DispatchPhase::Capture {
                    let _ = view.update(cx, |view, cx| {
                        view.drag().value = None;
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
        .aria_label(label)
        .aria_numeric_value(shown.into())
        .aria_min_numeric_value(min.into())
        .aria_max_numeric_value(max.into())
        .on_a11y_action(AccessibleAction::Increment, up)
        .on_a11y_action(AccessibleAction::Decrement, down)
        .relative()
        .flex_1()
        .h(px(22.))
        .flex()
        .items_center()
        // Controls never move the window.
        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
        .when(enabled, |slider| {
            let ring = theme.soft;
            slider
                .tab_stop(true)
                .rounded_full()
                .focus_visible(move |style| style.border_1().border_color(ring))
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(move |view, event: &MouseDownEvent, _, cx| drag_to(view, event.position.x, cx)),
                )
                .on_key_down(cx.listener(|view, event: &KeyDownEvent, _, cx| {
                    match event.keystroke.key.as_str() {
                        "up" | "right" => view.step(1, cx),
                        "down" | "left" => view.step(-1, cx),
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
                .bg(if pale { theme.soft } else { theme.fill }),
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
                .when(enabled, |knob| knob.group_hover("slider", |style| style.opacity(1.))),
        )
}
