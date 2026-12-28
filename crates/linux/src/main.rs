mod audio;
mod host;
mod ipc;
mod logging;
mod paired;
mod tcp_audio;

use std::net::{Ipv4Addr, SocketAddr, UdpSocket};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{mpsc, Arc, Mutex};
use std::time::{Duration, Instant};

use audio::{AudioConfig, AudioPipeline};
use host::{from_socket_addr, parse_mac, BtDriver, LinuxHost};
use ipc::{IpcServer, Request};
use logging::Logger;
use mesh_audio_core::{AudioRoutingMode, Config, Engine, LogLevel};
use tcp_audio::TcpAudioTransport;

struct Args {
    device_id: u32,
    control_port: u16,
    audio_port: u16,
    bt_capable: bool,
    bt_endpoint: [u8; 6],
    bt_name: String,
    bt_driver: String,
    bt_quality: u8,
    heartbeat_ms: u32,
    peer_timeout_ms: u32,
    switch_margin_pct: u32,
    dwell_ms: u32,
    cooldown_ms: u32,
    bind_ip: String,
    broadcast_ip: [u8; 4],
    peers: Vec<SocketAddr>,
    audio_driver: String,
    pulse_source: Option<String>,
    pulse_sink: String,
    virtual_audio: Option<String>,
    sample_rate: u32,
    channels: u8,
    run_ms: Option<u64>,
    log_level: String,
    log_file: Option<PathBuf>,
    log_max_bytes: u64,
    ipc_socket: Option<PathBuf>,
    no_ipc: bool,
    paired_file: Option<PathBuf>,
}

impl Default for Args {
    fn default() -> Self {
        Self {
            device_id: 0,
            control_port: 47100,
            audio_port: 47101,
            bt_capable: false,
            bt_endpoint: [0u8; 6],
            bt_name: String::new(),
            bt_driver: "auto".into(),
            bt_quality: 100,
            heartbeat_ms: 1000,
            peer_timeout_ms: 3000,
            switch_margin_pct: 15,
            dwell_ms: 3000,
            cooldown_ms: 30000,
            bind_ip: "0.0.0.0".into(),
            broadcast_ip: [255, 255, 255, 255],
            peers: Vec::new(),
            audio_driver: "auto".into(),
            pulse_source: None,
            pulse_sink: "@DEFAULT_SINK@".into(),
            virtual_audio: None,
            sample_rate: 48000,
            channels: 2,
            run_ms: None,
            log_level: "info".into(),
            log_file: None,
            log_max_bytes: 2 * 1024 * 1024,
            ipc_socket: None,
            no_ipc: false,
            paired_file: None,
        }
    }
}

static TERMINATE_REQUESTED: AtomicBool = AtomicBool::new(false);
const SIGHUP: i32 = 1;
const SIGINT: i32 = 2;
const SIGTERM: i32 = 15;
const SIG_IGN: usize = 1;

extern "C" {
    fn signal(signum: i32, handler: usize) -> usize;
}

extern "C" fn on_terminate_signal(signum: i32) {
    let _ = signum;
    TERMINATE_REQUESTED.store(true, Ordering::SeqCst);
}

fn install_signal_handlers() {
    unsafe {
        // Daemon should survive terminal hangup; terminate cleanly on INT/TERM.
        signal(SIGHUP, SIG_IGN);
        signal(SIGINT, on_terminate_signal as *const () as usize);
        signal(SIGTERM, on_terminate_signal as *const () as usize);
    }
}

fn default_paired_path(device_id: u32) -> PathBuf {
    paired::default_paired_path(device_id)
}

fn hostname() -> String {
    if let Ok(s) = std::fs::read_to_string("/proc/sys/kernel/hostname") {
        let t = s.trim();
        if !t.is_empty() {
            return t.to_string();
        }
    }
    if let Ok(h) = std::env::var("HOSTNAME") {
        if !h.trim().is_empty() {
            return h.trim().to_string();
        }
    }
    "mesh-audio".to_string()
}

fn peer_id_from_hostname(name: &str) -> u32 {
    let mut h: u32 = 0x811c_9dc5;
    for b in name.trim().as_bytes() {
        h ^= *b as u32;
        h = h.wrapping_mul(0x0100_0193);
    }
    let id = h & 0x7FFF_FFFF;
    if id == 0 {
        1
    } else {
        id
    }
}

