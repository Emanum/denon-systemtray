//! HEOS CLI client (TCP port 1255). One worker thread owns the connection.
//! HEOS has no power command, so that goes through Denon's own protocol (TCP port 23).
use crate::discovery;
use serde_json::Value;
use std::{
    collections::VecDeque,
    io::{BufRead, BufReader, ErrorKind, Read, Write},
    net::{SocketAddr, TcpStream},
    sync::mpsc::{Receiver, RecvTimeoutError, Sender, channel},
    thread,
    time::{Duration, Instant},
};

pub const PORT: u16 = 1255;
const POWER_PORT: u16 = 23;
/// The top of the HEOS volume range.
pub const MAX_VOLUME: u8 = 100;
const CD: &str = "inputs/cd";
/// HEOS numbers of its sources and options.
const TUNEIN: u16 = 3;
const FAVORITES: u16 = 1028;
const ADD_FAVORITE: u8 = 19;
const REMOVE_FAVORITE: u8 = 20;
/// The speaker asks the internet for these, which must not hold up the rest for long.
const ONLINE_TIMEOUT: Duration = Duration::from_secs(5);
const REPLY_TIMEOUT: Duration = Duration::from_secs(6);
const HEARTBEAT: Duration = Duration::from_secs(20);
const RETRY: Duration = Duration::from_secs(3);
/// How long the volume is watched after power on: a speaker that is still starting reports 0.
const WAKING: Duration = Duration::from_secs(15);
const WAKING_POLL: Duration = Duration::from_millis(300);
/// How long a CD may claim to have stopped, as it does on play and between tracks, before that is believed.
const SETTLING: Duration = Duration::from_secs(4);
const SETTLING_POLL: Duration = Duration::from_secs(1);

#[derive(Clone, Debug, PartialEq)]
pub struct Input {
    /// HEOS media id, e.g. "inputs/optical_in_1"
    pub id: String,
    pub name: String,
}

/// An internet radio station.
#[derive(Clone, Debug, PartialEq)]
pub struct Station {
    /// HEOS media id, exactly as the speaker sent it.
    pub id: String,
    pub name: String,
}

/// What another device plays on the speaker.
#[derive(Clone, Debug, PartialEq)]
pub struct Stream {
    /// "Song – Artist", as far as known.
    pub title: String,
    pub airplay: bool,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct State {
    pub connected: bool,
    /// None if the speaker has no power control.
    pub power: Option<bool>,
    pub name: String,
    /// What the speaker reports, 0-100.
    pub volume: u8,
    pub muted: bool,
    pub inputs: Vec<Input>,
    /// None while streaming.
    pub current_input: Option<String>,
    /// Only kept up to date for the CD, the radio and streams.
    pub playing: bool,
    /// What the CD plays, as the speaker calls it, e.g. "Titel 1".
    pub title: Option<String>,
    /// The internet radio station that is on.
    pub station: Option<Station>,
    /// What comes from another device, as with AirPlay.
    pub stream: Option<Stream>,
    /// The HEOS favorites. None if unknown, as without a HEOS account.
    pub stations: Option<Vec<Station>>,
    /// What the last search found.
    pub found: Vec<Station>,
    pub searching: bool,
    /// Why the last search or change of the stations did not work.
    pub notice: Option<String>,
    /// The widget never sets a volume above this.
    pub limit: u8,
}

impl State {
    pub fn standby(&self) -> bool {
        self.power == Some(false)
    }

    /// The CD can be controlled.
    pub fn on_cd(&self) -> bool {
        self.ready() && self.current_input.as_deref() == Some(CD)
    }

    pub fn on_radio(&self) -> bool {
        self.ready() && self.station.is_some()
    }

    pub fn on_stream(&self) -> bool {
        self.ready() && self.stream.is_some()
    }

    pub fn on_airplay(&self) -> bool {
        self.ready() && self.stream.as_ref().is_some_and(|stream| stream.airplay)
    }

    /// What can be played, paused and skipped, if anything: the name of the station, or the title of the CD or stream.
    pub fn now_playing(&self) -> Option<&str> {
        match &self.station {
            _ if self.on_cd() => Some(self.title.as_deref().unwrap_or("CD")),
            Some(station) if self.ready() => Some(&station.name),
            _ if self.ready() => self.stream.as_ref().map(|stream| stream.title.as_str()),
            _ => None,
        }
    }

    /// The station the radio starts with: the last one if it is still a favorite, else the first.
    pub fn first_station(&self, last: Option<&str>) -> Option<&Station> {
        let stations = self.stations.as_deref()?;
        stations.iter().find(|station| Some(station.id.as_str()) == last).or(stations.first())
    }

