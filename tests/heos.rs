#[path = "../examples/fake_speaker.rs"]
mod fake_speaker;

use denon_widget::{
    heos::{Command, Input, Speaker, State, Station, Target, Update},
    settings::Settings,
};
use fake_speaker::Fake;
use std::{
    io::Write,
    net::{SocketAddr, TcpListener, TcpStream},
    sync::{Arc, Mutex, mpsc::{Receiver, channel}},
    time::{Duration, Instant},
};

struct Setup {
    speaker: Speaker,
    updates: Receiver<Update>,
    fake: Arc<Mutex<Fake>>,
    address: SocketAddr,
}

impl Setup {
    fn new(limit: u8) -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let address = listener.local_addr().unwrap();
        let fake = fake_speaker::serve(listener);
        let (sender, updates) = channel();
        let speaker = Speaker::start(Target::Fixed(address), limit, move |update| drop(sender.send(update)));
        let setup = Self { speaker, updates, fake, address };
        setup.until(|state| state.connected);
        setup
    }

    fn until(&self, done: impl Fn(&State) -> bool) -> State {
        loop {
            if let Update::State(state) = self.updates.recv_timeout(Duration::from_secs(5)).expect("state never came")
                && done(&state)
            {
                return state;
            }
        }
    }

    fn volumes(&self) -> Vec<u8> {
        let log = &self.fake.lock().unwrap().log;
        log.iter().filter(|line| line.contains("set_volume")).map(|line| line.rsplit('=').next().unwrap().parse().unwrap()).collect()
    }
}

#[test]
fn connecting_reads_the_state_and_changes_nothing() {
    let setup = Setup::new(40);
    setup.speaker.send(Command::Mute(true));
    let state = setup.until(|state| state.muted);
    assert_eq!((state.name.as_str(), state.volume, state.limit), ("Fake Room", 20, 40));
    assert_eq!(state.current_input.as_deref(), Some("inputs/analog_in_1"));
    assert_eq!(state.inputs.len(), 5);
    assert_eq!(state.inputs[2], Input { id: "inputs/optical_in_1".into(), name: "Optical 1".into() });
    let log = setup.fake.lock().unwrap().log.clone();
    let writes: Vec<_> = log.iter().filter(|line| line.contains("/set_") || line.contains("play_input") || line.starts_with("PW") && *line != "PW?").collect();
    assert_eq!(writes, ["heos://player/set_mute?pid=-5&state=on"]);
}

#[test]
fn never_sets_a_volume_above_the_limit() {
    let setup = Setup::new(40);
    for level in 0..=255 {
        setup.speaker.send(Command::Volume(level));
    }
    setup.until(|state| state.volume == 40);
    for _ in 0..5 {
        setup.speaker.send(Command::Step(1));
    }
    setup.speaker.send(Command::Limit(30));
    setup.speaker.send(Command::Volume(100));
    setup.until(|state| state.volume == 30);
    assert!(setup.volumes().iter().all(|level| *level <= 40), "{:?}", setup.volumes());
    assert_eq!(setup.volumes().last(), Some(&30));
    assert!(setup.volumes().len() < 60, "a drag must skip old values: {}", setup.volumes().len());
}

#[test]
fn the_limit_can_be_raised_up_to_100() {
    let setup = Setup::new(60);
    setup.speaker.send(Command::Volume(90));
    setup.until(|state| state.volume == 60);
    setup.speaker.send(Command::Limit(255));
    setup.speaker.send(Command::Volume(255));
    let state = setup.until(|state| state.volume == 100);
    assert_eq!(state.limit, 100);
    assert_eq!(setup.volumes(), [60, 100]);
}

#[test]
fn follows_changes_made_elsewhere() {
    let setup = Setup::new(40);
    let mut remote = TcpStream::connect(setup.address).unwrap();
    remote.write_all(b"heos://player/set_volume?pid=-5&level=55\r\n").unwrap();
    assert_eq!(setup.until(|state| state.volume != 20).volume, 55);
    remote.write_all(b"heos://browse/play_input?pid=-5&input=inputs/cd\r\n").unwrap();
    setup.until(|state| state.current_input.as_deref() == Some("inputs/cd"));
    setup.speaker.send(Command::Step(-1)); // from above the limit it goes straight to the limit
    assert_eq!(setup.until(|state| state.volume != 55).volume, 40);
}

