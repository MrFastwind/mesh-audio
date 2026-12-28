use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr, UdpSocket};
use std::path::PathBuf;
use std::sync::mpsc;
use std::time::{Duration, Instant};

use mesh_audio_core::protocol::MessageType;
use mesh_audio_core::{
    Addr, AudioRoutingMode, Config, Engine, Host, LogLevel, PlayerCommand, Role, State, Status,
};

use mesh_audio_windows::audio::AudioPipeline;
use mesh_audio_windows::logging::Logger;
use mesh_audio_windows::paired;
use mesh_audio_windows::tcp_audio::TcpAudioTransport;
use mesh_audio_windows::ui_server::{bind_ui_server, spawn_ui_server, RefreshData, UiRequest};

struct Args {
    device_id: u32,
    control_port: u16,
    audio_port: u16,
    ui_port: u16,
    bind_ip: String,
    broadcast_ip: [u8; 4],
    peers: Vec<SocketAddr>,
    bt_capable: bool,
    bt_endpoint: [u8; 6],
    bt_name: String,
    bt_driver: String,
    bt_quality: u8,
    audio_driver: String,
    heartbeat_ms: u32,
    peer_timeout_ms: u32,
    switch_margin_pct: u32,
    dwell_ms: u32,
    cooldown_ms: u32,
    log_level: String,
    log_file: Option<PathBuf>,
    log_max_bytes: u64,
    paired_file: Option<PathBuf>,
    run_ms: Option<u64>,
    no_ui: bool,
}

impl Default for Args {
    fn default() -> Self {
        Self {
            device_id: 0,
            control_port: 47100,
            audio_port: 47101,
            ui_port: 47102,
            bind_ip: "0.0.0.0".into(),
            broadcast_ip: [255, 255, 255, 255],
            peers: Vec::new(),
            bt_capable: false,
            bt_endpoint: [0u8; 6],
            bt_name: String::new(),
            bt_driver: "auto".into(),
            bt_quality: 100,
            audio_driver: "auto".into(),
            heartbeat_ms: 1000,
            peer_timeout_ms: 3000,
            switch_margin_pct: 15,
            dwell_ms: 3000,
            cooldown_ms: 30000,
            log_level: "info".into(),
            log_file: None,
            log_max_bytes: 2 * 1024 * 1024,
            paired_file: None,
            run_ms: None,
            no_ui: false,
        }
    }
}

fn usage() -> &'static str {
    "mesh-audio-windows [options]\n\
     --device-id N --control-port N --audio-port N --ui-port N\n\
     --bind-ip IP --broadcast-ip IP --peer ADDR:PORT\n\
     --bt-capable --bt-endpoint XX:XX:XX:XX:XX:XX --bt-name NAME --bt-quality 0..100 --bt-driver auto|noop\n\
     --audio-driver auto|wasapi|none\n\
     --heartbeat-ms N --peer-timeout-ms N --switch-margin-pct N --dwell-ms N --cooldown-ms N\n\
     --log-level error|warn|info|debug|trace --log-file PATH --log-max-bytes N\n\
     --paired-file PATH --no-ui --run-ms N --help"
}

fn next_val(args: &[String], i: &mut usize, flag: &str) -> Result<String, String> {
    *i += 1;
    args.get(*i)
        .cloned()
        .ok_or_else(|| format!("{flag} requires a value"))
}

fn parse_u32(v: &str, flag: &str) -> Result<u32, String> {
    v.parse::<u32>().map_err(|_| format!("invalid {flag}: {v}"))
}

fn parse_mac(s: &str) -> Result<[u8; 6], String> {
    let parts: Vec<&str> = s.split([':', '-']).collect();
    if parts.len() != 6 {
        return Err(format!("invalid MAC address: {s}"));
    }
    let mut out = [0u8; 6];
    for (i, p) in parts.iter().enumerate() {
        out[i] = u8::from_str_radix(p, 16).map_err(|_| format!("invalid MAC address: {s}"))?;
    }
    Ok(out)
}