    /// Volume, mute and input can be changed.
    pub fn ready(&self) -> bool {
        self.connected && !self.standby()
    }
}

#[derive(Clone, Debug, PartialEq)]
pub enum Command {
    /// On, or standby.
    Power(bool),
    Volume(u8),
    /// Relative to what the speaker last reported.
    Step(i8),
    Mute(bool),
    Input(String),
    /// Play or pause the CD, the radio or a stream.
    Play(bool),
    /// The next or the previous track of the CD or stream, or favorite station.
    Skip { next: bool },
    /// Plays one of the favorites.
    Station(String),
    /// Reads the favorites again.
    ReadStations,
    FindStations(String),
    AddStation(Station),
    /// By its id.
    RemoveStation(String),
    Limit(u8),
}

#[derive(Clone, Debug, PartialEq)]
pub enum Update {
    State(State),
    /// The address worked; worth remembering.
    Connected(SocketAddr),
}

pub enum Target {
    /// Only ever use this address (tests).
    Fixed(SocketAddr),
    /// Try the last known address, then search the network.
    Search(Option<SocketAddr>),
}

enum Message {
    Command(Command),
    Line(u64, String),
    Closed(u64),
}

#[derive(Clone)]
pub struct Speaker(Sender<Message>);

impl Speaker {
    /// Starts the worker, which runs (and reconnects) for the life of the process.
    pub fn start(target: Target, limit: u8, on_update: impl Fn(Update) + Send + 'static) -> Self {
        let (sender, inbox) = channel();
        let worker = Worker::new(inbox, sender.clone(), limit, Box::new(on_update));
        thread::spawn(move || worker.run(target));
        Self(sender)
    }

    pub fn send(&self, command: Command) {
        let _ = self.0.send(Message::Command(command));
    }
}

/// For the iOS widget, which runs only for moments: connects, runs the command, and returns
/// the state after it. A command the speaker refuses is not an error.
pub fn once(address: SocketAddr, limit: u8, command: Option<Command>) -> std::result::Result<State, String> {
    let (lines, inbox) = channel();
    let mut worker = Worker::new(inbox, lines, limit, Box::new(|_| {}));
    let result = worker.open(address).and_then(|()| {
        let Some(command) = command else {
            worker.refresh_stations()?;
            return worker.settle();
        };
        // Takes time, so only when needed.
        if matches!(command, Command::Station(_)) || worker.state.on_radio() && matches!(command, Command::Skip { .. }) {
            worker.refresh_stations()?;
        }
        let selects_cd = command == Command::Input(CD.into());
        let lists = matches!(command, Command::ReadStations | Command::FindStations(_) | Command::AddStation(_) | Command::RemoveStation(_));
        let skips = matches!(command, Command::Skip { .. });
        let sets_playing = selects_cd || matches!(command, Command::Play(_) | Command::Station(_)) || skips && worker.state.on_radio();
        let result = worker.execute(command);
        if skips && (worker.state.on_cd() || worker.state.on_stream()) && result.is_ok() {
            worker.await_title()?;
        }
        if selects_cd && result.is_ok() {
            worker.state.playing = true; // the disc starts by itself, but takes several seconds
        }
        lenient(result)?;
        worker.wake_up()?;
        if sets_playing || lists { Ok(()) } else { worker.settle() }
    });
    let state = worker.state.clone();
    worker.disconnect();
    match result {
        Ok(()) => Ok(state),
        Err(Failure::Disconnected(why) | Failure::Rejected(why)) => Err(why),
    }
}

type Result<T> = std::result::Result<T, Failure>;

enum Failure {
    /// The speaker said no; the connection is fine.
    Rejected(String),
    Disconnected(String),
}

/// What the speaker says is on.
struct Media {
    input: Option<String>,
    /// Only of the CD.
    title: Option<String>,
    station: Option<Station>,
    stream: Option<Stream>,
}

struct Waking {
    until: Instant,
    /// Turned on by this widget, so the limit applies to the volume it wakes up with.
    ours: bool,
}

struct Worker {
    inbox: Receiver<Message>,
    lines: Sender<Message>,
    waiting: VecDeque<Command>,
    stream: Option<TcpStream>,
    connection: u64,
    pid: i64,
    input_stale: bool,
    power_address: Option<SocketAddr>,
    power_stale: bool,
    power_checked: Instant,
    waking: Option<Waking>,
    settling: Option<Instant>,
    state: State,
    on_update: Box<dyn Fn(Update) + Send>,
}

impl Worker {
    fn new(inbox: Receiver<Message>, lines: Sender<Message>, limit: u8, on_update: Box<dyn Fn(Update) + Send>) -> Self {
        Self {
            inbox,
            lines,
            waiting: VecDeque::new(),
            stream: None,
            connection: 0,
            pid: 0,
            input_stale: false,
            power_address: None,
            power_stale: false,
            power_checked: Instant::now(),
            waking: None,
            settling: None,
            state: State { limit: limit.min(MAX_VOLUME), ..State::default() },
            on_update,
        }
    }

    fn run(mut self, target: Target) {
        self.publish();
        let (mut known, search) = match target {
            Target::Fixed(address) => (Some(address), false),
            Target::Search(address) => (address, true),
        };
        loop {
            let address = known.or_else(|| {
                search.then(discovery::discover).flatten().map(|ip| SocketAddr::new(ip, PORT))
            });
            if let Some(address) = address
                && let Err(Failure::Disconnected(why) | Failure::Rejected(why)) = self.session(address)
            {
                eprintln!("{address}: {why}");
            }
            if search {
                known = None;
            }
            self.disconnect();
            thread::sleep(RETRY);
        }
    }

