use std::collections::{HashMap, VecDeque};
use std::ffi::{c_char, c_int, c_void, CString};
use std::io::{BufReader, Read, Write};
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::mpsc::{self, SyncSender};
use std::sync::{Arc, Mutex};
use std::thread::{self, JoinHandle};
use std::time::Duration;

use mesh_audio_core::{LogLevel, Role, State};

use crate::logging::Logger;

const CAPTURE_QUEUE_LIMIT: usize = 16;

#[derive(Debug, Clone)]
pub struct PcmChunk {
    pub samples: Vec<i16>,
    pub frames: usize,
    pub channels: u8,
    pub rate: u32,
}

#[derive(Debug, Clone)]
pub struct AudioConfig {
    pub device_id: u32,
    pub driver: String,
    pub sample_rate: u32,
    pub channels: u8,
    pub virtual_name: Option<String>,
    pub bt_sink: String,
    pub pulse_source: Option<String>,
    pub pulse_sink: String,
}

#[derive(Clone)]
pub struct AudioPipeline {
    shared: Arc<Shared>,
}

struct Shared {
    config: AudioConfig,
    logger: Logger,
    capture: Arc<Mutex<VecDeque<PcmChunk>>>,
    routing_enabled: Arc<AtomicBool>,
    virtual_input_node: String,
    fallback_sink: String,
    manage_default_sink: bool,
    bt_endpoint: Mutex<Option<[u8; 6]>>,
    inner: Mutex<Inner>,
}

struct Inner {
    state: State,
    role: Role,
    epoch: u32,
    remote_gateway: bool,
    last_key: Option<(State, Role, u32, bool)>,
    pw: Option<PwHandle>,
    pw_callback: Option<Box<CaptureCallback>>,
    pulse_capture: Option<PulseCapture>,
    pulse_playback: Option<PulsePlayback>,
    capture_enabled: bool,
    output_enabled: bool,
    default_sink_taken: bool,
    restore_default_sink: Option<String>,
    gateway_app_sink: Option<String>,
    moved_sink_inputs: Vec<(String, String)>,
    playback_epoch: Arc<AtomicU32>,
    last_error: Option<String>,
    output_target: String,
    output_target_index: String,
}

#[repr(C)]
struct PwHandle {
    raw: *mut c_void,
}

unsafe impl Send for PwHandle {}

impl Drop for PwHandle {
    fn drop(&mut self) {
        unsafe { mesh_pw_destroy(self.raw) };
    }
}

#[repr(C)]
struct CaptureCallback {
    queue: Arc<Mutex<VecDeque<PcmChunk>>>,
    routing_enabled: Arc<AtomicBool>,
    channels: u8,
    rate: u32,
}

type PwPcmCallback = extern "C" fn(*mut c_void, *const i16, usize);

extern "C" {
    fn mesh_pw_new(
        rate: c_int,
        channels: c_int,
        node_prefix: *const c_char,
        err: *mut c_char,
        err_len: usize,
    ) -> *mut c_void;
    fn mesh_pw_set_pcm_callback(handle: *mut c_void, cb: PwPcmCallback, user: *mut c_void);
    fn mesh_pw_create_graph(
        handle: *mut c_void,
        node_prefix: *const c_char,
        bt_target: *const c_char,
        err: *mut c_char,
        err_len: usize,
    ) -> c_int;
    fn mesh_pw_set_bt_active(handle: *mut c_void, active: c_int);
    fn mesh_pw_bt_ready(handle: *mut c_void) -> c_int;
    fn mesh_pw_set_bt_target(
        handle: *mut c_void,
        target: *const c_char,
        err: *mut c_char,
        err_len: usize,
    ) -> c_int;
    fn mesh_pw_write_monitor(handle: *mut c_void, samples: *const i16, count: usize) -> c_int;
    fn mesh_pw_write_bt(handle: *mut c_void, samples: *const i16, count: usize) -> c_int;
    fn mesh_pw_flush(handle: *mut c_void);
    fn mesh_pw_destroy(handle: *mut c_void);
}

extern "C" fn pw_capture_cb(user: *mut c_void, samples: *const i16, frames: usize) {
    if user.is_null() || samples.is_null() || frames == 0 {
        return;
    }
    let cb = unsafe { &*(user as *const CaptureCallback) };
    if !cb.routing_enabled.load(Ordering::SeqCst) {
        return;
    }
    let count = frames.saturating_mul(cb.channels as usize);
    let values = unsafe { std::slice::from_raw_parts(samples, count) };
    let chunk = PcmChunk {
        samples: values.to_vec(),
        frames,
        channels: cb.channels,
        rate: cb.rate,
    };
    push_capture(&cb.queue, chunk);
}

fn push_capture(queue: &Arc<Mutex<VecDeque<PcmChunk>>>, chunk: PcmChunk) {
    if let Ok(mut q) = queue.lock() {
        while q.len() >= CAPTURE_QUEUE_LIMIT {
            q.pop_front();
        }
        q.push_back(chunk);
    }
}

fn bt_sink_prefix(endpoint: [u8; 6]) -> String {
    format!(
        "bluez_output.{:02X}_{:02X}_{:02X}_{:02X}_{:02X}_{:02X}",
        endpoint[0], endpoint[1], endpoint[2], endpoint[3], endpoint[4], endpoint[5]
    )
}

fn find_bt_sink(sinks: &HashMap<String, String>, endpoint: [u8; 6]) -> Option<(String, String)> {
    let prefix = bt_sink_prefix(endpoint);
    sinks
        .iter()
        .find(|(_, name)| *name == &prefix || name.starts_with(&format!("{prefix}.")))
        .map(|(index, name)| (name.clone(), index.clone()))
}

