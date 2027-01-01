//! The settings window.
use crate::{
    settings::{LIMITS, Settings},
    slider::{Drag, HasSlider, Look, slider},
    view::{Close, FocusNext, FocusPrevious, Theme, card},
};
use gpui::{App, Context, FocusHandle, FontWeight, Role, Toggled, Window, div, prelude::*, px, rgb};

pub const WIDTH: f32 = 280.;
pub const HEIGHT: f32 = 195.;

pub struct SettingsView {
    settings: Settings,
    changed: fn(&Settings, &mut App),
    drag: Drag,
    focus: FocusHandle,
}

impl SettingsView {
    pub fn new(
        settings: Settings,
        changed: fn(&Settings, &mut App),
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        cx.observe_window_appearance(window, |_, _, cx| cx.notify()).detach();
        let focus = cx.focus_handle();
        window.focus(&focus, cx);
        Self { settings, changed, drag: Drag::default(), focus }
    }

    fn change(&mut self, edit: impl FnOnce(&mut Settings), cx: &mut Context<Self>) {
        edit(&mut self.settings);
        (self.changed)(&self.settings, cx);
        cx.notify();
    }

    fn switch(
        &self,
        id: &'static str,
        title: &'static str,
        on: bool,
        enabled: bool,
        edit: fn(&mut Settings),
        theme: &Theme,
        cx: &mut Context<Self>,
    ) -> impl IntoElement + use<> {
        let ring = theme.text;
        div()
            .flex()
            .items_center()
            .justify_between()
            .when(!enabled, |row| row.opacity(0.45))
            .child(title)
            .child(
                div()
                    .id(id)
                    .debug_selector(move || id.into())
                    .role(Role::Switch)
                    .aria_label(title)
                    .aria_toggled(if on { Toggled::True } else { Toggled::False })
                    .w(px(36.))
                    .h(px(22.))
                    .p(px(2.))
                    .flex()
                    .when(on, |switch| switch.justify_end())
                    .rounded_full()
                    .bg(if on { rgb(0x0a6cff) } else { theme.track })
                    .when(enabled, |switch| {
                        switch
                            .tab_stop(true)
                            .cursor_pointer()
                            .focus_visible(move |style| style.border_1().border_color(ring))
                            .on_click(cx.listener(move |view, _, _, cx| view.change(edit, cx)))
                    })
                    .child(div().size(px(18.)).rounded_full().bg(rgb(0xffffff))),
            )
    }
}

impl HasSlider for SettingsView {
    fn drag(&mut self) -> &mut Drag {
        &mut self.drag
    }

    fn set(&mut self, limit: u8, cx: &mut Context<Self>) {
        self.change(|settings| settings.limit = limit, cx);
    }

    fn step(&mut self, by: i8, cx: &mut Context<Self>) {
        let limit = self.settings.limit.saturating_add_signed(by).clamp(*LIMITS.start(), *LIMITS.end());
        self.set(limit, cx);
    }
}

impl Render for SettingsView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = Theme::of(window);
        let Settings { limit, floating, on_top, .. } = self.settings;
        let small = || div().text_size(px(12.)).text_color(theme.soft);
        let volume = card(&theme)
            .gap(px(8.))
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .font_weight(FontWeight::SEMIBOLD)
                    .child("Maximum volume")
                    .child(div().text_size(px(20.)).child(limit.to_string())),
            )
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_3()
                    .child(small().child(LIMITS.start().to_string()))
                    .child(slider(
                        &self.drag,
                        Look { label: "Maximum volume", shown: limit, range: LIMITS, enabled: true, pale: false },
                        &theme,
                        cx,
                    ))
                    .child(small().child(LIMITS.end().to_string())),
            );
        let window_options = card(&theme)
            .gap(px(10.))
            .child(self.switch(
                "floating",
                "Floating window",
                floating,
                true,
                |settings| settings.floating = !settings.floating,
                &theme,
                cx,
            ))
            .child(self.switch(
                "on_top",
                "Always on top",
                on_top,
                floating,
                |settings| settings.on_top = !settings.on_top,
                &theme,
                cx,
            ));
        div()
            .id("settings_view")
            .track_focus(&self.focus)
            .on_action(cx.listener(|_, _: &FocusNext, window, cx| window.focus_next(cx)))
            .on_action(cx.listener(|_, _: &FocusPrevious, window, cx| window.focus_prev(cx)))
            .on_action(cx.listener(|_, _: &Close, window, _| window.remove_window()))
            .size_full()
            .flex()
            .flex_col()
            .gap(px(10.))
            .p(px(10.))
            .bg(theme.solid)
            .text_color(theme.text)
            .text_size(px(13.))
            .child(volume)
            .child(window_options)
    }
}