fn default_ipc_path() -> PathBuf {
    if let Ok(dir) = std::env::var("XDG_RUNTIME_DIR") {
        if !dir.is_empty() {
            return PathBuf::from(dir).join("mesh-audio").join("control.sock");
        }
    }
    PathBuf::from("/tmp")
        .join("mesh-audio")
        .join("control.sock")
}

fn usage() {
    println!(
        "mesh-audio-linux [options]\n\
         --device-id N (default: hostname hash)\n\
         --control-port N (default 47100)\n\
         --audio-port N (default 47101)\n\
         --bt-capable\n\
         --bt-endpoint XX:XX:XX:XX:XX:XX --bt-name NAME\n\
         --bt-driver auto|noop|bluetoothctl\n\
         --bt-quality 0..100\n\
         --heartbeat-ms N --peer-timeout-ms N --switch-margin-pct N --dwell-ms N --cooldown-ms N\n\
         --bind-ip ADDR --broadcast-ip A.B.C.D --peer ADDR:PORT (repeatable)\n\
         --audio-driver auto|pipewire|pulse|none --pulse-source NAME --pulse-sink NAME\n\
         --virtual-audio PREFIX\n\
         --sample-rate HZ --channels 1|2 --run-ms N\n\
         --log-level error|warn|info|debug|trace --log-file PATH --log-max-bytes N\n\
         --ipc-socket PATH --no-ipc --paired-file PATH"
    );
}

fn next_val(args: &[String], i: &mut usize, name: &str) -> Result<String, String> {
    *i += 1;
    args.get(*i)
        .cloned()
        .ok_or_else(|| format!("missing value for {name}"))
}

fn parse_u32(s: &str, name: &str) -> Result<u32, String> {
    s.parse::<u32>().map_err(|_| format!("invalid {name}: {s}"))
}

