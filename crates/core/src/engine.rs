use std::collections::{HashMap, HashSet, VecDeque};

use crate::protocol::{
    build, parse, parse_payload, AckPayload, AudioPayloadHeader, AudioRoutePayload, BtInfoPayload,
    GatewayClaimPayload, GatewayStepdownPayload, Header, HeartbeatPayload, HelloPayload,
    MemberAdmitPayload, MembershipPayload, MessageType, PairPayload, Payload, PlayerCtlPayload,
    PromotePayload, BROADCAST_ID, FLAG_ACK_REQ, FLAG_AUDIO_MARKER, FLAG_HELLO_REPLY,
    MAX_AUDIO_DATA, VERSION,
};

const EWMA_ALPHA: f64 = 0.3;
const BT_WARN_QUALITY_PCT: u8 = 40;
pub const BT_LOW_QUALITY_PCT: u8 = 30;
pub const MAX_GROUP_MEMBERS: usize = 10;
const PAIR_TIMEOUT_US: u64 = 30_000_000;
const LOCATION_UNKNOWN_AGE: u32 = 0xFFFF_FFFF;
const JITTER_TARGET_US: u64 = 40_000;
const MAX_PLAYOUT_CHUNK_FRAMES: usize = 1024;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(i32)]
pub enum LogLevel {
    Error = 0,
    Warn = 1,
    Info = 2,
    Debug = 3,
    Trace = 4,
}