#[test]
fn switches_only_to_known_inputs() {
    let setup = Setup::new(40);
    setup.speaker.send(Command::Input("inputs/cd&level=99".into()));
    setup.speaker.send(Command::Input("inputs/tuner".into()));
    setup.until(|state| state.current_input.as_deref() == Some("inputs/tuner"));
    let log = setup.fake.lock().unwrap().log.clone();
    assert_eq!(log.iter().filter(|line| line.contains("play_input")).count(), 1);
}

#[test]
fn waking_up_brings_the_volume_down_to_the_limit() {
    let setup = Setup::new(40);
    let mut remote = TcpStream::connect(setup.address).unwrap();
    remote.write_all(b"heos://player/set_volume?pid=-5&level=75\r\n").unwrap();
    setup.until(|state| state.volume == 75);
    setup.speaker.send(Command::Power(false));
    setup.until(|state| state.standby() && state.volume == 0);
    setup.speaker.send(Command::Power(true));
    setup.until(|state| state.power == Some(true));
    setup.until(|state| state.volume == 40);
    assert_eq!(setup.volumes(), [75, 40]);
}

#[test]
fn waking_up_leaves_a_volume_within_the_limit() {
    let setup = Setup::new(40);
    setup.speaker.send(Command::Power(false));
    setup.until(|state| state.standby() && state.volume == 0);
    setup.speaker.send(Command::Power(true));
    setup.until(|state| state.volume == 20 && !state.muted);
    assert!(setup.volumes().is_empty());
}

#[test]
fn standby_accepts_only_power_on() {
    let setup = Setup::new(40);
    setup.speaker.send(Command::Power(false));
    setup.until(State::standby);
    for command in [Command::Volume(30), Command::Step(1), Command::Mute(false), Command::Input("inputs/cd".into())] {
        setup.speaker.send(command);
    }
    setup.speaker.send(Command::Power(true));
    setup.until(|state| state.power == Some(true));
    let log = setup.fake.lock().unwrap().log.clone();
    assert!(!log.iter().any(|line| line.contains("/set_") || line.contains("play_input")), "{log:?}");
}

#[test]
fn follows_power_changes_made_elsewhere_without_touching_the_volume() {
    let setup = Setup::new(10);
    let mut remote = TcpStream::connect(setup.address).unwrap();
    remote.write_all(b"PWSTANDBY\r").unwrap();
    setup.until(State::standby);
    remote.write_all(b"PWON\r").unwrap();
    setup.until(|state| state.ready() && state.volume == 20);
    std::thread::sleep(Duration::from_millis(700));
    assert!(setup.volumes().is_empty());
}

fn plays_a_cd(refuses: bool) -> Vec<String> {
    let setup = Setup::new(40);
    setup.fake.lock().unwrap().refuses_cd = refuses;
    // Another input is not touched.
    setup.speaker.send(Command::Play(true));
    setup.speaker.send(Command::Skip { next: true });
    setup.speaker.send(Command::Input("inputs/cd".into()));
    setup.until(|state| state.on_cd() && !state.playing);
    setup.speaker.send(Command::Play(true));
    setup.until(|state| state.playing);
    for next in [true, true, false] {
        setup.speaker.send(Command::Skip { next });
    }
    setup.speaker.send(Command::Play(false));
    setup.until(|state| !state.playing);
    let fake = setup.fake.lock().unwrap();
    assert_eq!(fake.track, 1);
    assert!(setup_volumes(&fake).is_empty());
    fake.log.iter().filter(|line| line.contains("play_state?pid=-5&") || line.contains("play_next") || line.contains("play_prev") || line.starts_with("BD")).cloned().collect()
}

fn setup_volumes(fake: &Fake) -> Vec<&String> {
    fake.log.iter().filter(|line| line.contains("set_volume")).collect()
}

#[test]
fn controls_the_cd() {
    let sent = plays_a_cd(false);
    let heos = ["set_play_state?pid=-5&state=play", "play_next?pid=-5", "play_next?pid=-5", "play_previous?pid=-5", "set_play_state?pid=-5&state=pause"];
    assert_eq!(sent, heos.map(|command| format!("heos://player/{command}")));
}

