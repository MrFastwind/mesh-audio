#![allow(clippy::missing_safety_doc)]

use std::ffi::{c_char, c_void, CString};
use std::os::raw::c_int;
use std::ptr;

use crate::engine::{
    Addr, AudioRoutingMode, Config, Engine, Host, LogLevel, PlayerCommand, Role, State, Status,
};

#[repr(C)]
#[derive(Clone, Copy)]
pub struct EbtAddr {
    pub family: u8,
    pub port: u16,
    pub addr: [u8; 16],
}

#[repr(C)]
#[derive(Clone, Copy)]
pub struct EbtConfig {
    pub device_id: u32,
    pub control_port: u16,
    pub audio_port: u16,
    pub bt_capable: u8,
    pub bt_endpoint: [u8; 6],
    pub heartbeat_ms: u32,
    pub peer_timeout_ms: u32,
    pub switch_margin_pct: u32,
    pub dwell_ms: u32,
    pub cooldown_ms: u32,
}

#[repr(C)]
#[derive(Clone, Copy)]
pub struct EbtCallbacks {
    pub user: *mut c_void,
    pub send_packet:
        Option<unsafe extern "C" fn(*mut c_void, *const EbtAddr, *const u8, usize) -> c_int>,
    pub bt_connect: Option<unsafe extern "C" fn(*mut c_void, *const u8) -> c_int>,
    pub bt_disconnect: Option<unsafe extern "C" fn(*mut c_void) -> c_int>,
    pub bt_write_pcm:
        Option<unsafe extern "C" fn(*mut c_void, *const i16, usize, u8, u32) -> c_int>,
    pub state_changed: Option<unsafe extern "C" fn(*mut c_void, State, Role, u32)>,
    pub audio_route_changed:
        Option<unsafe extern "C" fn(*mut c_void, State, Role, u32, *const EbtAddr, u32, u8)>,
    pub player_command: Option<unsafe extern "C" fn(*mut c_void, u8)>,
    pub log: Option<unsafe extern "C" fn(*mut c_void, LogLevel, *const c_char, *const c_char)>,
}

#[repr(C)]
#[derive(Clone, Copy)]
pub struct EbtSnapshot {
    pub state: State,
    pub role: Role,
    pub epoch: u32,
    pub gateway_id: u32,
    pub peer_count: u32,
    pub trusted_count: u32,
    pub bt_connected: u8,
    pub bt_link_quality_pct: u8,
}

#[repr(C)]
#[derive(Clone, Copy)]
pub struct EbtPeerInfo {
    pub device_id: u32,
    pub trusted: u8,
    pub join_requested: u8,
    pub bt_capable: u8,
    pub quality_pct: u8,
    pub role: Role,
    pub state: State,
    pub control_port: u16,
    pub audio_port: u16,
    pub family: u8,
    pub pairing_out: u8,
    pub reserved: [u8; 2],
    pub latency_us: u32,
    pub ip: [u8; 16],
    pub name: [u8; 64],
}

struct CffiHost {
    callbacks: EbtCallbacks,
}

impl Host for CffiHost {
    fn send_packet(&mut self, dst: &Addr, packet: &[u8]) -> Result<(), Status> {
        let callback = self.callbacks.send_packet.ok_or(Status::Io)?;
        let c_dst = EbtAddr {
            family: dst.family,
            port: dst.port,
            addr: dst.addr,
        };
        let rc = unsafe { callback(self.callbacks.user, &c_dst, packet.as_ptr(), packet.len()) };
        if rc == 0 {
            Ok(())
        } else {
            Err(Status::Io)
        }
    }

    fn bt_connect(&mut self, endpoint: [u8; 6]) -> Result<(), Status> {
        let callback = self.callbacks.bt_connect.ok_or(Status::Io)?;
        let rc = unsafe { callback(self.callbacks.user, endpoint.as_ptr()) };
        if rc == 0 {
            Ok(())
        } else {
            Err(Status::Io)
        }
    }

    fn bt_disconnect(&mut self) -> Result<(), Status> {
        let callback = self.callbacks.bt_disconnect.ok_or(Status::Io)?;
        let rc = unsafe { callback(self.callbacks.user) };
        if rc == 0 {
            Ok(())
        } else {
            Err(Status::Io)
        }
    }

