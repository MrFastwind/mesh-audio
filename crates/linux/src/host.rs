use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr, UdpSocket};
use std::process::{Command, Stdio};

use mesh_audio_core::{Addr, AudioRoutingMode, Host, LogLevel, PlayerCommand, Role, State, Status};

use crate::audio::AudioPipeline;
use crate::logging::Logger;
use crate::tcp_audio::TcpAudioSender;

pub struct LinuxHost {
    pub control: UdpSocket,
    pub audio_tx: TcpAudioSender,
    pub audio: AudioPipeline,
    pub control_port: u16,
    pub broadcast_v4: [u8; 4],
    pub seeds: Vec<SocketAddr>,
    pub sweep_addrs: Vec<Ipv4Addr>,
    pub bt_driver: BtDriver,
    pub bt_endpoint: [u8; 6],
    pub logger: Logger,
    pub last_emitted: Option<(State, Role, u32)>,
    pub last_route: Option<(State, Role, u32, u32, AudioRoutingMode)>,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum BtDriver {
    Noop,
    Bluetoothctl,
}

impl LinuxHost {}

impl Host for LinuxHost {
    fn send_packet(&mut self, dst: &Addr, packet: &[u8]) -> Result<(), Status> {
        if !dst.is_broadcast()
            && packet.len() > 5
            && packet[5] == mesh_audio_core::protocol::MessageType::Audio as u8
        {
            let Some(addr) = to_socket_addr(dst) else {
                return Err(Status::Invalid);
            };
            return self.audio_tx.send(addr, packet).map_err(|_| {
                self.logger.log(
                    LogLevel::Debug,
                    "transport",
                    &format!("TCP audio queue full/unavailable dst={addr}"),
                );
                Status::Io
            });
        }
        let sock = &self.control;
        if dst.is_broadcast() {
            let mut any_ok = false;
            let mut last_err = String::new();
            let baddr = SocketAddr::new(IpAddr::V4(Ipv4Addr::from(self.broadcast_v4)), dst.port);
            match sock.send_to(packet, baddr) {
                Ok(_) => any_ok = true,
                Err(e) => last_err = format!("bcast {}: {e}", baddr),
            }
            for seed in &self.seeds {
                let addr = if dst.port == self.control_port {
                    *seed
                } else {
                    SocketAddr::new(seed.ip(), dst.port)
                };
                match sock.send_to(packet, addr) {
                    Ok(_) => any_ok = true,
                    Err(e) => last_err = format!("seed {addr}: {e}"),
                }
            }
            let is_plain_hello = packet.len() > 6 && packet[5] == 0x01 && (packet[6] & 0x08) == 0;
            if is_plain_hello && !self.sweep_addrs.is_empty() && self.broadcast_v4[0] != 127 {
                let mut sweep_ok = 0usize;
                if let Ok(sweep_sock) = UdpSocket::bind("0.0.0.0:0") {
                    let _ = sweep_sock.set_broadcast(true);
                    let _ = sweep_sock.set_nonblocking(true);
                    for ip in &self.sweep_addrs {
                        let addr = SocketAddr::new(IpAddr::V4(*ip), dst.port);
                        if sweep_sock.send_to(packet, addr).is_ok() {
                            sweep_ok += 1;
                        }
                    }
                }
                if sweep_ok > 0 {
                    any_ok = true;
                    self.logger.log(
                        LogLevel::Debug,
                        "transport",
                        &format!("subnet sweep sent {} HELLO packets", sweep_ok),
                    );
                }
            }
            if any_ok {
                Ok(())
            } else {
                self.logger.log(
                    LogLevel::Warn,
                    "transport",
                    &format!(
                        "broadcast send failed port={} broadcast={:?} seeds={} err={}",
                        dst.port,
                        self.broadcast_v4,
                        self.seeds.len(),
                        last_err
                    ),
                );
                Err(Status::Io)
            }
        } else {
            let Some(addr) = to_socket_addr(dst) else {
                return Err(Status::Invalid);
            };
            let r = sock.send_to(packet, addr).map(|_| ()).map_err(|e| {
                self.logger.log(
                    LogLevel::Warn,
                    "transport",
                    &format!("send failed dst={addr} port={} err={e}", dst.port),
                );
                Status::Io
            });
            r
        }
    }