fn parse_args() -> Result<Args, String> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let mut out = Args::default();
    let mut i = 0;
    while i < args.len() {
        match args[i].as_str() {
            "--help" | "-h" => {
                println!("{}", usage());
                std::process::exit(0);
            }
            "--device-id" => {
                out.device_id = parse_u32(&next_val(&args, &mut i, "--device-id")?, "--device-id")?
            }
            "--control-port" => {
                out.control_port = parse_u32(
                    &next_val(&args, &mut i, "--control-port")?,
                    "--control-port",
                )? as u16
            }
            "--audio-port" => {
                out.audio_port =
                    parse_u32(&next_val(&args, &mut i, "--audio-port")?, "--audio-port")? as u16
            }
            "--ui-port" => {
                out.ui_port = parse_u32(&next_val(&args, &mut i, "--ui-port")?, "--ui-port")? as u16
            }
            "--bind-ip" => out.bind_ip = next_val(&args, &mut i, "--bind-ip")?,
            "--broadcast-ip" => {
                let v = next_val(&args, &mut i, "--broadcast-ip")?;
                let ip: Ipv4Addr = v.parse().map_err(|_| format!("invalid IPv4: {v}"))?;
                out.broadcast_ip = ip.octets();
            }
            "--peer" => {
                let v = next_val(&args, &mut i, "--peer")?;
                let addr: SocketAddr = v.parse().map_err(|_| format!("invalid peer addr: {v}"))?;
                out.peers.push(addr);
            }
            "--bt-capable" => out.bt_capable = true,
            "--bt-endpoint" => {
                out.bt_endpoint = parse_mac(&next_val(&args, &mut i, "--bt-endpoint")?)?
            }
            "--bt-name" => out.bt_name = next_val(&args, &mut i, "--bt-name")?,
            "--bt-driver" => out.bt_driver = next_val(&args, &mut i, "--bt-driver")?,
            "--bt-quality" => {
                out.bt_quality =
                    parse_u32(&next_val(&args, &mut i, "--bt-quality")?, "--bt-quality")? as u8;
                if out.bt_quality > 100 {
                    return Err("bt-quality must be 0..100".into());
                }
            }
            "--audio-driver" => out.audio_driver = next_val(&args, &mut i, "--audio-driver")?,
            "--heartbeat-ms" => {
                out.heartbeat_ms = parse_u32(
                    &next_val(&args, &mut i, "--heartbeat-ms")?,
                    "--heartbeat-ms",
                )?
            }
            "--peer-timeout-ms" => {
                out.peer_timeout_ms = parse_u32(
                    &next_val(&args, &mut i, "--peer-timeout-ms")?,
                    "--peer-timeout-ms",
                )?
            }
            "--switch-margin-pct" => {
                out.switch_margin_pct = parse_u32(
                    &next_val(&args, &mut i, "--switch-margin-pct")?,
                    "--switch-margin-pct",
                )?
            }
            "--dwell-ms" => {
                out.dwell_ms = parse_u32(&next_val(&args, &mut i, "--dwell-ms")?, "--dwell-ms")?
            }
            "--cooldown-ms" => {
                out.cooldown_ms =
                    parse_u32(&next_val(&args, &mut i, "--cooldown-ms")?, "--cooldown-ms")?
            }
            "--log-level" => out.log_level = next_val(&args, &mut i, "--log-level")?,
            "--log-file" => {
                out.log_file = Some(PathBuf::from(next_val(&args, &mut i, "--log-file")?))
            }
            "--log-max-bytes" => {
                out.log_max_bytes = parse_u32(
                    &next_val(&args, &mut i, "--log-max-bytes")?,
                    "--log-max-bytes",
                )? as u64
            }
            "--paired-file" => {
                out.paired_file = Some(PathBuf::from(next_val(&args, &mut i, "--paired-file")?))
            }
            "--run-ms" => {
                out.run_ms =
                    Some(parse_u32(&next_val(&args, &mut i, "--run-ms")?, "--run-ms")? as u64)
            }
            "--no-ui" => out.no_ui = true,
            other => return Err(format!("unknown argument: {other}")),
        }
        i += 1;
    }
    if out.control_port == 0 || out.audio_port == 0 || out.ui_port == 0 {
        return Err("ports must be 1..65535".into());
    }
    if out.ui_port == out.control_port
        || out.ui_port == out.audio_port
        || out.control_port == out.audio_port
    {
        return Err("control, audio, and ui ports must differ".into());
    }
    if out.audio_driver != "auto" && out.audio_driver != "wasapi" && out.audio_driver != "none" {
        return Err("audio-driver must be auto|wasapi|none".into());
    }
    if out.bt_driver != "auto" && out.bt_driver != "noop" && out.bt_driver != "windows" {
        return Err("bt-driver must be auto|noop|windows".into());
    }
    if out.device_id == 0 {
        out.device_id = peer_id_from_hostname(&hostname());
    }
    Ok(out)
}