    fn bt_write_pcm(
        &mut self,
        samples: &[i16],
        frames: usize,
        channels: u8,
        sample_rate: u32,
    ) -> Result<(), Status> {
        let callback = self.callbacks.bt_write_pcm.ok_or(Status::Io)?;
        let rc = unsafe {
            callback(
                self.callbacks.user,
                samples.as_ptr(),
                frames,
                channels,
                sample_rate,
            )
        };
        if rc == 0 {
            Ok(())
        } else {
            Err(Status::Io)
        }
    }

    fn state_changed(&mut self, state: State, role: Role, epoch: u32) {
        if let Some(callback) = self.callbacks.state_changed {
            unsafe { callback(self.callbacks.user, state, role, epoch) };
        }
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
        if let Some(callback) = self.callbacks.audio_route_changed {
            let c_gateway = gateway.map(|dst| EbtAddr {
                family: dst.family,
                port: dst.port,
                addr: dst.addr,
            });
            let ptr = c_gateway
                .as_ref()
                .map(|a| a as *const EbtAddr)
                .unwrap_or(ptr::null());
            unsafe {
                callback(
                    self.callbacks.user,
                    state,
                    role,
                    gateway_id,
                    ptr,
                    epoch,
                    routing_mode as u8,
                )
            };
        }
    }

    fn player_command_received(&mut self, command: PlayerCommand) {
        if let Some(callback) = self.callbacks.player_command {
            unsafe { callback(self.callbacks.user, command as u8) };
        }
    }

    fn log(&mut self, level: LogLevel, component: &str, message: &str) {
        let Some(callback) = self.callbacks.log else {
            return;
        };
        let Ok(component) = CString::new(component) else {
            return;
        };
        let Ok(message) = CString::new(message) else {
            return;
        };
        unsafe {
            callback(
                self.callbacks.user,
                level,
                component.as_ptr(),
                message.as_ptr(),
            )
        };
    }
}

#[allow(non_camel_case_types)]
pub struct ebt_ctx {
    engine: Engine<CffiHost>,
}

fn err(code: Status) -> c_int {
    code as c_int
}

unsafe fn addr_from_c(c: *const EbtAddr) -> Result<Addr, Status> {
    if c.is_null() {
        return Err(Status::Invalid);
    }
    let c = *c;
    Ok(Addr {
        family: c.family,
        port: c.port,
        addr: c.addr,
    })
}

#[no_mangle]
pub unsafe extern "C" fn ebt_create(
    cfg: *const EbtConfig,
    cb: *const EbtCallbacks,
    out: *mut *mut ebt_ctx,
) -> c_int {
    if cfg.is_null() || cb.is_null() || out.is_null() {
        return err(Status::Invalid);
    }
    let cfg = *cfg;
    let cb = *cb;
    let config = Config {
        device_id: cfg.device_id,
        control_port: cfg.control_port,
        audio_port: cfg.audio_port,
        bt_capable: cfg.bt_capable != 0,
        bt_endpoint: cfg.bt_endpoint,
        heartbeat_ms: cfg.heartbeat_ms,
        peer_timeout_ms: cfg.peer_timeout_ms,
        switch_margin_pct: cfg.switch_margin_pct,
        dwell_ms: cfg.dwell_ms,
        cooldown_ms: cfg.cooldown_ms,
    };
    match Engine::new(config, CffiHost { callbacks: cb }) {
        Ok(engine) => {
            let ctx = Box::new(ebt_ctx { engine });
            *out = Box::into_raw(ctx);
            err(Status::Ok)
        }
        Err(status) => err(status),
    }
}

#[no_mangle]
pub unsafe extern "C" fn ebt_destroy(ctx: *mut ebt_ctx) {
    if !ctx.is_null() {
        drop(Box::from_raw(ctx));
    }
}

#[no_mangle]
pub unsafe extern "C" fn ebt_up(ctx: *mut ebt_ctx) -> c_int {
    let Some(ctx) = ctx.as_mut() else {
        return err(Status::Invalid);
    };
    match ctx.engine.up() {
        Ok(()) => err(Status::Ok),
        Err(status) => err(status),
    }
}

#[no_mangle]
pub unsafe extern "C" fn ebt_down(ctx: *mut ebt_ctx) -> c_int {
    let Some(ctx) = ctx.as_mut() else {
        return err(Status::Invalid);
    };
    match ctx.engine.down() {
        Ok(()) => err(Status::Ok),
        Err(status) => err(status),
    }
}