fn find_sink_index(sinks: &HashMap<String, String>, name: &str) -> String {
    sinks
        .iter()
        .find(|(_, sink_name)| sink_name.as_str() == name)
        .map(|(index, _)| index.clone())
        .unwrap_or_default()
}

fn query_default_sink() -> Option<String> {
    let out = Command::new("pactl")
        .args(["get-default-sink"])
        .stderr(Stdio::null())
        .output()
        .ok()?;
    if !out.status.success() {
        return None;
    }
    let name = String::from_utf8_lossy(&out.stdout).trim().to_string();
    if name.is_empty() || name == "@DEFAULT_SINK@" {
        None
    } else {
        Some(name)
    }
}

fn set_default_sink(name: &str) -> Result<(), String> {
    let out = Command::new("pactl")
        .args(["set-default-sink", name])
        .stderr(Stdio::piped())
        .output()
        .map_err(|e| format!("pactl failed: {e}"))?;
    if out.status.success() {
        Ok(())
    } else {
        Err(String::from_utf8_lossy(&out.stderr).trim().to_string())
    }
}

fn list_sink_names() -> HashMap<String, String> {
    let mut map = HashMap::new();
    let Ok(out) = Command::new("pactl")
        .args(["list", "short", "sinks"])
        .stderr(Stdio::null())
        .output()
    else {
        return map;
    };
    if !out.status.success() {
        return map;
    }
    let text = String::from_utf8_lossy(&out.stdout);
    for line in text.lines() {
        let cols: Vec<&str> = line.split_whitespace().collect();
        if cols.len() >= 2 {
            map.insert(cols[0].to_string(), cols[1].to_string());
        }
    }
    map
}

fn fallback_output_sink(exclude: &str) -> Option<String> {
    let sinks = list_sink_names();
    let mut candidates: Vec<String> = sinks.into_values().collect();
    candidates.sort();
    candidates
        .into_iter()
        .find(|name| name != exclude && !name.starts_with("mesh-audio-"))
}

fn list_app_sink_inputs() -> Vec<(String, String, String)> {
    // (sink-input id, sink index, application.name)
    let Ok(out) = Command::new("pactl")
        .args(["list", "sink-inputs"])
        .stderr(Stdio::null())
        .output()
    else {
        return Vec::new();
    };
    if !out.status.success() {
        return Vec::new();
    }
    let text = String::from_utf8_lossy(&out.stdout);
    let mut out_vec = Vec::new();
    let mut id: Option<String> = None;
    let mut sink: Option<String> = None;
    let mut app = String::new();
    let flush = |out_vec: &mut Vec<(String, String, String)>,
                 id: &mut Option<String>,
                 sink: &mut Option<String>,
                 app: &mut String| {
        if let (Some(i), Some(sk)) = (id.take(), sink.take()) {
            out_vec.push((i, sk, std::mem::take(app)));
        } else {
            *id = None;
            *sink = None;
            app.clear();
        }
    };
    for line in text.lines() {
        let t = line.trim();
        if let Some(rest) = t.strip_prefix("Sink Input #") {
            flush(&mut out_vec, &mut id, &mut sink, &mut app);
            id = Some(rest.trim().to_string());
        } else if let Some(rest) = t.strip_prefix("Sink:") {
            sink = Some(rest.trim().to_string());
        } else if let Some(rest) = t.strip_prefix("application.name =") {
            app = rest.trim().trim_matches('"').to_string();
        }
    }
    flush(&mut out_vec, &mut id, &mut sink, &mut app);
    out_vec
}

fn move_sink_input(id: &str, sink: &str) -> Result<(), String> {
    let out = Command::new("pactl")
        .args(["move-sink-input", id, sink])
        .stderr(Stdio::piped())
        .output()
        .map_err(|e| format!("pactl move failed: {e}"))?;
    if out.status.success() {
        Ok(())
    } else {
        Err(String::from_utf8_lossy(&out.stderr).trim().to_string())
    }
}

fn move_app_streams_to(logger: &Logger, target_node: &str, inner: &mut Inner) {
    let sinks = list_sink_names();
    let inputs = list_app_sink_inputs();
    let mut moved = 0usize;
    for (id, sink_idx, app) in inputs {
        if app == "mesh-audio-linux" {
            continue;
        }
        let Some(sink_name) = sinks.get(&sink_idx).cloned() else {
            continue;
        };
        if sink_name == target_node {
            continue;
        }
        if !inner.moved_sink_inputs.iter().any(|(x, _)| x == &id) {
            inner
                .moved_sink_inputs
                .push((id.clone(), sink_name.clone()));
        }
        match move_sink_input(&id, target_node) {
            Ok(()) => moved += 1,
            Err(e) => logger.log(
                LogLevel::Debug,
                "audio",
                &format!("stream move failed id={id}: {e}"),
            ),
        }
    }
    if moved > 0 {
        logger.log(
            LogLevel::Info,
            "audio",
            &format!("moved {moved} app stream(s) to {target_node}"),
        );
    }
}