fn hostname() -> String {
    std::env::var("COMPUTERNAME")
        .or_else(|_| std::env::var("HOSTNAME"))
        .unwrap_or_else(|_| "windows".into())
}

fn peer_id_from_hostname(name: &str) -> u32 {
    let mut hash: u32 = 0x811c_9dc5;
    for b in name.as_bytes() {
        hash ^= *b as u32;
        hash = hash.wrapping_mul(0x0100_0193);
    }
    hash &= 0x7fff_ffff;
    if hash == 0 {
        1
    } else {
        hash
    }
}

fn local_ip_string() -> String {
    if let Ok(sock) = UdpSocket::bind("0.0.0.0:0") {
        if sock.connect("1.1.1.1:53").is_ok() {
            if let Ok(addr) = sock.local_addr() {
                return addr.ip().to_string();
            }
        }
    }
    "0.0.0.0".into()
}

fn local_sweep_addrs() -> Vec<Ipv4Addr> {
    let mut out = Vec::new();
    let Ok(sock) = UdpSocket::bind("0.0.0.0:0") else {
        return out;
    };
    if sock.connect("1.1.1.1:53").is_err() {
        return out;
    }
    let Ok(local) = sock.local_addr() else {
        return out;
    };
    if let IpAddr::V4(ip) = local.ip() {
        if !ip.is_loopback() {
            let base = u32::from_be_bytes(ip.octets()) & 0xFFFF_FF00;
            for h in 1..=254u32 {
                out.push(Ipv4Addr::from(base | h));
            }
        }
    }
    out
}

fn format_ip(family: u8, ip: &[u8; 16]) -> String {
    match family {
        4 => format!("{}.{}.{}.{}", ip[0], ip[1], ip[2], ip[3]),
        6 => {
            let mut parts = Vec::with_capacity(8);
            for i in 0..8 {
                parts.push(format!(
                    "{:x}",
                    u16::from_be_bytes([ip[i * 2], ip[i * 2 + 1]])
                ));
            }
            parts.join(":")
        }
        _ => "?".into(),
    }
}

fn state_name(state: State) -> &'static str {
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

fn role_name(role: Role) -> &'static str {
    match role {
        Role::None => "NONE",
        Role::Candidate => "CANDIDATE",
        Role::Gateway => "GATEWAY",
    }
}