    fn disconnect(&mut self) {
        if let Some(stream) = self.stream.take() {
            let _ = stream.shutdown(std::net::Shutdown::Both);
        }
        self.change(|state| state.connected = false);
    }

    /// Connects and reads the whole state.
    fn open(&mut self, address: SocketAddr) -> Result<()> {
        let stream = TcpStream::connect_timeout(&address, Duration::from_secs(4)).map_err(gone)?;
        self.connection += 1;
        let connection = self.connection;
        let reader = stream.try_clone().map_err(gone)?;
        let lines = self.lines.clone();
        thread::spawn(move || {
            for line in BufReader::new(reader).lines().map_while(|line| line.ok()) {
                if lines.send(Message::Line(connection, line)).is_err() {
                    return;
                }
            }
            let _ = lines.send(Message::Closed(connection));
        });
        self.stream = Some(stream);
        // The simulated speaker answers both protocols on one port.
        let power_port = if address.port() == PORT { POWER_PORT } else { address.port() };
        self.power_address = Some(SocketAddr::new(address.ip(), power_port));

        let reply = self.request("player/get_players", "")?;
        let players = reply["payload"].as_array().cloned().unwrap_or_default();
        let ip = address.ip().to_string();
        let player = players
            .iter()
            .find(|player| player["ip"] == ip.as_str())
            .or(players.first())
            .ok_or_else(|| Failure::Disconnected("no HEOS player found".into()))?;
        self.pid = player["pid"].as_i64().unwrap_or_default();
        let name = player["name"].as_str().unwrap_or("Denon").to_owned();

        // Subscribe before reading, so a change in between is not missed.
        self.request("system/register_for_change_events", "enable=on")?;
        let inputs = self.read_inputs(&name)?;
        self.refresh_power();
        self.refresh_volume()?;
        self.refresh_input()?;

        // Clicks from before the connection was up must not fire late.
        self.collect_waiting()?;
        self.waiting.clear();
        self.change(|state| {
            state.connected = true;
            state.name = name;
            state.inputs = inputs;
        });
        Ok(())
    }

    fn session(&mut self, address: SocketAddr) -> Result<()> {
        self.open(address)?;
        (self.on_update)(Update::Connected(address));
        self.refresh_stations()?;
        loop {
            match self.next_command()? {
                Some(command) => {
                    let result = self.execute(command);
                    lenient(result)?;
                }
                None => drop(self.request("system/heart_beat", "")?),
            }
        }
    }

    /// Waits for the next command. None means it is time for a heartbeat.
    fn next_command(&mut self) -> Result<Option<Command>> {
        self.collect_waiting()?;
        loop {
            if std::mem::take(&mut self.input_stale) {
                let result = self.refresh_input();
                lenient(result)?;
            }
            if std::mem::take(&mut self.power_stale) || self.power_checked.elapsed() >= HEARTBEAT {
                self.refresh_power();
            }
            self.watch_waking()?;
            if let Some(until) = self.settling {
                self.settling = Some(until).filter(|until| Instant::now() < *until);
                let result = self.refresh_playing().and_then(|()| if self.state.on_cd() || self.state.on_stream() { self.refresh_title() } else { Ok(()) });
                lenient(result)?;
            }
            if let Some(command) = self.waiting.pop_front() {
                return Ok(Some(command));
            }
            if self.input_stale || self.power_stale {
                continue; // something changed while the above was being read
            }
            let wait = match (&self.waking, self.settling) {
                (Some(_), _) => WAKING_POLL,
                (None, Some(_)) => SETTLING_POLL,
                (None, None) => HEARTBEAT,
            };
            match self.inbox.recv_timeout(wait) {
                Ok(message) => drop(self.handle(message)?),
                Err(RecvTimeoutError::Timeout) if self.waking.is_some() || self.settling.is_some() => {}
                Err(RecvTimeoutError::Timeout) => return Ok(None),
                Err(error) => return Err(gone(error)),
            }
        }
    }

    /// Takes in everything already queued, so a drag can skip to its newest value.
    fn collect_waiting(&mut self) -> Result<()> {
        while let Ok(message) = self.inbox.try_recv() {
            self.handle(message)?;
        }
        Ok(())
    }

    fn queue(&mut self, command: Command) {
        match command {
            // Applied at once, so a lower limit also covers commands that still wait.
            Command::Limit(limit) => self.change(|state| state.limit = limit.min(MAX_VOLUME)),
            Command::Volume(_) => {
                self.waiting.retain(|waiting| !matches!(waiting, Command::Volume(_)));
                self.waiting.push_back(command);
            }
            _ => self.waiting.push_back(command),
        }
    }

