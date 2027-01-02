//! C interface to denon-core, see ios/Shared/denon.h.
use denon_core::heos::{Command, PORT, State, Station, once};
use serde_json::{Value, json};
use std::{
    ffi::{CStr, CString, c_char},
    net::{IpAddr, SocketAddr},
    panic::catch_unwind,
};

/// # Safety
/// Both pointers must be null or valid C strings.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn denon_run(address: *const c_char, limit: u8, command: *const c_char) -> *mut c_char {
    let (address, command) = unsafe { (text(address), text(command)) };
    let reply = catch_unwind(|| run(&address, limit, &command)).unwrap_or_else(|_| Err("internal error".into()));
    let json = reply.unwrap_or_else(|error| json!({ "error": error })).to_string();
    CString::new(json).unwrap_or_default().into_raw()
}

/// # Safety
/// `reply` must come from `denon_run` and not have been freed yet.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn denon_free(reply: *mut c_char) {
    if !reply.is_null() {
        drop(unsafe { CString::from_raw(reply) });
    }
}

unsafe fn text(pointer: *const c_char) -> String {
    if pointer.is_null() { String::new() } else { unsafe { CStr::from_ptr(pointer) }.to_string_lossy().into_owned() }
}

pub fn run(address: &str, limit: u8, command: &str) -> Result<Value, String> {
    let address = parse_address(address).ok_or("not an IP address")?;
    let command = if command.is_empty() { None } else { Some(parse_command(command).ok_or("unknown command")?) };
    once(address, limit, command).map(|state| to_json(&state))
}

fn parse_address(text: &str) -> Option<SocketAddr> {
    let text = text.trim();
    text.parse().ok().or_else(|| Some(SocketAddr::new(text.parse::<IpAddr>().ok()?, PORT)))
}

fn parse_command(text: &str) -> Option<Command> {
    let (name, value) = text.split_once(':')?;
    let switch = || match value {
        "on" => Some(true),
        "off" => Some(false),
        _ => None,
    };
    Some(match name {
        "power" => Command::Power(switch()?),
        "mute" => Command::Mute(switch()?),
        "volume" => Command::Volume(value.parse().ok()?),
        "input" => Command::Input(value.to_owned()),
        "find" => Command::FindStations(value.to_owned()),
        "add" => {
            let (id, name) = value.split_once('\t')?;
            Command::AddStation(Station { id: id.to_owned(), name: name.to_owned() })
        }
        "remove" => Command::RemoveStation(value.to_owned()),
        "station" => Command::Station(value.to_owned()),
        "cd" => match value {
            "play" => Command::Play(true),
            "pause" => Command::Play(false),
            "next" => Command::Skip { next: true },
            "previous" => Command::Skip { next: false },
            _ => return None,
        },
        _ => return None,
    })
}

fn to_json(state: &State) -> Value {
    let inputs: Vec<_> = state.inputs.iter().map(|input| json!({"id": input.id, "name": input.name})).collect();
    let list = |stations: &Vec<Station>| stations.iter().map(|station| json!({"id": station.id, "name": station.name})).collect::<Vec<_>>();
    let (stations, found) = (state.stations.as_ref().map(list), list(&state.found));
    json!({
        "name": state.name, "power": state.power, "volume": state.volume, "muted": state.muted,
        "inputs": inputs, "input": state.current_input, "limit": state.limit,
        "playing": state.now_playing().map(|_| state.playing), "title": state.now_playing(), "airplay": state.on_airplay(),
        "station": state.station.as_ref().filter(|_| state.ready()).map(|station| &station.id), "stations": stations,
        "found": found, "notice": state.notice,
    })
}