fn restore_moved_streams(
    logger: &Logger,
    virtual_node: &str,
    gateway_sink: Option<&str>,
    inner: &mut Inner,
) {
    if inner.moved_sink_inputs.is_empty() {
        return;
    }
    let sinks = list_sink_names();
    let current: HashMap<String, String> = list_app_sink_inputs()
        .into_iter()
        .filter_map(|(id, idx, _)| sinks.get(&idx).map(|name| (id, name.clone())))
        .collect();
    let moved = std::mem::take(&mut inner.moved_sink_inputs);
    let mut restored = 0usize;
    for (id, orig) in moved {
        let cur = current.get(&id).map(String::as_str);
        let from_managed =
            cur == Some(virtual_node) || gateway_sink.map(|g| cur == Some(g)).unwrap_or(false);
        if from_managed && cur != Some(orig.as_str()) && move_sink_input(&id, &orig).is_ok() {
            restored += 1;
        }
    }
    if restored > 0 {
        logger.log(
            LogLevel::Info,
            "audio",
            &format!("restored {restored} app stream(s) to original sinks"),
        );
    }
}

fn take_managed_default(logger: &Logger, virtual_node: &str, fallback: &str, inner: &mut Inner) {
    if inner.default_sink_taken {
        return;
    }
    let current = query_default_sink();
    if current.as_deref() == Some(virtual_node) {
        if inner.restore_default_sink.is_none() && !fallback.is_empty() {
            inner.restore_default_sink = Some(fallback.to_string());
        }
        inner.default_sink_taken = true;
        inner.gateway_app_sink = None;
        move_app_streams_to(logger, virtual_node, inner);
        return;
    }
    match set_default_sink(virtual_node) {
        Ok(()) => {
            logger.log(
                LogLevel::Info,
                "audio",
                &format!(
                    "default sink switched to {} for capture (was {})",
                    virtual_node,
                    current.as_deref().unwrap_or("unknown")
                ),
            );
            if inner.restore_default_sink.is_none() {
                inner.restore_default_sink = current;
            }
            inner.default_sink_taken = true;
            inner.gateway_app_sink = None;
            move_app_streams_to(logger, virtual_node, inner);
        }
        Err(e) => logger.log(
            LogLevel::Error,
            "audio",
            &format!("failed to set default capture sink {virtual_node}: {e}"),
        ),
    }
}

fn route_gateway_apps(logger: &Logger, target: &str, fallback: &str, inner: &mut Inner) {
    let current = query_default_sink();
    if inner.gateway_app_sink.as_deref() == Some(target) && current.as_deref() == Some(target) {
        return;
    }
    if inner.restore_default_sink.is_none() {
        inner.restore_default_sink = current
            .as_deref()
            .filter(|name| !name.starts_with("mesh-audio-"))
            .map(str::to_string)
            .or_else(|| (!fallback.is_empty()).then(|| fallback.to_string()));
    }
    inner.default_sink_taken = false;
    let mut applied = current.as_deref() == Some(target);
    if !applied {
        match set_default_sink(target) {
            Ok(()) => {
                logger.log(
                    LogLevel::Info,
                    "audio",
                    &format!(
                        "default sink switched to {target} for gateway playback (was {})",
                        current.as_deref().unwrap_or("unknown")
                    ),
                );
                applied = true;
            }
            Err(e) => logger.log(
                LogLevel::Warn,
                "audio",
                &format!("failed to set default sink {target}: {e}"),
            ),
        }
    }
    if applied {
        move_app_streams_to(logger, target, inner);
        inner.gateway_app_sink = Some(target.to_string());
    } else {
        inner.gateway_app_sink = None;
    }
}

fn restore_managed_default(logger: &Logger, virtual_node: &str, inner: &mut Inner) {
    let gateway_sink = inner.gateway_app_sink.take();
    let was_taken = inner.default_sink_taken;
    inner.default_sink_taken = false;
    if !was_taken && gateway_sink.is_none() && inner.restore_default_sink.is_none() {
        return;
    }
    let Some(orig) = inner.restore_default_sink.take() else {
        restore_moved_streams(logger, virtual_node, gateway_sink.as_deref(), inner);
        return;
    };
    restore_moved_streams(logger, virtual_node, gateway_sink.as_deref(), inner);
    let current = query_default_sink();
    let managed =
        current.as_deref() == Some(virtual_node) || gateway_sink.as_deref() == current.as_deref();
    if !managed {
        logger.log(
            LogLevel::Info,
            "audio",
            &format!("default sink changed externally; keeping current default instead of {orig}"),
        );
        return;
    }
    match set_default_sink(&orig) {
        Ok(()) => logger.log(
            LogLevel::Info,
            "audio",
            &format!("default sink restored to {orig}"),
        ),
        Err(e) => logger.log(
            LogLevel::Error,
            "audio",
            &format!("failed to restore default sink {orig}: {e}"),
        ),
    }
}