    fn execute(&mut self, command: Command) -> Result<()> {
        let pid = self.pid;
        if self.state.standby() && !matches!(command, Command::Power(_)) {
            return Err(Failure::Rejected(format!("{command:?}: the speaker is in standby")));
        }
        match command {
            Command::Power(on) => self.set_power(on),
            Command::Volume(level) => self.set_volume(level.into()),
            Command::Step(step) => self.set_volume(i16::from(self.state.volume) + i16::from(step)),
            Command::Mute(muted) => {
                let value = if muted { "on" } else { "off" };
                self.request("player/set_mute", &format!("pid={pid}&state={value}"))?;
                self.change(|state| state.muted = muted);
                Ok(())
            }
            Command::Input(id) => {
                if !self.state.inputs.iter().any(|input| input.id == id) {
                    return Err(Failure::Rejected(format!("unknown input {id}")));
                }
                self.request("browse/play_input", &format!("pid={pid}&input={id}"))?;
                self.change(|state| {
                    state.current_input = Some(id);
                    state.title = None;
                    state.station = None;
                    state.stream = None;
                });
                Ok(())
            }
            Command::Station(id) => {
                let stations = self.state.stations.as_deref().unwrap_or_default();
                let station = stations.iter().find(|station| station.id == id).cloned();
                self.play_station(station.ok_or_else(|| Failure::Rejected(format!("unknown station {id}")))?)
            }
            Command::ReadStations => {
                self.change(|state| state.notice = None);
                self.refresh_stations()
            }
            Command::FindStations(text) => self.find_stations(&text),
            Command::AddStation(Station { id, name }) => {
                self.change_stations(&format!("sid={TUNEIN}&option={ADD_FAVORITE}&mid={id}&name={}", encode(&name)))
            }
            Command::RemoveStation(id) => self.change_stations(&format!("option={REMOVE_FAVORITE}&mid={id}")),
            Command::Skip { next } if self.state.on_radio() => {
                let stations = self.state.stations.as_deref().unwrap_or_default();
                let count = stations.len();
                let now = stations.iter().position(|station| Some(station) == self.state.station.as_ref());
                let station = match (now, next) {
                    _ if count == 0 => return Err(Failure::Rejected("there are no favorite stations".into())),
                    (Some(now), true) => (now + 1) % count,
                    (Some(now), false) => (now + count - 1) % count,
                    (None, true) => 0,
                    (None, false) => count - 1,
                };
                self.play_station(stations[station].clone())
            }
            Command::Play(play) if self.state.on_radio() => {
                // A live stream can only be stopped.
                let value = if play { "play" } else { "stop" };
                self.request("player/set_play_state", &format!("pid={pid}&state={value}"))?;
                self.change(|state| state.playing = play);
                Ok(())
            }
            Command::Play(play) if self.state.on_stream() => {
                let (value, denon) = if play { ("play", "NS9A") } else { ("pause", "NS9B") };
                if self.control_stream("player/set_play_state", &format!("pid={pid}&state={value}"), denon)? {
                    self.change(|state| state.playing = play);
                }
                Ok(())
            }
            Command::Skip { next } if self.state.on_stream() => {
                let (command, denon) = if next { ("player/play_next", "NS9D") } else { ("player/play_previous", "NS9E") };
                self.control_stream(command, &format!("pid={pid}"), denon).map(drop)
            }
            Command::Play(_) | Command::Skip { .. } if self.state.current_input.as_deref() != Some(CD) => {
                Err(Failure::Rejected(format!("{command:?}: nothing is on that can be controlled")))
            }
            Command::Play(play) => {
                let (value, denon) = if play { ("play", "BDPLAY") } else { ("pause", "BDPAUSE") };
                self.control_cd("player/set_play_state", &format!("pid={pid}&state={value}"), denon)?;
                self.change(|state| state.playing = play);
                Ok(())
            }
            Command::Skip { next: true } => self.control_cd("player/play_next", &format!("pid={pid}"), "BDSKIP +"),
            Command::Skip { next: false } => self.control_cd("player/play_previous", &format!("pid={pid}"), "BDSKIP -"),
            Command::Limit(_) => Ok(()),
        }
    }

    fn play_station(&mut self, station: Station) -> Result<()> {
        let pid = self.pid;
        let query = format!("pid={pid}&sid={FAVORITES}&mid={}&name={}", station.id, encode(&station.name));
        if let Err(Failure::Rejected(why)) = self.online("browse/play_stream", &query) {
            // By its place in the list instead, which has to be up to date for that.
            eprintln!("rejected: {why}");
            self.refresh_stations()?;
            let stations = self.state.stations.as_deref().unwrap_or_default();
            let Some(place) = stations.iter().position(|other| other.id == station.id) else { return Err(Failure::Rejected(why)) };
            self.online("browse/play_preset", &format!("pid={pid}&preset={}", place + 1))?;
        }
        self.change(|state| {
            state.current_input = None;
            state.title = None;
            state.station = Some(station);
            state.stream = None;
            state.playing = true;
        });
        Ok(())
    }

    /// Never an error for the caller unless the connection is gone: without a HEOS account there are just no favorites.
    fn refresh_stations(&mut self) -> Result<()> {
        let stations = match self.online("browse/browse", &format!("sid={FAVORITES}")) {
            Ok(reply) => Some(stations(&reply)),
            Err(Failure::Rejected(why)) => {
                eprintln!("no favorites: {why}");
                self.change(|state| state.notice = Some(explain(&why)));
                None
            }
            Err(gone) => return Err(gone),
        };
        self.change(|state| state.stations = stations);
        // The one that is on may have been read before the favorites were known.
        if self.state.station.is_some() {
            let result = self.refresh_input();
            lenient(result)?;
        }
        Ok(())
    }