fn parse_args() -> Result<Args, String> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let mut out = Args::default();
    let mut i = 0;
    while i < args.len() {
        match args[i].as_str() {
            "-h" | "--help" => {
                usage();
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
            "--bt-capable" => out.bt_capable = true,
            "--bt-endpoint" => {
                out.bt_endpoint = parse_mac(&next_val(&args, &mut i, "--bt-endpoint")?)?;
            }
            "--bt-name" => out.bt_name = next_val(&args, &mut i, "--bt-name")?,
            "--bt-driver" => out.bt_driver = next_val(&args, &mut i, "--bt-driver")?,
            "--bt-quality" => {
                out.bt_quality =
                    parse_u32(&next_val(&args, &mut i, "--bt-quality")?, "--bt-quality")? as u8
            }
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
            "--audio-driver" => out.audio_driver = next_val(&args, &mut i, "--audio-driver")?,
            "--pulse-source" => out.pulse_source = Some(next_val(&args, &mut i, "--pulse-source")?),
            "--pulse-sink" => out.pulse_sink = next_val(&args, &mut i, "--pulse-sink")?,
            "--virtual-audio" => {
                out.virtual_audio = Some(next_val(&args, &mut i, "--virtual-audio")?)
            }
            "--sample-rate" => {
                out.sample_rate =
                    parse_u32(&next_val(&args, &mut i, "--sample-rate")?, "--sample-rate")?
            }
            "--channels" => {
                out.channels =
                    parse_u32(&next_val(&args, &mut i, "--channels")?, "--channels")? as u8
            }
            "--run-ms" => {
                out.run_ms =
                    Some(parse_u32(&next_val(&args, &mut i, "--run-ms")?, "--run-ms")? as u64)
            }
            "--paired-file" => {
                out.paired_file = Some(PathBuf::from(next_val(&args, &mut i, "--paired-file")?))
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
            "--ipc-socket" => {
                out.ipc_socket = Some(PathBuf::from(next_val(&args, &mut i, "--ipc-socket")?))
            }
            "--no-ipc" => out.no_ipc = true,
            other => return Err(format!("unknown argument: {other}")),
        }
        i += 1;
    }
    if out.channels != 1 && out.channels != 2 {
        return Err("channels must be 1 or 2".into());
    }
    if out.sample_rate == 0 || out.sample_rate > u16::MAX as u32 {
        return Err("sample rate must be 1..65535".into());
    }
    if out.bt_quality > 100 {
        return Err("bt-quality must be 0..100".into());
    }
    if out.device_id == 0 {
        out.device_id = peer_id_from_hostname(&hostname());
    }
    Ok(out)
}

fn local_ip_string() -> String {
    if let Ok(sock) = UdpSocket::bind("0.0.0.0:0") {
        if sock.connect("1.1.1.1:53").is_ok() {
            if let Ok(addr) = sock.local_addr() {
                return addr.ip().to_string();
            }
        }
    }
    "0.0.0.0".to_string()
}

fn local_sweep_addrs() -> Vec<Ipv4Addr> {
    let mut out = Vec::new();
    let Ok(output) = Command::new("ip")
        .args(["-4", "-o", "addr", "show", "scope", "global"])
        .output()
    else {
        return out;
    };
    let text = String::from_utf8_lossy(&output.stdout);
    for line in text.lines() {
        let tokens: Vec<&str> = line.split_whitespace().collect();
        let Some(idx) = tokens.iter().position(|t| *t == "inet") else {
            continue;
        };
        let Some(cidr) = tokens.get(idx + 1) else {
            continue;
        };
        let Some((ip_s, prefix_s)) = cidr.split_once('/') else {
            continue;
        };
        let Ok(ip) = ip_s.parse::<Ipv4Addr>() else {
            continue;
        };
        let Ok(prefix) = prefix_s.parse::<u32>() else {
            continue;
        };
        let prefix = prefix.min(24);
        let bits = ip.octets();
        let ip_u32 = u32::from_be_bytes(bits);
        let mask = if prefix == 0 {
            0
        } else {
            u32::MAX << (32 - prefix)
        };
        let network = ip_u32 & mask;
        let host_count = (1u64 << (32 - prefix)) - 2;
        if host_count > 1024 {
            let base = ip_u32 & 0xFFFF_FF00;
            for h in 1..=254u32 {
                out.push(Ipv4Addr::from(base | h));
            }
        } else {
            for h in 1..=host_count as u32 {
                out.push(Ipv4Addr::from(network | h));
            }
        }
    }
    out.sort_unstable();
    out.dedup();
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
        _ => "?".to_string(),
    }
}