impl AudioPipeline {
    pub fn new(mut config: AudioConfig, logger: Logger) -> Self {
        let prefix = config
            .virtual_name
            .clone()
            .unwrap_or_else(|| format!("mesh-audio-{}", config.device_id));
        let virtual_input_node = format!("{prefix}-in");
        let mut manage_default_sink = config.driver == "pipewire"
            && !prefix.is_empty()
            && !prefix.chars().any(|c| c.is_whitespace());
        let mut restore_stale_default: Option<String> = None;
        let mut fallback_sink = String::new();
        if manage_default_sink {
            if config.bt_sink.is_empty() || config.bt_sink == "@DEFAULT_SINK@" {
                let mut resolved = query_default_sink();
                for _ in 0..10 {
                    if resolved.is_some() {
                        break;
                    }
                    thread::sleep(Duration::from_millis(200));
                    resolved = query_default_sink();
                }
                match resolved {
                    Some(sink) => config.bt_sink = sink,
                    None => {
                        logger.log(
                            LogLevel::Warn,
                            "audio",
                            "cannot resolve default sink for explicit output target; capture takeover disabled",
                        );
                        manage_default_sink = false;
                    }
                }
            }
            if config.bt_sink == virtual_input_node || config.bt_sink.starts_with("mesh-audio-") {
                if let Some(fallback) = fallback_output_sink(&virtual_input_node) {
                    logger.log(
                        LogLevel::Warn,
                        "audio",
                        &format!(
                            "stale default sink {}; using output target {}",
                            virtual_input_node, fallback
                        ),
                    );
                    config.bt_sink = fallback.clone();
                    restore_stale_default = Some(fallback);
                } else {
                    logger.log(
                        LogLevel::Warn,
                        "audio",
                        "output target is virtual input and no fallback sink exists; capture takeover disabled",
                    );
                    manage_default_sink = false;
                }
            }
            if config.bt_sink == "@DEFAULT_SINK@" {
                logger.log(
                    LogLevel::Warn,
                    "audio",
                    "output target unresolved default sink; capture takeover disabled",
                );
                manage_default_sink = false;
            }
            if !config.bt_sink.is_empty()
                && !config.bt_sink.starts_with("mesh-audio-")
                && !config.bt_sink.starts_with("bluez_")
            {
                fallback_sink = config.bt_sink.clone();
            } else if let Some(fallback) = fallback_output_sink(&virtual_input_node) {
                fallback_sink = fallback;
            }
        }
        Self {
            shared: Arc::new(Shared {
                config: config.clone(),
                logger,
                capture: Arc::new(Mutex::new(VecDeque::new())),
                routing_enabled: Arc::new(AtomicBool::new(true)),
                virtual_input_node,
                fallback_sink,
                manage_default_sink,
                bt_endpoint: Mutex::new(None),
                inner: Mutex::new(Inner {
                    state: State::Down,
                    role: Role::None,
                    epoch: 0,
                    remote_gateway: false,
                    last_key: None,
                    pw: None,
                    pw_callback: None,
                    pulse_capture: None,
                    pulse_playback: None,
                    capture_enabled: false,
                    output_enabled: false,
                    default_sink_taken: false,
                    restore_default_sink: restore_stale_default,
                    gateway_app_sink: None,
                    moved_sink_inputs: Vec::new(),
                    playback_epoch: Arc::new(AtomicU32::new(0)),
                    last_error: None,
                    output_target: config.bt_sink.clone(),
                    output_target_index: String::new(),
                }),
            }),
        }
    }

    /// Controller-level routing switch. Keeps owned endpoints alive but stops
    /// capture and playback and flushes stale audio when disabled.
    pub fn set_routing_enabled(&self, enabled: bool) {
        let prev = self.shared.routing_enabled.swap(enabled, Ordering::SeqCst);
        if prev == enabled {
            return;
        }
        if let Ok(mut q) = self.shared.capture.lock() {
            q.clear();
        }
        if !enabled {
            if let Ok(mut inner) = self.shared.inner.lock() {
                inner.capture_enabled = false;
                inner.output_enabled = false;
                inner.playback_epoch.store(inner.epoch, Ordering::SeqCst);
                self.flush_output_inner(&mut inner);
                if let Some(pw) = inner.pw.as_ref() {
                    unsafe { mesh_pw_set_bt_active(pw.raw, 0) };
                }
                inner.last_key = None;
                if self.shared.manage_default_sink {
                    restore_managed_default(
                        &self.shared.logger,
                        &self.shared.virtual_input_node,
                        &mut inner,
                    );
                }
            }
            self.shared
                .logger
                .log(LogLevel::Info, "audio", "routing disabled by controller");
            return;
        }
        let state_role = self
            .shared
            .inner
            .lock()
            .ok()
            .map(|inner| (inner.state, inner.role, inner.epoch, inner.remote_gateway));
        if let Some((state, role, epoch, remote_gateway)) = state_role {
            if let Ok(mut inner) = self.shared.inner.lock() {
                inner.last_key = None;
            }
            self.on_state(state, role, epoch, remote_gateway);
        }
        self.shared
            .logger
            .log(LogLevel::Info, "audio", "routing enabled by controller");
    }

    pub fn set_bt_endpoint(&self, endpoint: [u8; 6]) {
        if let Ok(mut ep) = self.shared.bt_endpoint.lock() {
            *ep = if endpoint == [0u8; 6] {
                None
            } else {
                Some(endpoint)
            };
        }
    }

