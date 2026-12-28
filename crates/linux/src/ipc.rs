use std::collections::HashMap;
use std::io::{Read, Write};
use std::net::Shutdown;
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::{Path, PathBuf};

use mesh_audio_core::{AudioRoutingMode, PlayerCommand};

use crate::host::parse_mac;

pub enum Request {
    Status,
    Peers,
    Up,
    Down,
    Logs(usize),
    ClearLogs,
    Discover,
    TakeLeader,
    AudioRoute(Option<AudioRoutingMode>),
    PlayerCommand(PlayerCommand),
    Promote(u32),
    Accept(u32),
    Reject(u32),
    Unpair(u32),
    SetBt {
        connected: bool,
        quality: u8,
        rssi: i8,
        endpoint: Option<[u8; 6]>,
    },
    SetEndpoint([u8; 6]),
    Ping,
    Shutdown,
    Invalid(String),
}

struct Client {
    stream: UnixStream,
    buf: Vec<u8>,
    eof: bool,
}

pub struct IpcServer {
    listener: UnixListener,
    clients: HashMap<u64, Client>,
    next_id: u64,
    path: PathBuf,
}

impl IpcServer {
    pub fn bind(path: &Path) -> std::io::Result<Self> {
        if let Some(parent) = path.parent() {
            if !parent.as_os_str().is_empty() {
                std::fs::create_dir_all(parent)?;
            }
        }
        let _ = std::fs::remove_file(path);
        let listener = UnixListener::bind(path)?;
        listener.set_nonblocking(true)?;
        Ok(Self {
            listener,
            clients: HashMap::new(),
            next_id: 1,
            path: path.to_path_buf(),
        })
    }

    pub fn poll(&mut self) -> Vec<(u64, Request)> {
        loop {
            match self.listener.accept() {
                Ok((stream, _)) => {
                    let _ = stream.set_nonblocking(true);
                    let id = self.next_id;
                    self.next_id = self.next_id.wrapping_add(1);
                    self.clients.insert(
                        id,
                        Client {
                            stream,
                            buf: Vec::new(),
                            eof: false,
                        },
                    );
                }
                Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => break,
                Err(_) => break,
            }
        }
        let mut out = Vec::new();
        let mut remove = Vec::new();
        let ids: Vec<u64> = self.clients.keys().copied().collect();
        for id in ids {
            let Some(client) = self.clients.get_mut(&id) else {
                continue;
            };
            let mut tmp = [0u8; 1024];
            loop {
                match client.stream.read(&mut tmp) {
                    Ok(0) => {
                        client.eof = true;
                        break;
                    }
                    Ok(n) => {
                        client.buf.extend_from_slice(&tmp[..n]);
                        if n < tmp.len() {
                            break;
                        }
                    }
                    Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => break,
                    Err(e) if e.kind() == std::io::ErrorKind::Interrupted => continue,
                    Err(_) => {
                        client.eof = true;
                        break;
                    }
                }
            }
            let mut had_request = false;
            while let Some(pos) = client.buf.iter().position(|&b| b == b'\n') {
                let line = String::from_utf8_lossy(&client.buf[..pos])
                    .trim()
                    .to_string();
                client.buf.drain(..=pos);
                if !line.is_empty() {
                    out.push((id, parse_request(&line)));
                    had_request = true;
                }
            }
            if client.eof && !had_request {
                remove.push(id);
            }
        }
        for id in remove {
            if let Some(client) = self.clients.remove(&id) {
                let _ = client.stream.shutdown(Shutdown::Both);
            }
        }
        out
    }

    pub fn send(&mut self, id: u64, body: &str) {
        let Some(client) = self.clients.get_mut(&id) else {
            return;
        };
        let mut data = String::with_capacity(body.len() + 8);
        if !body.is_empty() {
            data.push_str(body);
            if !body.ends_with('\n') {
                data.push('\n');
            }
        }
        data.push_str("END\n");
        let ok = client.stream.write_all(data.as_bytes()).is_ok() && client.stream.flush().is_ok();
        if !ok {
            let _ = client.stream.shutdown(Shutdown::Both);
            self.clients.remove(&id);
            return;
        }
        if client.eof {
            let _ = client.stream.shutdown(Shutdown::Both);
            self.clients.remove(&id);
        }
    }
}

impl Drop for IpcServer {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.path);
    }
}