    fn find_stations(&mut self, text: &str) -> Result<()> {
        let text: String = text.chars().filter(|letter| !letter.is_control()).take(100).collect();
        self.change(|state| {
            state.searching = true;
            state.notice = None;
            state.found.clear();
        });
        let result = self.search(text.trim());
        self.change(|state| {
            state.searching = false;
            match &result {
                Ok(found) if found.is_empty() => state.notice = Some("Nothing found".into()),
                Ok(found) => state.found = found.clone(),
                Err(Failure::Rejected(why) | Failure::Disconnected(why)) => state.notice = Some(explain(why)),
            }
        });
        result.map(drop)
    }

    fn search(&mut self, text: &str) -> Result<Vec<Station>> {
        let criteria = self.online("browse/get_search_criteria", &format!("sid={TUNEIN}"))?;
        let criteria = criteria["payload"].as_array().cloned().unwrap_or_default();
        let station = criteria.iter().find(|one| one["name"].as_str().is_some_and(|name| name.eq_ignore_ascii_case("station")));
        // The specification calls it "scid" and sends text, but numbers would do too.
        let id = station.map(|one| one["scid"].to_string().replace('"', "")).unwrap_or_else(|| "3".into());
        let reply = self.online("browse/search", &format!("sid={TUNEIN}&search={}&scid={id}", encode(text)))?;
        Ok(stations(&reply))
    }

    fn change_stations(&mut self, query: &str) -> Result<()> {
        let result = self.online("browse/set_service_option", query);
        self.change(|state| {
            state.notice = match &result {
                Ok(_) => None,
                Err(Failure::Rejected(why) | Failure::Disconnected(why)) => Some(explain(why)),
            }
        });
        result?;
        self.refresh_stations()
    }

    /// HEOS is made for streaming and may refuse to control a CD. Denon's own protocol has commands for that.
    fn control_cd(&mut self, command: &str, query: &str, denon: &str) -> Result<()> {
        let why = match self.request(command, query) {
            Ok(_) => return Ok(()),
            Err(Failure::Rejected(why)) => why,
            Err(gone) => return Err(gone),
        };
        match self.ask_denon(denon) {
            Some(answer) => {
                eprintln!("{why}; {denon}: {answer}");
                Ok(())
            }
            None => Err(Failure::Rejected(format!("{why}; {denon}: no answer"))),
        }
    }

    /// The same for what another device plays. Returns false if only Denon's protocol took the command:
    /// it need not answer these, so whether it worked shows in what the speaker reports next.
    fn control_stream(&mut self, command: &str, query: &str, denon: &str) -> Result<bool> {
        match self.request(command, query) {
            Ok(_) => return Ok(true),
            Err(Failure::Rejected(why)) => eprintln!("{why}; trying {denon}"),
            Err(gone) => return Err(gone),
        }
        self.ask_denon(denon);
        self.refresh_input()?;
        Ok(false)
    }

    /// Sends one command of Denon's own protocol and returns the line that answers it.
    fn ask_denon(&self, command: &str) -> Option<String> {
        let mut stream = TcpStream::connect_timeout(&self.power_address?, Duration::from_secs(1)).ok()?;
        stream.set_read_timeout(Some(Duration::from_secs(1))).ok()?;
        stream.write_all(format!("{command}\r").as_bytes()).ok()?;
        let name = command.split(' ').next()?;
        let lines = BufReader::new(stream).split(b'\r').map_while(std::result::Result::ok).take(20);
        lines.map(|line| String::from_utf8_lossy(&line).trim().to_owned()).find(|line| line.starts_with(name))
    }

    fn set_power(&mut self, on: bool) -> Result<()> {
        // Set first: the speaker may wake up even if its answer gets lost.
        self.waking = on.then(|| Waking { until: Instant::now() + WAKING, ours: true });
        let answer = self.ask_power(if on { "PWON" } else { "PWSTANDBY" }, Some(on));
        if answer.is_some() {
            self.change(|state| state.power = answer);
        }
        self.input_stale = true;
        if answer == Some(on) { Ok(()) } else { Err(Failure::Rejected(format!("power {on}: no confirmation"))) }
    }

    /// After power on: follows the volume until it is real, and brings it down to the limit.
    fn watch_waking(&mut self) -> Result<()> {
        let Some(Waking { until, ours }) = self.waking else { return Ok(()) };
        if Instant::now() >= until {
            self.waking = None;
            self.input_stale = true;
            return Ok(());
        }
        let result = self.refresh_volume();
        lenient(result)?;
        if ours && self.state.volume > self.state.limit {
            let result = self.set_volume(self.state.limit.into());
            lenient(result)?;
        }
        Ok(())
    }