    pub fn refresh_output_target(&self) {
        if self.shared.config.driver != "pipewire" {
            return;
        }
        let endpoint = self.shared.bt_endpoint.lock().ok().and_then(|ep| *ep);
        let mut inner = match self.shared.inner.lock() {
            Ok(g) => g,
            Err(_) => return,
        };
        let base = if !self.shared.fallback_sink.is_empty() {
            self.shared.fallback_sink.clone()
        } else {
            self.shared.config.bt_sink.clone()
        };
        let sinks = list_sink_names();
        let (desired, desired_index) = if inner.role == Role::Gateway {
            endpoint
                .and_then(|ep| find_bt_sink(&sinks, ep))
                .unwrap_or_else(|| (base.clone(), find_sink_index(&sinks, &base)))
        } else {
            (base.clone(), find_sink_index(&sinks, &base))
        };
        if desired.starts_with("mesh-audio-") || desired == "@DEFAULT_SINK@" || desired.is_empty() {
            return;
        }
        let need_recreate = inner.role == Role::Gateway
            && inner.output_enabled
            && inner
                .pw
                .as_ref()
                .map(|pw| unsafe { mesh_pw_bt_ready(pw.raw) } == 0)
                .unwrap_or(false);
        let target_changed = desired != inner.output_target
            || (!desired_index.is_empty() && desired_index != inner.output_target_index);
        if target_changed || need_recreate {
            let Some(pw) = inner.pw.as_ref() else {
                inner.output_target = desired.clone();
                inner.output_target_index = desired_index;
                if inner.role == Role::Gateway && self.shared.manage_default_sink {
                    route_gateway_apps(
                        &self.shared.logger,
                        &desired,
                        &self.shared.fallback_sink,
                        &mut inner,
                    );
                }
                return;
            };
            let ctarget = match CString::new(desired.as_str()) {
                Ok(v) => v,
                Err(_) => return,
            };
            let mut err = [0 as c_char; 256];
            let rc = unsafe {
                mesh_pw_set_bt_target(pw.raw, ctarget.as_ptr(), err.as_mut_ptr(), err.len())
            };
            if rc == 0 {
                let previous = std::mem::replace(&mut inner.output_target, desired);
                inner.output_target_index = desired_index;
                if target_changed {
                    self.shared.logger.log(
                        LogLevel::Info,
                        "audio",
                        &format!(
                            "output target switched {} -> {}",
                            previous, inner.output_target
                        ),
                    );
                } else {
                    self.shared.logger.log(
                        LogLevel::Debug,
                        "audio",
                        &format!("playback stream recreated target={}", inner.output_target),
                    );
                }
            } else {
                let msg = c_err(&err);
                self.shared.logger.log(
                    if target_changed {
                        LogLevel::Error
                    } else {
                        LogLevel::Debug
                    },
                    "audio",
                    &format!("failed to switch output target to {desired}: {msg}"),
                );
                return;
            }
        }
        if inner.role == Role::Gateway && self.shared.manage_default_sink {
            let target = inner.output_target.clone();
            route_gateway_apps(
                &self.shared.logger,
                &target,
                &self.shared.fallback_sink,
                &mut inner,
            );
        }
    }

    pub fn on_state(&self, state: State, role: Role, epoch: u32, remote_gateway: bool) {
        let mut inner = match self.shared.inner.lock() {
            Ok(g) => g,
            Err(_) => return,
        };
        if inner.last_key == Some((state, role, epoch, remote_gateway)) {
            return;
        }
        let epoch_changed = inner.epoch != epoch;
        inner.last_key = Some((state, role, epoch, remote_gateway));
        inner.state = state;
        inner.role = role;
        inner.epoch = epoch;
        inner.remote_gateway = remote_gateway;

        if state == State::Draining {
            inner.capture_enabled = false;
            inner.output_enabled = false;
            if self.shared.manage_default_sink {
                restore_managed_default(
                    &self.shared.logger,
                    &self.shared.virtual_input_node,
                    &mut inner,
                );
            }
            inner.playback_epoch.store(epoch, Ordering::SeqCst);
            self.flush_output(&mut inner);
            if let Some(pw) = inner.pw.as_ref() {
                unsafe { mesh_pw_set_bt_active(pw.raw, 0) };
            }
            self.shared.logger.log(
                LogLevel::Info,
                "audio",
                &format!(
                    "pipeline drain state={} role={} epoch={}",
                    state_name(state),
                    role_name(role),
                    epoch
                ),
            );
            return;
        }
        if matches!(state, State::Down | State::Failed) {
            inner.capture_enabled = false;
            inner.output_enabled = false;
            if self.shared.manage_default_sink {
                restore_managed_default(
                    &self.shared.logger,
                    &self.shared.virtual_input_node,
                    &mut inner,
                );
            }
            inner.playback_epoch.store(epoch, Ordering::SeqCst);
            self.shared.logger.log(
                LogLevel::Info,
                "audio",
                &format!(
                    "pipeline close state={} role={} epoch={}",
                    state_name(state),
                    role_name(role),
                    epoch
                ),
            );
            drop(inner);
            self.close_all();
            return;
        }

        if inner.pw.is_none() && self.shared.config.driver == "pipewire" {
            self.ensure_pipewire(&mut inner);
        }
        if self.shared.config.driver == "pulse" {
            if inner.pulse_capture.is_none() {
                self.ensure_pulse_capture(&mut inner);
            }
            let cfg = self.shared.config.clone();
            ensure_pulse_playback(&mut inner, &cfg, &self.shared.logger);
        }

        let routing_on = self.shared.routing_enabled.load(Ordering::SeqCst);
        // Do not touch the default sink/application streams during startup or
        // while local gateway is being elected; only capture once a remote
        // gateway is confirmed by the network state.
        let want_capture = routing_on
            && role != Role::Gateway
            && remote_gateway
            && matches!(
                state,
                State::Starting | State::Up | State::Degraded | State::Migrating
            );
        if self.shared.manage_default_sink && inner.pw.is_some() {
            if want_capture {
                take_managed_default(
                    &self.shared.logger,
                    &self.shared.virtual_input_node,
                    &self.shared.fallback_sink,
                    &mut inner,
                );
            } else {
                restore_managed_default(
                    &self.shared.logger,
                    &self.shared.virtual_input_node,
                    &mut inner,
                );
            }
        }
        if want_capture && !inner.capture_enabled {
            inner.capture_enabled = true;
            self.shared.logger.log(
                LogLevel::Info,
                "audio",
                &format!(
                    "capture enabled state={} role={} epoch={}",
                    state_name(state),
                    role_name(role),
                    epoch
                ),
            );
        }
        if !want_capture {
            inner.capture_enabled = false;
        }

        let want_output =
            routing_on && role == Role::Gateway && matches!(state, State::Up | State::Degraded);
        if epoch_changed || inner.output_enabled != want_output {
            inner.playback_epoch.store(epoch, Ordering::SeqCst);
            self.flush_output(&mut inner);
        }
        inner.output_enabled = want_output;
        if let Some(pw) = inner.pw.as_ref() {
            unsafe { mesh_pw_set_bt_active(pw.raw, if want_output { 1 } else { 0 }) };
        }
        if !want_output {
            if let Some(pb) = inner.pulse_playback.as_ref() {
                pb.epoch.store(epoch, Ordering::SeqCst);
            }
        }
        self.shared.logger.log(
            LogLevel::Info,
            "audio",
            &format!(
                "route state={} role={} epoch={} capture={} output={}",
                state_name(state),
                role_name(role),
                epoch,
                inner.capture_enabled,
                inner.output_enabled
            ),
        );
    }

