#![cfg_attr(windows, windows_subsystem = "windows")]

#[cfg(target_os = "macos")]
mod mac;

use denon_widget::{
    heos::{Command, Speaker, State, Target, Update},
    settings::Settings,
    settings_view::{self, SettingsView},
    view::{self, Model, WIDTH, Widget},
};
use gpui::{
    ActivationPolicy, App, AppContext, Bounds, Entity, Global, QuitMode, Task, TitlebarOptions, WindowBackgroundAppearance,
    WindowBounds, WindowHandle, WindowKind, WindowOptions, Pixels, Size, point, px, size,
};
use std::{
    env,
    sync::Arc,
    time::{Duration, Instant},
};
use tray_icon::{
    Icon, MouseButton, MouseButtonState, TrayIcon, TrayIconBuilder, TrayIconEvent,
    menu::{Menu, MenuEvent, MenuItem, PredefinedMenuItem},
};

enum Event {
    Speaker(Update),
    Toggle,
    Menu(String),
}

struct Desktop {
    settings: Settings,
    speaker: Speaker,
    model: Entity<Model>,
    window: Option<WindowHandle<Widget>>,
    opening: bool,
    /// When the panel last closed because the user clicked elsewhere.
    dismissed: Option<Instant>,
    settings_window: Option<WindowHandle<SettingsView>>,
    #[cfg_attr(not(target_os = "macos"), expect(dead_code, reason = "the icon is gone once dropped"))]
    tray: TrayIcon,
    saving: Option<Task<()>>,
}

impl Global for Desktop {}

fn main() {
    let app = gpui_platform::application().with_quit_mode(QuitMode::Explicit);
    // macOS: opening the app again while it runs.
    app.on_reopen(|cx| {
        if cx.has_global::<Desktop>() && !is_open(cx) {
            show(cx);
        }
    });
    app.run(|cx: &mut App| {
        cx.set_activation_policy(ActivationPolicy::Accessory); // no Dock icon
        view::bind_keys(cx);
        let settings = Settings::load();
        let (sender, events) = async_channel::unbounded();

        // With a fixed address the network is never searched, so tests cannot reach a real speaker.
        let target = match env::var("DENON_ADDR") {
            Ok(address) => Target::Fixed(address.parse().expect("DENON_ADDR must look like 127.0.0.1:1255")),
            Err(_) => Target::Search(settings.speaker),
        };
        let updates = sender.clone();
        let speaker = Speaker::start(target, settings.limit, move |update| {
            let _ = updates.send_blocking(Event::Speaker(update));
        });
        let clicks = sender.clone();
        TrayIconEvent::set_event_handler(Some(move |event| {
            if let TrayIconEvent::Click { button: MouseButton::Left, button_state: MouseButtonState::Up, .. } = event {
                let _ = clicks.send_blocking(Event::Toggle);
            }
        }));
        MenuEvent::set_event_handler(Some(Arc::new(move |event: MenuEvent| {
            let _ = sender.send_blocking(Event::Menu(event.id.0));
        })));

        let commands = speaker.clone();
        let model = cx.new(|_| Model {
            state: State { limit: settings.limit, ..State::default() },
            last_station: settings.station.clone(),
            send: Box::new(move |command| commands.send(command)),
            open_settings: show_settings,
        });
        let tray = TrayIconBuilder::new();
        // macOS recolors a template icon to match the menu bar.
        #[cfg(target_os = "macos")]
        let tray = tray.with_icon_templated(icon());
        #[cfg(not(target_os = "macos"))]
        let tray = tray.with_icon(icon());
        let tray = tray
            .with_tooltip("Denon Widget")
            .with_menu(Box::new(menu()))
            .with_menu_on_left_click(false)
            .build()
            .expect("could not create the tray icon");
        cx.set_global(Desktop { settings, speaker, model, window: None, opening: false, dismissed: None, settings_window: None, tray, saving: None });
        if cx.global::<Desktop>().settings.floating {
            show(cx);
        }

        cx.spawn(async move |cx| {
            while let Ok(event) = events.recv().await {
                cx.update(|cx| handle(event, cx));
            }
        })
        .detach();
    });
}

