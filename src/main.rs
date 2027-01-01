#![cfg_attr(windows, windows_subsystem = "windows")]

#[cfg(target_os = "macos")]
mod mac;

use denon_widget::{
    heos::{Command, Speaker, State, Target, Update},
    settings::{LIMITS, Settings},
    view::{self, Model, WIDTH, Widget},
};
use gpui::{
    ActivationPolicy, App, AppContext, Bounds, Entity, Global, QuitMode, Task, WindowBackgroundAppearance,
    WindowBounds, WindowHandle, WindowKind, WindowOptions, Pixels, Size, point, px, size,
};
use std::{
    env,
    sync::Arc,
    time::{Duration, Instant},
};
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
    /// When the panel last closed because the user clicked elsewhere.
    dismissed: Option<Instant>,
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
        cx.set_global(Desktop { settings, speaker, model, window: None, opening: false, dismissed: None, tray, saving: None });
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
            // The kind of window is fixed at creation, so open it again.
            "floating" => {
                change(cx, |settings| settings.floating = !settings.floating);
                hide(cx);
                show(cx);
            }
            "on_top" => {
                change(cx, |settings| settings.on_top = !settings.on_top);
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
    let size = size(px(WIDTH), px(view::height(model.read(cx).state.inputs.len())));
    let bounds = if floating { window_bounds(&settings, size, cx) } else { panel_bounds(size, cx) };
    let options = WindowOptions {
        window_bounds: Some(WindowBounds::Windowed(bounds)),
        titlebar: None,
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
    let top = if cfg!(windows) { screen.bottom() - size.height - MARGIN } else { screen.top() + MARGIN };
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
        &CheckMenuItem::with_id("floating", "Floating window", true, settings.floating, None),
        &CheckMenuItem::with_id("on_top", "Always on top", settings.floating, settings.on_top, None),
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
