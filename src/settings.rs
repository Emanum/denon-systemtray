use crate::heos::MAX_VOLUME;
use serde_json::{Value, json};
use std::{env, fs, net::SocketAddr, ops::RangeInclusive, path::PathBuf};

/// The maximum volume can be set within this range.
pub const LIMITS: RangeInclusive<u8> = 10..=MAX_VOLUME;

#[derive(Clone, Debug, PartialEq)]
pub struct Settings {
    pub limit: u8,
    /// A free window instead of the panel at the tray icon.
    pub floating: bool,
    /// Only for the free window.
    pub on_top: bool,
    pub speaker: Option<SocketAddr>,
    /// The id of the last radio station.
    pub station: Option<String>,
    pub position: Option<(f32, f32)>,
}

impl Default for Settings {
    fn default() -> Self {
        Self { limit: 60, floating: false, on_top: true, speaker: None, station: None, position: None }
    }
}

impl Settings {
    pub fn load() -> Self {
        path().and_then(|path| fs::read_to_string(path).ok()).map_or_else(Self::default, |text| Self::parse(&text))
    }

    pub fn parse(text: &str) -> Self {
        let value: Value = serde_json::from_str(text).unwrap_or_default();
        let default = Self::default();
        Self {
            limit: value["limit"]
                .as_u64()
                .and_then(|limit| u8::try_from(limit).ok())
                .filter(|limit| LIMITS.contains(limit))
                .unwrap_or(default.limit),
            floating: value["floating"].as_bool().unwrap_or(default.floating),
            on_top: value["on_top"].as_bool().unwrap_or(default.on_top),
            speaker: value["speaker"].as_str().and_then(|text| text.parse().ok()),
            station: value["station"].as_str().map(str::to_owned),
            position: value["x"].as_f64().zip(value["y"].as_f64()).map(|(x, y)| (x as f32, y as f32)),
        }
    }

    pub fn to_json(&self) -> String {
        json!({
            "limit": self.limit,
            "floating": self.floating,
            "on_top": self.on_top,
            "speaker": self.speaker.map(|address| address.to_string()),
            "station": self.station,
            "x": self.position.map(|position| position.0),
            "y": self.position.map(|position| position.1),
        })
        .to_string()
    }

    pub fn save(&self) {
        let Some(path) = path() else { return };
        let result = fs::create_dir_all(path.parent().unwrap()).and_then(|()| fs::write(&path, self.to_json()));
        if let Err(error) = result {
            eprintln!("Could not save settings: {error}");
        }
    }
}

fn path() -> Option<PathBuf> {
    // Tests use their own folder.
    let base = env::var_os("DENON_SETTINGS_DIR").map(PathBuf::from).or_else(|| {
        if cfg!(windows) {
            env::var_os("APPDATA").map(PathBuf::from)
        } else {
            env::var_os("HOME").map(|home| PathBuf::from(home).join("Library/Application Support"))
        }
    })?;
    Some(base.join("Denon Widget").join("settings.json"))
}