    pub fn write_program(
        &self,
        samples: &[i16],
        frames: usize,
        channels: u8,
        sample_rate: u32,
    ) -> Result<(), String> {
        if frames == 0
            || channels != self.shared.config.channels
            || sample_rate != self.shared.config.sample_rate
        {
            return Err(format!(
                "pcm format mismatch frames={} channels={} rate={} expected_channels={} expected_rate={}",
                frames, channels, sample_rate, self.shared.config.channels, self.shared.config.sample_rate
            ));
        }
        let inner = self
            .shared
            .inner
            .lock()
            .map_err(|_| "audio lock poisoned".to_string())?;
        if !inner.output_enabled || inner.role != Role::Gateway {
            return Ok(());
        }
        let count = frames * channels as usize;
        let samples = &samples[..samples.len().min(count)];
        match self.shared.config.driver.as_str() {
            "pipewire" => {
                let Some(pw) = inner.pw.as_ref() else {
                    return Ok(());
                };
                unsafe {
                    mesh_pw_write_monitor(pw.raw, samples.as_ptr(), samples.len());
                    mesh_pw_write_bt(pw.raw, samples.as_ptr(), samples.len());
                }
                Ok(())
            }
            "pulse" => {
                let Some(pb) = inner.pulse_playback.as_ref() else {
                    return Ok(());
                };
                let mut bytes = Vec::with_capacity(samples.len() * 2);
                for s in samples {
                    bytes.extend_from_slice(&s.to_le_bytes());
                }
                match pb.tx.try_send(PulseBlock {
                    epoch: inner.epoch,
                    bytes,
                    channels,
                    rate: sample_rate,
                }) {
                    Ok(()) => Ok(()),
                    Err(mpsc::TrySendError::Full(_)) => Ok(()),
                    Err(mpsc::TrySendError::Disconnected(_)) => {
                        Err("pulse playback worker stopped".into())
                    }
                }
            }
            _ => Ok(()),
        }
    }

    pub fn drain_capture(&self) -> Vec<PcmChunk> {
        let inner = match self.shared.inner.lock() {
            Ok(g) => g,
            Err(_) => return Vec::new(),
        };
        if !inner.capture_enabled || !self.shared.routing_enabled.load(Ordering::SeqCst) {
            return Vec::new();
        }
        drop(inner);
        let mut out = Vec::new();
        if let Ok(mut q) = self.shared.capture.lock() {
            while let Some(c) = q.pop_front() {
                out.push(c);
            }
        }
        out
    }

    pub fn shutdown(&self) {
        self.close_all();
    }

    fn ensure_pipewire(&self, inner: &mut Inner) {
        let cfg = &self.shared.config;
        let prefix = cfg
            .virtual_name
            .clone()
            .unwrap_or_else(|| format!("mesh-audio-{}", cfg.device_id));
        if prefix.is_empty() || prefix.chars().any(|c| c.is_whitespace()) {
            self.log_error(
                inner,
                "virtual node prefix must be non-empty without spaces",
            );
            return;
        }
        let cprefix = match CString::new(prefix.as_str()) {
            Ok(v) => v,
            Err(_) => {
                self.log_error(inner, "invalid virtual node prefix");
                return;
            }
        };
        let target = CString::new(inner.output_target.as_str())
            .unwrap_or_else(|_| CString::new("").unwrap());
        let mut err = [0 as c_char; 256];
        unsafe {
            let raw = mesh_pw_new(
                cfg.sample_rate as c_int,
                cfg.channels as c_int,
                cprefix.as_ptr(),
                err.as_mut_ptr(),
                err.len(),
            );
            if raw.is_null() {
                let msg = c_err(&err);
                self.log_error(inner, &format!("pipewire init failed: {msg}"));
                return;
            }
            let cb = Box::new(CaptureCallback {
                queue: self.shared.capture.clone(),
                routing_enabled: self.shared.routing_enabled.clone(),
                channels: cfg.channels,
                rate: cfg.sample_rate,
            });
            let cb_ptr = (&*cb) as *const CaptureCallback as *mut c_void;
            mesh_pw_set_pcm_callback(raw, pw_capture_cb, cb_ptr);
            if mesh_pw_create_graph(
                raw,
                cprefix.as_ptr(),
                target.as_ptr(),
                err.as_mut_ptr(),
                err.len(),
            ) != 0
            {
                let msg = c_err(&err);
                mesh_pw_destroy(raw);
                self.log_error(inner, &format!("pipewire graph create failed: {msg}"));
                return;
            }
            inner.pw = Some(PwHandle { raw });
            inner.pw_callback = Some(cb);
        }
        self.shared.logger.log(
            LogLevel::Info,
            "audio",
            &format!(
                "pipewire graph ready prefix={} virtual_in={}-in virtual_out={}-out target={}",
                prefix, prefix, prefix, inner.output_target
            ),
        );
    }