fn handle(event: Event, cx: &mut App) {
    match event {
        Event::Speaker(Update::State(state)) => {
            let desktop = cx.global::<Desktop>();
            let model = desktop.model.clone();
            // Only favorites can be started again.
            let favorite = state.station.as_ref().filter(|station| state.stations.as_ref().is_some_and(|all| all.contains(station)));
            let station = favorite.map(|station| station.id.clone()).filter(|id| desktop.settings.station.as_ref() != Some(id));
            if station.is_some() {
                change(cx, |settings| settings.station = station.clone());
            }
            model.update(cx, |model, cx| {
                model.last_station = station.or(model.last_station.take());
                model.state = state;
                cx.notify();
            });
        }
        Event::Speaker(Update::Connected(address)) => {
            // A test speaker must not replace the real address.
            if env::var_os("DENON_ADDR").is_none() {
                change(cx, |settings| settings.speaker = Some(address));
            }
        }
        Event::Toggle => toggle(cx),
        Event::Menu(id) => match id.as_str() {
            "toggle" => toggle(cx),
            "settings" => show_settings(cx),
            "quit" => {
                cx.global::<Desktop>().settings.save();
                cx.quit();
            }
            _ => {}
        },
    }
}

fn change(cx: &mut App, edit: impl FnOnce(&mut Settings)) {
    let desktop = cx.global_mut::<Desktop>();
    edit(&mut desktop.settings);
    desktop.settings.save();
}

fn show_settings(cx: &mut App) {
    cx.activate(true); // without a Dock icon, the window would open behind others
    let open = cx.global::<Desktop>().settings_window;
    if open.is_some_and(|window| window.update(cx, |_, window, _| window.activate_window()).is_ok()) {
        return;
    }
    let desktop = cx.global::<Desktop>();
    let (settings, model) = (desktop.settings.clone(), desktop.model.clone());
    desktop.speaker.send(Command::ReadStations); // may have changed in the HEOS app
    let options = WindowOptions {
        window_bounds: Some(WindowBounds::centered(None, size(px(settings_view::WIDTH), px(settings_view::HEIGHT)), cx)),
        titlebar: Some(TitlebarOptions { title: Some("Settings".into()), ..Default::default() }),
        is_resizable: false,
        is_minimizable: false,
        ..WindowOptions::default()
    };
    let window = cx.open_window(options, move |window, cx| {
        cx.new(|cx| SettingsView::new(settings, model, apply_settings, window, cx))
    });
    cx.spawn(async move |cx| match window.await {
        Ok(window) => cx.update(|cx| cx.global_mut::<Desktop>().settings_window = Some(window)),
        Err(error) => eprintln!("Could not open the settings: {error}"),
    })
    .detach();
}

fn apply_settings(new: &Settings, cx: &mut App) {
    let old = cx.global::<Desktop>().settings.clone();
    let (limit, floating, on_top) = (new.limit, new.floating, new.on_top);
    change(cx, |settings| (settings.limit, settings.floating, settings.on_top) = (limit, floating, on_top));
    if limit != old.limit {
        cx.global::<Desktop>().speaker.send(Command::Limit(limit));
    }
    // The kind of window is fixed at creation, so open it again.
    if floating != old.floating || on_top != old.on_top {
        let was_open = hide(cx);
        if floating && (was_open || !old.floating) {
            show(cx);
        }
    }
}

fn toggle(cx: &mut App) {
    // A click on the icon already closes the panel by taking its focus; do not open it again.
    let dismissed = cx.global_mut::<Desktop>().dismissed.take();
    if dismissed.is_some_and(|at| at.elapsed() < Duration::from_millis(400)) {
        return;
    }
    if !hide(cx) {
        show(cx);
    }
}

fn is_open(cx: &mut App) -> bool {
    let window = cx.global::<Desktop>().window;
    window.is_some_and(|window| window.update(cx, |_, _, _| ()).is_ok())
}

/// Returns whether the window was open.
fn hide(cx: &mut App) -> bool {
    let window = cx.global_mut::<Desktop>().window.take();
    window.is_some_and(|window| window.update(cx, |_, window, _| window.remove_window()).is_ok())
}

fn show(cx: &mut App) {
    let desktop = cx.global_mut::<Desktop>();
    if std::mem::replace(&mut desktop.opening, true) {
        return;
    }
    let (model, settings) = (desktop.model.clone(), desktop.settings.clone());
    let floating = settings.floating;
    let size = size(px(WIDTH), px(view::height(&model.read(cx).state)));
    let bounds = if floating { window_bounds(&settings, size, cx) } else { panel_bounds(size, cx) };
    let options = WindowOptions {
        window_bounds: Some(WindowBounds::Windowed(bounds)),
        titlebar: None,
        focus: !floating, // the panel needs it to notice a click elsewhere
        kind: if settings.on_top || !floating { WindowKind::PopUp } else { WindowKind::Normal },
        is_resizable: false,
        is_minimizable: false,
        window_background: WindowBackgroundAppearance::Blurred,
        ..WindowOptions::default()
    };
    let window = cx.open_window(options, move |window, cx| {
        window.set_window_title("Denon Widget");
        cx.new(|cx| {
            if floating {
                cx.observe_window_bounds(window, |_, window, cx| {
                    let origin = window.bounds().origin;
                    remember((origin.x.into(), origin.y.into()), cx);
                })
                .detach();
            } else {
                let mut was_active = false;
                cx.observe_window_activation(window, move |_, window, cx| {
                    if window.is_window_active() {
                        was_active = true;
                    } else if was_active {
                        cx.global_mut::<Desktop>().dismissed = Some(Instant::now());
                        window.remove_window();
                    }
                })
                .detach();
            }
            Widget::new(model, floating, window, cx)
        })
    });
    cx.spawn(async move |cx| {
        let window = window.await;
        cx.update(|cx| {
            let desktop = cx.global_mut::<Desktop>();
            desktop.opening = false;
            match window {
                Ok(window) => desktop.window = Some(window),
                Err(error) => eprintln!("Could not open the window: {error}"),
            }
        });
    })
    .detach();
}