    fn bt_connect(&mut self, endpoint: [u8; 6]) -> Result<(), Status> {
        self.bt_endpoint = endpoint;
        self.audio.set_bt_endpoint(endpoint);
        let mac = format_mac(endpoint);
        match self.bt_driver {
            BtDriver::Noop => {
                eprintln!("bt connect {mac}");
            }
            BtDriver::Bluetoothctl => {
                let logger = self.logger.clone();
                let ep = endpoint;
                std::thread::spawn(move || {
                    match Command::new("bluetoothctl")
                        .args(["connect", &mac])
                        .stdout(Stdio::null())
                        .stderr(Stdio::null())
                        .status()
                    {
                        Ok(status) if status.success() => logger.log(
                            LogLevel::Info,
                            "bt",
                            &format!("bluetoothctl driver connect {mac} ok"),
                        ),
                        Ok(_status) if bluetooth_device_connected(ep) => logger.log(
                            LogLevel::Info,
                            "bt",
                            &format!("bluetooth device {mac} already connected"),
                        ),
                        Ok(status) => logger.log(
                            LogLevel::Error,
                            "bt",
                            &format!("bluetoothctl driver connect {mac} failed status={status:?}"),
                        ),
                        Err(e) => logger.log(
                            LogLevel::Error,
                            "bt",
                            &format!("bluetoothctl driver connect {mac} failed: {e}"),
                        ),
                    }
                });
            }
        }
        self.audio.refresh_output_target();
        Ok(())
    }

    fn bt_disconnect(&mut self) -> Result<(), Status> {
        let mac = format_mac(self.bt_endpoint);
        match self.bt_driver {
            BtDriver::Noop => {
                eprintln!("bt disconnect");
            }
            BtDriver::Bluetoothctl => {
                let logger = self.logger.clone();
                let ep = self.bt_endpoint;
                std::thread::spawn(move || {
                    let result = if ep != [0u8; 6] {
                        Command::new("bluetoothctl")
                            .args(["disconnect", &mac])
                            .stdout(Stdio::null())
                            .stderr(Stdio::null())
                            .status()
                    } else {
                        Command::new("bluetoothctl")
                            .arg("disconnect")
                            .stdout(Stdio::null())
                            .stderr(Stdio::null())
                            .status()
                    };
                    match result {
                        Ok(status) if status.success() => {
                            logger.log(LogLevel::Info, "bt", &format!("bt disconnect {mac} ok"))
                        }
                        Ok(status) => logger.log(
                            LogLevel::Error,
                            "bt",
                            &format!("bt disconnect {mac} failed status={status:?}"),
                        ),
                        Err(e) => logger.log(
                            LogLevel::Error,
                            "bt",
                            &format!("bt disconnect {mac} failed: {e}"),
                        ),
                    }
                });
            }
        }
        Ok(())
    }

    fn bt_write_pcm(
        &mut self,
        samples: &[i16],
        frames: usize,
        channels: u8,
        sample_rate: u32,
    ) -> Result<(), Status> {
        match self
            .audio
            .write_program(samples, frames, channels, sample_rate)
        {
            Ok(()) => Ok(()),
            Err(e) => {
                self.logger.log(
                    LogLevel::Error,
                    "audio",
                    &format!(
                        "sink write failed frames={} channels={} rate={} err={e}",
                        frames, channels, sample_rate
                    ),
                );
                Ok(())
            }
        }
    }

    fn state_changed(&mut self, state: State, role: Role, epoch: u32) {
        let key = (state, role, epoch);
        if self.last_emitted == Some(key) {
            return;
        }
        self.last_emitted = Some(key);
        self.logger.log(
            LogLevel::Info,
            "state",
            &format!(
                "{} role={} epoch={}",
                state_name(state),
                role_name(role),
                epoch
            ),
        );
        use std::io::Write as _;
        let mut out = std::io::stdout();
        let _ = writeln!(
            out,
            "EVENT state={} role={} epoch={}",
            state_name(state),
            role_name(role),
            epoch
        );
        let _ = out.flush();
    }

    fn player_command_received(&mut self, command: PlayerCommand) {
        let action = match command {
            PlayerCommand::Play => "play",
            PlayerCommand::Pause => "pause",
            PlayerCommand::Next => "next",
            PlayerCommand::Previous => "previous",
            PlayerCommand::Stop => "stop",
            PlayerCommand::Toggle => "play-pause",
        };
        self.logger.log(
            LogLevel::Info,
            "player",
            &format!("executing playerctl {action}"),
        );
        let logger = self.logger.clone();
        let action_string = action.to_string();
        std::thread::spawn(
            move || match Command::new("playerctl").arg(&action_string).status() {
                Ok(status) if status.success() => logger.log(
                    LogLevel::Info,
                    "player",
                    &format!("playerctl {action_string} ok"),
                ),
                Ok(status) => logger.log(
                    LogLevel::Warn,
                    "player",
                    &format!("playerctl {action_string} exited status={status}"),
                ),
                Err(e) => logger.log(
                    LogLevel::Warn,
                    "player",
                    &format!("playerctl {action_string} failed: {e}"),
                ),
            },
        );
    }