    fn ensure_pulse_capture(&self, inner: &mut Inner) {
        let Some(source) = self.shared.config.pulse_source.clone() else {
            return;
        };
        match spawn_pulse_capture(
            source.clone(),
            self.shared.config.sample_rate,
            self.shared.config.channels,
            self.shared.capture.clone(),
            self.shared.routing_enabled.clone(),
        ) {
            Ok(cap) => {
                inner.pulse_capture = Some(cap);
                self.shared.logger.log(
                    LogLevel::Info,
                    "audio",
                    &format!(
                        "pulse capture started source={} rate={} channels={}",
                        source, self.shared.config.sample_rate, self.shared.config.channels
                    ),
                );
            }
            Err(e) => self.log_error(inner, &format!("pulse capture: {e}")),
        }
    }

    fn flush_output(&self, inner: &mut Inner) {
        self.flush_output_inner(inner);
    }

    fn flush_output_inner(&self, inner: &mut Inner) {
        if let Some(pw) = inner.pw.as_ref() {
            unsafe { mesh_pw_flush(pw.raw) };
        }
        inner.playback_epoch.store(inner.epoch, Ordering::SeqCst);
        if let Some(pb) = inner.pulse_playback.as_ref() {
            pb.epoch.store(inner.epoch, Ordering::SeqCst);
        }
    }

    fn log_error(&self, inner: &mut Inner, message: &str) {
        inner.last_error = Some(message.to_string());
        self.shared.logger.log(LogLevel::Error, "audio", message);
    }

    fn close_all(&self) {
        let (pw, callback, pulse_capture, pulse_playback, pulse_sink) = {
            let Ok(mut inner) = self.shared.inner.lock() else {
                return;
            };
            if self.shared.manage_default_sink {
                restore_managed_default(
                    &self.shared.logger,
                    &self.shared.virtual_input_node,
                    &mut inner,
                );
            }
            (
                inner.pw.take(),
                inner.pw_callback.take(),
                inner.pulse_capture.take(),
                inner.pulse_playback.take(),
                self.shared.config.pulse_sink.clone(),
            )
        };
        if let Some(pw) = pw {
            drop(pw);
        }
        // callback must outlive the PipeWire handle, and is dropped after it.
        drop(callback);
        if let Some(mut cap) = pulse_capture {
            cap.stop();
        }
        if let Some(mut pb) = pulse_playback {
            pb.stop();
        }
        // Flush pending capture so a future Up never replays old PCM.
        if let Ok(mut q) = self.shared.capture.lock() {
            q.clear();
        }
        if self.shared.config.driver == "pulse" && !pulse_sink.is_empty() {
            self.shared.logger.log(
                LogLevel::Debug,
                "audio",
                &format!("pulse output closed sink={pulse_sink}"),
            );
        }
        if let Ok(mut inner) = self.shared.inner.lock() {
            inner.capture_enabled = false;
            inner.output_enabled = false;
        }
    }
}

impl Drop for Shared {
    fn drop(&mut self) {
        if self.manage_default_sink {
            if let Ok(mut inner) = self.inner.lock() {
                restore_managed_default(&self.logger, &self.virtual_input_node, &mut inner);
            }
        }
        let pw = self.inner.lock().ok().and_then(|mut i| i.pw.take());
        drop(pw);
        let callback = self
            .inner
            .lock()
            .ok()
            .and_then(|mut i| i.pw_callback.take());
        drop(callback);
        let cap = self
            .inner
            .lock()
            .ok()
            .and_then(|mut i| i.pulse_capture.take());
        if let Some(mut c) = cap {
            c.stop();
        }
        let pb = self
            .inner
            .lock()
            .ok()
            .and_then(|mut i| i.pulse_playback.take());
        if let Some(mut p) = pb {
            p.stop();
        }
    }
}

