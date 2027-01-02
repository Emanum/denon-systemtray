//! Simulated HEOS speaker (with Denon's power commands on the same port), so the widget can be tried without a real one:
//!   cargo run --example fake_speaker (add "signed-out" for one without a HEOS account, "airplay" for one that plays from a phone)
//!   DENON_ADDR=127.0.0.1:12550 cargo run
use serde_json::{Value, json};
use std::{
    io::{BufRead, BufReader, Write},
    net::{TcpListener, TcpStream},
    sync::{Arc, Mutex},
    thread,
    time::{Duration, Instant},
};

/// What a search can find, as the real one writes it.
const FOUND: [(&str, &str); 6] = [
    ("s1", "Radio One"), ("s2", "Rock %26 Pop FM"), ("s3", "Jazz Night"), ("s4", "News 24"), ("s5", "Classic"), ("s6", "A Station With a Very Long Name That Goes On"),
];

#[derive(Default)]
pub struct Fake {
    pub log: Vec<String>,
    clients: Vec<TcpStream>,
    volume: String,
    mute: String,
    input: String,
    playing: bool,
    pub track: i32,
    /// Until then it claims that a playing disc has stopped.
    pub claims_stop: Option<Instant>,
    /// The HEOS favorites: id and name.
    pub favorites: Vec<(String, String)>,
    station: Option<(String, String)>,
    /// No HEOS account on the speaker.
    pub signed_out: bool,
    /// The speaker has no internet and never answers what needs it.
    pub offline: bool,
    /// Plays favorites only by their place in the list.
    pub only_presets: bool,
    /// What a phone plays: the answer about the media, where {} is the number of the track.
    pub airplay: Option<&'static str>,
    /// Refuses to control the CD or AirPlay through HEOS, as a real one might.
    pub refuses_cd: bool,
    /// None in standby. Until this time it is still starting.
    awake: Option<Instant>,
}

pub fn serve(listener: TcpListener) -> Arc<Mutex<Fake>> {
    let fake = Arc::new(Mutex::new(Fake {
        volume: "20".into(),
        mute: "off".into(),
        input: "inputs/analog_in_1".into(),
        awake: Some(Instant::now()),
        favorites: FOUND[..3].iter().map(|(id, name)| (id.to_string(), name.to_string())).collect(),
        ..Fake::default()
    }));
    let shared = fake.clone();
    thread::spawn(move || {
        for stream in listener.incoming().flatten() {
            let shared = shared.clone();
            shared.lock().unwrap().clients.push(stream.try_clone().unwrap());
            thread::spawn(move || {
                let mut writer = stream.try_clone().unwrap();
                // Power commands end with \r only, HEOS ones with \r\n.
                for line in BufReader::new(stream).split(b'\r').map_while(Result::ok) {
                    let line = String::from_utf8_lossy(&line).trim().to_owned();
                    shared.lock().unwrap().answer(&line, &mut writer);
                }
            });
        }
    });
    fake
}

impl Fake {
    #[allow(dead_code)]
    pub fn set_volume(&mut self, level: u8) {
        self.volume = level.to_string();
    }

    /// Like the real one: in standby and while starting, it reports 0 and muted.
    fn sound(&self) -> (&str, &str) {
        if self.awake.is_some_and(|at| Instant::now() >= at) { (&self.volume, &self.mute) } else { ("0", "on") }
    }

    /// A phone starts or ends AirPlay.
    pub fn airplay(&mut self, media: Option<&'static str>) {
        self.airplay = media;
        self.station = None;
        self.play(media.is_some());
    }

    fn tune(&mut self, station: Option<(String, String)>) {
        self.station = station;
        self.airplay = None;
        self.playing = self.station.is_some();
        self.event("player_now_playing_changed");
        self.state_event("stop");
        if self.playing {
            self.state_event("play");
        }
    }

    fn event(&mut self, name: &str) {
        let (volume, mute) = self.sound();
        let message = format!("pid=-5&level={volume}&mute={mute}");
        let event = json!({"heos": {"command": format!("event/{name}"), "message": message}});
        self.clients.retain_mut(|client| write!(client, "{event}\r\n").is_ok());
    }

    fn play(&mut self, playing: bool) {
        self.playing = playing;
        self.event("player_now_playing_changed");
        self.state_event(if playing { "play" } else { "pause" });
        if playing {
            self.state_event("stop"); // the real one claims this too, and plays on
        }
    }