/// The free window: where the user left it, else the top right corner.
fn window_bounds(settings: &Settings, size: Size<Pixels>, cx: &App) -> Bounds<Pixels> {
    let saved = settings.position.map(|(x, y)| Bounds::new(point(px(x), px(y)), size));
    // Use the saved position only if that screen is still connected.
    let saved = saved.filter(|saved| cx.displays().iter().any(|display| display.bounds().contains(&saved.center())));
    saved.unwrap_or_else(|| {
        let screen = screen(cx);
        Bounds::new(point(screen.right() - size.width - px(20.), screen.top() + px(20.)), size)
    })
}

/// The panel: under the menu bar icon, or in the corner where Windows shows its own panels.
fn panel_bounds(size: Size<Pixels>, cx: &App) -> Bounds<Pixels> {
    const MARGIN: Pixels = px(10.);
    #[cfg(target_os = "macos")]
    if let Some(icon) = mac::tray_bounds(&cx.global::<Desktop>().tray) {
        let displays = cx.displays();
        let screen = displays.iter().map(|display| display.bounds()).find(|bounds| bounds.contains(&icon.center()));
        let screen = screen.unwrap_or_else(|| self::screen(cx));
        let left = (icon.center().x - size.width / 2.)
            .min(screen.right() - size.width - MARGIN)
            .max(screen.left() + MARGIN);
        return Bounds::new(point(left, icon.bottom() + px(6.)), size);
    }
    let screen = screen(cx);
    // On Windows it sits at the bottom, so leave room for the row that CD adds.
    let tallest = px(view::max_height(&cx.global::<Desktop>().model.read(cx).state));
    let top = if cfg!(windows) { screen.bottom() - tallest - MARGIN } else { screen.top() + MARGIN };
    Bounds::new(point(screen.right() - size.width - MARGIN, top), size)
}

/// The main screen without menu bar, Dock or taskbar.
fn screen(cx: &App) -> Bounds<Pixels> {
    cx.primary_display().map(|display| display.visible_bounds()).unwrap_or_default()
}

/// Saves the position once the window has stopped moving.
fn remember(position: (f32, f32), cx: &mut App) {
    if cx.global::<Desktop>().settings.position == Some(position) {
        return;
    }
    let saving = cx.spawn(async move |cx| {
        cx.background_executor().timer(Duration::from_millis(500)).await;
        cx.update(|cx| cx.global::<Desktop>().settings.save());
    });
    let desktop = cx.global_mut::<Desktop>();
    desktop.settings.position = Some(position);
    desktop.saving = Some(saving);
}

fn menu() -> Menu {
    let menu = Menu::new();
    menu.append_items(&[
        &MenuItem::with_id("toggle", "Show or hide", true, None),
        &MenuItem::with_id("settings", "Settings…", true, None),
        &PredefinedMenuItem::separator(),
        &MenuItem::with_id("quit", "Quit", true, None),
    ])
    .unwrap();
    menu
}

/// A volume knob.
fn icon() -> Icon {
    const SIZE: usize = 36;
    let mut pixels = Vec::with_capacity(SIZE * SIZE * 4);
    for index in 0..SIZE * SIZE {
        let hits = (0..16)
            .filter(|sample| {
                let at = |cell: usize, sub: usize| (cell as f32 + (sub as f32 + 0.5) / 4.) / SIZE as f32 - 0.5;
                let (x, y) = (at(index % SIZE, sample % 4), at(index / SIZE, sample / 4));
                let radius = x.hypot(y);
                (0.33..0.43).contains(&radius) || (x.abs() < 0.05 && (-0.30..-0.02).contains(&y))
            })
            .count();
        pixels.extend([60, 180, 160, (hits * 255 / 16) as u8]);
    }
    Icon::from_rgba(pixels, SIZE as u32, SIZE as u32).unwrap()
}