#[test]
fn controls_the_cd_when_heos_refuses() {
    let sent = plays_a_cd(true);
    let denon: Vec<_> = sent.iter().filter(|line| line.starts_with("BD")).collect();
    assert_eq!(denon, ["BDPLAY", "BDSKIP +", "BDSKIP +", "BDSKIP -", "BDPAUSE"]);
}

#[test]
fn follows_play_and_pause_made_elsewhere() {
    let setup = Setup::new(40);
    let mut remote = TcpStream::connect(setup.address).unwrap();
    remote.write_all(b"heos://browse/play_input?pid=-5&input=inputs/cd\r\nheos://player/set_play_state?pid=-5&state=play\r\n").unwrap();
    setup.until(|state| state.on_cd() && state.playing);
    remote.write_all(b"heos://player/set_play_state?pid=-5&state=pause\r\n").unwrap();
    setup.until(|state| !state.playing);
}

#[test]
fn a_playing_disc_still_counts_as_the_cd_input() {
    let setup = Setup::new(40);
    setup.speaker.send(Command::Input("inputs/cd".into()));
    setup.speaker.send(Command::Play(true));
    setup.until(|state| state.playing);
    // Answered only after the input was read again.
    setup.speaker.send(Command::Mute(true));
    assert!(setup.until(|state| state.muted).on_cd());
    // Also when it already plays at the start.
    let (sender, updates) = channel();
    let _second = Speaker::start(Target::Fixed(setup.address), 40, move |update| drop(sender.send(update)));
    let state = loop {
        if let Update::State(state) = updates.recv_timeout(Duration::from_secs(5)).unwrap() && state.connected {
            break state;
        }
    };
    assert!(state.on_cd() && state.playing);
}

#[test]
fn follows_the_title_of_the_cd() {
    let setup = Setup::new(40);
    setup.speaker.send(Command::Input("inputs/cd".into()));
    setup.speaker.send(Command::Play(true));
    setup.until(|state| state.title.as_deref() == Some("Titel 1"));
    setup.speaker.send(Command::Skip { next: true });
    setup.until(|state| state.title.as_deref() == Some("Titel 2"));
    // The disc moves on by itself.
    setup.fake.lock().unwrap().skip(1);
    setup.until(|state| state.title.as_deref() == Some("Titel 3"));
    setup.speaker.send(Command::Input("inputs/tuner".into()));
    setup.speaker.send(Command::Mute(true));
    assert_eq!(setup.until(|state| state.muted).title, None);
}

fn names(stations: &[Station]) -> Vec<&str> {
    stations.iter().map(|station| station.name.as_str()).collect()
}

fn skips_through_the_stations(only_presets: bool) {
    let setup = Setup::new(40);
    setup.fake.lock().unwrap().only_presets = only_presets;
    let state = setup.until(|state| state.stations.is_some());
    assert_eq!(names(state.stations.as_deref().unwrap()), ["Radio One", "Rock & Pop FM", "Jazz Night"]);
    assert_eq!(state.now_playing(), None);
    let id = state.first_station(Some("s2")).unwrap().id.clone();
    setup.speaker.send(Command::Station(id));
    let state = setup.until(State::on_radio);
    assert_eq!((state.now_playing(), state.current_input.clone(), state.playing), (Some("Rock & Pop FM"), None, true));
    for (next, name) in [(true, "Jazz Night"), (true, "Radio One"), (false, "Jazz Night")] {
        setup.speaker.send(Command::Skip { next });
        setup.until(|state| state.now_playing() == Some(name));
    }
    setup.speaker.send(Command::Play(false));
    assert!(setup.until(|state| !state.playing).on_radio());
    setup.speaker.send(Command::Play(true));
    setup.until(|state| state.playing);
    setup.speaker.send(Command::Input("inputs/tuner".into()));
    setup.speaker.send(Command::Mute(true));
    assert_eq!(setup.until(|state| state.muted).station, None);
    assert!(setup.volumes().is_empty());
}

#[test]
fn skips_through_the_favorite_stations() {
    skips_through_the_stations(false);
}