    pub fn skip(&mut self, by: i32) {
        self.track += by;
        self.event("player_now_playing_changed");
        self.state_event("stop");
    }

    /// The end of the disc.
    #[allow(dead_code)]
    pub fn end(&mut self) {
        self.playing = false;
        self.state_event("stop");
    }

    fn state_event(&mut self, state: &str) {
        let event = json!({"heos": {"command": "event/player_state_changed", "message": format!("pid=-5&state={state}")}});
        self.clients.retain_mut(|client| write!(client, "{event}\r\n").is_ok());
    }

    /// Denon's own commands for the CD.
    fn cd(&mut self, line: &str, writer: &mut TcpStream) {
        let _ = write!(writer, "{line}\r");
        match line {
            "BDPLAY" => self.play(true),
            "BDPAUSE" => self.play(false),
            "BDSKIP +" => self.skip(1),
            "BDSKIP -" => self.skip(-1),
            _ => {}
        }
    }

    fn power(&mut self, line: &str, writer: &mut TcpStream) {
        let was_on = self.awake.is_some();
        match line {
            "PWON" if !was_on => self.awake = Some(Instant::now() + Duration::from_millis(700)),
            "PWSTANDBY" => self.awake = None,
            _ => {}
        }
        let _ = write!(writer, "{}\r", if self.awake.is_some() { "PWON" } else { "PWSTANDBY" });
        if was_on != self.awake.is_some() {
            self.event("player_volume_changed");
        }
    }