#[no_mangle]
pub unsafe extern "C" fn ebt_tick(ctx: *mut ebt_ctx, now_us: u64) -> c_int {
    let Some(ctx) = ctx.as_mut() else {
        return err(Status::Invalid);
    };
    match ctx.engine.tick(now_us) {
        Ok(()) => err(Status::Ok),
        Err(status) => err(status),
    }
}

#[no_mangle]
pub unsafe extern "C" fn ebt_recv_packet(
    ctx: *mut ebt_ctx,
    src: *const EbtAddr,
    packet: *const u8,
    len: usize,
    now_us: u64,
) -> c_int {
    let Some(ctx) = ctx.as_mut() else {
        return err(Status::Invalid);
    };
    let src = match addr_from_c(src) {
        Ok(v) => v,
        Err(status) => return err(status),
    };
    if packet.is_null() && len != 0 {
        return err(Status::Invalid);
    }
    let bytes = if len == 0 {
        &[]
    } else {
        std::slice::from_raw_parts(packet, len)
    };
    match ctx.engine.recv_packet(&src, bytes, now_us) {
        Ok(()) => err(Status::Ok),
        Err(status) => err(status),
    }
}

#[no_mangle]
pub unsafe extern "C" fn ebt_on_bt_link(
    ctx: *mut ebt_ctx,
    connected: u8,
    endpoint: *const u8,
    rssi_dbm: i8,
    quality_pct: u8,
    now_us: u64,
) -> c_int {
    let Some(ctx) = ctx.as_mut() else {
        return err(Status::Invalid);
    };
    let endpoint = if endpoint.is_null() {
        [0u8; 6]
    } else {
        let mut ep = [0u8; 6];
        ptr::copy_nonoverlapping(endpoint, ep.as_mut_ptr(), 6);
        ep
    };
    match ctx
        .engine
        .on_bt_link(connected != 0, endpoint, rssi_dbm, quality_pct, now_us)
    {
        Ok(()) => err(Status::Ok),
        Err(status) => err(status),
    }
}

#[no_mangle]
pub unsafe extern "C" fn ebt_on_endpoint_changed(
    ctx: *mut ebt_ctx,
    endpoint: *const u8,
    now_us: u64,
) -> c_int {
    let Some(ctx) = ctx.as_mut() else {
        return err(Status::Invalid);
    };
    if endpoint.is_null() {
        return err(Status::Invalid);
    }
    let mut ep = [0u8; 6];
    ptr::copy_nonoverlapping(endpoint, ep.as_mut_ptr(), 6);
    match ctx.engine.on_endpoint_changed(ep, now_us) {
        Ok(()) => err(Status::Ok),
        Err(status) => err(status),
    }
}

#[no_mangle]
pub unsafe extern "C" fn ebt_on_location(
    ctx: *mut ebt_ctx,
    x_cm: i32,
    y_cm: i32,
    z_cm: i32,
    age_ms: u32,
    now_us: u64,
) -> c_int {
    let Some(ctx) = ctx.as_mut() else {
        return err(Status::Invalid);
    };
    match ctx.engine.on_location(x_cm, y_cm, z_cm, age_ms, now_us) {
        Ok(()) => err(Status::Ok),
        Err(status) => err(status),
    }
}

#[no_mangle]
pub unsafe extern "C" fn ebt_on_signal(
    ctx: *mut ebt_ctx,
    peer_id: u32,
    rssi_dbm: i8,
    quality_pct: u8,
    now_us: u64,
) -> c_int {
    let Some(ctx) = ctx.as_mut() else {
        return err(Status::Invalid);
    };
    match ctx.engine.on_signal(peer_id, rssi_dbm, quality_pct, now_us) {
        Ok(()) => err(Status::Ok),
        Err(status) => err(status),
    }
}

#[no_mangle]
pub unsafe extern "C" fn ebt_on_capture_pcm(
    ctx: *mut ebt_ctx,
    samples: *const i16,
    frames: usize,
    channels: u8,
    sample_rate_hz: u32,
    timestamp_us: u64,
) -> c_int {
    let Some(ctx) = ctx.as_mut() else {
        return err(Status::Invalid);
    };
    if samples.is_null() && frames != 0 {
        return err(Status::Invalid);
    }
    let count = frames.saturating_mul(channels as usize);
    let slice = if count == 0 {
        &[]
    } else {
        std::slice::from_raw_parts(samples, count)
    };
    match ctx
        .engine
        .on_capture_pcm(slice, frames, channels, sample_rate_hz, timestamp_us)
    {
        Ok(()) => err(Status::Ok),
        Err(status) => err(status),
    }
}