#[test]
fn skips_through_the_favorite_stations_by_place() {
    skips_through_the_stations(true);
}

#[test]
fn finds_adds_and_removes_stations() {
    let setup = Setup::new(40);
    setup.speaker.send(Command::FindStations("news".into()));
    let found = setup.until(|state| !state.searching && !state.found.is_empty()).found;
    assert_eq!(names(&found), ["News 24"]);
    setup.speaker.send(Command::AddStation(found[0].clone()));
    setup.until(|state| state.stations.as_ref().is_some_and(|stations| stations.len() == 4));
    setup.speaker.send(Command::RemoveStation("s2".into()));
    let state = setup.until(|state| state.stations.as_ref().is_some_and(|stations| stations.len() == 3));
    assert_eq!(names(state.stations.as_deref().unwrap()), ["Radio One", "Jazz Night", "News 24"]);

    setup.speaker.send(Command::FindStations("k & p\r\nheos://player/set_volume?pid=-5".into()));
    assert!(setup.until(|state| state.notice.is_some()).found.is_empty());
    setup.speaker.send(Command::FindStations("k & p".into()));
    setup.until(|state| !state.searching && state.found.len() == 1);
    // Special characters survive being saved.
    setup.speaker.send(Command::AddStation(Station { id: "s2".into(), name: "Rock & Pop FM".into() }));
    setup.until(|state| state.stations.as_ref().is_some_and(|stations| names(stations).contains(&"Rock & Pop FM")));
    // What was typed cannot become a command of its own.
    assert!(!setup.fake.lock().unwrap().log.iter().any(|line| line.starts_with("heos://player/set_volume")));
}

#[test]
fn everything_else_works_without_a_heos_account() {
    let setup = Setup::new(40);
    setup.fake.lock().unwrap().signed_out = true;
    setup.speaker.send(Command::ReadStations);
    let state = setup.until(|state| state.notice.is_some());
    assert!(state.stations.is_none() && state.first_station(None).is_none());
    setup.speaker.send(Command::Station("s1".into()));
    setup.speaker.send(Command::AddStation(Station { id: "s1".into(), name: "Radio One".into() }));
    let notice = setup.until(|state| state.notice.is_some()).notice.unwrap();
    assert!(notice.contains("Sign in"), "{notice}");
    setup.speaker.send(Command::Volume(25));
    assert!(setup.until(|state| state.volume == 25).connected);
    setup.speaker.send(Command::Input("inputs/cd".into()));
    setup.until(State::on_cd);
    // Also for the iPhone.
    let run = |command: &str| denon_ios::run(&setup.address.to_string(), 40, command).unwrap();
    assert!(run("")["stations"].is_null());
    assert!(run("add:s1\tRadio One")["notice"].as_str().unwrap().contains("Sign in"));
    assert!(run("station:s1")["station"].is_null());
    assert_eq!(run("volume:30")["volume"], 30);
}

#[test]
fn a_speaker_without_internet_stays_connected() {
    let setup = Setup::new(40);
    setup.until(|state| state.stations.is_some());
    setup.fake.lock().unwrap().offline = true;
    setup.speaker.send(Command::FindStations("news".into()));
    setup.speaker.send(Command::Volume(25));
    setup.until(|state| state.searching);
    while let Ok(update) = setup.updates.recv_timeout(Duration::from_secs(8)) {
        let Update::State(state) = update else { continue };
        assert!(state.connected);
        if state.volume == 25 {
            assert!(state.notice.unwrap().contains("in time"));
            return;
        }
    }
    panic!("the volume was never set");
}

