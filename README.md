# Denon Widget

Small desktop widget for Denon HEOS speakers (built for a Denon CEOL): power, volume, mute and input.
Written in Rust with [GPUI](https://gpui.rs), one codebase for macOS and Windows.
There is also an [iPhone widget](#iphone-widget) that uses the same Rust code.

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
- When the input is CD, a row with the current title, previous track, play/pause and next track appears below the inputs.
- Radio has the place of the tuner and plays internet stations. The same row then skips through your stations; search, add and remove them in the settings.
  They are your HEOS favorites, so the speaker needs to be signed in to a HEOS account (in the HEOS app). Without one, everything else works.
- While something plays over AirPlay, the same row shows its title and controls it.
- The settings (in the panel, or right-click the icon) hold the maximum volume and the option to use a
  floating window instead of the panel.
- The widget never *sets* a volume above the maximum. It is 60 at first and can be set
  from 10 to 100. The HEOS app and remote are not restricted.
- The power button next to the name switches between on and standby. A speaker wakes up at its own last volume;
  if the widget turned it on and that is above the maximum, the widget turns it down right after.

## iPhone widget

A medium Home Screen widget with power, mute, volume, inputs, the title and controls of the CD while the input is CD, the radio and AirPlay
(iOS 17 or later). No paid developer account is needed.

1. Install Rust and Xcode, open `ios/Denon.xcodeproj`, and add your Apple ID under Xcode > Settings > Accounts.
2. For both targets (Denon and DenonWidget), choose your team under Signing & Capabilities. If Xcode says the
   bundle identifier is taken, change `dev.emanum.denon-ios` in both; the widget's must stay the app's plus `.widget`,
   and the group in `ios/Denon.entitlements` must be `group.` plus the app's.
3. Connect the iPhone, turn on Settings > Privacy & Security > Developer Mode on it, choose it in Xcode, and press Run.
   If iOS refuses to open the app, trust yourself under Settings > General > VPN & Device Management.
4. Open the app once and allow access to the local network. Then add the Denon widget to the Home Screen.

- Tap the volume bar where the level should be; iOS widgets cannot have a draggable slider.
- The app holds the settings: the maximum volume (60 at first) and the radio stations.
- Hold the widget and tap Edit Widget to set a fixed speaker IP.
- iOS decides when widgets refresh, so changes made elsewhere, and the next title of a CD or AirPlay,
  can show up late. Every tap reads the current state; the arrow next to the power button does only that.
- With a free Apple ID the app stops working after 7 days; press Run in Xcode again.
- In the iOS Simulator it only talks to `cargo run --example fake_speaker`.

## Test without a speaker

    cargo test
    cargo run --example fake_speaker
    DENON_ADDR=127.0.0.1:12550 cargo run

With `DENON_ADDR` set, the widget never searches the network.

## Code

- `core/src/heos.rs`: HEOS and power protocol client, enforces the maximum volume
- `core/src/discovery.rs`: finds the speaker via SSDP
- `src/view.rs`: what the widget looks like
- `src/settings_view.rs`: the settings window
- `ios/`: the iPhone widget in SwiftUI; `ios/bridge` connects it to `core`
- `src/main.rs`: tray icon, menu, and placing the window
