//! HEOS CLI client (TCP port 1255). One worker thread owns the connection.
use crate::discovery;
use serde_json::Value;
use std::{
    collections::VecDeque,
    io::{BufRead, BufReader, Write},
    net::{SocketAddr, TcpStream},
    sync::mpsc::{Receiver, RecvTimeoutError, Sender, channel},
    thread,
    time::{Duration, Instant},
};

pub const PORT: u16 = 1255;
/// Hard maximum: louder than this is never set, whatever the settings say.
pub const MAX_VOLUME: u8 = 60;
const REPLY_TIMEOUT: Duration = Duration::from_secs(6);
const HEARTBEAT: Duration = Duration::from_secs(20);
const RETRY: Duration = Duration::from_secs(3);

#[derive(Clone, Debug, PartialEq)]
pub struct Input {
    /// HEOS media id, e.g. "inputs/optical_in_1"
    pub id: String,
    pub name: String,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct State {
    pub connected: bool,
    pub name: String,
    /// What the speaker reports, 0-100.
    pub volume: u8,
    pub muted: bool,
    pub inputs: Vec<Input>,
    /// None while streaming.
    pub current_input: Option<String>,
    /// The widget never sets a volume above this.
    pub limit: u8,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Command {
    Volume(u8),
    /// Relative to what the speaker last reported.
    Step(i8),
    Mute(bool),
    Input(String),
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
        let worker = Worker {
            inbox,
            lines: sender.clone(),
            waiting: VecDeque::new(),
            stream: None,
            connection: 0,
            pid: 0,
            input_stale: false,
            state: State { limit: limit.min(MAX_VOLUME), ..State::default() },
            on_update: Box::new(on_update),
        };
        thread::spawn(move || worker.run(target));
        Self(sender)
    }

    pub fn send(&self, command: Command) {
        let _ = self.0.send(Message::Command(command));
    }
}

type Result<T> = std::result::Result<T, Failure>;

enum Failure {
    /// The speaker said no; the connection is fine.
    Rejected(String),
    Disconnected(String),
}

struct Worker {
    inbox: Receiver<Message>,
    lines: Sender<Message>,
    waiting: VecDeque<Command>,
    stream: Option<TcpStream>,
    connection: u64,
    pid: i64,
    input_stale: bool,
    state: State,
    on_update: Box<dyn Fn(Update) + Send>,
}

impl Worker {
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
            if let Some(stream) = self.stream.take() {
                let _ = stream.shutdown(std::net::Shutdown::Both);
            }
            self.change(|state| state.connected = false);
            thread::sleep(RETRY);
        }
    }

    fn session(&mut self, address: SocketAddr) -> Result<()> {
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
        (self.on_update)(Update::Connected(address));

        loop {
            match self.next_command()? {
                Some(command) => match self.execute(command) {
                    Err(Failure::Rejected(why)) => eprintln!("rejected: {why}"),
                    other => other?,
                },
                None => drop(self.request("system/heart_beat", "")?),
            }
        }
    }

    /// Waits for the next command. None means it is time for a heartbeat.
    fn next_command(&mut self) -> Result<Option<Command>> {
        self.collect_waiting()?;
        loop {
            if std::mem::take(&mut self.input_stale) {
                self.refresh_input()?;
            }
            if let Some(command) = self.waiting.pop_front() {
                return Ok(Some(command));
            }
            match self.inbox.recv_timeout(HEARTBEAT) {
                Ok(message) => drop(self.handle(message)?),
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
        match command {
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
                self.change(|state| state.current_input = Some(id));
                Ok(())
            }
            Command::Limit(_) => Ok(()),
        }
    }

    /// The only place that changes the volume, so the limit cannot be bypassed.
    fn set_volume(&mut self, level: i16) -> Result<()> {
        let level = level.clamp(0, self.state.limit.min(MAX_VOLUME).into()) as u8;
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
        let reply = self.request("player/get_now_playing_media", &format!("pid={}", self.pid))?;
        let id = reply["payload"]["mid"].as_str().filter(|id| id.starts_with("inputs/"));
        self.change(|state| state.current_input = id.map(str::to_owned));
        Ok(())
    }

    /// Replies carry no request id, so only one request is in flight at a time.
    fn request(&mut self, command: &str, query: &str) -> Result<Value> {
        let separator = if query.is_empty() { "" } else { "?" };
        let line = format!("heos://{command}{separator}{query}\r\n");
        let stream = self.stream.as_mut().ok_or_else(|| Failure::Disconnected("no connection".into()))?;
        stream.write_all(line.as_bytes()).map_err(gone)?;

        let deadline = Instant::now() + REPLY_TIMEOUT;
        loop {
            let left = deadline.saturating_duration_since(Instant::now());
            let message = self.inbox.recv_timeout(left).map_err(gone)?;
            let Some(reply) = self.handle(message)? else { continue };
            if reply["heos"]["command"] != command {
                continue;
            }
            let text = reply["heos"]["message"].as_str().unwrap_or_default();
            if text.starts_with("command under process") {
                continue; // the real reply follows
            }
            if reply["heos"]["result"] == "success" {
                return Ok(reply);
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
            match command {
                "event/player_volume_changed" => self.change(|state| {
                    state.volume = number(&reply, "level").unwrap_or(state.volume);
                    state.muted = field(&reply, "mute") == Some("on");
                }),
                "event/player_now_playing_changed" => self.input_stale = true,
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