/// How AirPlay might show up, and what should be shown for it. HEOS does not document it.
const AIRPLAY: [(&str, &str, bool); 5] = [
    (r#"{"type": "station", "station": "AirPlay", "song": "Song {}", "artist": "Rock %26 Co", "mid": "", "sid": 1024}"#, "Song 1 – Rock & Co", true),
    (r#"{"type": "song", "song": "Song {}", "artist": "", "album": "Album", "mid": "airplay/1", "sid": 13}"#, "Song 1", true),
    (r#"{"type": "song", "song": "Song {}", "artist": "Artist"}"#, "Song 1 – Artist", false),
    (r#"{"type": "station", "station": "Air Play", "song": null}"#, "AirPlay", true),
    (r#"{"type": "station", "song": "AirPlay", "mid": "x{}"}"#, "AirPlay", true),
];

#[test]
fn airplay_shows_its_title_and_can_be_controlled() {
    for refuses in [false, true] {
        let setup = Setup::new(40);
        setup.fake.lock().unwrap().refuses_cd = refuses;
        for (media, title, airplay) in AIRPLAY {
            setup.fake.lock().unwrap().airplay(Some(media));
            let state = setup.until(|state| state.now_playing() == Some(title) && state.playing);
            assert_eq!((state.on_airplay(), state.on_radio(), state.on_cd(), state.current_input), (airplay, false, false, None));
            setup.fake.lock().unwrap().airplay(None);
            setup.until(|state| !state.on_stream());
        }
        setup.fake.lock().unwrap().airplay(Some(AIRPLAY[0].0));
        setup.until(|state| state.on_airplay() && state.playing);
        setup.speaker.send(Command::Play(false));
        setup.until(|state| state.on_airplay() && !state.playing);
        setup.speaker.send(Command::Play(true));
        setup.until(|state| state.playing);
        setup.speaker.send(Command::Skip { next: true });
        setup.until(|state| state.now_playing() == Some("Song 2 – Rock & Co"));
        setup.speaker.send(Command::Skip { next: false });
        setup.until(|state| state.now_playing() == Some("Song 1 – Rock & Co"));
        setup.speaker.send(Command::Input("inputs/cd".into()));
        assert_eq!(setup.until(State::on_cd).stream, None);
        assert!(setup.volumes().is_empty());
    }
}

#[test]
fn the_ios_interface_controls_airplay() {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let address = listener.local_addr().unwrap().to_string();
    let fake = fake_speaker::serve(listener);
    let run = |command: &str| denon_ios::run(&address, 40, command).unwrap();
    assert_eq!(run("")["airplay"], false);
    for refuses in [false, true] {
        fake.lock().unwrap().refuses_cd = refuses;
        fake.lock().unwrap().airplay(Some(AIRPLAY[0].0));
        let state = run("");
        assert_eq!((&state["title"], &state["airplay"], &state["playing"]), (&"Song 1 – Rock & Co".into(), &true.into(), &true.into()));
        assert!(state["station"].is_null() && state["input"].is_null());
        assert_eq!(run("cd:pause")["playing"], false);
        assert_eq!(run("cd:play")["playing"], true);
        assert_eq!(run("cd:next")["title"], "Song 2 – Rock & Co");
        assert_eq!(run("cd:previous")["title"], "Song 1 – Rock & Co");
    }
}

#[test]
fn the_ios_interface_plays_the_radio() {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let address = listener.local_addr().unwrap().to_string();
    let _fake = fake_speaker::serve(listener);
    let run = |command: &str| denon_ios::run(&address, 40, command).unwrap();
    let state = run("");
    assert_eq!((state["stations"].as_array().unwrap().len(), &state["stations"][1]["name"]), (3, &"Rock & Pop FM".into()));
    assert!(state["playing"].is_null());
    let state = run("station:s3");
    assert_eq!((&state["title"], &state["station"], &state["playing"], &state["input"]), (&"Jazz Night".into(), &"s3".into(), &true.into(), &serde_json::Value::Null));
    assert_eq!(run("cd:next")["title"], "Radio One");
    assert_eq!(run("cd:previous")["title"], "Jazz Night");
    assert_eq!(run("cd:pause")["playing"], false);
    assert_eq!(run("cd:play")["playing"], true);
    assert_eq!(run("")["station"], "s3");
    assert!(run("input:inputs/tuner")["station"].is_null());

    let found = run("find:news")["found"].clone();
    assert_eq!((&found[0]["id"], &found[0]["name"]), (&"s4".into(), &"News 24".into()));
    assert_eq!(run("add:s4\tNews 24")["stations"].as_array().unwrap().len(), 4);
    assert_eq!(run("remove:s4")["stations"].as_array().unwrap().len(), 3);
    assert_eq!(run("find:nothing like this")["notice"], "Nothing found");
}

#[test]
fn a_false_stop_between_tracks_is_ignored_but_a_real_one_counts() {
    let setup = Setup::new(40);
    setup.speaker.send(Command::Input("inputs/cd".into()));
    setup.speaker.send(Command::Play(true));
    setup.until(|state| state.playing);
    setup.speaker.send(Command::Skip { next: true });
    while let Ok(update) = setup.updates.recv_timeout(Duration::from_millis(4800)) {
        assert!(!matches!(update, Update::State(state) if !state.playing));
    }
    setup.fake.lock().unwrap().end();
    setup.until(|state| !state.playing);
}

/// What the iPhone widget does: one short connection per tap.
#[test]
fn the_ios_bridge_controls_the_speaker() {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let address = listener.local_addr().unwrap().to_string();
    let fake = fake_speaker::serve(listener);
    let run = |command: &str| denon_ios::run(&address, 40, command).unwrap();
    let state = run("");
    assert_eq!((&state["name"], &state["volume"], &state["power"]), (&"Fake Room".into(), &20.into(), &true.into()));
    assert_eq!(state["inputs"].as_array().unwrap().len(), 5);
    assert!(!fake.lock().unwrap().log.iter().any(|line| line.contains("/set_") || line.contains("PWON")));
    assert_eq!(run("volume:99")["volume"], 40);
    assert_eq!(run("mute:on")["muted"], true);
    assert_eq!(run("mute:off")["muted"], false);
    assert_eq!(run("input:inputs/cd")["input"], "inputs/cd");
    assert_eq!(run("power:off")["power"], false);
    assert_eq!(run("volume:10")["power"], false);

    fake.lock().unwrap().set_volume(75);
    let state = run("power:on");
    assert_eq!((&state["power"], &state["volume"], &state["muted"]), (&true.into(), &40.into(), &false.into()));
    assert!(denon_ios::run(&address, 40, "volume:loud").is_err());
    assert!(denon_ios::run("nonsense", 40, "").is_err());
}

#[test]
fn the_ios_interface_controls_the_cd() {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let address = listener.local_addr().unwrap().to_string();
    let fake = fake_speaker::serve(listener);
    let run = |command: &str| denon_ios::run(&address, 40, command).unwrap();
    assert!(run("")["playing"].is_null());
    run("cd:next");
    assert_eq!(fake.lock().unwrap().track, 0, "only works on the CD");

    // The disc is still loading, but will play.
    let state = run("input:inputs/cd");
    assert_eq!((&state["input"], &state["playing"]), (&"inputs/cd".into(), &true.into()));
    assert_eq!(run("cd:play")["playing"], true);
    assert_eq!(run("")["input"], "inputs/cd");
    assert_eq!(run("cd:pause")["playing"], false);
    assert_eq!(run("")["playing"], false);
    run("cd:play");
    fake.lock().unwrap().claims_stop = Some(Instant::now() + Duration::from_millis(800));
    let state = run("cd:next");
    assert_eq!((&state["playing"], &state["title"]), (&true.into(), &"Titel 2".into()));
    assert_eq!(fake.lock().unwrap().track, 1);
    assert_eq!(run("cd:previous")["title"], "Titel 1");
    assert_eq!(fake.lock().unwrap().track, 0);
    fake.lock().unwrap().claims_stop = Some(Instant::now() + Duration::from_secs(60));
    assert_eq!(run("")["playing"], false, "a disc that stays stopped is stopped");
    assert!(run("input:inputs/tuner")["title"].is_null());
    assert!(run("")["playing"].is_null());
    assert!(denon_ios::run(&address, 40, "cd:eject").is_err());
}

#[test]
fn settings_survive_a_round_trip_and_garbage() {
    let settings = Settings { limit: 30, floating: true, on_top: false, speaker: "10.0.0.2:1255".parse().ok(), station: Some("s1".into()), position: Some((5.0, 6.0)) };
    assert_eq!(Settings::parse(&settings.to_json()), settings);
    assert_eq!(Settings::parse("nonsense"), Settings::default());
    assert_eq!(Settings::parse(r#"{"limit": 100}"#).limit, 100);
    assert_eq!(Settings::parse(r#"{"limit": 300}"#).limit, 60);
    assert_eq!(Settings::parse(r#"{"limit": 35}"#).limit, 35);
}
