use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr, UdpSocket};
use std::process::{Command, Stdio};

use edge_bt_core::{Addr, AudioRoutingMode, Host, LogLevel, Role, State, Status};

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
    pub logger: Logger,
    pub last_emitted: Option<(State, Role, u32)>,
    pub last_route: Option<(State, Role, u32, u32, AudioRoutingMode)>,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum BtDriver {
    Noop,
    Bluetoothctl,
}

impl LinuxHost {
    fn bt_call(&self, op: &str, endpoint: [u8; 6]) -> Result<(), Status> {
        let mac = format_mac(endpoint);
        let result = match self.bt_driver {
            BtDriver::Noop => {
                eprintln!("bt {op} {mac}");
                Ok(())
            }
            BtDriver::Bluetoothctl => {
                let status = Command::new("bluetoothctl")
                    .args([op, &mac])
                    .stdout(Stdio::null())
                    .stderr(Stdio::null())
                    .status()
                    .map_err(|_| Status::Io)?;
                if status.success() {
                    Ok(())
                } else {
                    Err(Status::Io)
                }
            }
        };
        match result {
            Ok(()) => self.logger.log(
                LogLevel::Info,
                "bt",
                &format!("bluetoothctl driver {op} {mac} ok"),
            ),
            Err(e) => self.logger.log(
                LogLevel::Error,
                "bt",
                &format!("bluetoothctl driver {op} {mac} failed status={e:?}"),
            ),
        }
        result
    }
}

impl Host for LinuxHost {
    fn send_packet(&mut self, dst: &Addr, packet: &[u8]) -> Result<(), Status> {
        if !dst.is_broadcast()
            && packet.len() > 5
            && packet[5] == edge_bt_core::protocol::MessageType::Audio as u8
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
        self.bt_call("connect", endpoint)
    }

    fn bt_disconnect(&mut self) -> Result<(), Status> {
        let result = match self.bt_driver {
            BtDriver::Noop => {
                eprintln!("bt disconnect");
                Ok(())
            }
            BtDriver::Bluetoothctl => {
                let status = Command::new("bluetoothctl")
                    .arg("disconnect")
                    .stdout(Stdio::null())
                    .stderr(Stdio::null())
                    .status()
                    .map_err(|_| Status::Io)?;
                if status.success() {
                    Ok(())
                } else {
                    Err(Status::Io)
                }
            }
        };
        match result {
            Ok(()) => self.logger.log(LogLevel::Info, "bt", "bt disconnect ok"),
            Err(_) => self
                .logger
                .log(LogLevel::Error, "bt", "bt disconnect failed"),
        }
        result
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
        self.audio.on_state(state, role, epoch);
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