#[no_mangle]
pub unsafe extern "C" fn ebt_get_snapshot(ctx: *const ebt_ctx, out: *mut EbtSnapshot) -> c_int {
    let Some(ctx) = ctx.as_ref() else {
        return err(Status::Invalid);
    };
    if out.is_null() {
        return err(Status::Invalid);
    }
    let snap = ctx.engine.snapshot();
    *out = EbtSnapshot {
        state: snap.state,
        role: snap.role,
        epoch: snap.epoch,
        gateway_id: snap.gateway_id,
        peer_count: snap.peer_count,
        trusted_count: snap.trusted_count,
        bt_connected: if snap.bt_connected { 1 } else { 0 },
        bt_link_quality_pct: snap.bt_link_quality_pct,
    };
    err(Status::Ok)
}

#[no_mangle]
pub unsafe extern "C" fn ebt_take_leader(ctx: *mut ebt_ctx, now_us: u64) -> c_int {
    let Some(ctx) = ctx.as_mut() else {
        return err(Status::Invalid);
    };
    match ctx.engine.take_leader(now_us) {
        Ok(()) => err(Status::Ok),
        Err(status) => err(status),
    }
}

#[no_mangle]
pub unsafe extern "C" fn ebt_set_audio_routing(
    ctx: *mut ebt_ctx,
    enabled: u8,
    now_us: u64,
) -> c_int {
    let Some(ctx) = ctx.as_mut() else {
        return err(Status::Invalid);
    };
    match ctx.engine.set_audio_routing(enabled != 0, now_us) {
        Ok(()) => err(Status::Ok),
        Err(status) => err(status),
    }
}

#[no_mangle]
pub unsafe extern "C" fn ebt_set_audio_routing_mode(
    ctx: *mut ebt_ctx,
    mode: u8,
    now_us: u64,
) -> c_int {
    let Some(ctx) = ctx.as_mut() else {
        return err(Status::Invalid);
    };
    let Some(mode) = AudioRoutingMode::from_u8(mode) else {
        return err(Status::Invalid);
    };
    match ctx.engine.set_audio_routing_mode(mode, now_us) {
        Ok(()) => err(Status::Ok),
        Err(status) => err(status),
    }
}

#[no_mangle]
pub unsafe extern "C" fn ebt_audio_routing_mode(ctx: *const ebt_ctx) -> c_int {
    let Some(ctx) = ctx.as_ref() else {
        return 0;
    };
    ctx.engine.audio_routing_mode() as c_int
}

#[no_mangle]
pub unsafe extern "C" fn ebt_audio_routing_enabled(ctx: *const ebt_ctx) -> c_int {
    let Some(ctx) = ctx.as_ref() else {
        return 0;
    };
    if ctx.engine.audio_routing_enabled() {
        1
    } else {
        0
    }
}

#[no_mangle]
pub unsafe extern "C" fn ebt_send_player_command(
    ctx: *mut ebt_ctx,
    command: u8,
    now_us: u64,
) -> c_int {
    let Some(ctx) = ctx.as_mut() else {
        return err(Status::Invalid);
    };
    let Some(command) = PlayerCommand::from_u8(command) else {
        return err(Status::Invalid);
    };
    match ctx.engine.send_player_command(command, now_us) {
        Ok(()) => err(Status::Ok),
        Err(status) => err(status),
    }
}

#[no_mangle]
pub unsafe extern "C" fn ebt_set_bt_device_info(
    ctx: *mut ebt_ctx,
    endpoint: *const u8,
    name: *const c_char,
) -> c_int {
    let Some(ctx) = ctx.as_mut() else {
        return err(Status::Invalid);
    };
    if endpoint.is_null() {
        return err(Status::Invalid);
    }
    let mut ep = [0u8; 6];
    unsafe { ptr::copy_nonoverlapping(endpoint, ep.as_mut_ptr(), 6) };
    let name = if name.is_null() {
        ""
    } else {
        match unsafe { std::ffi::CStr::from_ptr(name) }.to_str() {
            Ok(s) => s,
            Err(_) => return err(Status::Invalid),
        }
    };
    ctx.engine.set_bt_device_info(ep, name);
    err(Status::Ok)
}