    fn answer(&mut self, line: &str, writer: &mut TcpStream) {
        if line.is_empty() {
            return;
        }
        self.log.push(line.to_owned());
        if line.starts_with("PW") {
            return self.power(line, writer);
        }
        if self.airplay.is_some() && line.starts_with("NS9") {
            return match line { // without an answer
                "NS9A" => self.play(true),
                "NS9B" => self.play(false),
                "NS9D" => self.skip(1),
                "NS9E" => self.skip(-1),
                _ => {}
            };
        }
        if line.starts_with("BD") {
            return self.cd(line, writer);
        }
        let (command, query) = line.trim_start_matches("heos://").split_once('?').unwrap_or((line.trim_start_matches("heos://"), ""));
        let value = query.rsplit('=').next().unwrap_or_default().to_owned();
        let get = |key: &str| query.split('&').find_map(|pair| pair.strip_prefix(key)?.strip_prefix('=')).unwrap_or_default().to_owned();
        let refuse = |writer: &mut TcpStream, text: &str| drop(write!(writer, "{}\r\n", json!({"heos": {"command": command, "result": "fail", "message": text}})));
        let online = matches!(command, "browse/play_stream" | "browse/play_preset" | "browse/search" | "browse/get_search_criteria" | "browse/set_service_option");
        if online || query == "sid=1028" {
            if self.offline {
                return;
            }
            if self.signed_out && (query.contains("sid=1028") || query.contains("option=")) {
                return refuse(writer, "eid=8&text=User not logged in");
            }
        }
        let list = |items: &mut dyn Iterator<Item = (&str, &str)>| -> Value {
            items.map(|(id, name)| json!({"container": "no", "playable": "yes", "type": "station", "mid": id, "name": name, "image_url": ""})).collect()
        };
        let mut reply = |message: &str, payload: Value| {
            let _ = write!(writer, "{}\r\n", json!({"heos": {"command": command, "result": "success", "message": message}, "payload": payload}));
        };
        match command {
            "player/set_play_state" | "player/play_next" | "player/play_previous" if self.refuses_cd => {
                let _ = write!(writer, "{}\r\n", json!({"heos": {"command": command, "result": "fail", "message": "eid=9&text=Not supported"}}));
            }
            "player/get_play_state" => reply(&format!("pid=-5&state={}", match self.claims_stop {
                Some(until) if Instant::now() < until => "stop",
                _ if self.playing => "play",
                _ if self.station.is_some() => "stop",
                _ => "pause",
            }), Value::Null),
            "player/get_players" => reply("", json!([{"name": "Fake Room", "pid": -5, "ip": "127.0.0.1"}])),
            "player/get_volume" => reply(&format!("pid=-5&level={}", self.sound().0), Value::Null),
            "player/get_mute" => reply(&format!("pid=-5&state={}", self.sound().1), Value::Null),
            "browse/browse" if query == "sid=1028" => {
                reply("command under process&sid=1028", Value::Null);
                reply("sid=1028&returned=3&count=3", list(&mut self.favorites.iter().map(|(id, name)| (id.as_str(), name.as_str()))));
            }
            "browse/get_search_criteria" => reply(query, json!([{"name": "Artist", "scid": "1"}, {"name": "Station", "scid": "3"}])),
            "browse/search" => {
                let wanted = get("search").to_lowercase();
                reply(query, list(&mut FOUND.iter().copied().filter(|(_, name)| get("scid") == "3" && name.to_lowercase().contains(&wanted))));
            }
            "browse/set_service_option" => {
                match get("option").as_str() {
                    "19" => self.favorites.push((get("mid"), get("name"))),
                    _ => self.favorites.retain(|(id, _)| *id != get("mid")),
                }
                reply(query, Value::Null);
            }
            "browse/play_stream" if self.only_presets => refuse(writer, "eid=2&text=ID not valid"),
            "browse/play_stream" | "browse/play_preset" => {
                let place = get("preset").parse::<usize>().ok();
                let station = self.favorites.iter().enumerate().find(|(index, (id, _))| place.map_or(*id == get("mid"), |place| index + 1 == place));
                let Some((_, station)) = station else { return refuse(writer, "eid=2&text=ID not valid") };
                let station = station.clone();
                reply(query, Value::Null);
                self.tune(Some(station));
            }
            "player/get_now_playing_media" if self.airplay.is_some() => {
                let media = self.airplay.unwrap().replace("{}", &(self.track + 1).to_string());
                reply("pid=-5", serde_json::from_str(&media).unwrap());
            }
            "player/get_now_playing_media" if self.station.is_some() => {
                let (id, name) = self.station.clone().unwrap();
                // The real one may use another id here than in the list.
                reply("pid=-5", json!({"type": "station", "song": "A song", "station": name, "album_id": id, "mid": format!("http://stream/{id}"), "sid": 3}));
            }
            "player/get_now_playing_media" => reply("pid=-5", json!({
                "mid": if self.input == "inputs/cd" && self.playing { "cd/cdda" } else { &self.input },
                "type": "station",
                "station": "Fake Room - Input",
                "song": if self.input == "inputs/cd" { format!("Titel {}", self.track + 1) } else { "Fake Room - Input".into() },
            })),
            "browse/browse" => {
                reply("command under process&sid=-5", Value::Null);
                let item = |id: &str, name: &str| json!({"mid": format!("inputs/{id}"), "name": format!("Fake Room - {name}")});
                reply("sid=-5", json!([
                    item("cd", "CD"), item("tuner", "Tuner"), item("optical_in_1", "Optical In 1"),
                    item("optical_in_2", "Optical In 2"), item("analog_in_1", "Analog In"),
                ]));
            }
            _ => {
                reply(query, Value::Null);
                let event = match command {
                    "player/set_play_state" => return self.play(value == "play"),
                    "player/play_next" => return self.skip(1),
                    "player/play_previous" => return self.skip(-1),
                    "player/set_volume" => { self.volume = value; "player_volume_changed" }
                    "player/set_mute" => { self.mute = value; "player_volume_changed" }
                    "browse/play_input" => { self.station = None; self.airplay = None; self.input = value; "player_now_playing_changed" }
                    _ => return,
                };
                self.event(event);
            }
        }
    }
}

#[allow(dead_code)]
fn main() {
    let fake = serve(TcpListener::bind("127.0.0.1:12550").expect("port 12550 is in use"));
    fake.lock().unwrap().signed_out = std::env::args().any(|argument| argument == "signed-out");
    if std::env::args().any(|argument| argument == "airplay") {
        fake.lock().unwrap().airplay(Some(r#"{"type": "station", "station": "AirPlay", "song": "Song {}", "artist": "An Artist", "mid": "", "sid": 1024}"#));
    }
    println!("Fake speaker on 127.0.0.1:12550");
    let mut shown = 0;
    loop {
        thread::sleep(Duration::from_millis(100));
        let log = &fake.lock().unwrap().log;
        log[shown..].iter().for_each(|line| println!("{line}"));
        shown = log.len();
    }
}
