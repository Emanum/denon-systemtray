# Denon Widget

Small desktop widget for Denon HEOS speakers (built for a Denon CEOL): power, volume, mute and input.
Written in Rust with [GPUI](https://gpui.rs), one codebase for macOS and Windows.

## Download

GitHub builds both apps on every push: open the latest run under
[Actions](https://github.com/Emanum/denon-systemtray/actions) and download it from "Artifacts"
(you need to be signed in to GitHub). The apps are not signed by a registered developer, so macOS and Windows warn on first start.

## Build it yourself

- macOS: `./package-mac.sh` creates `build/Denon Widget.app`
- Windows: install Rust and the Visual Studio C++ build tools, then `cargo build --release`
  creates `target\release\denon-widget.exe`

## Use

- The speaker is found automatically; its address is remembered.
- Click the menu bar / tray icon to open the panel; click anywhere else or press Escape to close it.
- The settings (in the panel, or right-click the icon) hold the maximum volume and the option to use a
  floating window instead of the panel.
- The widget never *sets* a volume above the maximum. It is 60 at first and can be set
  from 10 to 100. The HEOS app and remote are not restricted.
- The power button next to the name switches between on and standby. A speaker wakes up at its own last volume;
  if the widget turned it on and that is above the maximum, the widget turns it down right after.

## Test without a speaker

    cargo test
    cargo run --example fake_speaker
    DENON_ADDR=127.0.0.1:12550 cargo run

With `DENON_ADDR` set, the widget never searches the network.

## Code

- `src/heos.rs`: HEOS and power protocol client, enforces the maximum volume
- `src/discovery.rs`: finds the speaker via SSDP
- `src/view.rs`: what the widget looks like
- `src/settings_view.rs`: the settings window
- `src/main.rs`: tray icon, menu, and placing the window