    /// Waits until a speaker that was just turned on reports its real volume, and applies the limit.
    fn wake_up(&mut self) -> Result<()> {
        if self.waking.is_none() {
            return Ok(());
        }
        let deadline = Instant::now() + Duration::from_secs(10);
        while Instant::now() < deadline {
            self.watch_waking()?;
            if self.state.volume > 0 && !self.state.muted {
                break;
            }
            thread::sleep(WAKING_POLL);
            self.collect_waiting()?;
        }
        let result = self.refresh_input();
        lenient(result)
    }

    fn refresh_power(&mut self) {
        self.power_checked = Instant::now();
        // No answer keeps the last state: another remote may be using the port.
        let Some(on) = self.ask_power("PW?", None) else { return };
        if on && self.state.standby() && self.waking.is_none() {
            self.waking = Some(Waking { until: Instant::now() + WAKING, ours: false });
        }
        self.change(|state| state.power = Some(on));
    }

    /// Sends one power command and returns the state the speaker answers with.
    /// The connection is closed again, since some models accept only one.
    fn ask_power(&self, command: &str, wanted: Option<bool>) -> Option<bool> {
        let mut stream = TcpStream::connect_timeout(&self.power_address?, Duration::from_secs(1)).ok()?;
        stream.set_read_timeout(Some(Duration::from_millis(500))).ok()?;
        stream.write_all(format!("{command}\r").as_bytes()).ok()?;
        let deadline = Instant::now() + Duration::from_secs(if wanted.is_some() { 3 } else { 1 });
        let (mut text, mut buffer) = (Vec::new(), [0; 512]);
        let mut state = None;
        while Instant::now() < deadline {
            match stream.read(&mut buffer) {
                Ok(0) => break,
                Ok(count) => text.extend_from_slice(&buffer[..count]),
                Err(error) if matches!(error.kind(), ErrorKind::WouldBlock | ErrorKind::TimedOut) => continue,
                Err(_) => break,
            }
            state = power_state(&text).or(state);
            if state.is_some() && (wanted.is_none() || state == wanted) {
                break;
            }
        }
        state
    }

    /// The only place that changes the volume, so the limit cannot be bypassed.
    fn set_volume(&mut self, level: i16) -> Result<()> {
        let level = level.clamp(0, self.state.limit.into()) as u8;
        self.request("player/set_volume", &format!("pid={}&level={level}", self.pid))?;
        self.change(|state| state.volume = level);
        Ok(())
    }

    fn read_inputs(&mut self, player: &str) -> Result<Vec<Input>> {
        // Browsing with the player id as source id lists the inputs of that player.
        let reply = self.request("browse/browse", &format!("sid={}", self.pid))?;
        let items = reply["payload"].as_array().cloned().unwrap_or_default();
        Ok(items
            .iter()
            .filter_map(|item| {
                let id = item["mid"].as_str()?;
                let name = item["name"].as_str()?;
                id.starts_with("inputs/").then(|| Input {
                    id: id.to_owned(),
                    name: name.replace(&format!("{player} - "), "").replace(" In", ""),
                })
            })
            .collect())
    }

    fn refresh_volume(&mut self) -> Result<()> {
        let pid = format!("pid={}", self.pid);
        let volume = self.request("player/get_volume", &pid)?;
        let mute = self.request("player/get_mute", &pid)?;
        self.change(|state| {
            state.volume = number(&volume, "level").unwrap_or(state.volume);
            state.muted = field(&mute, "state") == Some("on");
        });
        Ok(())
    }

    fn refresh_input(&mut self) -> Result<()> {
        let Media { input, title, station, stream } = self.read_media()?;
        let controlled = input.as_deref() == Some(CD) || station.is_some() || stream.is_some();
        self.change(|state| {
            state.current_input = input;
            state.title = title;
            state.station = station;
            state.stream = stream;
        });
        if controlled { self.refresh_playing() } else { Ok(()) }
    }

    /// Leaves the input alone: just after a switch the speaker still reports the old one.
    fn refresh_title(&mut self) -> Result<()> {
        let Media { input, title, stream, .. } = self.read_media()?;
        if stream.is_some() && self.state.on_stream() {
            self.change(|state| state.stream = stream);
        } else if input.as_deref() == Some(CD) && self.state.on_cd() {
            self.change(|state| state.title = title);
        }
        Ok(())
    }

    /// After a skip: the speaker needs a moment to name the new track.
    /// Going back to the start of the same track changes nothing, so the wait is short.
    fn await_title(&mut self) -> Result<()> {
        let now = |state: &State| state.now_playing().map(str::to_owned);
        let (before, deadline) = (now(&self.state), Instant::now() + Duration::from_millis(1500));
        while now(&self.state) == before && Instant::now() < deadline {
            thread::sleep(WAKING_POLL);
            let result = self.refresh_title();
            lenient(result)?;
        }
        Ok(())
    }