fn handle_ipc_request(
    engine: &mut Engine<LinuxHost>,
    logger: &Logger,
    log_file: Option<&Path>,
    ipc_path: &Path,
    req: Request,
    now_us: u64,
) -> (String, bool) {
    let mut shutdown = false;
    let body = match req {
        Request::Status => {
            let snap = engine.snapshot();
            let log_path = log_file
                .map(|p| p.display().to_string())
                .unwrap_or_else(|| "(stderr only)".to_string());
            format!(
                "STATE {}\nROLE {}\nEPOCH {}\nGATEWAY {}\nPEERS {}\nTRUSTED {}\nBT_CAPABLE {}\nBT_CONNECTED {}\nBT_QUALITY {}\nELIGIBLE {}\nAUDIO_ROUTING {}\nAUDIO_MODE {}\nDEVICE_ID {}\nHOSTNAME {}\nCONTROL_PORT {}\nAUDIO_PORT {}\nLOCAL_IP {}\nLOG_FILE {}\nIPC_SOCKET {}",
                host::state_name(snap.state),
                host::role_name(snap.role),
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
                local_ip_string(),
                log_path,
                ipc_path.display()
            )
        }
        Request::Peers => engine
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
                    host::role_name(peer.role),
                    host::state_name(peer.state),
                    peer.family,
                    format_ip(peer.family, &peer.ip),
                    peer.control_port,
                    peer.audio_port,
                    peer.latency_us,
                    peer.name
                )
            })
            .collect::<Vec<_>>()
            .join("\n"),
        Request::Up => match engine.up() {
            Ok(()) => {
                logger.log(LogLevel::Info, "ipc", "up requested");
                "OK".to_string()
            }
            Err(e) => format!("ERR up failed {e:?}"),
        },
        Request::Down => match engine.down() {
            Ok(()) => {
                logger.log(LogLevel::Info, "ipc", "down requested");
                "OK".to_string()
            }
            Err(e) => format!("ERR down failed {e:?}"),
        },
        Request::Discover => match engine.discover(now_us) {
            Ok(()) => {
                logger.log(LogLevel::Info, "ipc", "discover requested");
                "OK".to_string()
            }
            Err(e) => format!("ERR discover failed {e:?}"),
        },
        Request::AudioRoute(mode) => {
            let target = mode.unwrap_or_else(|| match engine.audio_routing_mode() {
                AudioRoutingMode::Auto => AudioRoutingMode::Manual,
                AudioRoutingMode::Manual => AudioRoutingMode::Off,
                AudioRoutingMode::Off => AudioRoutingMode::Auto,
            });
            match engine.set_audio_routing_mode(target, now_us) {
                Ok(()) => {
                    logger.log(
                        LogLevel::Info,
                        "ipc",
                        &format!("audio routing mode requested={}", target.as_str()),
                    );
                    "OK".to_string()
                }
                Err(e) => format!("ERR audio_route failed {e:?}"),
            }
        }
        Request::PlayerCommand(command) => match engine.send_player_command(command, now_us) {
            Ok(()) => {
                logger.log(
                    LogLevel::Info,
                    "ipc",
                    &format!("player command requested {}", command.as_str()),
                );
                "OK".to_string()
            }
            Err(e) => format!("ERR player_command failed {e:?}"),
        },
        Request::Promote(device_id) => match engine.request_promote(device_id, now_us) {
            Ok(()) => {
                logger.log(
                    LogLevel::Info,
                    "ipc",
                    &format!("promote requested device_id={device_id}"),
                );
                "OK".to_string()
            }
            Err(e) => format!("ERR promote failed {e:?}"),
        },
        Request::TakeLeader => match engine.take_leader(now_us) {
            Ok(()) => {
                logger.log(LogLevel::Info, "ipc", "take leader requested");
                "OK".to_string()
            }
            Err(e) => format!("ERR take_leader failed {e:?}"),
        },
        Request::Accept(device_id) => match engine.accept_device(device_id, now_us) {
            Ok(()) => {
                logger.log(
                    LogLevel::Info,
                    "ipc",
                    &format!("accept requested device_id={device_id}"),
                );
                "OK".to_string()
            }
            Err(e) => format!("ERR accept failed {e:?}"),
        },
        Request::Reject(device_id) => match engine.reject_device(device_id, now_us) {
            Ok(()) => {
                logger.log(
                    LogLevel::Info,
                    "ipc",
                    &format!("reject requested device_id={device_id}"),
                );
                "OK".to_string()
            }
            Err(e) => format!("ERR reject failed {e:?}"),
        },
        Request::Unpair(device_id) => match engine.unpair_device(device_id, now_us) {
            Ok(()) => {
                logger.log(
                    LogLevel::Info,
                    "ipc",
                    &format!("unpair requested device_id={device_id}"),
                );
                "OK".to_string()
            }
            Err(e) => format!("ERR unpair failed {e:?}"),
        },
        Request::Logs(max) => logger
            .recent_lines(max)
            .into_iter()
            .map(|line| format!("LOG {line}"))
            .collect::<Vec<_>>()
            .join("\n"),
        Request::ClearLogs => {
            logger.clear();
            logger.log(LogLevel::Info, "ipc", "logs cleared");
            "OK".to_string()
        }
        Request::SetBt {
            connected,
            quality,
            rssi,
            endpoint,
        } => match engine.on_bt_link(
            connected,
            endpoint.unwrap_or([0u8; 6]),
            rssi,
            quality,
            now_us,
        ) {
            Ok(()) => {
                logger.log(
                    LogLevel::Info,
                    "ipc",
                    &format!(
                        "set bt link connected={} quality={} rssi={} endpoint={}",
                        connected,
                        quality,
                        rssi,
                        endpoint
                            .map(host::format_mac)
                            .unwrap_or_else(|| "unchanged".into())
                    ),
                );
                "OK".to_string()
            }
            Err(e) => format!("ERR set_bt failed {e:?}"),
        },
        Request::SetEndpoint(ep) => match engine.on_endpoint_changed(ep, now_us) {
            Ok(()) => {
                logger.log(
                    LogLevel::Info,
                    "ipc",
                    &format!("set endpoint {}", host::format_mac(ep)),
                );
                "OK".to_string()
            }
            Err(e) => format!("ERR set_endpoint failed {e:?}"),
        },
        Request::Ping => "PONG".to_string(),
        Request::Shutdown => {
            shutdown = true;
            logger.log(LogLevel::Info, "ipc", "shutdown requested");
            "OK".to_string()
        }
        Request::Invalid(msg) => format!("ERR invalid request: {msg}"),
    };
    (body, shutdown)
}