fn c_err(buf: &[c_char]) -> String {
    unsafe {
        std::ffi::CStr::from_ptr(buf.as_ptr())
            .to_string_lossy()
            .trim()
            .to_string()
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

struct PulseCapture {
    stop_flag: Arc<AtomicBool>,
    child: Arc<Mutex<Child>>,
    reader: Option<JoinHandle<()>>,
}

impl PulseCapture {
    fn stop(&mut self) {
        self.stop_flag.store(true, Ordering::SeqCst);
        if let Ok(mut child) = self.child.lock() {
            let _ = child.kill();
            let _ = child.wait();
        }
        if let Some(handle) = self.reader.take() {
            let _ = handle.join();
        }
    }
}

impl Drop for PulseCapture {
    fn drop(&mut self) {
        self.stop();
    }
}

fn spawn_pulse_capture(
    source: String,
    rate: u32,
    channels: u8,
    queue: Arc<Mutex<VecDeque<PcmChunk>>>,
    routing_enabled: Arc<AtomicBool>,
) -> Result<PulseCapture, String> {
    let mut child = Command::new("parec")
        .args([
            "--raw",
            "--format=s16le",
            &format!("--rate={rate}"),
            &format!("--channels={channels}"),
            &format!("--device={source}"),
        ])
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .map_err(|e| format!("failed to start parec: {e}"))?;
    let stdout = child.stdout.take().ok_or("parec stdout missing")?;
    let child = Arc::new(Mutex::new(child));
    let stop_flag = Arc::new(AtomicBool::new(false));
    let stop_clone = stop_flag.clone();
    let frames_per_chunk = (rate / 100).max(1) as usize;
    let frame_bytes = channels as usize * 2;
    let reader = thread::Builder::new()
        .name("mesh-audio-pulse-cap".into())
        .spawn(move || {
            let mut reader = BufReader::new(stdout);
            let mut buf = vec![0u8; frames_per_chunk * frame_bytes];
            while !stop_clone.load(Ordering::Relaxed) {
                let mut read = 0usize;
                while read < buf.len() {
                    match reader.read(&mut buf[read..]) {
                        Ok(0) => return,
                        Ok(n) => read += n,
                        Err(_) => return,
                    }
                }
                let mut samples = Vec::with_capacity(frames_per_chunk * channels as usize);
                for chunk in buf.as_chunks::<2>().0 {
                    samples.push(i16::from_le_bytes([chunk[0], chunk[1]]));
                }
                if routing_enabled.load(Ordering::SeqCst) {
                    push_capture(
                        &queue,
                        PcmChunk {
                            samples,
                            frames: frames_per_chunk,
                            channels,
                            rate,
                        },
                    );
                }
            }
        })
        .map_err(|e| format!("spawn parec reader failed: {e}"))?;
    Ok(PulseCapture {
        stop_flag,
        child,
        reader: Some(reader),
    })
}

struct PulseBlock {
    epoch: u32,
    bytes: Vec<u8>,
    channels: u8,
    rate: u32,
}

struct PulsePlayback {
    tx: SyncSender<PulseBlock>,
    epoch: Arc<AtomicU32>,
    stop_flag: Arc<AtomicBool>,
    worker: Option<JoinHandle<()>>,
}

impl PulsePlayback {
    fn stop(&mut self) {
        self.stop_flag.store(true, Ordering::SeqCst);
        if let Some(handle) = self.worker.take() {
            let _ = handle.join();
        }
    }
}

impl Drop for PulsePlayback {
    fn drop(&mut self) {
        self.stop();
    }
}

fn ensure_pulse_playback(inner: &mut Inner, cfg: &AudioConfig, logger: &Logger) {
    if cfg.driver != "pulse" || cfg.pulse_sink.is_empty() || inner.pulse_playback.is_some() {
        return;
    }
    let (tx, rx) = mpsc::sync_channel::<PulseBlock>(32);
    let epoch = inner.playback_epoch.clone();
    let epoch_worker = epoch.clone();
    let stop_flag = Arc::new(AtomicBool::new(false));
    let stop_clone = stop_flag.clone();
    let sink = cfg.pulse_sink.clone();
    let log = logger.clone();
    let worker = thread::Builder::new()
        .name("mesh-audio-pulse-out".into())
        .spawn(move || {
            let mut child: Option<(Child, u8, u32)> = None;
            while !stop_clone.load(Ordering::Relaxed) {
                let block = match rx.recv_timeout(std::time::Duration::from_millis(100)) {
                    Ok(b) => b,
                    Err(mpsc::RecvTimeoutError::Timeout) => continue,
                    Err(mpsc::RecvTimeoutError::Disconnected) => break,
                };
                if block.epoch != epoch_worker.load(Ordering::SeqCst) {
                    continue;
                }
                let need_new = child
                    .as_ref()
                    .map(|(_, ch, rate)| *ch != block.channels || *rate != block.rate)
                    .unwrap_or(true);
                if need_new {
                    if let Some((mut c, _, _)) = child.take() {
                        let _ = c.kill();
                        let _ = c.wait();
                    }
                    match Command::new("pacat")
                        .args([
                            "--raw",
                            "--playback",
                            "--format=s16le",
                            &format!("--rate={}", block.rate),
                            &format!("--channels={}", block.channels),
                            &format!("--device={sink}"),
                        ])
                        .stdin(Stdio::piped())
                        .stdout(Stdio::null())
                        .stderr(Stdio::null())
                        .spawn()
                    {
                        Ok(c) => {
                            log.log(
                                LogLevel::Debug,
                                "audio",
                                &format!("pulse playback open sink={sink}"),
                            );
                            child = Some((c, block.channels, block.rate));
                        }
                        Err(e) => {
                            log.log(
                                LogLevel::Error,
                                "audio",
                                &format!("pacat spawn failed: {e}"),
                            );
                            continue;
                        }
                    }
                }
                if let Some((c, _, _)) = child.as_mut() {
                    if let Some(stdin) = c.stdin.as_mut() {
                        if stdin.write_all(&block.bytes).is_err() || stdin.flush().is_err() {
                            let _ = c.kill();
                            let _ = c.wait();
                            child = None;
                        }
                    }
                }
            }
            if let Some((mut c, _, _)) = child.take() {
                let _ = c.kill();
                let _ = c.wait();
            }
        });
    let worker = match worker {
        Ok(handle) => Some(handle),
        Err(e) => {
            logger.log(
                LogLevel::Error,
                "audio",
                &format!("pulse playback worker spawn failed: {e}"),
            );
            return;
        }
    };
    inner.pulse_playback = Some(PulsePlayback {
        tx,
        epoch,
        stop_flag,
        worker,
    });
}