    fn read_media(&mut self) -> Result<Media> {
        let reply = self.request("player/get_now_playing_media", &format!("pid={}", self.pid))?;
        let media = &reply["payload"];
        let mid = media["mid"].as_str().unwrap_or_default();
        // While a disc plays, the speaker reports "cd/cdda" instead of the input.
        let id = if mid.starts_with("cd/") { Some(CD) } else { Some(mid).filter(|id| id.starts_with("inputs/")) };
        // Without a track it may send the name of the input, like "Living Room - CD".
        let title = media["song"].as_str().map(str::trim).filter(|title| id == Some(CD) && !title.is_empty() && !title.ends_with(" - CD"));
        let stream = if id.is_none() { stream(media) } else { None };
        // Inputs and the CD call themselves stations too.
        let station = (id.is_none() && stream.is_none() && media["type"] == "station").then(|| {
            let name = decode(media["station"].as_str().unwrap_or_default());
            let album = media["album_id"].as_str().unwrap_or_default();
            let favorites = self.state.stations.as_deref().unwrap_or_default();
            // A favorite can play under another id than the one in the list.
            let known = favorites.iter().find(|one| one.id == mid || one.id == album).or_else(|| favorites.iter().find(|one| one.name == name));
            known.cloned().unwrap_or_else(|| Station { id: mid.to_owned(), name: if name.is_empty() { "Radio".into() } else { name } })
        });
        Ok(Media { input: id.map(str::to_owned), title: title.map(str::to_owned), station, stream })
    }

    fn refresh_playing(&mut self) -> Result<()> {
        let reply = self.request("player/get_play_state", &format!("pid={}", self.pid))?;
        self.set_playing(field(&reply, "state"), self.settling.is_none());
        Ok(())
    }

    /// Waits while the CD claims to have stopped, until it says otherwise or that can be believed.
    fn settle(&mut self) -> Result<()> {
        let deadline = Instant::now() + SETTLING;
        while self.state.on_cd() {
            let reply = self.request("player/get_play_state", &format!("pid={}", self.pid))?;
            let reported = field(&reply, "state");
            let settled = Instant::now() >= deadline;
            self.set_playing(reported, settled);
            if settled || matches!(reported, Some("play" | "pause")) {
                break;
            }
            thread::sleep(WAKING_POLL);
        }
        Ok(())
    }

    /// "play" and "pause" are always right, anything else only once the disc has settled.
    fn set_playing(&mut self, reported: Option<&str>, settled: bool) {
        match reported {
            Some("play") => self.change(|state| state.playing = true),
            Some("pause") => self.change(|state| state.playing = false),
            _ if settled => self.change(|state| state.playing = false),
            _ => {}
        }
    }

    /// Replies carry no request id, so only one request is in flight at a time.
    fn request(&mut self, command: &str, query: &str) -> Result<Value> {
        self.send(command, query)?;
        self.reply(command, REPLY_TIMEOUT, |_| true).and_then(|reply| reply.ok_or_else(|| gone("no answer")))
    }

    /// For what the speaker looks up on the internet: no answer does not mean that the connection is gone.
    fn online(&mut self, command: &str, query: &str) -> Result<Value> {
        self.send(command, query)?;
        // The source tells this answer from a late one to an earlier request.
        let source = query.split('&').find(|pair| pair.starts_with("sid=")).unwrap_or_default();
        let fits = |text: &str| !text.contains("sid=") || text.contains(source);
        self.reply(command, ONLINE_TIMEOUT, fits)?.ok_or_else(|| Failure::Rejected(format!("{command}: no answer")))
    }

    fn send(&mut self, command: &str, query: &str) -> Result<()> {
        let separator = if query.is_empty() { "" } else { "?" };
        let line = format!("heos://{command}{separator}{query}\r\n");
        let stream = self.stream.as_mut().ok_or_else(|| Failure::Disconnected("no connection".into()))?;
        stream.write_all(line.as_bytes()).map_err(gone)
    }

    /// None if it does not come in time.
    fn reply(&mut self, command: &str, timeout: Duration, fits: impl Fn(&str) -> bool) -> Result<Option<Value>> {
        let deadline = Instant::now() + timeout;
        loop {
            let left = deadline.saturating_duration_since(Instant::now());
            let message = match self.inbox.recv_timeout(left) {
                Ok(message) => message,
                Err(RecvTimeoutError::Timeout) => return Ok(None),
                Err(error) => return Err(gone(error)),
            };
            let Some(reply) = self.handle(message)? else { continue };
            if reply["heos"]["command"] != command {
                continue;
            }
            let text = reply["heos"]["message"].as_str().unwrap_or_default();
            if text.starts_with("command under process") || !fits(text) {
                continue; // the real reply follows
            }
            if reply["heos"]["result"] == "success" {
                return Ok(Some(reply));
            }
            return Err(Failure::Rejected(format!("{command}: {text}")));
        }
    }