    fn audio_route_changed(
        &mut self,
        state: State,
        role: Role,
        gateway_id: u32,
        gateway: Option<&Addr>,
        epoch: u32,
        routing_mode: AudioRoutingMode,
    ) {
        let key = (state, role, gateway_id, epoch, routing_mode);
        if self.last_route == Some(key) {
            return;
        }
        self.last_route = Some(key);
        self.audio
            .set_routing_enabled(routing_mode != AudioRoutingMode::Off);
        let remote_gateway = role != Role::Gateway && gateway_id != 0;
        self.audio.on_state(state, role, epoch, remote_gateway);
        let gateway_text = gateway
            .and_then(to_socket_addr)
            .map(|a| a.to_string())
            .unwrap_or_else(|| "local".to_string());
        self.logger.log(
            LogLevel::Info,
            "audio",
            &format!(
                "route state={} role={} gateway_id={} gateway={} epoch={} routing={}",
                state_name(state),
                role_name(role),
                gateway_id,
                gateway_text,
                epoch,
                routing_mode.as_str()
            ),
        );
    }

    fn log(&mut self, level: LogLevel, component: &str, message: &str) {
        self.logger.log(level, component, message);
    }
}

pub fn to_socket_addr(a: &Addr) -> Option<SocketAddr> {
    match a.family {
        4 => Some(SocketAddr::new(
            IpAddr::V4(Ipv4Addr::new(a.addr[0], a.addr[1], a.addr[2], a.addr[3])),
            a.port,
        )),
        6 => {
            let mut octets = [0u8; 16];
            octets.copy_from_slice(&a.addr);
            Some(SocketAddr::new(IpAddr::V6(Ipv6Addr::from(octets)), a.port))
        }
        _ => None,
    }
}

pub fn from_socket_addr(a: SocketAddr) -> Addr {
    let mut addr = [0u8; 16];
    match a.ip() {
        IpAddr::V4(v4) => {
            addr[0..4].copy_from_slice(&v4.octets());
            Addr {
                family: 4,
                port: a.port(),
                addr,
            }
        }
        IpAddr::V6(v6) => {
            addr.copy_from_slice(&v6.octets());
            Addr {
                family: 6,
                port: a.port(),
                addr,
            }
        }
    }
}

pub fn bluetooth_adapter_present() -> bool {
    if let Ok(entries) = std::fs::read_dir("/sys/class/bluetooth") {
        for entry in entries.flatten() {
            let name = entry.file_name();
            let name = name.to_string_lossy();
            if name.starts_with("hci") && !name.contains(':') {
                return true;
            }
        }
    }
    Command::new("bluetoothctl")
        .arg("list")
        .output()
        .map(|out| {
            out.status.success() && String::from_utf8_lossy(&out.stdout).contains("Controller")
        })
        .unwrap_or(false)
}

pub fn bluetooth_device_connected(ep: [u8; 6]) -> bool {
    let mac = format_mac(ep);
    Command::new("bluetoothctl")
        .args(["info", &mac])
        .output()
        .map(|out| {
            out.status.success()
                && String::from_utf8_lossy(&out.stdout)
                    .lines()
                    .any(|line| line.trim() == "Connected: yes")
        })
        .unwrap_or(false)
}

pub fn bluetooth_device_name(ep: [u8; 6]) -> Option<String> {
    let mac = format_mac(ep);
    let out = Command::new("bluetoothctl")
        .args(["info", &mac])
        .output()
        .ok()?;
    if !out.status.success() {
        return None;
    }
    let text = String::from_utf8_lossy(&out.stdout);
    for line in text.lines() {
        let t = line.trim();
        if let Some(name) = t.strip_prefix("Name:") {
            let name = name.trim();
            if !name.is_empty() {
                return Some(name.to_string());
            }
        }
    }
    None
}

/// Detect a connected (preferred) or paired Bluetooth audio device.
pub fn detect_bt_audio_device() -> Option<([u8; 6], String)> {
    if let Some(found) = scan_bt_audio_devices("Connected", true) {
        return Some(found);
    }
    scan_bt_audio_devices("Paired", false)
}

fn scan_bt_audio_devices(filter: &str, must_be_connected: bool) -> Option<([u8; 6], String)> {
    let out = Command::new("bluetoothctl")
        .args(["devices", filter])
        .output()
        .ok()?;
    if !out.status.success() {
        return None;
    }
    let text = String::from_utf8_lossy(&out.stdout);
    for line in text.lines() {
        let t = line.trim();
        let Some(rest) = t.strip_prefix("Device ") else {
            continue;
        };
        let mut parts = rest.splitn(2, ' ');
        let Some(mac) = parts.next() else {
            continue;
        };
        let fallback_name = parts.next().unwrap_or("").trim().to_string();
        let Ok(ep) = parse_mac(mac) else {
            continue;
        };
        if ep == [0u8; 6] {
            continue;
        }
        let Ok(info) = Command::new("bluetoothctl").args(["info", mac]).output() else {
            continue;
        };
        if !info.status.success() {
            continue;
        }
        let info_text = String::from_utf8_lossy(&info.stdout);
        let is_audio = info_text.contains("Audio Sink")
            || info_text.contains("Icon: audio-")
            || info_text.contains("audio-headset")
            || info_text.contains("audio-headphones");
        if !is_audio {
            continue;
        }
        let connected = info_text.lines().any(|l| l.trim() == "Connected: yes");
        let paired = info_text.lines().any(|l| l.trim() == "Paired: yes");
        if must_be_connected && !connected {
            continue;
        }
        if !must_be_connected && !paired {
            continue;
        }
        let mut name = fallback_name;
        for l in info_text.lines() {
            if let Some(n) = l.trim().strip_prefix("Name:") {
                let n = n.trim();
                if !n.is_empty() {
                    name = n.to_string();
                }
                break;
            }
        }
        return Some((ep, name));
    }
    None
}

/// Read BlueZ connection status and RSSI for endpoint.
pub fn bluetooth_link_sample(ep: [u8; 6]) -> Option<(bool, Option<i8>)> {
    if ep == [0u8; 6] {
        return None;
    }
    let mac = format_mac(ep);
    let out = Command::new("bluetoothctl")
        .args(["info", &mac])
        .output()
        .ok()?;
    if !out.status.success() {
        return None;
    }
    let text = String::from_utf8_lossy(&out.stdout);
    let mut connected = false;
    let mut rssi = None;
    for line in text.lines() {
        let t = line.trim();
        if t == "Connected: yes" {
            connected = true;
        } else if let Some(rest) = t.strip_prefix("RSSI:") {
            let raw = rest.trim();
            let parsed = if let Some(start) = raw.find('(') {
                raw[start + 1..]
                    .split(')')
                    .next()
                    .and_then(|v| v.trim().parse::<i8>().ok())
            } else {
                raw.parse::<i8>().ok()
            };
            if let Some(v) = parsed {
                if (-120..=0).contains(&v) {
                    rssi = Some(v);
                }
            }
        }
    }
    Some((connected, rssi))
}

pub fn rssi_to_quality(rssi: i8) -> u8 {
    (((i32::from(rssi) + 90) * 100) / 60).clamp(0, 100) as u8
}

pub fn detect_connected_bt_audio() -> Option<([u8; 6], String)> {
    detect_bt_audio_device()
}

pub fn format_mac(ep: [u8; 6]) -> String {
    format!(
        "{:02X}:{:02X}:{:02X}:{:02X}:{:02X}:{:02X}",
        ep[0], ep[1], ep[2], ep[3], ep[4], ep[5]
    )
}

pub fn parse_mac(s: &str) -> Result<[u8; 6], String> {
    let parts: Vec<&str> = s.split([':', '-']).collect();
    if parts.len() != 6 {
        return Err(format!("invalid MAC address: {s}"));
    }
    let mut out = [0u8; 6];
    for (i, part) in parts.iter().enumerate() {
        out[i] = u8::from_str_radix(part, 16).map_err(|_| format!("invalid MAC address: {s}"))?;
    }
    Ok(out)
}

pub fn state_name(state: State) -> &'static str {
    match state {
        State::Down => "DOWN",
        State::Starting => "STARTING",
        State::Up => "UP",
        State::Degraded => "DEGRADED",
        State::Migrating => "MIGRATING",
        State::Draining => "DRAINING",
        State::Failed => "FAILED",
    }
}

pub fn role_name(role: Role) -> &'static str {
    match role {
        Role::None => "NONE",
        Role::Candidate => "CANDIDATE",
        Role::Gateway => "GATEWAY",
    }
}