fn main() {
    let mut args = match parse_args() {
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
    let logger = match Logger::new(log_level, args.log_file.clone(), args.log_max_bytes) {
        Ok(l) => l,
        Err(e) => {
            eprintln!("error: {e}");
            std::process::exit(1);
        }
    };
    if !args.bt_capable && args.bt_driver == "auto" && host::bluetooth_adapter_present() {
        args.bt_capable = true;
        logger.log(
            LogLevel::Info,
            "bt",
            "auto-detected Bluetooth adapter; enabling Bluetooth capability",
        );
    }
    if args.bt_capable && args.bt_endpoint == [0u8; 6] {
        if let Some((endpoint, name)) = host::detect_connected_bt_audio() {
            args.bt_endpoint = endpoint;
            if args.bt_name.is_empty() {
                args.bt_name = name;
            }
            logger.log(
                LogLevel::Info,
                "bt",
                &format!(
                    "detected connected Bluetooth audio device {} ({})",
                    host::format_mac(endpoint),
                    args.bt_name
                ),
            );
        }
    }
    if args.bt_capable && args.bt_endpoint != [0u8; 6] && args.bt_name.is_empty() {
        if let Some(name) = host::bluetooth_device_name(args.bt_endpoint) {
            args.bt_name = name;
        }
    }
    let requested_driver = match args.audio_driver.as_str() {
        "auto" => {
            let has_runtime = std::env::var_os("PIPEWIRE_RUNTIME_DIR").is_some()
                || std::env::var("XDG_RUNTIME_DIR")
                    .map(|d| Path::new(&d).join("pipewire-0").exists())
                    .unwrap_or(false)
                || args.virtual_audio.is_some();
            if has_runtime { "pipewire" } else { "none" }.to_string()
        }
        "none" | "pulse" | "pipewire" => args.audio_driver.clone(),
        other => {
            eprintln!("error: unknown audio driver: {other}");
            std::process::exit(2);
        }
    };
    let audio_driver = if args.virtual_audio.is_some() && requested_driver == "none" {
        "pipewire".to_string()
    } else {
        requested_driver
    };
    let audio_pipeline = AudioPipeline::new(
        AudioConfig {
            device_id: args.device_id,
            driver: audio_driver.clone(),
            sample_rate: args.sample_rate,
            channels: args.channels,
            virtual_name: args.virtual_audio.clone(),
            bt_sink: args.pulse_sink.clone(),
            pulse_source: args.pulse_source.clone(),
            pulse_sink: args.pulse_sink.clone(),
        },
        logger.clone(),
    );
    if args.bt_capable {
        audio_pipeline.set_bt_endpoint(args.bt_endpoint);
    }
    let paired_path = args
        .paired_file
        .clone()
        .unwrap_or_else(|| default_paired_path(args.device_id));
    let paired_ids = paired::load_paired(&paired_path);
    logger.log(
        LogLevel::Info,
        "paired",
        &format!(
            "loaded {} paired device(s) from {}",
            paired_ids.len(),
            paired_path.display()
        ),
    );
    logger.log(
        LogLevel::Info,
        "main",
        &format!(
            "starting mesh-audio-linux device_id={} hostname={} control_port={} audio_port={} bt_capable={} bt_endpoint={} bt_driver={} audio_driver={} seeds={}",
            args.device_id,
            hostname(),
            args.control_port,
            args.audio_port,
            args.bt_capable,
            host::format_mac(args.bt_endpoint),
            args.bt_driver,
            audio_driver,
            args.peers.len()
        ),
    );
    let ipc_path = if args.no_ipc {
        None
    } else {
        Some(args.ipc_socket.clone().unwrap_or_else(default_ipc_path))
    };
    let mut ipc_server = match ipc_path.as_ref() {
        Some(path) => match IpcServer::bind(path) {
            Ok(server) => {
                logger.log(
                    LogLevel::Info,
                    "ipc",
                    &format!("listening socket={}", path.display()),
                );
                Some(server)
            }
            Err(e) => {
                logger.log(
                    LogLevel::Error,
                    "ipc",
                    &format!("bind socket={} failed: {e}", path.display()),
                );
                eprintln!("error: ipc bind {}: {e}", path.display());
                None
            }
        },
        None => None,
    };
    let control_sock = match UdpSocket::bind(format!("{}:{}", args.bind_ip, args.control_port)) {
        Ok(s) => s,
        Err(e) => {
            logger.log(
                LogLevel::Error,
                "transport",
                &format!(
                    "control bind {}:{} failed: {e}",
                    args.bind_ip, args.control_port
                ),
            );
            eprintln!("error: control bind: {e}");
            std::process::exit(1);
        }
    };
    let audio_transport = match TcpAudioTransport::bind(&args.bind_ip, args.audio_port) {
        Ok(t) => t,
        Err(e) => {
            logger.log(LogLevel::Error, "transport", &e);
            eprintln!("error: {e}");
            std::process::exit(1);
        }
    };
    logger.log(
        LogLevel::Info,
        "transport",
        &format!(
            "bound control={}:{} (udp) audio={}:{} (tcp) broadcast={:?}",
            args.bind_ip, args.control_port, args.bind_ip, args.audio_port, args.broadcast_ip
        ),
    );
    if let Err(e) = control_sock.set_nonblocking(true) {
        eprintln!("error: set_nonblocking: {e}");
        std::process::exit(1);
    }
    if let Err(e) = control_sock.set_broadcast(true) {
        logger.log(
            LogLevel::Warn,
            "transport",
            &format!("set_broadcast failed: {e}"),
        );
        eprintln!("error: set_broadcast: {e}");
    }
    let control_host = control_sock.try_clone().expect("clone control socket");
    let bt_driver = match args.bt_driver.as_str() {
        "noop" => BtDriver::Noop,
        "bluetoothctl" => BtDriver::Bluetoothctl,
        "auto" if args.bt_capable => BtDriver::Bluetoothctl,
        "auto" => BtDriver::Noop,
        other => {
            eprintln!("error: unknown bt driver: {other}");
            std::process::exit(2);
        }
    };
    let host = LinuxHost {
        control: control_host,
        audio_tx: audio_transport.sender(),
        audio: audio_pipeline.clone(),
        control_port: args.control_port,
        broadcast_v4: args.broadcast_ip,
        seeds: args.peers.clone(),
        sweep_addrs: local_sweep_addrs(),
        bt_driver,
        bt_endpoint: args.bt_endpoint,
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
            eprintln!("error: engine create: {e:?}");
            std::process::exit(1);
        }
    };
    install_signal_handlers();
    let start = Instant::now();
    if args.bt_capable {
        engine.set_bt_device_info(args.bt_endpoint, &args.bt_name);
    }
    if let Err(e) = engine.set_local_name(&hostname()) {
        logger.log(
            LogLevel::Warn,
            "lifecycle",
            &format!("set local name failed: {e:?}"),
        );
    }
    for id in &paired_ids {
        let _ = engine.add_paired_device(*id);
    }
    let mut saved_trusted: Vec<u32> = engine
        .trusted_devices()
        .into_iter()
        .filter(|id| *id != args.device_id)
        .collect();
    if let Err(e) = paired::save_paired(&paired_path, &saved_trusted) {
        logger.log(LogLevel::Error, "paired", &e);
    }
    if let Err(e) = engine.up() {
        logger.log(LogLevel::Error, "main", &format!("engine up failed: {e:?}"));
        eprintln!("error: engine up: {e:?}");
        std::process::exit(1);
    }
    if args.bt_capable {
        let now_us = start.elapsed().as_micros() as u64;
        let linked = args.bt_endpoint != [0u8; 6];
        let (linked, rssi, quality) = if bt_driver == BtDriver::Noop {
            if linked {
                (true, -50, args.bt_quality)
            } else {
                (false, -100, 0)
            }
        } else {
            match host::bluetooth_link_sample(args.bt_endpoint) {
                Some((true, Some(r))) => (true, r, host::rssi_to_quality(r)),
                Some((true, None)) => (true, -50, args.bt_quality),
                _ => (false, -100, 0),
            }
        };
        let result = engine.on_bt_link(linked, args.bt_endpoint, rssi, quality, now_us);
        if let Err(e) = result {
            logger.log(
                LogLevel::Error,
                "bt",
                &format!("initial bt link failed: {e:?}"),
            );
            eprintln!("error: on_bt_link: {e:?}");
        }
    }
    let bt_monitor_endpoint = Arc::new(Mutex::new(args.bt_endpoint));
    let bt_monitor_ep = bt_monitor_endpoint.clone();
    let bt_fallback_quality = args.bt_quality;
    let bt_monitor_enabled = args.bt_capable && bt_driver != BtDriver::Noop;
    let (bt_tx, bt_rx) = mpsc::channel();
    std::thread::spawn(move || loop {
        std::thread::sleep(Duration::from_secs(2));
        if !bt_monitor_enabled {
            continue;
        }
        let ep = bt_monitor_ep.lock().map(|v| *v).unwrap_or([0u8; 6]);
        if ep == [0u8; 6] {
            continue;
        }
        if let Some((connected, rssi)) = host::bluetooth_link_sample(ep) {
            let (rssi_dbm, quality) = if connected {
                match rssi {
                    Some(r) => (r, host::rssi_to_quality(r)),
                    None => (-50, bt_fallback_quality),
                }
            } else {
                (-100, 0)
            };
            let _ = bt_tx.send((connected, rssi_dbm, quality));
        }
    });
    let mut buf = [0u8; 2048];
    let mut shutdown_requested = false;
    let mut last_bt_sample: Option<(bool, i8, u8)> = None;
    let mut last_paired_check_us = 0u64;
    let mut last_audio_sync_us = 0u64;
    let mut last_route_key = (0u32, 0u32, 0u32);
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
        let snap = engine.snapshot();
        let (bt_capable, bt_endpoint) = {
            let cfg = engine.config();
            (cfg.bt_capable, cfg.bt_endpoint)
        };
        if let Ok(mut ep) = bt_monitor_endpoint.lock() {
            *ep = if bt_capable { bt_endpoint } else { [0u8; 6] };
        }
        let mut latest_bt_sample = None;
        while let Ok(sample) = bt_rx.try_recv() {
            latest_bt_sample = Some(sample);
        }
        if let Some(sample) = latest_bt_sample {
            if last_bt_sample != Some(sample) {
                last_bt_sample = Some(sample);
                if bt_capable && bt_endpoint != [0u8; 6] {
                    let (connected, rssi, quality) = sample;
                    let _ = engine.on_bt_link(connected, bt_endpoint, rssi, quality, now_us);
                }
            }
        }
        if bt_capable {
            audio_pipeline.set_bt_endpoint(bt_endpoint);
        } else {
            audio_pipeline.set_bt_endpoint([0u8; 6]);
        }
        let route_key = (snap.role as u32, snap.gateway_id, snap.epoch);
        if route_key != last_route_key || now_us.saturating_sub(last_audio_sync_us) >= 1_000_000 {
            last_route_key = route_key;
            last_audio_sync_us = now_us;
            audio_pipeline.refresh_output_target();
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
                    Ok(()) => {
                        logger.log(
                            LogLevel::Info,
                            "paired",
                            &format!("saved paired devices {:?}", trusted),
                        );
                        saved_trusted = trusted;
                    }
                    Err(e) => logger.log(LogLevel::Error, "paired", &e),
                }
            }
        }
        if let Some(ipc) = ipc_server.as_mut() {
            let requests = ipc.poll();
            for (client_id, request) in requests {
                let (body, shutdown) = handle_ipc_request(
                    &mut engine,
                    &logger,
                    args.log_file.as_deref(),
                    ipc_path.as_deref().unwrap_or(Path::new("")),
                    request,
                    now_us,
                );
                ipc.send(client_id, &body);
                if shutdown {
                    shutdown_requested = true;
                }
            }
        }
        if shutdown_requested || TERMINATE_REQUESTED.load(Ordering::SeqCst) {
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