impl LogLevel {
    pub fn parse(s: &str) -> Option<Self> {
        match s.to_ascii_lowercase().as_str() {
            "error" => Some(Self::Error),
            "warn" | "warning" => Some(Self::Warn),
            "info" => Some(Self::Info),
            "debug" => Some(Self::Debug),
            "trace" => Some(Self::Trace),
            _ => None,
        }
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Self::Error => "ERROR",
            Self::Warn => "WARN",
            Self::Info => "INFO",
            Self::Debug => "DEBUG",
            Self::Trace => "TRACE",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(i32)]
pub enum Status {
    Ok = 0,
    Invalid = -1,
    State = -2,
    NoMem = -3,
    Io = -4,
    Timeout = -5,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(i32)]
pub enum State {
    Down = 0,
    Starting = 1,
    Up = 2,
    Degraded = 3,
    Migrating = 4,
    Draining = 5,
    Failed = 6,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(i32)]
pub enum Role {
    None = 0,
    Candidate = 1,
    Gateway = 2,
}

impl State {
    pub fn from_u8(v: u8) -> Self {
        match v {
            0 => State::Down,
            1 => State::Starting,
            2 => State::Up,
            3 => State::Degraded,
            4 => State::Migrating,
            5 => State::Draining,
            6 => State::Failed,
            _ => State::Down,
        }
    }
}

impl Role {
    pub fn from_u8(v: u8) -> Self {
        match v {
            0 => Role::None,
            1 => Role::Candidate,
            2 => Role::Gateway,
            _ => Role::None,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(u8)]
pub enum AudioRoutingMode {
    Auto = 0,
    Manual = 1,
    Off = 2,
}

impl AudioRoutingMode {
    pub fn from_u8(v: u8) -> Option<Self> {
        match v {
            0 => Some(Self::Auto),
            1 => Some(Self::Manual),
            2 => Some(Self::Off),
            _ => None,
        }
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Self::Auto => "AUTO",
            Self::Manual => "MANUAL",
            Self::Off => "OFF",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(u8)]
pub enum PlayerCommand {
    Play = 0,
    Pause = 1,
    Next = 2,
    Previous = 3,
    Stop = 4,
    Toggle = 5,
}

impl PlayerCommand {
    pub fn from_u8(v: u8) -> Option<Self> {
        match v {
            0 => Some(Self::Play),
            1 => Some(Self::Pause),
            2 => Some(Self::Next),
            3 => Some(Self::Previous),
            4 => Some(Self::Stop),
            5 => Some(Self::Toggle),
            _ => None,
        }
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Self::Play => "PLAY",
            Self::Pause => "PAUSE",
            Self::Next => "NEXT",
            Self::Previous => "PREVIOUS",
            Self::Stop => "STOP",
            Self::Toggle => "TOGGLE",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Addr {
    pub family: u8,
    pub port: u16,
    pub addr: [u8; 16],
}

impl Addr {
    pub fn broadcast_v4(port: u16) -> Self {
        let mut addr = [0u8; 16];
        addr[0..4].copy_from_slice(&[255, 255, 255, 255]);
        Self {
            family: 4,
            port,
            addr,
        }
    }

    pub fn is_broadcast(&self) -> bool {
        self.family == 4 && self.addr[0..4] == [255, 255, 255, 255]
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Config {
    pub device_id: u32,
    pub control_port: u16,
    pub audio_port: u16,
    pub bt_capable: bool,
    pub bt_endpoint: [u8; 6],
    pub heartbeat_ms: u32,
    pub peer_timeout_ms: u32,
    pub switch_margin_pct: u32,
    pub dwell_ms: u32,
    pub cooldown_ms: u32,
}

impl Config {
    pub fn normalized(mut self) -> Result<Self, Status> {
        if self.device_id == 0 {
            return Err(Status::Invalid);
        }
        if self.control_port == 0 {
            self.control_port = 47100;
        }
        if self.audio_port == 0 {
            self.audio_port = 47101;
        }
        if self.heartbeat_ms == 0 {
            self.heartbeat_ms = 1000;
        }
        if self.peer_timeout_ms == 0 {
            self.peer_timeout_ms = 3000;
        }
        if self.switch_margin_pct == 0 {
            self.switch_margin_pct = 15;
        }
        if self.dwell_ms == 0 {
            self.dwell_ms = 3000;
        }
        if self.cooldown_ms == 0 {
            self.cooldown_ms = 30000;
        }
        Ok(self)
    }
}

pub trait Host {
    fn send_packet(&mut self, dst: &Addr, packet: &[u8]) -> Result<(), Status>;
    fn bt_connect(&mut self, endpoint: [u8; 6]) -> Result<(), Status>;
    fn bt_disconnect(&mut self) -> Result<(), Status>;
    fn bt_write_pcm(
        &mut self,
        samples: &[i16],
        frames: usize,
        channels: u8,
        sample_rate: u32,
    ) -> Result<(), Status>;
    fn state_changed(&mut self, state: State, role: Role, epoch: u32);
    fn audio_route_changed(
        &mut self,
        _state: State,
        _role: Role,
        _gateway_id: u32,
        _gateway: Option<&Addr>,
        _epoch: u32,
        _routing_mode: AudioRoutingMode,
    ) {
    }
    fn player_command_received(&mut self, _command: PlayerCommand) {}
    fn log(&mut self, _level: LogLevel, _component: &str, _message: &str) {}
}

#[derive(Debug, Clone, Copy)]
struct Location {
    x_cm: i32,
    y_cm: i32,
    z_cm: i32,
    age_ms: u32,
}

#[derive(Debug, Clone)]
struct Peer {
    id: u32,
    family: u8,
    ip: [u8; 16],
    control_port: u16,
    audio_port: u16,
    bt_capable: bool,
    name: String,
    last_seen_us: u64,
    last_heartbeat_us: u64,
    has_heartbeat: bool,
    state: State,
    role: Role,
    epoch: u32,
    bt_link_quality_pct: u8,
    bt_endpoint: Option<[u8; 6]>,
    bt_name: String,
    bt_info_received: bool,
    bt_rssi_dbm: i8,
    loss_pct: u8,
    jitter_ms: u16,
    location: Option<Location>,
    score: f64,
    score_init: bool,
    observed_quality_pct: Option<u8>,
    observed_rssi_dbm: Option<i8>,
    join_requested: bool,
    pairing_out: bool,
    latency_samples: Vec<u64>,
    latency_us: u32,
}

impl Peer {
    fn new(id: u32, src: &Addr, now_us: u64) -> Self {
        Self {
            id,
            family: src.family,
            ip: src.addr,
            control_port: if src.port != 0 { src.port } else { 0 },
            audio_port: 0,
            bt_capable: false,
            name: String::new(),
            last_seen_us: now_us,
            last_heartbeat_us: 0,
            has_heartbeat: false,
            state: State::Down,
            role: Role::None,
            epoch: 0,
            bt_link_quality_pct: 0,
            bt_endpoint: None,
            bt_name: String::new(),
            bt_info_received: false,
            bt_rssi_dbm: 0,
            loss_pct: 0,
            jitter_ms: 0,
            location: None,
            score: 0.0,
            score_init: false,
            observed_quality_pct: None,
            observed_rssi_dbm: None,
            join_requested: false,
            pairing_out: false,
            latency_samples: Vec::new(),
            latency_us: u32::MAX,
        }
    }

    fn control_addr(&self) -> Option<Addr> {
        if self.control_port == 0 || self.family == 0 {
            return None;
        }
        Some(Addr {
            family: self.family,
            port: self.control_port,
            addr: self.ip,
        })
    }

    fn audio_addr(&self) -> Option<Addr> {
        if self.audio_port == 0 || self.family == 0 {
            return None;
        }
        Some(Addr {
            family: self.family,
            port: self.audio_port,
            addr: self.ip,
        })
    }
}

#[derive(Debug, Clone)]
struct LocalMetrics {
    bt_connected: bool,
    bt_link_quality_pct: u8,
    bt_rssi_dbm: i8,
    loss_pct: u8,
    jitter_ms: u16,
    location: Option<Location>,
    score: f64,
    score_init: bool,
}

impl Default for LocalMetrics {
    fn default() -> Self {
        Self {
            bt_connected: false,
            bt_link_quality_pct: 0,
            bt_rssi_dbm: 0,
            loss_pct: 0,
            jitter_ms: 0,
            location: None,
            score: 0.0,
            score_init: false,
        }
    }
}

#[derive(Debug, Clone)]
struct BufferedPcm {
    due_us: u64,
    samples: Vec<i16>,
    frames: usize,
    channels: u8,
    sample_rate: u32,
}

#[derive(Debug, Clone)]
struct PendingClaim {
    packet: Vec<u8>,
    retransmit_until_us: u64,
    next_retry_us: u64,
}

#[derive(Debug, Clone)]
struct PairSession {
    session_id: u32,
    started_us: u64,
    last_send_us: u64,
    accepted: bool,
}

#[derive(Debug, Clone, Copy)]
pub struct Snapshot {
    pub state: State,
    pub role: Role,
    pub epoch: u32,
    pub gateway_id: u32,
    pub peer_count: u32,
    pub trusted_count: u32,
    pub bt_connected: bool,
    pub bt_link_quality_pct: u8,
}

#[derive(Debug, Clone)]
pub struct PeerInfo {
    pub device_id: u32,
    pub name: String,
    pub trusted: bool,
    pub join_requested: bool,
    pub pairing_out: bool,
    pub bt_capable: bool,
    pub quality_pct: u8,
    pub role: Role,
    pub state: State,
    pub control_port: u16,
    pub audio_port: u16,
    pub family: u8,
    pub latency_us: u32,
    pub ip: [u8; 16],
}

fn raw_score(quality_pct: u8) -> f64 {
    quality_pct.min(100) as f64 / 100.0
}

fn update_ewma(current: &mut f64, initialized: &mut bool, raw: f64) {
    if !*initialized {
        *current = raw;
        *initialized = true;
    } else {
        *current = EWMA_ALPHA * raw + (1.0 - EWMA_ALPHA) * *current;
    }
}

fn format_bt_mac(ep: &[u8; 6]) -> String {
    format!(
        "{:02X}:{:02X}:{:02X}:{:02X}:{:02X}:{:02X}",
        ep[0], ep[1], ep[2], ep[3], ep[4], ep[5]
    )
}

fn is_placeholder_bt_endpoint(ep: &[u8; 6]) -> bool {
    matches!(
        *ep,
        [0xAA, 0xBB, 0xCC, 0xDD, 0xEE, 0x01] | [0xAA, 0xBB, 0xCC, 0xDD, 0xEE, 0x02]
    )
}

fn default_bt_name(ep: &[u8; 6]) -> String {
    format!("BT {}", format_bt_mac(ep))
}

pub struct Engine<H: Host> {
    host: H,
    config: Config,
    local_name: String,
    local: LocalMetrics,
    peers: HashMap<u32, Peer>,
    trusted: HashSet<u32>,
    rejected: HashSet<u32>,
    removed: HashSet<u32>,
    pending_pings: HashMap<(u32, u32), u64>,
    outgoing_pairs: HashMap<u32, PairSession>,
    incoming_pairs: HashMap<u32, PairSession>,
    next_pair_session: u32,
    state: State,
    role: Role,
    epoch: u32,
    gateway_id: u32,
    routing_mode: AudioRoutingMode,
    local_bt_info: Option<([u8; 6], String)>,
    last_switch_us: u64,
    margin_challenger: Option<(u32, u64)>,
    last_now_us: u64,
    next_heartbeat_us: u64,
    next_membership_us: u64,
    startup_deadline_us: u64,
    drain_deadline_us: u64,
    pending_claim: Option<PendingClaim>,
    claim_sequence: u32,
    control_sequence: u32,
    audio_sequence: u32,
    audio_last_seq: HashMap<u32, u32>,
    audio_sources: HashMap<u32, VecDeque<BufferedPcm>>,
}

impl<H: Host> Engine<H> {
    pub fn new(config: Config, host: H) -> Result<Self, Status> {
        let config = config.normalized()?;
        let mut trusted = HashSet::new();
        trusted.insert(config.device_id);
        Ok(Self {
            host,
            local_name: format!("ebt-{}", config.device_id),
            config,
            local: LocalMetrics::default(),
            peers: HashMap::new(),
            trusted,
            rejected: HashSet::new(),
            removed: HashSet::new(),
            pending_pings: HashMap::new(),
            outgoing_pairs: HashMap::new(),
            incoming_pairs: HashMap::new(),
            next_pair_session: 1,
            state: State::Down,
            role: Role::None,
            epoch: 0,
            gateway_id: 0,
            routing_mode: AudioRoutingMode::Auto,
            local_bt_info: if config.bt_capable && config.bt_endpoint != [0u8; 6] {
                Some((config.bt_endpoint, default_bt_name(&config.bt_endpoint)))
            } else {
                None
            },
            last_switch_us: 0,
            margin_challenger: None,
            last_now_us: 0,
            next_heartbeat_us: 0,
            next_membership_us: 0,
            startup_deadline_us: 0,
            drain_deadline_us: 0,
            pending_claim: None,
            claim_sequence: 0,
            control_sequence: 0,
            audio_sequence: 0,
            audio_last_seq: HashMap::new(),
            audio_sources: HashMap::new(),
        })
    }

    pub fn config(&self) -> &Config {
        &self.config
    }

    pub fn set_local_name(&mut self, name: &str) -> Result<(), Status> {
        let trimmed = name.trim();
        if trimmed.is_empty() {
            return Err(Status::Invalid);
        }
        let mut out = String::new();
        for ch in trimmed.chars() {
            let next_len = out.len() + ch.len_utf8();
            if next_len > 63 {
                break;
            }
            out.push(ch);
        }
        if out.is_empty() {
            return Err(Status::Invalid);
        }
        self.local_name = out;
        self.host.log(
            LogLevel::Info,
            "lifecycle",
            &format!("local name set to {}", self.local_name),
        );
        Ok(())
    }

    pub fn up(&mut self) -> Result<(), Status> {
        if !matches!(self.state, State::Down | State::Failed) {
            return Err(Status::State);
        }
        self.state = State::Starting;
        self.role = Role::Candidate;
        self.flush_audio();
        self.margin_challenger = None;
        self.next_heartbeat_us = self.last_now_us;
        self.next_membership_us = self.last_now_us;
        self.startup_deadline_us = self
            .last_now_us
            .saturating_add(self.config.heartbeat_ms as u64 * 1000);
        self.host.log(
            LogLevel::Info,
            "lifecycle",
            &format!("up requested device_id={}", self.config.device_id),
        );
        self.emit_state();
        self.send_hello(self.last_now_us);
        Ok(())
    }

    pub fn down(&mut self) -> Result<(), Status> {
        if matches!(self.state, State::Down | State::Draining) {
            return Err(Status::State);
        }
        if self.role == Role::Gateway || self.gateway_id == self.config.device_id {
            self.send_stepdown(2, self.epoch, self.last_now_us);
            let _ = self.host.bt_disconnect();
            self.role = Role::Candidate;
            self.gateway_id = 0;
            self.pending_claim = None;
        }
        self.flush_audio();
        self.host.log(LogLevel::Info, "lifecycle", "down requested");
        self.state = State::Draining;
        self.drain_deadline_us = self.last_now_us;
        self.emit_state();
        Ok(())
    }

    pub fn snapshot(&self) -> Snapshot {
        Snapshot {
            state: self.state,
            role: self.role,
            epoch: self.epoch,
            gateway_id: self.gateway_id,
            peer_count: self.peers.len() as u32,
            trusted_count: self.trusted.len() as u32,
            bt_connected: self.local.bt_connected,
            bt_link_quality_pct: self.local.bt_link_quality_pct,
        }
    }

    pub fn peers(&self) -> Vec<PeerInfo> {
        let mut out: Vec<PeerInfo> = self
            .peers
            .values()
            .map(|peer| PeerInfo {
                device_id: peer.id,
                name: peer.name.clone(),
                trusted: self.trusted.contains(&peer.id),
                join_requested: peer.join_requested,
                pairing_out: peer.pairing_out,
                bt_capable: peer.bt_capable,
                quality_pct: peer.bt_link_quality_pct,
                role: peer.role,
                state: peer.state,
                control_port: peer.control_port,
                audio_port: peer.audio_port,
                family: peer.family,
                latency_us: peer.latency_us,
                ip: peer.ip,
            })
            .collect();
        out.sort_by_key(|p| p.device_id);
        out
    }

    pub fn trusted_devices(&self) -> Vec<u32> {
        let mut ids: Vec<u32> = self.trusted.iter().copied().collect();
        ids.sort_unstable();
        ids
    }

    pub fn add_paired_device(&mut self, device_id: u32) -> Result<(), Status> {
        if device_id == 0 || device_id == self.config.device_id {
            return Ok(());
        }
        if !self.trusted.contains(&device_id) && self.trusted.len() >= MAX_GROUP_MEMBERS {
            self.host.log(
                LogLevel::Warn,
                "membership",
                &format!(
                    "group full ({} devices max); cannot add paired device {}",
                    MAX_GROUP_MEMBERS, device_id
                ),
            );
            return Err(Status::State);
        }
        self.rejected.remove(&device_id);
        self.removed.remove(&device_id);
        if self.trusted.insert(device_id) {
            self.host.log(
                LogLevel::Info,
                "membership",
                &format!("loaded paired device {device_id}"),
            );
        }
        Ok(())
    }

    pub fn discover(&mut self, now_us: u64) -> Result<(), Status> {
        self.host.log(
            LogLevel::Info,
            "discovery",
            "search requested; sending HELLO broadcast",
        );
        self.send_hello(now_us);
        Ok(())
    }

    pub fn take_leader(&mut self, now_us: u64) -> Result<(), Status> {
        if !self.local_eligible() {
            self.host.log(
                LogLevel::Warn,
                "election",
                &format!("take leader rejected: state={:?}", self.state),
            );
            return Err(Status::State);
        }
        if self.role == Role::Gateway && self.gateway_id == self.config.device_id {
            self.apply_routing_mode(AudioRoutingMode::Manual);
            self.send_audio_route_all(AudioRoutingMode::Manual, None, now_us);
            return Ok(());
        }
        self.host
            .log(LogLevel::Info, "election", "manual take leader requested");
        self.claim_gateway(3, now_us);
        Ok(())
    }

    pub fn gateway_eligible(&self) -> bool {
        self.local_eligible()
    }

    pub fn audio_routing_mode(&self) -> AudioRoutingMode {
        self.routing_mode
    }

    pub fn audio_routing_enabled(&self) -> bool {
        self.routing_mode != AudioRoutingMode::Off
    }

    pub fn set_audio_routing_mode(
        &mut self,
        mode: AudioRoutingMode,
        now_us: u64,
    ) -> Result<(), Status> {
        self.last_now_us = now_us;
        self.apply_routing_mode(mode);
        if self.role == Role::Gateway && self.gateway_id == self.config.device_id {
            self.send_audio_route_all(mode, None, now_us);
        } else if self.gateway_id != 0 && self.gateway_id != self.config.device_id {
            self.send_audio_route_to(self.gateway_id, mode, now_us);
        }
        Ok(())
    }

    pub fn set_audio_routing(&mut self, enabled: bool, now_us: u64) -> Result<(), Status> {
        let mode = if enabled {
            AudioRoutingMode::Auto
        } else {
            AudioRoutingMode::Off
        };
        self.set_audio_routing_mode(mode, now_us)
    }

    pub fn send_player_command(
        &mut self,
        command: PlayerCommand,
        now_us: u64,
    ) -> Result<(), Status> {
        if self.role != Role::Gateway || self.gateway_id != self.config.device_id {
            return Err(Status::State);
        }
        self.host.log(
            LogLevel::Info,
            "player",
            &format!("gateway sends player command {}", command.as_str()),
        );
        self.host.player_command_received(command);
        let payload = PlayerCtlPayload {
            command: command as u8,
            reserved: 0,
        }
        .encode();
        self.control_sequence = self.control_sequence.wrapping_add(1);
        let timestamp = (now_us / 1000) as u32;
        let targets: Vec<(u32, Addr)> = self
            .peers
            .values()
            .filter(|p| self.trusted.contains(&p.id) && p.id != self.config.device_id)
            .filter_map(|p| p.control_addr().map(|addr| (p.id, addr)))
            .collect();
        for (peer_id, addr) in targets {
            if let Ok(packet) = build(
                MessageType::PlayerCtl,
                0,
                self.config.device_id,
                peer_id,
                self.epoch,
                self.control_sequence,
                timestamp,
                &payload,
            ) {
                let _ = self.host.send_packet(&addr, &packet);
            }
        }
        Ok(())
    }

    pub fn set_bt_device_info(&mut self, endpoint: [u8; 6], name: &str) {
        if endpoint == [0u8; 6] {
            self.config.bt_endpoint = endpoint;
            self.local_bt_info = None;
            return;
        }
        self.config.bt_endpoint = endpoint;
        let trimmed = name.trim();
        let name = if trimmed.is_empty() {
            default_bt_name(&endpoint)
        } else {
            let mut out = String::new();
            for ch in trimmed.chars() {
                if out.len() + ch.len_utf8() > 63 {
                    break;
                }
                out.push(ch);
            }
            out
        };
        let changed = self.local_bt_info.as_ref() != Some(&(endpoint, name.clone()));
        self.local_bt_info = Some((endpoint, name));
        if changed {
            self.send_bt_info_all();
        }
    }

    pub fn local_bt_info(&self) -> Option<([u8; 6], String)> {
        self.local_bt_info.clone()
    }

    pub fn peer_bt_info(&self, device_id: u32) -> Option<([u8; 6], String)> {
        self.peers.get(&device_id).and_then(|p| {
            p.bt_endpoint
                .filter(|ep| *ep != [0u8; 6] && !is_placeholder_bt_endpoint(ep))
                .map(|ep| (ep, p.bt_name.clone()))
        })
    }

    pub fn request_promote(&mut self, device_id: u32, now_us: u64) -> Result<(), Status> {
        if device_id == self.config.device_id {
            return self.take_leader(now_us);
        }
        if !self.trusted.contains(&device_id) {
            return Err(Status::Invalid);
        }
        let Some(addr) = self.peers.get(&device_id).and_then(Peer::control_addr) else {
            return Err(Status::Invalid);
        };
        let payload = PromotePayload { device_id }.encode();
        self.control_sequence = self.control_sequence.wrapping_add(1);
        let timestamp = (now_us / 1000) as u32;
        let packet = build(
            MessageType::PromotePeer,
            0,
            self.config.device_id,
            device_id,
            self.epoch,
            self.control_sequence,
            timestamp,
            &payload,
        )
        .map_err(|_| Status::Invalid)?;
        self.host.log(
            LogLevel::Info,
            "election",
            &format!("requested promotion of device_id={device_id}"),
        );
        self.host.send_packet(&addr, &packet)
    }

    pub fn accept_device(&mut self, device_id: u32, now_us: u64) -> Result<(), Status> {
        if device_id == 0 || device_id == self.config.device_id {
            return Err(Status::Invalid);
        }
        if self.trusted.contains(&device_id) {
            return Ok(());
        }
        if self.incoming_pairs.contains_key(&device_id) {
            return self.accept_pair(device_id, now_us);
        }
        self.initiate_pair(device_id, now_us)
    }

    pub fn reject_device(&mut self, device_id: u32, now_us: u64) -> Result<(), Status> {
        if device_id == 0 || device_id == self.config.device_id {
            return Err(Status::Invalid);
        }
        if self.trusted.contains(&device_id) {
            return Err(Status::State);
        }
        if self.outgoing_pairs.contains_key(&device_id)
            || self.incoming_pairs.contains_key(&device_id)
        {
            return self.reject_pair(device_id, now_us);
        }
        self.rejected.insert(device_id);
        if let Some(peer) = self.peers.get_mut(&device_id) {
            peer.join_requested = false;
            peer.pairing_out = false;
        }
        self.host.log(
            LogLevel::Warn,
            "membership",
            &format!("rejected join request device_id={device_id}"),
        );
        Ok(())
    }

    fn initiate_pair(&mut self, device_id: u32, now_us: u64) -> Result<(), Status> {
        if self.trusted.len() >= MAX_GROUP_MEMBERS {
            self.host.log(
                LogLevel::Warn,
                "pairing",
                &format!(
                    "group full ({} devices max); cannot pair device {}",
                    MAX_GROUP_MEMBERS, device_id
                ),
            );
            return Err(Status::State);
        }
        let peer = self.peers.get(&device_id).ok_or(Status::Invalid)?;
        if peer.control_addr().is_none() {
            return Err(Status::Invalid);
        }
        let mut session_id = self.next_pair_session;
        self.next_pair_session = self.next_pair_session.wrapping_add(1);
        if self.next_pair_session == 0 {
            self.next_pair_session = 1;
        }
        if session_id == 0 {
            session_id = 1;
        }
        self.outgoing_pairs.insert(
            device_id,
            PairSession {
                session_id,
                started_us: now_us,
                last_send_us: now_us,
                accepted: true,
            },
        );
        if let Some(peer) = self.peers.get_mut(&device_id) {
            peer.pairing_out = true;
            peer.join_requested = false;
        }
        self.host.log(
            LogLevel::Info,
            "pairing",
            &format!(
                "pair request sent device_id={} session={} (waiting peer accept)",
                device_id, session_id
            ),
        );
        self.send_pair(MessageType::PairRequest, device_id, session_id, now_us);
        Ok(())
    }

    fn accept_pair(&mut self, device_id: u32, now_us: u64) -> Result<(), Status> {
        if self.trusted.len() >= MAX_GROUP_MEMBERS {
            return Err(Status::State);
        }
        let Some(session) = self.incoming_pairs.get_mut(&device_id) else {
            return Err(Status::State);
        };
        let session_id = session.session_id;
        if !session.accepted {
            session.accepted = true;
        }
        session.last_send_us = now_us;
        if let Some(peer) = self.peers.get_mut(&device_id) {
            peer.join_requested = false;
            peer.pairing_out = true;
        }
        self.host.log(
            LogLevel::Info,
            "pairing",
            &format!(
                "pair accepted locally device_id={} session={} (waiting confirm)",
                device_id, session_id
            ),
        );
        self.send_pair(MessageType::PairAccept, device_id, session_id, now_us);
        Ok(())
    }

    fn reject_pair(&mut self, device_id: u32, now_us: u64) -> Result<(), Status> {
        let mut session_id = None;
        if let Some(s) = self.outgoing_pairs.remove(&device_id) {
            session_id = Some(s.session_id);
        }
        if let Some(s) = self.incoming_pairs.remove(&device_id) {
            if session_id.is_none() {
                session_id = Some(s.session_id);
            }
        }
        if let Some(peer) = self.peers.get_mut(&device_id) {
            peer.join_requested = false;
            peer.pairing_out = false;
        }
        if let Some(sid) = session_id {
            self.host.log(
                LogLevel::Warn,
                "pairing",
                &format!(
                    "pair rejected/cancelled device_id={} session={}",
                    device_id, sid
                ),
            );
            self.send_pair(MessageType::PairReject, device_id, sid, now_us);
            Ok(())
        } else {
            Err(Status::State)
        }
    }

    fn complete_pair(&mut self, device_id: u32, now_us: u64) -> bool {
        self.outgoing_pairs.remove(&device_id);
        self.incoming_pairs.remove(&device_id);
        if let Some(peer) = self.peers.get_mut(&device_id) {
            peer.join_requested = false;
            peer.pairing_out = false;
        }
        self.trust_and_gossip(device_id, now_us)
    }

    fn trust_and_gossip(&mut self, device_id: u32, now_us: u64) -> bool {
        if self.trusted.contains(&device_id) {
            return true;
        }
        if self.trusted.len() >= MAX_GROUP_MEMBERS {
            self.host.log(
                LogLevel::Warn,
                "membership",
                &format!(
                    "group full ({} devices max); cannot trust device {}",
                    MAX_GROUP_MEMBERS, device_id
                ),
            );
            return false;
        }
        self.rejected.remove(&device_id);
        self.removed.remove(&device_id);
        self.trusted.insert(device_id);
        if let Some(peer) = self.peers.get_mut(&device_id) {
            peer.join_requested = false;
            peer.pairing_out = false;
        }
        self.host.log(
            LogLevel::Info,
            "membership",
            &format!("paired/trusted device_id={device_id}"),
        );
        self.send_member_admit(device_id, now_us);
        self.send_membership(now_us);
        self.send_bt_info_all();
        self.next_membership_us = now_us.saturating_add(self.config.heartbeat_ms as u64 * 1000);
        true
    }

    pub fn unpair_device(&mut self, device_id: u32, now_us: u64) -> Result<(), Status> {
        if device_id == 0 || device_id == self.config.device_id {
            return Err(Status::Invalid);
        }
        if !self.trusted.remove(&device_id) {
            return Err(Status::State);
        }
        self.removed.insert(device_id);
        if let Some(peer) = self.peers.get_mut(&device_id) {
            peer.join_requested = false;
            peer.pairing_out = false;
        }
        self.outgoing_pairs.remove(&device_id);
        self.incoming_pairs.remove(&device_id);
        self.host.log(
            LogLevel::Info,
            "membership",
            &format!("unpaired device_id={device_id}"),
        );
        self.send_member_remove(device_id, now_us);
        self.send_membership(now_us);
        self.next_membership_us = now_us.saturating_add(self.config.heartbeat_ms as u64 * 1000);
        Ok(())
    }

    pub fn tick(&mut self, now_us: u64) -> Result<(), Status> {
        self.last_now_us = now_us;

        self.render_playout(now_us);

        if self.state == State::Draining && now_us >= self.drain_deadline_us {
            self.state = State::Down;
            self.role = Role::None;
            self.gateway_id = 0;
            self.margin_challenger = None;
            self.pending_claim = None;
            self.emit_state();
            return Ok(());
        }
        if matches!(self.state, State::Down | State::Failed) {
            return Ok(());
        }

        let timeout_us = self.config.peer_timeout_ms as u64 * 1000;
        let mut gateway_lost = false;
        if self.gateway_id != 0 && self.gateway_id != self.config.device_id {
            match self.peers.get(&self.gateway_id) {
                Some(peer) => {
                    if !peer.has_heartbeat
                        || now_us.saturating_sub(peer.last_heartbeat_us) > timeout_us
                    {
                        gateway_lost = true;
                    }
                }
                None => gateway_lost = true,
            }
        }
        if gateway_lost {
            self.host.log(
                LogLevel::Warn,
                "election",
                "gateway heartbeat timeout; starting hard election",
            );
            self.gateway_id = 0;
            self.role = Role::Candidate;
            self.margin_challenger = None;
            self.pending_claim = None;
            self.transition(State::Migrating);
            self.evaluate(now_us, true);
        }

        // Gateway became ineligible (e.g. quality dropped to zero without event).
        if self.role == Role::Gateway && !self.local_eligible() {
            self.relinquish_gateway(3, now_us);
        }

        let heartbeat_interval_us = self.config.heartbeat_ms as u64 * 1000;
        if now_us >= self.next_heartbeat_us {
            self.send_heartbeat(now_us);
            self.next_heartbeat_us = now_us.saturating_add(heartbeat_interval_us);
        }
        if now_us >= self.next_membership_us {
            self.next_membership_us = now_us.saturating_add(heartbeat_interval_us);
            if !self.peers.is_empty() {
                self.send_membership(now_us);
            }
        }
        self.pending_pings
            .retain(|_, sent| now_us.saturating_sub(*sent) < 10_000_000);

        let mut remove_out = Vec::new();
        let mut retry_out = Vec::new();
        for (id, session) in &self.outgoing_pairs {
            if now_us.saturating_sub(session.started_us) >= PAIR_TIMEOUT_US {
                remove_out.push(*id);
            } else if now_us.saturating_sub(session.last_send_us) >= heartbeat_interval_us {
                retry_out.push((*id, session.session_id));
            }
        }
        for id in remove_out {
            self.outgoing_pairs.remove(&id);
            if let Some(peer) = self.peers.get_mut(&id) {
                peer.pairing_out = false;
            }
            self.host.log(
                LogLevel::Warn,
                "pairing",
                &format!("pair request timeout device_id={id}; pairing not completed"),
            );
        }
        for (id, sid) in retry_out {
            if let Some(session) = self.outgoing_pairs.get_mut(&id) {
                session.last_send_us = now_us;
            }
            self.send_pair(MessageType::PairRequest, id, sid, now_us);
        }
        let mut remove_in = Vec::new();
        let mut retry_in = Vec::new();
        for (id, session) in &self.incoming_pairs {
            if now_us.saturating_sub(session.started_us) >= PAIR_TIMEOUT_US {
                remove_in.push(*id);
            } else if session.accepted
                && now_us.saturating_sub(session.last_send_us) >= heartbeat_interval_us
            {
                retry_in.push((*id, session.session_id));
            }
        }
        for id in remove_in {
            self.incoming_pairs.remove(&id);
            if let Some(peer) = self.peers.get_mut(&id) {
                peer.join_requested = false;
                peer.pairing_out = false;
            }
            self.host.log(
                LogLevel::Warn,
                "pairing",
                &format!("pairing timeout device_id={id}; pairing not completed"),
            );
        }
        for (id, sid) in retry_in {
            if let Some(session) = self.incoming_pairs.get_mut(&id) {
                session.last_send_us = now_us;
            }
            self.send_pair(MessageType::PairAccept, id, sid, now_us);
        }

        if let Some(pending) = self.pending_claim.clone() {
            if now_us >= pending.retransmit_until_us {
                self.pending_claim = None;
            } else if now_us >= pending.next_retry_us {
                let _ = self.host.send_packet(
                    &Addr::broadcast_v4(self.config.control_port),
                    &pending.packet,
                );
                if let Some(p) = self.pending_claim.as_mut() {
                    p.next_retry_us = now_us.saturating_add(heartbeat_interval_us);
                }
            }
        }

        if self.gateway_id == 0 {
            self.evaluate(now_us, true);
        } else if self.role != Role::Gateway {
            self.evaluate(now_us, false);
        }

        if self.gateway_id != 0
            && self.role != Role::Gateway
            && matches!(
                self.state,
                State::Starting | State::Degraded | State::Migrating
            )
        {
            self.transition(State::Up);
        }
        if self.role == Role::Gateway {
            let new_state = self.local_gateway_state();
            self.transition(new_state);
        }
        Ok(())
    }

    pub fn recv_packet(&mut self, src: &Addr, bytes: &[u8], now_us: u64) -> Result<(), Status> {
        self.last_now_us = now_us;
        let decoded = parse(bytes).map_err(|_| Status::Invalid)?;
        let header = decoded.header;
        let payload = parse_payload(&header, decoded.payload).map_err(|_| Status::Invalid)?;
        if header.sender_id == self.config.device_id {
            return Ok(());
        }
        match payload {
            Payload::Hello(hello) => self.handle_hello(&header, &hello, src, now_us),
            Payload::Heartbeat(hb) => self.handle_heartbeat(&header, &hb, src, now_us),
            Payload::GatewayClaim(claim) => self.handle_claim(&header, &claim, src, now_us),
            Payload::GatewayStepdown(sd) => self.handle_stepdown(&header, &sd, src, now_us),
            Payload::Audio(frame) => self.handle_audio(&header, frame.data, frame.header, now_us),
            Payload::Ack(ack) => self.handle_ack(&header, &ack, now_us),
            Payload::JoinRequest => self.handle_join_request(&header, src, now_us),
            Payload::MemberAdmit(admit) => self.handle_member_admit(&header, &admit, src, now_us),
            Payload::Membership(members) => self.handle_membership(&header, &members, src, now_us),
            Payload::MemberRemove(remove) => {
                self.handle_member_remove(&header, &remove, src, now_us)
            }
            Payload::PairRequest(pair) => self.handle_pair_request(&header, &pair, src, now_us),
            Payload::PairAccept(pair) => self.handle_pair_accept(&header, &pair, src, now_us),
            Payload::PairReject(pair) => self.handle_pair_reject(&header, &pair, src, now_us),
            Payload::PairConfirm(pair) => self.handle_pair_confirm(&header, &pair, src, now_us),
            Payload::AudioRoute(route) => self.handle_audio_route(&header, &route, now_us),
            Payload::PlayerCtl(ctl) => self.handle_player_ctl(&header, &ctl),
            Payload::PromotePeer(promote) => self.handle_promote(&header, &promote, now_us),
            Payload::BtInfo(info) => self.handle_bt_info(&header, &info),
        }
    }

    pub fn on_bt_link(
        &mut self,
        connected: bool,
        endpoint: [u8; 6],
        rssi_dbm: i8,
        quality_pct: u8,
        now_us: u64,
    ) -> Result<(), Status> {
        self.last_now_us = now_us;
        let was_connected = self.local.bt_connected;
        self.local.bt_connected = connected;
        self.local.bt_link_quality_pct = quality_pct.min(100);
        self.local.bt_rssi_dbm = rssi_dbm;
        if endpoint != [0u8; 6] && !is_placeholder_bt_endpoint(&endpoint) {
            self.config.bt_endpoint = endpoint;
            if self.config.bt_capable {
                let existing_name = self.local_bt_info.as_ref().and_then(|(ep, name)| {
                    if *ep == endpoint {
                        Some(name.clone())
                    } else {
                        None
                    }
                });
                let name = existing_name.unwrap_or_else(|| default_bt_name(&endpoint));
                let changed = self.local_bt_info.as_ref() != Some(&(endpoint, name.clone()));
                self.local_bt_info = Some((endpoint, name));
                if changed {
                    self.send_bt_info_all();
                }
            }
        }
        let log_level = if connected != was_connected {
            if connected {
                LogLevel::Info
            } else {
                LogLevel::Warn
            }
        } else {
            LogLevel::Debug
        };
        self.host.log(
            log_level,
            "bt",
            &format!(
                "link connected={} quality={} rssi={} endpoint={:02x?}",
                connected, quality_pct, rssi_dbm, endpoint
            ),
        );

        if self.role == Role::Gateway && self.config.bt_capable && was_connected && !connected {
            self.relinquish_gateway(3, now_us);
        } else if self.gateway_id == 0 {
            self.evaluate(now_us, true);
        } else if self.role == Role::Gateway {
            let new_state = self.local_gateway_state();
            self.transition(new_state);
        }
        Ok(())
    }

    pub fn on_endpoint_changed(&mut self, endpoint: [u8; 6], now_us: u64) -> Result<(), Status> {
        self.last_now_us = now_us;
        if endpoint != [0u8; 6] {
            self.config.bt_endpoint = endpoint;
        }
        if !self.config.bt_capable {
            return Ok(());
        }
        self.host.log(
            LogLevel::Info,
            "bt",
            &format!("endpoint changed endpoint={:02x?}", endpoint),
        );
        if self.role == Role::Gateway {
            let _ = self.host.bt_disconnect();
            self.claim_gateway(2, now_us);
        } else {
            self.evaluate(now_us, true);
            if self.role == Role::Gateway {
                // claim_gateway already sent claim; ensure reason endpoint change is used above.
            }
        }
        Ok(())
    }

    pub fn on_location(
        &mut self,
        x_cm: i32,
        y_cm: i32,
        z_cm: i32,
        age_ms: u32,
        _now_us: u64,
    ) -> Result<(), Status> {
        self.local.location = if age_ms == LOCATION_UNKNOWN_AGE {
            None
        } else {
            Some(Location {
                x_cm,
                y_cm,
                z_cm,
                age_ms,
            })
        };
        Ok(())
    }

    pub fn on_signal(
        &mut self,
        peer_id: u32,
        rssi_dbm: i8,
        quality_pct: u8,
        _now_us: u64,
    ) -> Result<(), Status> {
        if let Some(peer) = self.peers.get_mut(&peer_id) {
            peer.observed_quality_pct = Some(quality_pct.min(100));
            peer.observed_rssi_dbm = Some(rssi_dbm);
        }
        Ok(())
    }

    pub fn on_capture_pcm(
        &mut self,
        samples: &[i16],
        frames: usize,
        channels: u8,
        sample_rate_hz: u32,
        timestamp_us: u64,
    ) -> Result<(), Status> {
        if channels != 1 && channels != 2 {
            return Err(Status::Invalid);
        }
        if sample_rate_hz == 0 || sample_rate_hz > u16::MAX as u32 {
            return Err(Status::Invalid);
        }
        if frames == 0 {
            return Ok(());
        }
        let needed = frames.saturating_mul(channels as usize);
        if samples.len() < needed {
            return Err(Status::Invalid);
        }
        if self.role == Role::Gateway && self.gateway_id == self.config.device_id {
            self.queue_playout(
                self.config.device_id,
                samples[..needed].to_vec(),
                frames,
                channels,
                sample_rate_hz,
                timestamp_us,
            );
            return Ok(());
        }
        if matches!(self.state, State::Down | State::Failed | State::Draining) {
            return Ok(());
        }
        if self.gateway_id == 0 {
            return Ok(());
        }
        if self.gateway_id != self.config.device_id && !self.trusted.contains(&self.gateway_id) {
            return Ok(());
        }
        let Some(audio_addr) = self.peers.get(&self.gateway_id).and_then(Peer::audio_addr) else {
            return Ok(());
        };
        let frame_bytes = channels as usize * 2;
        let frames_per_packet = (MAX_AUDIO_DATA / frame_bytes).max(1);
        let base_timestamp = ((timestamp_us as u128 * sample_rate_hz as u128) / 1_000_000) as u32;
        let mut offset = 0usize;
        let mut first = true;
        while offset < frames {
            let chunk_frames = (frames - offset).min(frames_per_packet) as u16;
            let sample_count = chunk_frames as usize * channels as usize;
            let sample_slice =
                &samples[offset * channels as usize..offset * channels as usize + sample_count];
            let mut payload = Vec::with_capacity(8 + sample_count * 2);
            let audio_header = AudioPayloadHeader {
                codec: 0,
                channels,
                sample_rate_hz: sample_rate_hz as u16,
                frame_count: chunk_frames,
                reserved: 0,
            };
            payload.extend_from_slice(&audio_header.encode());
            for s in sample_slice {
                payload.extend_from_slice(&s.to_le_bytes());
            }
            let seq = self.audio_sequence;
            self.audio_sequence = self.audio_sequence.wrapping_add(1);
            let timestamp = base_timestamp.wrapping_add(offset as u32);
            let flags = if first { FLAG_AUDIO_MARKER } else { 0 };
            let packet = build(
                MessageType::Audio,
                flags,
                self.config.device_id,
                self.gateway_id,
                self.epoch,
                seq,
                timestamp,
                &payload,
            )
            .map_err(|_| Status::Invalid)?;
            self.host.send_packet(&audio_addr, &packet)?;
            offset += chunk_frames as usize;
            first = false;
        }
        Ok(())
    }

    fn handle_hello(
        &mut self,
        header: &Header,
        hello: &HelloPayload,
        src: &Addr,
        now_us: u64,
    ) -> Result<(), Status> {
        let peer = self
            .peers
            .entry(header.sender_id)
            .or_insert_with(|| Peer::new(header.sender_id, src, now_us));
        peer.family = src.family;
        peer.ip = src.addr;
        peer.bt_capable = hello.bt_capable;
        peer.control_port = hello.control_port;
        peer.audio_port = hello.audio_port;
        peer.name = hello.name.clone();
        peer.last_seen_us = now_us;
        let needs_bt_info = self.trusted.contains(&header.sender_id) && !peer.bt_info_received;
        let reply_dst = peer.control_addr();
        let reply_dst = reply_dst.unwrap_or(*src);
        let need_reply = (header.flags & FLAG_HELLO_REPLY) == 0;
        if needs_bt_info {
            self.send_bt_info_to(header.sender_id);
        }
        self.next_heartbeat_us = self.next_heartbeat_us.min(now_us);
        self.host.log(
            LogLevel::Info,
            "discovery",
            &format!(
                "HELLO sender={} bt_capable={} control_port={} audio_port={} name={} reply={}",
                header.sender_id,
                hello.bt_capable,
                hello.control_port,
                hello.audio_port,
                hello.name,
                need_reply
            ),
        );
        if need_reply {
            self.send_hello_msg(reply_dst, header.sender_id, FLAG_HELLO_REPLY, now_us);
        }
        if (header.flags & FLAG_ACK_REQ) != 0 {
            self.send_ack(
                header.msg_type as u8,
                header.sequence,
                0,
                header.sender_id,
                src,
            );
        }
        Ok(())
    }

    fn handle_heartbeat(
        &mut self,
        header: &Header,
        hb: &HeartbeatPayload,
        src: &Addr,
        now_us: u64,
    ) -> Result<(), Status> {
        self.host.log(
            LogLevel::Trace,
            "protocol",
            &format!(
                "heartbeat sender={} epoch={} state={} role={} quality={}",
                header.sender_id, header.epoch, hb.state, hb.role, hb.bt_link_quality_pct
            ),
        );
        let location = if hb.location_age_ms == LOCATION_UNKNOWN_AGE {
            None
        } else {
            Some(Location {
                x_cm: hb.location_x_cm,
                y_cm: hb.location_y_cm,
                z_cm: hb.location_z_cm,
                age_ms: hb.location_age_ms,
            })
        };
        let raw = raw_score(hb.bt_link_quality_pct);
        let (peer_role, peer_epoch) = {
            let peer = self
                .peers
                .entry(header.sender_id)
                .or_insert_with(|| Peer::new(header.sender_id, src, now_us));
            peer.family = src.family;
            peer.ip = src.addr;
            if peer.control_port == 0 {
                peer.control_port = src.port;
            }
            peer.last_seen_us = now_us;
            peer.last_heartbeat_us = now_us;
            peer.has_heartbeat = true;
            peer.state = State::from_u8(hb.state);
            peer.role = Role::from_u8(hb.role);
            peer.epoch = header.epoch;
            peer.bt_link_quality_pct = hb.bt_link_quality_pct.min(100);
            peer.bt_rssi_dbm = hb.bt_rssi_dbm;
            peer.loss_pct = hb.loss_pct;
            peer.jitter_ms = hb.jitter_ms;
            peer.location = location;
            update_ewma(&mut peer.score, &mut peer.score_init, raw);
            (peer.role, peer.epoch)
        };

        if self.trusted.contains(&header.sender_id)
            && self
                .peers
                .get(&header.sender_id)
                .map(|p| !p.bt_info_received)
                .unwrap_or(false)
        {
            self.send_bt_info_to(header.sender_id);
        }
        if (header.flags & FLAG_ACK_REQ) != 0 {
            self.send_ack(
                header.msg_type as u8,
                header.sequence,
                0,
                header.sender_id,
                src,
            );
        }

        if peer_role == Role::Gateway
            && header.sender_id != self.config.device_id
            && self.trusted.contains(&header.sender_id)
        {
            let accept = header.epoch > self.epoch
                || (header.epoch == self.epoch
                    && (self.gateway_id == 0
                        || (self.gateway_id != header.sender_id
                            && header.sender_id < self.gateway_id)));
            if accept {
                let manual = self.routing_mode == AudioRoutingMode::Manual;
                self.adopt_gateway(header.sender_id, peer_epoch, src, now_us, false, manual);
            }
            if self.gateway_id == header.sender_id
                && header.epoch == self.epoch
                && (hb.reserved & 0xC0) == 0xC0
            {
                if let Some(mode) = AudioRoutingMode::from_u8(hb.reserved & 0x03) {
                    if self.routing_mode != mode {
                        self.apply_routing_mode(mode);
                    }
                }
            }
        }
        Ok(())
    }

    fn handle_claim(
        &mut self,
        header: &Header,
        claim: &GatewayClaimPayload,
        src: &Addr,
        now_us: u64,
    ) -> Result<(), Status> {
        let peer = self
            .peers
            .entry(header.sender_id)
            .or_insert_with(|| Peer::new(header.sender_id, src, now_us));
        peer.family = src.family;
        peer.ip = src.addr;
        peer.last_seen_us = now_us;
        if claim.bt_endpoint != [0u8; 6] && !is_placeholder_bt_endpoint(&claim.bt_endpoint) {
            peer.bt_endpoint = Some(claim.bt_endpoint);
        }
        if !self.trusted.contains(&header.sender_id) {
            self.host.log(
                LogLevel::Debug,
                "election",
                &format!("ignoring claim from untrusted sender={}", header.sender_id),
            );
            if (header.flags & FLAG_ACK_REQ) != 0 {
                self.send_ack(
                    header.msg_type as u8,
                    header.sequence,
                    1,
                    header.sender_id,
                    src,
                );
            }
            return Ok(());
        }
        let accept = header.epoch > self.epoch
            || (header.epoch == self.epoch
                && (self.gateway_id == header.sender_id
                    || self.gateway_id == 0
                    || header.sender_id < self.gateway_id));
        if accept {
            self.host.log(
                LogLevel::Info,
                "election",
                &format!(
                    "accepting gateway claim sender={} epoch={}",
                    header.sender_id, header.epoch
                ),
            );
            self.adopt_gateway(
                header.sender_id,
                header.epoch,
                src,
                now_us,
                true,
                claim.reason == 3,
            );
            if (header.flags & FLAG_ACK_REQ) != 0 {
                self.send_ack(
                    header.msg_type as u8,
                    header.sequence,
                    0,
                    header.sender_id,
                    src,
                );
            }
        } else if (header.flags & FLAG_ACK_REQ) != 0 {
            self.send_ack(
                header.msg_type as u8,
                header.sequence,
                1,
                header.sender_id,
                src,
            );
        }
        Ok(())
    }

    fn handle_stepdown(
        &mut self,
        header: &Header,
        _sd: &GatewayStepdownPayload,
        _src: &Addr,
        now_us: u64,
    ) -> Result<(), Status> {
        if header.sender_id == self.gateway_id && header.epoch == self.epoch {
            self.host.log(
                LogLevel::Warn,
                "election",
                &format!(
                    "gateway stepdown sender={} epoch={}; starting hard election",
                    header.sender_id, header.epoch
                ),
            );
            self.gateway_id = 0;
            self.role = Role::Candidate;
            self.margin_challenger = None;
            self.pending_claim = None;
            self.transition(State::Migrating);
            self.evaluate(now_us, true);
        }
        Ok(())
    }

    fn handle_ack(&mut self, header: &Header, ack: &AckPayload, now_us: u64) -> Result<(), Status> {
        if ack.acked_type == MessageType::Heartbeat as u8 && ack.status == 0 {
            if let Some(sent) = self
                .pending_pings
                .remove(&(header.sender_id, ack.acked_sequence))
            {
                let rtt = now_us.saturating_sub(sent);
                if let Some(peer) = self.peers.get_mut(&header.sender_id) {
                    peer.latency_samples.push(rtt);
                    while peer.latency_samples.len() > 7 {
                        peer.latency_samples.remove(0);
                    }
                    let mut sorted = peer.latency_samples.clone();
                    sorted.sort_unstable();
                    let median = sorted[sorted.len() / 2];
                    peer.latency_us = median.min(u32::MAX as u64 - 1) as u32;
                }
            }
        }
        Ok(())
    }

    fn handle_member_remove(
        &mut self,
        header: &Header,
        remove: &crate::protocol::MemberRemovePayload,
        src: &Addr,
        now_us: u64,
    ) -> Result<(), Status> {
        let sender = header.sender_id;
        let target = remove.device_id;
        if target == 0 {
            return Ok(());
        }
        {
            let peer = self
                .peers
                .entry(sender)
                .or_insert_with(|| Peer::new(sender, src, now_us));
            peer.family = src.family;
            peer.ip = src.addr;
            peer.last_seen_us = now_us;
        }
        if !self.trusted.contains(&sender) {
            return Ok(());
        }
        if target == self.config.device_id {
            self.host.log(
                LogLevel::Warn,
                "membership",
                &format!("removed from group by device_id={sender}"),
            );
            self.trusted.clear();
            self.trusted.insert(self.config.device_id);
            self.removed.insert(sender);
            self.next_membership_us = 0;
            return Ok(());
        }
        self.trusted.remove(&target);
        self.removed.insert(target);
        if let Some(peer) = self.peers.get_mut(&target) {
            peer.join_requested = false;
        }
        self.host.log(
            LogLevel::Info,
            "membership",
            &format!("device_id={target} removed by device_id={sender}"),
        );
        self.next_membership_us = 0;
        Ok(())
    }

    fn handle_join_request(
        &mut self,
        header: &Header,
        src: &Addr,
        now_us: u64,
    ) -> Result<(), Status> {
        let peer = self
            .peers
            .entry(header.sender_id)
            .or_insert_with(|| Peer::new(header.sender_id, src, now_us));
        peer.family = src.family;
        peer.ip = src.addr;
        if peer.control_port == 0 {
            peer.control_port = src.port;
        }
        peer.last_seen_us = now_us;
        if self.trusted.contains(&header.sender_id) {
            return Ok(());
        }
        if self.rejected.contains(&header.sender_id) {
            return Ok(());
        }
        if !peer.join_requested {
            peer.join_requested = true;
            self.host.log(
                LogLevel::Info,
                "membership",
                &format!(
                    "join request from device_id={} name={}",
                    header.sender_id, peer.name
                ),
            );
        }
        Ok(())
    }

    fn handle_member_admit(
        &mut self,
        header: &Header,
        admit: &MemberAdmitPayload,
        src: &Addr,
        now_us: u64,
    ) -> Result<(), Status> {
        let sender = header.sender_id;
        let target = admit.device_id;
        if target == 0 {
            return Ok(());
        }
        {
            let peer = self
                .peers
                .entry(sender)
                .or_insert_with(|| Peer::new(sender, src, now_us));
            peer.family = src.family;
            peer.ip = src.addr;
            peer.last_seen_us = now_us;
        }
        if target == self.config.device_id
            && !self.trusted.contains(&sender)
            && !self.removed.contains(&sender)
        {
            self.rejected.remove(&sender);
            if self.trusted.insert(sender) {
                self.host.log(
                    LogLevel::Info,
                    "membership",
                    &format!("accepted by device_id={sender}; trusting admitter"),
                );
                self.next_membership_us = 0;
            }
        }
        if !self.trusted.contains(&sender) {
            self.host.log(
                LogLevel::Debug,
                "membership",
                &format!("ignoring admit from untrusted sender={sender}"),
            );
            return Ok(());
        }
        if self.removed.contains(&target) {
            return Ok(());
        }
        if !self.trusted.contains(&target) && self.trusted.len() >= MAX_GROUP_MEMBERS {
            self.host.log(
                LogLevel::Warn,
                "membership",
                &format!(
                    "group full ({} devices max); ignoring admit for {}",
                    MAX_GROUP_MEMBERS, target
                ),
            );
            return Ok(());
        }
        self.rejected.remove(&target);
        if self.trusted.insert(target) {
            if let Some(peer) = self.peers.get_mut(&target) {
                peer.join_requested = false;
            }
            self.host.log(
                LogLevel::Info,
                "membership",
                &format!("device_id={target} admitted by device_id={sender}"),
            );
            self.next_membership_us = 0;
        }
        Ok(())
    }

    fn handle_membership(
        &mut self,
        header: &Header,
        membership: &MembershipPayload,
        src: &Addr,
        now_us: u64,
    ) -> Result<(), Status> {
        let sender = header.sender_id;
        {
            let peer = self
                .peers
                .entry(sender)
                .or_insert_with(|| Peer::new(sender, src, now_us));
            peer.family = src.family;
            peer.ip = src.addr;
            peer.last_seen_us = now_us;
        }
        if !self.trusted.contains(&sender) {
            self.host.log(
                LogLevel::Debug,
                "membership",
                &format!("ignoring membership from untrusted sender={sender}"),
            );
            return Ok(());
        }
        let mut added = Vec::new();
        for id in &membership.members {
            if *id == 0 || self.removed.contains(id) {
                continue;
            }
            if !self.trusted.contains(id) && self.trusted.len() >= MAX_GROUP_MEMBERS {
                self.host.log(
                    LogLevel::Warn,
                    "membership",
                    &format!(
                        "group full ({} devices max); ignoring membership id {}",
                        MAX_GROUP_MEMBERS, id
                    ),
                );
                continue;
            }
            self.rejected.remove(id);
            if self.trusted.insert(*id) {
                added.push(*id);
            }
            if let Some(peer) = self.peers.get_mut(id) {
                peer.join_requested = false;
            }
        }
        if !added.is_empty() {
            self.host.log(
                LogLevel::Info,
                "membership",
                &format!("membership sync added {:?}", added),
            );
            self.next_membership_us = 0;
        }
        Ok(())
    }

    fn update_peer_from_src(&mut self, sender: u32, src: &Addr, now_us: u64) {
        let peer = self
            .peers
            .entry(sender)
            .or_insert_with(|| Peer::new(sender, src, now_us));
        peer.family = src.family;
        peer.ip = src.addr;
        if peer.control_port == 0 {
            peer.control_port = src.port;
        }
        peer.last_seen_us = now_us;
    }

    fn handle_pair_request(
        &mut self,
        header: &Header,
        pair: &PairPayload,
        src: &Addr,
        now_us: u64,
    ) -> Result<(), Status> {
        let sender = header.sender_id;
        self.update_peer_from_src(sender, src, now_us);
        if self.trusted.contains(&sender) {
            return Ok(());
        }
        if let Some(out) = self.outgoing_pairs.remove(&sender) {
            self.host.log(
                LogLevel::Info,
                "pairing",
                &format!(
                    "mutual pair request with device_id={sender}; our_session={} peer_session={}",
                    out.session_id, pair.session_id
                ),
            );
            self.send_pair(MessageType::PairAccept, sender, pair.session_id, now_us);
            self.complete_pair(sender, now_us);
            return Ok(());
        }
        if let Some(existing) = self.incoming_pairs.get_mut(&sender) {
            if existing.accepted {
                existing.last_send_us = now_us;
                let sid = existing.session_id;
                self.send_pair(MessageType::PairAccept, sender, sid, now_us);
                return Ok(());
            }
            existing.session_id = pair.session_id;
            existing.started_us = now_us;
            existing.last_send_us = now_us;
        } else {
            self.incoming_pairs.insert(
                sender,
                PairSession {
                    session_id: pair.session_id,
                    started_us: now_us,
                    last_send_us: now_us,
                    accepted: false,
                },
            );
        }
        if let Some(peer) = self.peers.get_mut(&sender) {
            peer.join_requested = true;
            peer.pairing_out = false;
        }
        self.host.log(
            LogLevel::Info,
            "pairing",
            &format!(
                "pair request received device_id={} session={}; entered pairing mode",
                sender, pair.session_id
            ),
        );
        Ok(())
    }

    fn handle_pair_accept(
        &mut self,
        header: &Header,
        pair: &PairPayload,
        src: &Addr,
        now_us: u64,
    ) -> Result<(), Status> {
        let sender = header.sender_id;
        self.update_peer_from_src(sender, src, now_us);
        if let Some(out) = self.outgoing_pairs.get(&sender) {
            if out.session_id == pair.session_id {
                self.outgoing_pairs.remove(&sender);
                if let Some(peer) = self.peers.get_mut(&sender) {
                    peer.pairing_out = false;
                    peer.join_requested = false;
                }
                self.host.log(
                    LogLevel::Info,
                    "pairing",
                    &format!(
                        "pair accept received device_id={} session={}; both sides accepted",
                        sender, pair.session_id
                    ),
                );
                self.send_pair(MessageType::PairConfirm, sender, pair.session_id, now_us);
                self.complete_pair(sender, now_us);
                return Ok(());
            }
        }
        if self.trusted.contains(&sender) {
            self.send_pair(MessageType::PairConfirm, sender, pair.session_id, now_us);
        } else {
            self.host.log(
                LogLevel::Debug,
                "pairing",
                &format!("unexpected pair accept from device_id={sender}"),
            );
        }
        Ok(())
    }

    fn handle_pair_confirm(
        &mut self,
        header: &Header,
        pair: &PairPayload,
        src: &Addr,
        now_us: u64,
    ) -> Result<(), Status> {
        let sender = header.sender_id;
        self.update_peer_from_src(sender, src, now_us);
        if let Some(incoming) = self.incoming_pairs.get(&sender) {
            if incoming.session_id == pair.session_id {
                self.incoming_pairs.remove(&sender);
                if let Some(peer) = self.peers.get_mut(&sender) {
                    peer.join_requested = false;
                    peer.pairing_out = false;
                }
                self.host.log(
                    LogLevel::Info,
                    "pairing",
                    &format!(
                        "pair confirm received device_id={} session={}; pairing completed",
                        sender, pair.session_id
                    ),
                );
                self.complete_pair(sender, now_us);
            }
        }
        Ok(())
    }

    fn handle_pair_reject(
        &mut self,
        header: &Header,
        pair: &PairPayload,
        src: &Addr,
        now_us: u64,
    ) -> Result<(), Status> {
        let sender = header.sender_id;
        self.update_peer_from_src(sender, src, now_us);
        let removed_out = self.outgoing_pairs.remove(&sender).is_some();
        let removed_in = self.incoming_pairs.remove(&sender).is_some();
        if let Some(peer) = self.peers.get_mut(&sender) {
            peer.join_requested = false;
            peer.pairing_out = false;
        }
        if removed_out || removed_in {
            self.host.log(
                LogLevel::Warn,
                "pairing",
                &format!(
                    "pair reject received device_id={} session={}; pairing cancelled",
                    sender, pair.session_id
                ),
            );
        }
        Ok(())
    }

    fn apply_routing_mode(&mut self, mode: AudioRoutingMode) {
        if self.routing_mode == mode {
            return;
        }
        self.routing_mode = mode;
        if mode == AudioRoutingMode::Off {
            self.flush_audio();
        }
        self.host.log(
            LogLevel::Info,
            "audio",
            &format!("routing mode {}", mode.as_str().to_ascii_lowercase()),
        );
        self.emit_state();
    }

    fn send_audio_route_to(&mut self, peer_id: u32, mode: AudioRoutingMode, now_us: u64) {
        let Some(addr) = self.peers.get(&peer_id).and_then(Peer::control_addr) else {
            return;
        };
        let payload = AudioRoutePayload {
            mode: mode as u8,
            reserved: 0,
        }
        .encode();
        self.control_sequence = self.control_sequence.wrapping_add(1);
        let timestamp = (now_us / 1000) as u32;
        if let Ok(packet) = build(
            MessageType::AudioRoute,
            0,
            self.config.device_id,
            peer_id,
            self.epoch,
            self.control_sequence,
            timestamp,
            &payload,
        ) {
            let _ = self.host.send_packet(&addr, &packet);
        }
    }

    fn send_audio_route_all(&mut self, mode: AudioRoutingMode, exclude: Option<u32>, now_us: u64) {
        let payload = AudioRoutePayload {
            mode: mode as u8,
            reserved: 0,
        }
        .encode();
        self.control_sequence = self.control_sequence.wrapping_add(1);
        let timestamp = (now_us / 1000) as u32;
        let targets: Vec<(u32, Addr)> = self
            .peers
            .values()
            .filter(|p| {
                self.trusted.contains(&p.id)
                    && Some(p.id) != exclude
                    && p.id != self.config.device_id
            })
            .filter_map(|p| p.control_addr().map(|addr| (p.id, addr)))
            .collect();
        for (peer_id, addr) in targets {
            if let Ok(packet) = build(
                MessageType::AudioRoute,
                0,
                self.config.device_id,
                peer_id,
                self.epoch,
                self.control_sequence,
                timestamp,
                &payload,
            ) {
                let _ = self.host.send_packet(&addr, &packet);
            }
        }
    }

    fn handle_audio_route(
        &mut self,
        header: &Header,
        route: &AudioRoutePayload,
        now_us: u64,
    ) -> Result<(), Status> {
        if !self.trusted.contains(&header.sender_id) {
            self.host.log(
                LogLevel::Warn,
                "audio",
                &format!(
                    "ignoring audio route from untrusted sender={}",
                    header.sender_id
                ),
            );
            return Ok(());
        }
        let Some(mode) = AudioRoutingMode::from_u8(route.mode) else {
            return Ok(());
        };
        let is_gateway = self.role == Role::Gateway && self.gateway_id == self.config.device_id;
        if is_gateway {
            self.apply_routing_mode(mode);
            self.send_audio_route_all(mode, Some(header.sender_id), now_us);
            self.host.log(
                LogLevel::Info,
                "audio",
                &format!(
                    "gateway relayed routing_mode={} from={}",
                    mode.as_str(),
                    header.sender_id
                ),
            );
        } else if self.gateway_id == header.sender_id {
            self.apply_routing_mode(mode);
        } else {
            self.host.log(
                LogLevel::Debug,
                "audio",
                &format!(
                    "ignoring audio route from non-gateway sender={}",
                    header.sender_id
                ),
            );
        }
        Ok(())
    }

    fn handle_player_ctl(&mut self, header: &Header, ctl: &PlayerCtlPayload) -> Result<(), Status> {
        if !self.trusted.contains(&header.sender_id) {
            self.host.log(
                LogLevel::Warn,
                "player",
                &format!(
                    "ignoring player command from untrusted sender={}",
                    header.sender_id
                ),
            );
            return Ok(());
        }
        if self.gateway_id != header.sender_id {
            self.host.log(
                LogLevel::Debug,
                "player",
                &format!(
                    "ignoring player command from non-gateway sender={}",
                    header.sender_id
                ),
            );
            return Ok(());
        }
        let Some(command) = PlayerCommand::from_u8(ctl.command) else {
            return Ok(());
        };
        self.host.log(
            LogLevel::Info,
            "player",
            &format!(
                "received player command {} from gateway={}",
                command.as_str(),
                header.sender_id
            ),
        );
        self.host.player_command_received(command);
        Ok(())
    }

    fn handle_promote(
        &mut self,
        header: &Header,
        promote: &PromotePayload,
        now_us: u64,
    ) -> Result<(), Status> {
        if !self.trusted.contains(&header.sender_id) {
            self.host.log(
                LogLevel::Warn,
                "election",
                &format!(
                    "ignoring promote from untrusted sender={}",
                    header.sender_id
                ),
            );
            return Ok(());
        }
        if promote.device_id != self.config.device_id {
            return Ok(());
        }
        self.host.log(
            LogLevel::Info,
            "election",
            &format!("promotion requested by device_id={}", header.sender_id),
        );
        let _ = self.take_leader(now_us);
        Ok(())
    }

    fn send_bt_info_to(&mut self, peer_id: u32) {
        let Some((endpoint, name)) = self.local_bt_info.clone() else {
            return;
        };
        let Some(addr) = self.peers.get(&peer_id).and_then(Peer::control_addr) else {
            return;
        };
        let Ok(payload) = (BtInfoPayload { endpoint, name }).encode() else {
            return;
        };
        self.control_sequence = self.control_sequence.wrapping_add(1);
        let timestamp = (self.last_now_us / 1000) as u32;
        if let Ok(packet) = build(
            MessageType::BtInfo,
            0,
            self.config.device_id,
            peer_id,
            self.epoch,
            self.control_sequence,
            timestamp,
            &payload,
        ) {
            let _ = self.host.send_packet(&addr, &packet);
        }
    }

    fn send_bt_info_all(&mut self) {
        let Some((endpoint, name)) = self.local_bt_info.clone() else {
            return;
        };
        let Ok(payload) = (BtInfoPayload { endpoint, name }).encode() else {
            return;
        };
        self.control_sequence = self.control_sequence.wrapping_add(1);
        let timestamp = (self.last_now_us / 1000) as u32;
        let targets: Vec<(u32, Addr)> = self
            .peers
            .values()
            .filter(|p| self.trusted.contains(&p.id) && p.id != self.config.device_id)
            .filter_map(|p| p.control_addr().map(|addr| (p.id, addr)))
            .collect();
        for (peer_id, addr) in targets {
            if let Ok(packet) = build(
                MessageType::BtInfo,
                0,
                self.config.device_id,
                peer_id,
                self.epoch,
                self.control_sequence,
                timestamp,
                &payload,
            ) {
                let _ = self.host.send_packet(&addr, &packet);
            }
        }
    }

    fn handle_bt_info(&mut self, header: &Header, info: &BtInfoPayload) -> Result<(), Status> {
        if !self.trusted.contains(&header.sender_id) {
            return Ok(());
        }
        if info.endpoint == [0u8; 6] && info.name.is_empty() {
            return Ok(());
        }
        if is_placeholder_bt_endpoint(&info.endpoint) {
            return Ok(());
        }
        let mut changed = false;
        if let Some(peer) = self.peers.get_mut(&header.sender_id) {
            let ep = if info.endpoint == [0u8; 6] {
                None
            } else {
                Some(info.endpoint)
            };
            if ep.is_some() && peer.bt_endpoint != ep {
                peer.bt_endpoint = ep;
                changed = true;
            }
            if !info.name.is_empty() && peer.bt_name != info.name {
                peer.bt_name = info.name.clone();
                changed = true;
            }
            peer.bt_info_received = true;
        }
        if changed {
            self.host.log(
                LogLevel::Info,
                "bt",
                &format!(
                    "shared bt device from={} endpoint={} name={}",
                    header.sender_id,
                    format_bt_mac(&info.endpoint),
                    info.name
                ),
            );
        }
        Ok(())
    }

    fn flush_audio(&mut self) {
        self.audio_sources.clear();
        self.audio_last_seq.clear();
    }

    fn queue_playout(
        &mut self,
        source_id: u32,
        samples: Vec<i16>,
        frames: usize,
        channels: u8,
        sample_rate: u32,
        due_us: u64,
    ) {
        let queue = self.audio_sources.entry(source_id).or_default();
        queue.push_back(BufferedPcm {
            due_us,
            samples,
            frames,
            channels,
            sample_rate,
        });
        while queue.len() > 64 {
            queue.pop_front();
        }
    }

    fn render_playout(&mut self, now_us: u64) {
        if self.role != Role::Gateway || self.gateway_id != self.config.device_id {
            return;
        }
        let mut ids: Vec<u32> = self.audio_sources.keys().copied().collect();
        ids.sort_unstable();
        let mut program: Option<(usize, u8, u32, Vec<i32>)> = None;
        for id in ids {
            let Some(queue) = self.audio_sources.get_mut(&id) else {
                continue;
            };
            let mut stream: Option<(usize, u8, u32, Vec<i16>)> = None;
            let mut collected_frames = 0usize;
            while collected_frames < MAX_PLAYOUT_CHUNK_FRAMES
                && queue
                    .front()
                    .map(|pcm| now_us >= pcm.due_us)
                    .unwrap_or(false)
            {
                let Some(pcm) = queue.pop_front() else {
                    break;
                };
                collected_frames += pcm.frames;
                match stream.as_mut() {
                    None => {
                        stream = Some((pcm.frames, pcm.channels, pcm.sample_rate, pcm.samples));
                    }
                    Some((_, channels, rate, samples)) => {
                        if *channels == pcm.channels && *rate == pcm.sample_rate {
                            samples.extend_from_slice(&pcm.samples);
                        } else {
                            self.host.log(
                                LogLevel::Warn,
                                "audio",
                                &format!(
                                    "dropping mismatched playout chunk source={} channels={} rate={}",
                                    id, pcm.channels, pcm.sample_rate
                                ),
                            );
                        }
                    }
                }
            }
            let Some((_, channels, rate, samples)) = stream else {
                continue;
            };
            let frames = samples.len() / channels.max(1) as usize;
            match program.as_mut() {
                None => {
                    program = Some((
                        frames,
                        channels,
                        rate,
                        samples.into_iter().map(i32::from).collect(),
                    ));
                }
                Some((prog_frames, prog_channels, prog_rate, mix)) => {
                    if *prog_channels != channels || *prog_rate != rate {
                        self.host.log(
                            LogLevel::Warn,
                            "audio",
                            &format!(
                                "dropping mismatched playout source={} channels={} rate={}",
                                id, channels, rate
                            ),
                        );
                        continue;
                    }
                    if *prog_frames < frames {
                        mix.resize(frames * channels as usize, 0);
                        *prog_frames = frames;
                    }
                    for (dst, src) in mix.iter_mut().zip(samples.iter()) {
                        *dst = dst.saturating_add(i32::from(*src));
                    }
                }
            }
        }
        if let Some((frames, channels, rate, mix)) = program {
            let samples: Vec<i16> = mix
                .into_iter()
                .map(|s| s.clamp(i16::MIN as i32, i16::MAX as i32) as i16)
                .collect();
            let _ = self.host.bt_write_pcm(&samples, frames, channels, rate);
        }
    }

    fn handle_audio(
        &mut self,
        header: &Header,
        data: &[u8],
        audio_header: AudioPayloadHeader,
        now_us: u64,
    ) -> Result<(), Status> {
        if self.role != Role::Gateway || self.gateway_id != self.config.device_id {
            return Ok(());
        }
        if !self.trusted.contains(&header.sender_id) {
            return Ok(());
        }
        if header.epoch != self.epoch {
            return Ok(());
        }
        if audio_header.codec != 0 {
            return Ok(());
        }
        if audio_header.sample_rate_hz == 0 || audio_header.frame_count == 0 {
            return Ok(());
        }
        let channels = audio_header.channels as usize;
        let frames = audio_header.frame_count as usize;
        let expected = frames * channels * 2;
        if data.len() != expected {
            return Ok(());
        }
        if let Some(last) = self.audio_last_seq.get(&header.sender_id).copied() {
            if header.sequence == last {
                return Ok(());
            }
            let diff = header.sequence.wrapping_sub(last);
            if diff > 0x8000_0000 {
                return Ok(());
            }
        }
        self.audio_last_seq
            .insert(header.sender_id, header.sequence);
        let mut samples = Vec::with_capacity(frames * channels);
        let mut idx = 0;
        while idx + 1 < data.len() {
            samples.push(i16::from_le_bytes([data[idx], data[idx + 1]]));
            idx += 2;
        }
        self.queue_playout(
            header.sender_id,
            samples,
            frames,
            audio_header.channels,
            audio_header.sample_rate_hz as u32,
            now_us.saturating_add(JITTER_TARGET_US),
        );
        Ok(())
    }

    fn adopt_gateway(
        &mut self,
        sender_id: u32,
        epoch: u32,
        src: &Addr,
        now_us: u64,
        send_ack_stepdown: bool,
        manual: bool,
    ) {
        let old_gateway = self.gateway_id;
        let old_epoch = self.epoch;
        self.host.log(
            LogLevel::Info,
            "election",
            &format!(
                "adopt gateway sender={} epoch={} old_gateway={} old_epoch={}",
                sender_id, epoch, old_gateway, old_epoch
            ),
        );
        if old_gateway == self.config.device_id && self.role == Role::Gateway {
            if send_ack_stepdown && sender_id != self.config.device_id && epoch > old_epoch {
                self.send_stepdown(1, old_epoch, now_us);
            }
            let _ = self.host.bt_disconnect();
        }
        if let Some(peer) = self.peers.get_mut(&sender_id) {
            peer.family = src.family;
            peer.ip = src.addr;
            if peer.control_port == 0 {
                peer.control_port = src.port;
            }
        }
        if self.epoch != epoch || self.gateway_id != sender_id {
            self.flush_audio();
        }
        self.epoch = epoch;
        self.gateway_id = sender_id;
        if manual {
            self.routing_mode = AudioRoutingMode::Manual;
        }
        if sender_id != self.config.device_id {
            self.role = Role::Candidate;
        }
        self.last_switch_us = now_us;
        self.margin_challenger = None;
        self.pending_claim = None;
        if matches!(
            self.state,
            State::Starting | State::Degraded | State::Migrating | State::Up
        ) {
            self.transition(State::Up);
        }
        self.emit_state();
    }

    fn relinquish_gateway(&mut self, reason: u8, now_us: u64) {
        if self.role != Role::Gateway && self.gateway_id != self.config.device_id {
            return;
        }
        let old_epoch = self.epoch;
        self.host.log(
            LogLevel::Warn,
            "election",
            &format!(
                "relinquishing gateway reason={} epoch={}",
                reason, old_epoch
            ),
        );
        self.send_stepdown(reason, old_epoch, now_us);
        let _ = self.host.bt_disconnect();
        self.flush_audio();
        self.role = Role::Candidate;
        self.gateway_id = 0;
        self.pending_claim = None;
        self.margin_challenger = None;
        self.transition(State::Migrating);
        self.emit_state();
    }

    fn local_eligible(&self) -> bool {
        !matches!(self.state, State::Down | State::Failed | State::Draining)
    }

    fn local_gateway_state(&self) -> State {
        if self.config.bt_capable
            && !(self.local.bt_connected && self.local.bt_link_quality_pct >= BT_WARN_QUALITY_PCT)
        {
            State::Degraded
        } else {
            State::Up
        }
    }

    fn local_score(&self) -> f64 {
        if self.config.bt_capable && self.local.bt_link_quality_pct == 0 {
            return 0.0;
        }
        if self.local.score_init {
            self.local.score
        } else {
            raw_score(self.local.bt_link_quality_pct)
        }
    }

    fn peer_score(peer: &Peer) -> f64 {
        if peer.bt_link_quality_pct == 0 {
            return 0.0;
        }
        if peer.score_init {
            peer.score
        } else {
            raw_score(peer.bt_link_quality_pct)
        }
    }

    fn peer_eligible(&self, peer: &Peer, now_us: u64) -> bool {
        self.trusted.contains(&peer.id)
            && peer.has_heartbeat
            && !matches!(peer.state, State::Down | State::Failed | State::Draining)
            && now_us.saturating_sub(peer.last_heartbeat_us)
                <= self.config.peer_timeout_ms as u64 * 1000
    }

    fn best_candidate(&self, now_us: u64) -> Option<(u32, f64)> {
        let mut best: Option<(u32, f64)> = None;
        if self.local_eligible() {
            best = Some((self.config.device_id, self.local_score()));
        }
        for peer in self.peers.values() {
            if !self.peer_eligible(peer, now_us) {
                continue;
            }
            let score = Self::peer_score(peer);
            match best {
                None => best = Some((peer.id, score)),
                Some((best_id, best_score)) => {
                    if score > best_score + 1e-9
                        || ((score - best_score).abs() <= 1e-9 && peer.id < best_id)
                    {
                        best = Some((peer.id, score));
                    }
                }
            }
        }
        best
    }

    fn evaluate(&mut self, now_us: u64, hard: bool) {
        if matches!(self.state, State::Down | State::Failed | State::Draining) {
            return;
        }
        if self.epoch == 0 && self.gateway_id == 0 && now_us < self.startup_deadline_us {
            return;
        }
        let Some((best_id, best_score)) = self.best_candidate(now_us) else {
            self.margin_challenger = None;
            return;
        };
        if self.gateway_id == 0 || hard {
            if best_id == self.config.device_id
                && self.role != Role::Gateway
                && self.local_eligible()
            {
                let reason = if self.epoch > 0 { 1 } else { 0 };
                self.claim_gateway(reason, now_us);
            }
            return;
        }

        let incumbent_id = self.gateway_id;
        if best_id == incumbent_id {
            self.margin_challenger = None;
            return;
        }
        let hub = self.config.peer_timeout_ms as u64 * 1000;
        let incumbent_score = if incumbent_id == self.config.device_id {
            Some(self.local_score())
        } else {
            self.peers.get(&incumbent_id).and_then(|peer| {
                if peer.has_heartbeat && now_us.saturating_sub(peer.last_heartbeat_us) <= hub {
                    Some(Self::peer_score(peer))
                } else {
                    None
                }
            })
        };
        let Some(incumbent_score) = incumbent_score else {
            if best_id == self.config.device_id && self.role != Role::Gateway {
                self.claim_gateway(1, now_us);
            }
            return;
        };
        let incumbent_valid = if incumbent_id == self.config.device_id {
            self.local_eligible()
        } else {
            self.peers
                .get(&incumbent_id)
                .map(|peer| self.peer_eligible(peer, now_us))
                .unwrap_or(false)
        };
        if self.routing_mode != AudioRoutingMode::Auto && incumbent_valid {
            self.margin_challenger = None;
            return;
        }
        if best_id != self.config.device_id {
            self.margin_challenger = None;
            return;
        }
        let incumbent_quality = if incumbent_id == self.config.device_id {
            self.local.bt_link_quality_pct
        } else {
            self.peers
                .get(&incumbent_id)
                .map(|p| p.bt_link_quality_pct)
                .unwrap_or(0)
        };
        let low_quality = incumbent_quality < BT_LOW_QUALITY_PCT;
        let margin = self.config.switch_margin_pct as f64 / 100.0;
        let qualifies = if low_quality {
            best_score > incumbent_score + 1e-9
        } else {
            best_score >= incumbent_score * (1.0 + margin) || incumbent_score <= 0.0
        };
        if !qualifies {
            self.margin_challenger = None;
            return;
        }
        let dwell_us = self.config.dwell_ms as u64 * 1000;
        let cooldown_us = self.config.cooldown_ms as u64 * 1000;
        let (_, since) = match self.margin_challenger {
            Some((id, since)) if id == self.config.device_id => (id, since),
            _ => {
                self.margin_challenger = Some((self.config.device_id, now_us));
                return;
            }
        };
        if now_us.saturating_sub(since) >= dwell_us
            && (low_quality || now_us.saturating_sub(self.last_switch_us) >= cooldown_us)
        {
            self.claim_gateway(0, now_us);
        }
    }

    fn claim_gateway(&mut self, reason: u8, now_us: u64) {
        if !self.local_eligible() {
            return;
        }
        let mut new_epoch = self.epoch.wrapping_add(1);
        if new_epoch == 0 {
            new_epoch = 1;
        }
        let previous_gateway = self.gateway_id;
        let shared = if previous_gateway != 0 && previous_gateway != self.config.device_id {
            self.peers.get(&previous_gateway).and_then(|p| {
                p.bt_endpoint
                    .filter(|ep| *ep != [0u8; 6] && !is_placeholder_bt_endpoint(ep))
                    .map(|ep| (ep, p.bt_name.clone()))
            })
        } else {
            None
        };
        let selected_endpoint = if self.config.bt_capable {
            shared
                .as_ref()
                .map(|(ep, _)| *ep)
                .or_else(|| {
                    if self.config.bt_endpoint != [0u8; 6] {
                        Some(self.config.bt_endpoint)
                    } else {
                        self.local_bt_info.as_ref().map(|(ep, _)| *ep)
                    }
                })
                .unwrap_or([0u8; 6])
        } else {
            [0u8; 6]
        };
        if selected_endpoint != [0u8; 6] {
            self.config.bt_endpoint = selected_endpoint;
            if self.config.bt_capable {
                let name = shared
                    .and_then(|(ep, name)| {
                        if ep == selected_endpoint && !name.is_empty() {
                            Some(name)
                        } else {
                            None
                        }
                    })
                    .or_else(|| {
                        self.local_bt_info.as_ref().and_then(|(ep, name)| {
                            if *ep == selected_endpoint {
                                Some(name.clone())
                            } else {
                                None
                            }
                        })
                    })
                    .unwrap_or_else(|| default_bt_name(&selected_endpoint));
                self.local_bt_info = Some((selected_endpoint, name));
            }
        }
        self.flush_audio();
        self.epoch = new_epoch;
        self.gateway_id = self.config.device_id;
        self.role = Role::Gateway;
        if reason == 3 {
            self.routing_mode = AudioRoutingMode::Manual;
        }
        self.last_switch_us = now_us;
        self.margin_challenger = None;
        self.claim_sequence = self.claim_sequence.wrapping_add(1);
        self.host.log(
            LogLevel::Info,
            "election",
            &format!(
                "claim gateway epoch={} reason={} endpoint={:02x?}",
                new_epoch, reason, self.config.bt_endpoint
            ),
        );
        let claim = GatewayClaimPayload {
            bt_endpoint: self.config.bt_endpoint,
            reason,
            reserved: 0,
        };
        let timestamp = (now_us / 1000) as u32;
        if let Ok(packet) = build(
            MessageType::GatewayClaim,
            FLAG_ACK_REQ,
            self.config.device_id,
            BROADCAST_ID,
            self.epoch,
            self.claim_sequence,
            timestamp,
            &claim.encode(),
        ) {
            let _ = self
                .host
                .send_packet(&Addr::broadcast_v4(self.config.control_port), &packet);
            self.pending_claim = Some(PendingClaim {
                packet,
                retransmit_until_us: now_us
                    .saturating_add(self.config.peer_timeout_ms as u64 * 1000),
                next_retry_us: now_us.saturating_add(self.config.heartbeat_ms as u64 * 1000),
            });
        }
        if self.config.bt_capable && self.config.bt_endpoint != [0u8; 6] {
            let _ = self.host.bt_connect(self.config.bt_endpoint);
        }
        let new_state = self.local_gateway_state();
        self.state = new_state;
        self.emit_state();
    }

    fn send_hello(&mut self, now_us: u64) {
        self.send_hello_msg(
            Addr::broadcast_v4(self.config.control_port),
            BROADCAST_ID,
            0,
            now_us,
        );
    }

    fn send_hello_msg(&mut self, dst: Addr, dst_id: u32, flags: u8, now_us: u64) {
        let hello = HelloPayload {
            version_min: VERSION,
            version_max: VERSION,
            bt_capable: self.config.bt_capable,
            control_port: self.config.control_port,
            audio_port: self.config.audio_port,
            name: self.local_name.clone(),
        };
        let Ok(payload) = hello.encode() else {
            return;
        };
        self.host.log(
            LogLevel::Debug,
            "discovery",
            &format!(
                "HELLO sent dst_id={} flags={} dst_port={}",
                dst_id, flags, dst.port
            ),
        );
        self.control_sequence = self.control_sequence.wrapping_add(1);
        let timestamp = (now_us / 1000) as u32;
        if let Ok(packet) = build(
            MessageType::Hello,
            flags,
            self.config.device_id,
            dst_id,
            self.epoch,
            self.control_sequence,
            timestamp,
            &payload,
        ) {
            let _ = self.host.send_packet(&dst, &packet);
        }
    }

    fn send_heartbeat(&mut self, now_us: u64) {
        let raw = raw_score(self.local.bt_link_quality_pct);
        update_ewma(&mut self.local.score, &mut self.local.score_init, raw);
        let location = self.local.location;
        let hb = HeartbeatPayload {
            state: self.state as u8,
            role: self.role as u8,
            bt_link_quality_pct: self.local.bt_link_quality_pct,
            loss_pct: self.local.loss_pct,
            jitter_ms: self.local.jitter_ms,
            location_age_ms: location.map(|l| l.age_ms).unwrap_or(LOCATION_UNKNOWN_AGE),
            location_x_cm: location.map(|l| l.x_cm).unwrap_or(0),
            location_y_cm: location.map(|l| l.y_cm).unwrap_or(0),
            location_z_cm: location.map(|l| l.z_cm).unwrap_or(0),
            bt_rssi_dbm: self.local.bt_rssi_dbm,
            reserved: 0xC0 | (self.routing_mode as u8),
        };
        let payload = hb.encode();
        self.control_sequence = self.control_sequence.wrapping_add(1);
        let timestamp = (now_us / 1000) as u32;
        let peer_addrs: Vec<(u32, Addr)> = self
            .peers
            .values()
            .filter_map(|peer| peer.control_addr().map(|addr| (peer.id, addr)))
            .collect();
        if peer_addrs.is_empty() {
            return;
        }
        for (peer_id, addr) in peer_addrs {
            if let Ok(packet) = build(
                MessageType::Heartbeat,
                FLAG_ACK_REQ,
                self.config.device_id,
                peer_id,
                self.epoch,
                self.control_sequence,
                timestamp,
                &payload,
            ) {
                let _ = self.host.send_packet(&addr, &packet);
                self.pending_pings
                    .insert((peer_id, self.control_sequence), now_us);
            }
        }
    }

    fn send_member_admit(&mut self, device_id: u32, now_us: u64) {
        let payload = MemberAdmitPayload { device_id }.encode();
        self.control_sequence = self.control_sequence.wrapping_add(1);
        let timestamp = (now_us / 1000) as u32;
        if let Ok(packet) = build(
            MessageType::MemberAdmit,
            0,
            self.config.device_id,
            BROADCAST_ID,
            self.epoch,
            self.control_sequence,
            timestamp,
            &payload,
        ) {
            let _ = self
                .host
                .send_packet(&Addr::broadcast_v4(self.config.control_port), &packet);
        }
    }

    fn send_membership(&mut self, now_us: u64) {
        let mut members: Vec<u32> = self.trusted.iter().copied().collect();
        members.sort_unstable();
        if members.len() > 64 {
            members.truncate(64);
        }
        let membership = MembershipPayload { members };
        let Ok(payload) = membership.encode() else {
            return;
        };
        self.control_sequence = self.control_sequence.wrapping_add(1);
        let timestamp = (now_us / 1000) as u32;
        let peer_addrs: Vec<(u32, Addr)> = self
            .peers
            .values()
            .filter_map(|peer| peer.control_addr().map(|addr| (peer.id, addr)))
            .collect();
        for (peer_id, addr) in peer_addrs {
            if let Ok(packet) = build(
                MessageType::Membership,
                0,
                self.config.device_id,
                peer_id,
                self.epoch,
                self.control_sequence,
                timestamp,
                &payload,
            ) {
                let _ = self.host.send_packet(&addr, &packet);
            }
        }
    }

    fn send_pair(&mut self, msg_type: MessageType, device_id: u32, session_id: u32, now_us: u64) {
        let Some(addr) = self.peers.get(&device_id).and_then(Peer::control_addr) else {
            return;
        };
        let payload = PairPayload { session_id }.encode();
        self.control_sequence = self.control_sequence.wrapping_add(1);
        let timestamp = (now_us / 1000) as u32;
        if let Ok(packet) = build(
            msg_type,
            0,
            self.config.device_id,
            device_id,
            self.epoch,
            self.control_sequence,
            timestamp,
            &payload,
        ) {
            let _ = self.host.send_packet(&addr, &packet);
        }
    }

    fn send_member_remove(&mut self, device_id: u32, now_us: u64) {
        let payload = crate::protocol::MemberRemovePayload { device_id }.encode();
        self.control_sequence = self.control_sequence.wrapping_add(1);
        let timestamp = (now_us / 1000) as u32;
        if let Ok(packet) = build(
            MessageType::MemberRemove,
            0,
            self.config.device_id,
            BROADCAST_ID,
            self.epoch,
            self.control_sequence,
            timestamp,
            &payload,
        ) {
            let _ = self
                .host
                .send_packet(&Addr::broadcast_v4(self.config.control_port), &packet);
        }
    }

    fn send_stepdown(&mut self, reason: u8, epoch: u32, now_us: u64) {
        self.host.log(
            LogLevel::Info,
            "election",
            &format!("send gateway stepdown reason={} epoch={}", reason, epoch),
        );
        let payload = GatewayStepdownPayload {
            reason,
            reserved: [0; 3],
        };
        self.control_sequence = self.control_sequence.wrapping_add(1);
        let timestamp = (now_us / 1000) as u32;
        if let Ok(packet) = build(
            MessageType::GatewayStepdown,
            0,
            self.config.device_id,
            BROADCAST_ID,
            epoch,
            self.control_sequence,
            timestamp,
            &payload.encode(),
        ) {
            let _ = self
                .host
                .send_packet(&Addr::broadcast_v4(self.config.control_port), &packet);
        }
    }

    fn send_ack(
        &mut self,
        acked_type: u8,
        acked_sequence: u32,
        status: u8,
        dst_id: u32,
        fallback_src: &Addr,
    ) {
        let payload = AckPayload {
            acked_type,
            status,
            acked_sequence,
            reserved: 0,
        };
        let dst = self
            .peers
            .get(&dst_id)
            .and_then(Peer::control_addr)
            .unwrap_or(*fallback_src);
        self.control_sequence = self.control_sequence.wrapping_add(1);
        let timestamp = (self.last_now_us / 1000) as u32;
        if let Ok(packet) = build(
            MessageType::Ack,
            0,
            self.config.device_id,
            dst_id,
            self.epoch,
            self.control_sequence,
            timestamp,
            &payload.encode(),
        ) {
            let _ = self.host.send_packet(&dst, &packet);
        }
    }

    fn transition(&mut self, new_state: State) {
        if self.state != new_state {
            self.state = new_state;
            self.emit_state();
        }
    }

    fn emit_state(&mut self) {
        self.host.state_changed(self.state, self.role, self.epoch);
        let gateway = if self.gateway_id != 0 && self.gateway_id != self.config.device_id {
            self.peers.get(&self.gateway_id).and_then(Peer::audio_addr)
        } else {
            None
        };
        self.host.audio_route_changed(
            self.state,
            self.role,
            self.gateway_id,
            gateway.as_ref(),
            self.epoch,
            self.routing_mode,
        );
    }
}
