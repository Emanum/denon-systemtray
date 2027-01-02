//! The settings window.
use crate::{
    heos::{Command, State, Station},
    settings::{LIMITS, Settings},
    slider::{Drag, HasSlider, Look, slider},
    text_field::{Submitted, TextField},
    view::{Close, FocusNext, FocusPrevious, Model, Theme, card, icon, round},
};
use gpui::{App, Context, Entity, FocusHandle, FontWeight, Role, Toggled, Window, div, prelude::*, px, rgb, rgba};

pub const WIDTH: f32 = 280.;
pub const HEIGHT: f32 = 445.;

pub struct SettingsView {
    settings: Settings,
    model: Entity<Model>,
    search: Entity<TextField>,
    /// The list shows what was found instead of the favorites.
    finding: bool,
    changed: fn(&Settings, &mut App),
    drag: Drag,
    focus: FocusHandle,
}

impl SettingsView {
    pub fn new(
        settings: Settings,
        model: Entity<Model>,
        changed: fn(&Settings, &mut App),
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        cx.observe_window_appearance(window, |_, _, cx| cx.notify()).detach();
        cx.observe(&model, |_, _, cx| cx.notify()).detach();
        let search = cx.new(|cx| TextField::new("Search stations", cx));
        cx.subscribe(&search, |view, search, _: &Submitted, cx| {
            let text = search.read(cx).text().to_owned();
            view.finding = !text.is_empty();
            if view.finding {
                view.send(Command::FindStations(text), cx);
            }
            cx.notify();
        })
        .detach();
        let focus = cx.focus_handle();
        window.focus(&focus, cx);
        Self { settings, model, search, finding: false, changed, drag: Drag::default(), focus }
    }

    fn send(&self, command: Command, cx: &App) {
        let model = self.model.read(cx);
        if model.state.connected {
            (model.send)(command);
        }
    }

    /// The favorites, or what was found.
    fn radio(&self, state: &State, theme: &Theme, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let favorites = state.stations.as_deref().unwrap_or_default();
        let shown = if self.finding { &state.found[..] } else { favorites };
        let hint = if !state.connected {
            Some("Searching for the speaker…")
        } else if self.finding && state.searching {
            Some("Searching…")
        } else if let Some(notice) = &state.notice {
            Some(notice.as_str())
        } else if !self.finding && state.stations.is_none() {
            Some("Loading…")
        } else if !self.finding && favorites.is_empty() {
            Some("No stations yet. Search for one above.")
        } else {
            None
        };
        let hint = hint.map(|hint| div().py_1().text_size(px(12.)).text_color(theme.soft).child(hint.to_owned()));
        let rows: Vec<_> = shown.iter().map(|station| self.station(station, favorites, theme, cx)).collect();
        card(theme)
            .flex_1()
            .min_h_0()
            .gap(px(8.))
            .child(div().font_weight(FontWeight::SEMIBOLD).child("Radio stations"))
            .child(
                div().flex().items_center().gap_1().child(self.search.clone()).when(self.finding, |row| {
                    row.child(
                        round("clear".into(), 24., rgba(0x00000000), true, theme)
                            .border_color(rgba(0x00000000))
                            .aria_label("Back to the favorites")
                            .on_click(cx.listener(|view, _, _, cx| view.search.update(cx, |search, cx| search.clear(cx))))
                            .child(icon!("close").size(px(15.)).text_color(theme.soft)),
                    )
                }),
            )
            .child(div().id("stations").flex_1().min_h_0().overflow_y_scroll().children(hint).children(rows))
    }

    fn station(&self, station: &Station, favorites: &[Station], theme: &Theme, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let saved = favorites.iter().any(|favorite| favorite.id == station.id);
        let (label, icon, command) = match (self.finding, saved) {
            (false, _) => ("Remove", icon!("close"), Some(Command::RemoveStation(station.id.clone()))),
            (true, false) => ("Add", icon!("plus"), Some(Command::AddStation(station.clone()))),
            (true, true) => ("Added", icon!("check"), None),
        };
        let id = format!("{}-{}", label.to_lowercase(), station.id);
        div()
            .flex()
            .items_center()
            .gap_2()
            .h(px(26.))
            .child(div().flex_1().min_w_0().truncate().child(station.name.clone()))
            .child(
                round(id.into(), 22., rgba(0x00000000), command.is_some(), theme)
                    .border_color(rgba(0x00000000))
                    .aria_label(format!("{label} {}", station.name))
                    .when_some(command, |button, command| button.on_click(cx.listener(move |view, _, _, cx| view.send(command.clone(), cx))))
                    .child(icon.size(px(15.)).text_color(theme.soft)),
            )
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
        let state = self.model.read(cx).state.clone();
        let radio = self.radio(&state, &theme, cx);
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
            .child(radio)
    }
}