#[no_mangle]
pub unsafe extern "C" fn ebt_request_promote(
    ctx: *mut ebt_ctx,
    device_id: u32,
    now_us: u64,
) -> c_int {
    let Some(ctx) = ctx.as_mut() else {
        return err(Status::Invalid);
    };
    match ctx.engine.request_promote(device_id, now_us) {
        Ok(()) => err(Status::Ok),
        Err(status) => err(status),
    }
}

#[no_mangle]
pub unsafe extern "C" fn ebt_add_paired_device(ctx: *mut ebt_ctx, device_id: u32) -> c_int {
    let Some(ctx) = ctx.as_mut() else {
        return err(Status::Invalid);
    };
    match ctx.engine.add_paired_device(device_id) {
        Ok(()) => err(Status::Ok),
        Err(status) => err(status),
    }
}

#[no_mangle]
pub unsafe extern "C" fn ebt_discover(ctx: *mut ebt_ctx, now_us: u64) -> c_int {
    let Some(ctx) = ctx.as_mut() else {
        return err(Status::Invalid);
    };
    match ctx.engine.discover(now_us) {
        Ok(()) => err(Status::Ok),
        Err(status) => err(status),
    }
}

#[no_mangle]
pub unsafe extern "C" fn ebt_accept_device(
    ctx: *mut ebt_ctx,
    device_id: u32,
    now_us: u64,
) -> c_int {
    let Some(ctx) = ctx.as_mut() else {
        return err(Status::Invalid);
    };
    match ctx.engine.accept_device(device_id, now_us) {
        Ok(()) => err(Status::Ok),
        Err(status) => err(status),
    }
}

#[no_mangle]
pub unsafe extern "C" fn ebt_reject_device(
    ctx: *mut ebt_ctx,
    device_id: u32,
    now_us: u64,
) -> c_int {
    let Some(ctx) = ctx.as_mut() else {
        return err(Status::Invalid);
    };
    match ctx.engine.reject_device(device_id, now_us) {
        Ok(()) => err(Status::Ok),
        Err(status) => err(status),
    }
}

#[no_mangle]
pub unsafe extern "C" fn ebt_get_peers(
    ctx: *const ebt_ctx,
    out: *mut EbtPeerInfo,
    max_peers: u32,
    out_count: *mut u32,
) -> c_int {
    let Some(ctx) = ctx.as_ref() else {
        return err(Status::Invalid);
    };
    if out_count.is_null() {
        return err(Status::Invalid);
    }
    let peers = ctx.engine.peers();
    *out_count = peers.len() as u32;
    if out.is_null() || max_peers == 0 {
        return err(Status::Ok);
    }
    let count = peers.len().min(max_peers as usize);
    for (i, peer) in peers.iter().take(count).enumerate() {
        let mut name = [0u8; 64];
        let bytes = peer.name.as_bytes();
        let n = bytes.len().min(63);
        name[..n].copy_from_slice(&bytes[..n]);
        *out.add(i) = EbtPeerInfo {
            device_id: peer.device_id,
            trusted: if peer.trusted { 1 } else { 0 },
            join_requested: if peer.join_requested { 1 } else { 0 },
            bt_capable: if peer.bt_capable { 1 } else { 0 },
            quality_pct: peer.quality_pct,
            role: peer.role,
            state: peer.state,
            control_port: peer.control_port,
            audio_port: peer.audio_port,
            family: peer.family,
            pairing_out: if peer.pairing_out { 1 } else { 0 },
            reserved: [0; 2],
            latency_us: peer.latency_us,
            ip: peer.ip,
            name,
        };
    }
    err(Status::Ok)
}

#[no_mangle]
pub unsafe extern "C" fn ebt_set_local_name(ctx: *mut ebt_ctx, name: *const c_char) -> c_int {
    let Some(ctx) = ctx.as_mut() else {
        return err(Status::Invalid);
    };
    if name.is_null() {
        return err(Status::Invalid);
    }
    let Ok(name) = std::ffi::CStr::from_ptr(name).to_str() else {
        return err(Status::Invalid);
    };
    match ctx.engine.set_local_name(name) {
        Ok(()) => err(Status::Ok),
        Err(status) => err(status),
    }
}

#[no_mangle]
pub unsafe extern "C" fn ebt_unpair_device(
    ctx: *mut ebt_ctx,
    device_id: u32,
    now_us: u64,
) -> c_int {
    let Some(ctx) = ctx.as_mut() else {
        return err(Status::Invalid);
    };
    match ctx.engine.unpair_device(device_id, now_us) {
        Ok(()) => err(Status::Ok),
        Err(status) => err(status),
    }
}