    /// Queues commands, applies events, and returns replies.
    fn handle(&mut self, message: Message) -> Result<Option<Value>> {
        let line = match message {
            Message::Command(command) => {
                self.queue(command);
                return Ok(None);
            }
            Message::Closed(connection) if connection == self.connection => {
                return Err(Failure::Disconnected("connection closed".into()));
            }
            Message::Line(connection, line) if connection == self.connection => line,
            _ => return Ok(None), // from an older connection
        };
        let Ok(reply) = serde_json::from_str::<Value>(&line) else { return Ok(None) };
        let command = reply["heos"]["command"].as_str().unwrap_or_default();
        if !command.starts_with("event/") {
            return Ok(Some(reply));
        }
        if field(&reply, "pid") == Some(self.pid.to_string().as_str()) {
            // Going to standby shows up as volume 0 and muted; in standby any event may mean power on.
            let silent = field(&reply, "level") == Some("0") && field(&reply, "mute") == Some("on");
            self.power_stale |= self.state.power.is_some() && (silent || self.state.standby());
            match command {
                "event/player_volume_changed" => self.change(|state| {
                    state.volume = number(&reply, "level").unwrap_or(state.volume);
                    state.muted = field(&reply, "mute") == Some("on");
                }),
                "event/player_now_playing_changed" => self.input_stale = true,
                "event/player_state_changed" => {
                    let reported = field(&reply, "state");
                    // Also on play: a disc that just loaded gets its title around then.
                    if (self.state.on_cd() || self.state.on_radio() || self.state.on_stream()) && reported != Some("pause") {
                        self.settling = Some(Instant::now() + SETTLING);
                    }
                    self.set_playing(reported, false);
                }
                _ => {}
            }
        }
        Ok(None)
    }

    fn change(&mut self, edit: impl FnOnce(&mut State)) {
        let before = self.state.clone();
        edit(&mut self.state);
        if self.state != before {
            self.publish();
        }
    }

    fn publish(&self) {
        (self.on_update)(Update::State(self.state.clone()));
    }
}

/// A refused request is only worth a note; a lost connection ends the session.
fn lenient(result: Result<()>) -> Result<()> {
    match result {
        Err(Failure::Rejected(why)) => {
            eprintln!("rejected: {why}");
            Ok(())
        }
        other => other,
    }
}

/// The newest power state in what the speaker sent, e.g. "PWON\r".
fn power_state(text: &[u8]) -> Option<bool> {
    let text = String::from_utf8_lossy(text);
    let complete = &text[..text.rfind('\r')?];
    complete.split('\r').rev().find_map(|line| match line.trim() {
        "PWON" => Some(true),
        "PWSTANDBY" => Some(false),
        _ => None,
    })
}

/// The stations in a list from the speaker.
fn stations(reply: &Value) -> Vec<Station> {
    let items = reply["payload"].as_array().map(Vec::as_slice).unwrap_or_default();
    let station = |item: &Value| {
        let (id, name) = (item["mid"].as_str()?, item["name"].as_str()?);
        (item["type"] == "station" && !id.is_empty()).then(|| Station { id: id.to_owned(), name: decode(name).trim().to_owned() })
    };
    items.iter().filter_map(station).collect()
}

/// HEOS does not document how AirPlay shows up, so this goes by the name wherever it stands.
/// Anything else with a title that is no radio station counts as a stream too.
fn stream(media: &Value) -> Option<Stream> {
    let text = |key: &str| decode(media[key].as_str().unwrap_or_default()).trim().to_owned();
    let names_airplay = |text: &str| text.to_lowercase().replace([' ', '_', '-'], "").contains("airplay");
    // A radio station or song may have the word in its title, but hardly as its whole name.
    let airplay = names_airplay(&text("mid")) || ["type", "station", "song", "album"].iter().any(|key| names_airplay(&text(key)) && text(key).len() <= 9);
    if !airplay && media["type"] == "station" {
        return None;
    }
    let parts: Vec<_> = [text("song"), text("artist")].into_iter().filter(|part| !part.is_empty() && !names_airplay(part)).collect();
    match parts.is_empty() {
        true => airplay.then(|| Stream { title: "AirPlay".into(), airplay }),
        false => Some(Stream { title: parts.join(" – "), airplay }),
    }
}

/// Turns what the speaker answered into something to show.
fn explain(why: &str) -> String {
    let lower = why.to_lowercase();
    if lower.contains("logged in") || lower.contains("eid=8&") || lower.contains("signed") {
        "Sign in to your HEOS account in the HEOS app first".into()
    } else if why.ends_with("no answer") {
        "The speaker did not answer in time".into()
    } else {
        let text = why.split("text=").nth(1).and_then(|text| text.split('&').next());
        format!("Did not work: {}", text.unwrap_or(why).replace('_', " "))
    }
}

/// HEOS needs these three written differently.
fn encode(text: &str) -> String {
    text.replace('%', "%25").replace('&', "%26").replace('=', "%3D")
}

fn decode(text: &str) -> String {
    text.replace("%26", "&").replace("%3D", "=").replace("%25", "%")
}

fn gone(error: impl std::fmt::Display) -> Failure {
    Failure::Disconnected(error.to_string())
}

/// Reads a value from a "pid=1&level=20" style message.
fn field<'a>(reply: &'a Value, key: &str) -> Option<&'a str> {
    let message = reply["heos"]["message"].as_str()?;
    message.split('&').filter_map(|pair| pair.split_once('=')).find(|(name, _)| *name == key).map(|(_, value)| value)
}

fn number(reply: &Value, key: &str) -> Option<u8> {
    field(reply, key)?.parse().ok()
}
