#![cfg_attr(windows, windows_subsystem = "windows")]

use denon_widget::{
    heos::{Command, Speaker, State, Target, Update},
    settings::{LIMITS, Settings},
    view::{self, HEIGHT, Model, WIDTH, Widget},
};
use gpui::{
    ActivationPolicy, App, AppContext, Bounds, Entity, Global, QuitMode, Task, WindowBackgroundAppearance,
    WindowBounds, WindowHandle, WindowKind, WindowOptions, point, px, size,
};
use std::{env, sync::Arc, time::Duration};
use tray_icon::{
    Icon, MouseButton, MouseButtonState, TrayIcon, TrayIconBuilder, TrayIconEvent,
    menu::{CheckMenuItem, Menu, MenuEvent, MenuItem, PredefinedMenuItem, Submenu},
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
    tray: TrayIcon,
    saving: Option<Task<()>>,
}

impl Global for Desktop {}

fn main() {
    gpui_platform::application().with_quit_mode(QuitMode::Explicit).run(|cx: &mut App| {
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
            send: Box::new(move |command| commands.send(command)),
        });
        let tray = TrayIconBuilder::new();
        // macOS recolors a template icon to match the menu bar.
        #[cfg(target_os = "macos")]
        let tray = tray.with_icon_templated(icon());
        #[cfg(not(target_os = "macos"))]
        let tray = tray.with_icon(icon());
        let tray = tray
            .with_tooltip("Denon Widget")
            .with_menu(Box::new(menu(&settings)))
            .with_menu_on_left_click(false)
            .build()
            .expect("could not create the tray icon");
        cx.set_global(Desktop { settings, speaker, model, window: None, opening: false, tray, saving: None });
        show(cx);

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
            let model = cx.global::<Desktop>().model.clone();
            model.update(cx, |model, cx| {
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
            "on_top" => {
                change(cx, |settings| settings.on_top = !settings.on_top);
                // The window kind is fixed at creation, so open it again.
                if hide(cx) {
                    show(cx);
                }
            }
            "quit" => {
                cx.global::<Desktop>().settings.save();
                cx.quit();
            }
            limit => {
                if let Ok(limit) = limit.parse() {
                    change(cx, |settings| settings.limit = limit);
                    cx.global::<Desktop>().speaker.send(Command::Limit(limit));
                }
            }
        },
    }
}

fn change(cx: &mut App, edit: impl FnOnce(&mut Settings)) {
    let desktop = cx.global_mut::<Desktop>();
    edit(&mut desktop.settings);
    desktop.settings.save();
    // Also resets the check marks that the system toggled by itself.
    desktop.tray.set_menu(Some(Box::new(menu(&desktop.settings))));
}

fn toggle(cx: &mut App) {
    if !hide(cx) {
        show(cx);
    }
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
    let size = size(px(WIDTH), px(HEIGHT));
    let saved = settings.position.map(|(x, y)| Bounds::new(point(px(x), px(y)), size));
    // Use the saved position only if that screen is still connected.
    let saved = saved.filter(|saved| cx.displays().iter().any(|display| display.bounds().contains(&saved.center())));
    let bounds = saved.unwrap_or_else(|| {
        let screen = cx.primary_display().map(|display| display.bounds()).unwrap_or_default();
        Bounds::new(point(screen.right() - size.width - px(20.), screen.top() + px(50.)), size)
    });
    let options = WindowOptions {
        window_bounds: Some(WindowBounds::Windowed(bounds)),
        titlebar: None,
        kind: if settings.on_top { WindowKind::PopUp } else { WindowKind::Normal },
        is_resizable: false,
        is_minimizable: false,
        window_background: WindowBackgroundAppearance::Transparent,
        ..WindowOptions::default()
    };
    let window = cx.open_window(options, |window, cx| {
        window.set_window_title("Denon Widget");
        cx.new(|cx| {
            cx.observe_window_bounds(window, |_, window, cx| {
                let origin = window.bounds().origin;
                remember((origin.x.into(), origin.y.into()), cx);
            })
            .detach();
            Widget::new(model, window, cx)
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

fn menu(settings: &Settings) -> Menu {
    let menu = Menu::new();
    let limits = Submenu::new("Maximum volume", true);
    for limit in LIMITS {
        let item = CheckMenuItem::with_id(limit.to_string(), limit.to_string(), true, limit == settings.limit, None);
        limits.append(&item).unwrap();
    }
    menu.append_items(&[
        &MenuItem::with_id("toggle", "Show or hide", true, None),
        &PredefinedMenuItem::separator(),
        &limits,
        &CheckMenuItem::with_id("on_top", "Always on top", true, settings.on_top, None),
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