fn parse_request(line: &str) -> Request {
    let parts: Vec<&str> = line.split_whitespace().collect();
    if parts.is_empty() {
        return Request::Invalid(line.to_string());
    }
    match parts[0].to_ascii_uppercase().as_str() {
        "STATUS" => Request::Status,
        "PEERS" => Request::Peers,
        "UP" => Request::Up,
        "DOWN" => Request::Down,
        "DISCOVER" | "SEARCH" => Request::Discover,
        "TAKE_LEADER" | "TAKE_GATEWAY" => Request::TakeLeader,
        "AUDIO_ROUTE" | "AUDIO_ROUTING" => match parts.get(1).map(|v| v.to_ascii_lowercase()) {
            None => Request::AudioRoute(None),
            Some(ref v) if v == "toggle" => Request::AudioRoute(None),
            Some(ref v) if matches!(v.as_str(), "auto" | "1" | "on" | "true" | "enable") => {
                Request::AudioRoute(Some(AudioRoutingMode::Auto))
            }
            Some(ref v) if matches!(v.as_str(), "manual" | "promote") => {
                Request::AudioRoute(Some(AudioRoutingMode::Manual))
            }
            Some(ref v) if matches!(v.as_str(), "off" | "0" | "false" | "disable") => {
                Request::AudioRoute(Some(AudioRoutingMode::Off))
            }
            _ => Request::Invalid("AUDIO_ROUTE [auto|manual|off|toggle]".into()),
        },
        "PLAYER" | "PLAYERCTL" | "PLAYER_CTL" => match parts.get(1).map(|v| v.to_ascii_lowercase())
        {
            Some(ref v) if matches!(v.as_str(), "play" | "start") => {
                Request::PlayerCommand(PlayerCommand::Play)
            }
            Some(ref v) if matches!(v.as_str(), "pause") => {
                Request::PlayerCommand(PlayerCommand::Pause)
            }
            Some(ref v) if matches!(v.as_str(), "next" | "forward") => {
                Request::PlayerCommand(PlayerCommand::Next)
            }
            Some(ref v) if matches!(v.as_str(), "previous" | "prev" | "back") => {
                Request::PlayerCommand(PlayerCommand::Previous)
            }
            Some(ref v) if matches!(v.as_str(), "stop") => {
                Request::PlayerCommand(PlayerCommand::Stop)
            }
            Some(ref v) if matches!(v.as_str(), "toggle" | "play-pause" | "playpause") => {
                Request::PlayerCommand(PlayerCommand::Toggle)
            }
            _ => Request::Invalid("PLAYER play|pause|next|previous|stop|toggle".into()),
        },
        "PROMOTE" => {
            if let Some(id) = parts.get(1).and_then(|s| s.parse::<u32>().ok()) {
                Request::Promote(id)
            } else {
                Request::Invalid("PROMOTE device_id".into())
            }
        }
        "ACCEPT" => {
            if let Some(id) = parts.get(1).and_then(|s| s.parse::<u32>().ok()) {
                Request::Accept(id)
            } else {
                Request::Invalid("ACCEPT device_id".into())
            }
        }
        "REJECT" => {
            if let Some(id) = parts.get(1).and_then(|s| s.parse::<u32>().ok()) {
                Request::Reject(id)
            } else {
                Request::Invalid("REJECT device_id".into())
            }
        }
        "UNPAIR" => {
            if let Some(id) = parts.get(1).and_then(|s| s.parse::<u32>().ok()) {
                Request::Unpair(id)
            } else {
                Request::Invalid("UNPAIR device_id".into())
            }
        }
        "PING" => Request::Ping,
        "SHUTDOWN" => Request::Shutdown,
        "LOGS" => {
            let max = parts
                .get(1)
                .and_then(|s| s.parse::<usize>().ok())
                .unwrap_or(200)
                .min(2000);
            Request::Logs(max)
        }
        "CLEAR_LOGS" | "CLEAN_LOGS" => Request::ClearLogs,
        "SET_BT" => {
            if parts.len() < 3 {
                return Request::Invalid("SET_BT connected quality [rssi] [mac]".into());
            }
            let connected = match parts[1].to_ascii_lowercase().as_str() {
                "1" | "true" | "on" | "yes" => true,
                "0" | "false" | "off" | "no" => false,
                _ => return Request::Invalid("SET_BT connected 0|1".into()),
            };
            let Ok(quality) = parts[2].parse::<u8>() else {
                return Request::Invalid("SET_BT quality 0..100".into());
            };
            let rssi = parts
                .get(3)
                .and_then(|s| s.parse::<i8>().ok())
                .unwrap_or(-50);
            let endpoint = match parts.get(4) {
                Some(mac) => match parse_mac(mac) {
                    Ok(ep) => Some(ep),
                    Err(_) => return Request::Invalid("SET_BT bad mac".into()),
                },
                None => None,
            };
            Request::SetBt {
                connected,
                quality: quality.min(100),
                rssi,
                endpoint,
            }
        }
        "SET_ENDPOINT" => {
            if parts.len() < 2 {
                return Request::Invalid("SET_ENDPOINT mac".into());
            }
            match parse_mac(parts[1]) {
                Ok(ep) => Request::SetEndpoint(ep),
                Err(_) => Request::Invalid("SET_ENDPOINT bad mac".into()),
            }
        }
        _ => Request::Invalid(line.to_string()),
    }
}