fn to_socket_addr(a: &Addr) -> Option<SocketAddr> {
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

fn from_socket_addr(a: SocketAddr) -> Addr {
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

struct WindowsHost {
    control: UdpSocket,
    audio_tx: mesh_audio_windows::tcp_audio::TcpAudioSender,
    audio: AudioPipeline,
    control_port: u16,
    broadcast_v4: [u8; 4],
    seeds: Vec<SocketAddr>,
    sweep_addrs: Vec<Ipv4Addr>,
    logger: Logger,
    last_emitted: Option<(State, Role, u32)>,
    last_route: Option<(State, Role, u32, u32, AudioRoutingMode)>,
}

impl Host for WindowsHost {
    fn send_packet(&mut self, dst: &Addr, packet: &[u8]) -> Result<(), Status> {
        if !dst.is_broadcast() && packet.len() > 5 && packet[5] == MessageType::Audio as u8 {
            let Some(addr) = to_socket_addr(dst) else {
                return Err(Status::Invalid);
            };
            return self.audio_tx.send(addr, packet).map_err(|_| Status::Io);
        }
        let sock = &self.control;
        if dst.is_broadcast() {
            let mut any_ok = false;
            let baddr = SocketAddr::new(IpAddr::V4(Ipv4Addr::from(self.broadcast_v4)), dst.port);
            if sock.send_to(packet, baddr).is_ok() {
                any_ok = true;
            }
            for seed in &self.seeds {
                let addr = if dst.port == self.control_port {
                    *seed
                } else {
                    SocketAddr::new(seed.ip(), dst.port)
                };
                if sock.send_to(packet, addr).is_ok() {
                    any_ok = true;
                }
            }
            let is_plain_hello = packet.len() > 6 && packet[5] == 0x01 && (packet[6] & 0x08) == 0;
            if is_plain_hello && !self.sweep_addrs.is_empty() && self.broadcast_v4[0] != 127 {
                if let Ok(sweep_sock) = UdpSocket::bind("0.0.0.0:0") {
                    let _ = sweep_sock.set_broadcast(true);
                    let _ = sweep_sock.set_nonblocking(true);
                    for ip in &self.sweep_addrs {
                        if sweep_sock
                            .send_to(packet, SocketAddr::new(IpAddr::V4(*ip), dst.port))
                            .is_ok()
                        {
                            any_ok = true;
                        }
                    }
                }
            }
            if any_ok {
                Ok(())
            } else {
                Err(Status::Io)
            }
        } else {
            let Some(addr) = to_socket_addr(dst) else {
                return Err(Status::Invalid);
            };
            sock.send_to(packet, addr)
                .map(|_| ())
                .map_err(|_| Status::Io)
        }
    }

    fn bt_connect(&mut self, endpoint: [u8; 6]) -> Result<(), Status> {
        self.logger.log(
            LogLevel::Info,
            "bt",
            &format!(
                "Windows Bluetooth request endpoint={:02x?} (system default audio endpoint; connect headset in Windows Settings if needed)",
                endpoint
            ),
        );
        Ok(())
    }

    fn bt_disconnect(&mut self) -> Result<(), Status> {
        self.logger.log(
            LogLevel::Info,
            "bt",
            "Windows Bluetooth disconnect is managed by Windows",
        );
        Ok(())
    }

    fn bt_write_pcm(
        &mut self,
        samples: &[i16],
        frames: usize,
        channels: u8,
        sample_rate: u32,
    ) -> Result<(), Status> {
        if let Err(e) = self
            .audio
            .write_program(samples, frames, channels, sample_rate)
        {
            self.logger
                .log(LogLevel::Error, "audio", &format!("sink write failed: {e}"));
        }
        Ok(())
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
            .apply_route(state, role, gateway_id, routing_mode);
        let gateway_text = gateway
            .and_then(to_socket_addr)
            .map(|a| a.to_string())
            .unwrap_or_else(|| "local".into());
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

    fn player_command_received(&mut self, command: PlayerCommand) {
        self.logger.log(
            LogLevel::Info,
            "player",
            &format!("received media command {}", command.as_str()),
        );
        #[cfg(windows)]
        {
            let vk: u8 = match command {
                PlayerCommand::Play => 0xB3,
                PlayerCommand::Pause => 0xB3,
                PlayerCommand::Next => 0xB0,
                PlayerCommand::Previous => 0xB1,
                PlayerCommand::Stop => 0xB2,
                PlayerCommand::Toggle => 0xB3,
            };
            unsafe {
                windows::Win32::UI::Input::KeyboardAndMouse::keybd_event(
                    vk,
                    0,
                    windows::Win32::UI::Input::KeyboardAndMouse::KEYBD_EVENT_FLAGS(0),
                    0,
                );
                windows::Win32::UI::Input::KeyboardAndMouse::keybd_event(
                    vk,
                    0,
                    windows::Win32::UI::Input::KeyboardAndMouse::KEYEVENTF_KEYUP,
                    0,
                );
            }
        }
        #[cfg(not(windows))]
        {
            let _ = command;
        }
    }

    fn log(&mut self, level: LogLevel, component: &str, message: &str) {
        self.logger.log(level, component, message);
    }
}

fn build_status(engine: &Engine<WindowsHost>) -> String {
    let snap = engine.snapshot();
    format!(
        "STATE {}\nROLE {}\nEPOCH {}\nGATEWAY {}\nPEERS {}\nTRUSTED {}\nBT_CAPABLE {}\nBT_CONNECTED {}\nBT_QUALITY {}\nELIGIBLE {}\nAUDIO_ROUTING {}\nAUDIO_MODE {}\nDEVICE_ID {}\nHOSTNAME {}\nCONTROL_PORT {}\nAUDIO_PORT {}\nLOCAL_IP {}\n",
        state_name(snap.state),
        role_name(snap.role),
        snap.epoch,
        snap.gateway_id,
        snap.peer_count,
        snap.trusted_count,
        if engine.config().bt_capable { 1 } else { 0 },
        if snap.bt_connected { 1 } else { 0 },
        snap.bt_link_quality_pct,
        if engine.gateway_eligible() { 1 } else { 0 },
        if engine.audio_routing_enabled() { 1 } else { 0 },
        engine.audio_routing_mode().as_str(),
        engine.config().device_id,
        hostname(),
        engine.config().control_port,
        engine.config().audio_port,
        local_ip_string()
    )
}

fn build_peers(engine: &Engine<WindowsHost>) -> String {
    engine
        .peers()
        .into_iter()
        .map(|peer| {
            format!(
                "PEER {} trusted={} join={} pairing_out={} bt={} quality={} role={} state={} family={} ip={} control={} audio={} latency_us={} name={}",
                peer.device_id,
                if peer.trusted { 1 } else { 0 },
                if peer.join_requested { 1 } else { 0 },
                if peer.pairing_out { 1 } else { 0 },
                if peer.bt_capable { 1 } else { 0 },
                peer.quality_pct,
                role_name(peer.role),
                state_name(peer.state),
                peer.family,
                format_ip(peer.family, &peer.ip),
                peer.control_port,
                peer.audio_port,
                peer.latency_us,
                peer.name
            )
        })
        .collect::<Vec<_>>()
        .join("\n")
}

fn handle_ui_request(
    req: UiRequest,
    engine: &mut Engine<WindowsHost>,
    logger: &Logger,
    now_us: u64,
) -> bool {
    match req {
        UiRequest::Refresh { reply } => {
            let data = RefreshData {
                status: build_status(engine),
                peers: build_peers(engine),
                logs: logger
                    .recent_lines(200)
                    .into_iter()
                    .map(|l| format!("LOG {l}"))
                    .collect::<Vec<_>>()
                    .join("\n"),
            };
            let _ = reply.send(data);
            false
        }
        UiRequest::Command { command, reply } => {
            let line = command.trim();
            let mut shutdown = false;
            let result = if line == "UP" {
                engine
                    .up()
                    .map(|_| "OK".to_string())
                    .unwrap_or_else(|e| format!("ERR up failed {e:?}"))
            } else if line == "DOWN" {
                engine
                    .down()
                    .map(|_| "OK".to_string())
                    .unwrap_or_else(|e| format!("ERR down failed {e:?}"))
            } else if line == "DISCOVER" || line == "SEARCH" {
                engine
                    .discover(now_us)
                    .map(|_| "OK".to_string())
                    .unwrap_or_else(|e| format!("ERR discover failed {e:?}"))
            } else if line == "TAKE_LEADER" || line == "TAKE_GATEWAY" {
                engine
                    .take_leader(now_us)
                    .map(|_| "OK".to_string())
                    .unwrap_or_else(|e| format!("ERR take_leader failed {e:?}"))
            } else if let Some(rest) = line.strip_prefix("AUDIO_ROUTE") {
                let m = rest.trim().to_ascii_lowercase();
                let target = match m.as_str() {
                    "auto" => Some(AudioRoutingMode::Auto),
                    "manual" => Some(AudioRoutingMode::Manual),
                    "off" => Some(AudioRoutingMode::Off),
                    "toggle" | "" => {
                        let next = match engine.audio_routing_mode() {
                            AudioRoutingMode::Auto => AudioRoutingMode::Manual,
                            AudioRoutingMode::Manual => AudioRoutingMode::Off,
                            AudioRoutingMode::Off => AudioRoutingMode::Auto,
                        };
                        Some(next)
                    }
                    _ => None,
                };
                match target {
                    Some(mode) => engine
                        .set_audio_routing_mode(mode, now_us)
                        .map(|_| "OK".to_string())
                        .unwrap_or_else(|e| format!("ERR audio_route failed {e:?}")),
                    None => "ERR invalid AUDIO_ROUTE".into(),
                }
            } else if let Some(rest) = line.strip_prefix("PLAYER") {
                let a = rest.trim().to_ascii_lowercase();
                let cmd = match a.as_str() {
                    "play" | "start" => Some(PlayerCommand::Play),
                    "pause" => Some(PlayerCommand::Pause),
                    "next" | "forward" => Some(PlayerCommand::Next),
                    "previous" | "prev" | "back" => Some(PlayerCommand::Previous),
                    "stop" => Some(PlayerCommand::Stop),
                    "toggle" | "play-pause" | "playpause" => Some(PlayerCommand::Toggle),
                    _ => None,
                };
                match cmd {
                    Some(c) => engine
                        .send_player_command(c, now_us)
                        .map(|_| "OK".to_string())
                        .unwrap_or_else(|e| format!("ERR player_command failed {e:?}")),
                    None => "ERR invalid PLAYER".into(),
                }
            } else if let Some(rest) = line.strip_prefix("PROMOTE") {
                match rest.trim().parse::<u32>() {
                    Ok(id) => engine
                        .request_promote(id, now_us)
                        .map(|_| "OK".to_string())
                        .unwrap_or_else(|e| format!("ERR promote failed {e:?}")),
                    Err(_) => "ERR PROMOTE device_id".into(),
                }
            } else if let Some(rest) = line.strip_prefix("ACCEPT") {
                match rest.trim().parse::<u32>() {
                    Ok(id) => engine
                        .accept_device(id, now_us)
                        .map(|_| "OK".to_string())
                        .unwrap_or_else(|e| format!("ERR accept failed {e:?}")),
                    Err(_) => "ERR ACCEPT device_id".into(),
                }
            } else if let Some(rest) = line.strip_prefix("REJECT") {
                match rest.trim().parse::<u32>() {
                    Ok(id) => engine
                        .reject_device(id, now_us)
                        .map(|_| "OK".to_string())
                        .unwrap_or_else(|e| format!("ERR reject failed {e:?}")),
                    Err(_) => "ERR REJECT device_id".into(),
                }
            } else if let Some(rest) = line.strip_prefix("UNPAIR") {
                match rest.trim().parse::<u32>() {
                    Ok(id) => engine
                        .unpair_device(id, now_us)
                        .map(|_| "OK".to_string())
                        .unwrap_or_else(|e| format!("ERR unpair failed {e:?}")),
                    Err(_) => "ERR UNPAIR device_id".into(),
                }
            } else if line == "CLEAR_LOGS" {
                logger.clear();
                "OK".into()
            } else if line == "PING" {
                "PONG".into()
            } else if line == "SHUTDOWN" {
                shutdown = true;
                "OK".into()
            } else if line == "START_DAEMON" {
                "ERR daemon is already running".into()
            } else {
                format!("ERR unknown command: {line}")
            };
            let _ = reply.send(result);
            shutdown
        }
    }
}

fn default_log_path() -> PathBuf {
    if let Ok(dir) = std::env::var("LOCALAPPDATA") {
        if !dir.is_empty() {
            return PathBuf::from(dir).join("MeshAudio").join("mesh-audio.log");
        }
    }
    std::env::temp_dir()
        .join("mesh-audio")
        .join("mesh-audio.log")
}

fn main() {
    let args = match parse_args() {
        Ok(a) => a,
        Err(e) => {
            eprintln!("error: {e}");
            std::process::exit(2);
        }
    };
    let log_level = match LogLevel::parse(&args.log_level) {
        Some(l) => l,
        None => {
            eprintln!("error: invalid log level: {}", args.log_level);
            std::process::exit(2);
        }
    };
    let log_path = args.log_file.clone().unwrap_or_else(default_log_path);
    let logger = match Logger::new(log_level, Some(log_path.clone()), args.log_max_bytes) {
        Ok(l) => l,
        Err(e) => {
            eprintln!("error: {e}");
            std::process::exit(1);
        }
    };
    logger.log(
        LogLevel::Info,
        "main",
        &format!(
            "starting mesh-audio-windows device_id={} control_port={} audio_port={} ui_port={} bt_capable={} audio_driver={} log={}",
            args.device_id,
            args.control_port,
            args.audio_port,
            args.ui_port,
            args.bt_capable,
            args.audio_driver,
            log_path.display()
        ),
    );

    let audio_driver = if args.audio_driver == "auto" {
        if cfg!(windows) {
            "wasapi".to_string()
        } else {
            "none".to_string()
        }
    } else {
        args.audio_driver.clone()
    };
    let audio_pipeline = AudioPipeline::new(audio_driver.clone(), logger.clone());
    let audio_transport = match TcpAudioTransport::bind(&args.bind_ip, args.audio_port) {
        Ok(t) => t,
        Err(e) => {
            eprintln!("error: {e}");
            std::process::exit(1);
        }
    };
    let control_sock = match UdpSocket::bind(format!("{}:{}", args.bind_ip, args.control_port)) {
        Ok(s) => s,
        Err(e) => {
            eprintln!(
                "error: bind control UDP {}:{} failed: {e}",
                args.bind_ip, args.control_port
            );
            std::process::exit(1);
        }
    };
    if let Err(e) = control_sock.set_nonblocking(true) {
        eprintln!("error: control nonblocking: {e}");
        std::process::exit(1);
    }
    let _ = control_sock.set_broadcast(true);
    let control_host = control_sock.try_clone().expect("clone control socket");
    let host = WindowsHost {
        control: control_host,
        audio_tx: audio_transport.sender(),
        audio: audio_pipeline.clone(),
        control_port: args.control_port,
        broadcast_v4: args.broadcast_ip,
        seeds: args.peers.clone(),
        sweep_addrs: local_sweep_addrs(),
        logger: logger.clone(),
        last_emitted: None,
        last_route: None,
    };
    let config = Config {
        device_id: args.device_id,
        control_port: args.control_port,
        audio_port: args.audio_port,
        bt_capable: args.bt_capable,
        bt_endpoint: args.bt_endpoint,
        heartbeat_ms: args.heartbeat_ms,
        peer_timeout_ms: args.peer_timeout_ms,
        switch_margin_pct: args.switch_margin_pct,
        dwell_ms: args.dwell_ms,
        cooldown_ms: args.cooldown_ms,
    };
    let mut engine = match Engine::new(config, host) {
        Ok(e) => e,
        Err(e) => {
            logger.log(
                LogLevel::Error,
                "main",
                &format!("engine create failed: {e:?}"),
            );
            std::process::exit(1);
        }
    };
    let paired_path = args
        .paired_file
        .clone()
        .unwrap_or_else(|| paired::default_paired_path(args.device_id));
    let paired_ids = paired::load_paired(&paired_path);
    for id in paired_ids {
        let _ = engine.add_paired_device(id);
    }
    logger.log(
        LogLevel::Info,
        "paired",
        &format!("loaded paired devices from {}", paired_path.display()),
    );
    let _ = engine.set_local_name(&hostname());
    if args.bt_capable {
        engine.set_bt_device_info(args.bt_endpoint, &args.bt_name);
    }
    if let Err(e) = engine.up() {
        logger.log(LogLevel::Warn, "lifecycle", &format!("up failed: {e:?}"));
    }
    if args.bt_capable {
        let _ = engine.on_bt_link(true, args.bt_endpoint, -50, args.bt_quality, 0);
    }

    let (ui_tx, ui_rx) = mpsc::channel::<UiRequest>();
    if !args.no_ui {
        match bind_ui_server(args.ui_port) {
            Ok(listener) => spawn_ui_server(listener, ui_tx, logger.clone()),
            Err(e) => {
                logger.log(LogLevel::Error, "ui", &e);
                eprintln!("error: {e}");
            }
        }
    }

    let start = Instant::now();
    let mut shutdown_requested = false;
    let mut last_paired_check_us = 0u64;
    let mut saved_trusted: Vec<u32> = engine
        .trusted_devices()
        .into_iter()
        .filter(|id| *id != args.device_id)
        .collect();
    let mut buf = [0u8; 2048];
    loop {
        let now_us = start.elapsed().as_micros() as u64;
        loop {
            match control_sock.recv_from(&mut buf) {
                Ok((n, src)) => {
                    let addr = from_socket_addr(src);
                    let _ = engine.recv_packet(&addr, &buf[..n], now_us);
                }
                Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => break,
                Err(e) if e.kind() == std::io::ErrorKind::Interrupted => continue,
                Err(_) => break,
            }
        }
        audio_transport.poll_accept();
        for (src, packet) in audio_transport.drain_received() {
            let addr = from_socket_addr(src);
            let _ = engine.recv_packet(&addr, &packet, now_us);
        }
        for chunk in audio_pipeline.drain_capture() {
            let _ = engine.on_capture_pcm(
                &chunk.samples,
                chunk.frames,
                chunk.channels,
                chunk.rate,
                now_us,
            );
        }
        let _ = engine.tick(now_us);
        while let Ok(req) = ui_rx.try_recv() {
            if handle_ui_request(req, &mut engine, &logger, now_us) {
                shutdown_requested = true;
            }
        }
        if now_us.saturating_sub(last_paired_check_us) >= 500_000 {
            last_paired_check_us = now_us;
            let trusted: Vec<u32> = engine
                .trusted_devices()
                .into_iter()
                .filter(|id| *id != args.device_id)
                .collect();
            if trusted != saved_trusted {
                match paired::save_paired(&paired_path, &trusted) {
                    Ok(()) => saved_trusted = trusted,
                    Err(e) => logger.log(LogLevel::Error, "paired", &e),
                }
            }
        }
        if shutdown_requested {
            break;
        }
        if let Some(run_ms) = args.run_ms {
            if start.elapsed().as_millis() as u64 >= run_ms {
                break;
            }
        }
        std::thread::sleep(Duration::from_millis(5));
    }
    let now_us = start.elapsed().as_micros() as u64;
    let _ = engine.down();
    let _ = engine.tick(now_us.saturating_add(1));
    audio_pipeline.shutdown();
    drop(audio_transport);
    logger.log(
        LogLevel::Info,
        "main",
        &format!("exiting uptime_ms={}", now_us / 1000),
    );
}
