use std::collections::VecDeque;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
#[cfg(windows)]
use std::thread;
#[cfg(windows)]
use std::time::Duration;

use mesh_audio_core::{AudioRoutingMode, LogLevel, Role, State};

use crate::logging::Logger;

pub const SAMPLE_RATE: u32 = 48_000;
pub const CHANNELS: u8 = 2;
#[cfg(windows)]
const CAPTURE_QUEUE_LIMIT: usize = 16;
const OUTPUT_QUEUE_SAMPLES: usize = (SAMPLE_RATE as usize) * 2 * 2; // 2 seconds stereo

#[derive(Debug, Clone)]
pub struct PcmChunk {
    pub samples: Vec<i16>,
    pub frames: usize,
    pub channels: u8,
    pub rate: u32,
}

#[derive(Clone)]
pub struct AudioPipeline {
    shared: Arc<Shared>,
}

struct Shared {
    logger: Logger,
    capture: Mutex<VecDeque<PcmChunk>>,
    output: Mutex<VecDeque<i16>>,
    capture_enabled: AtomicBool,
    output_enabled: AtomicBool,
    stop: AtomicBool,
}

impl AudioPipeline {
    pub fn new(driver: String, logger: Logger) -> Self {
        let shared = Arc::new(Shared {
            logger: logger.clone(),
            capture: Mutex::new(VecDeque::new()),
            output: Mutex::new(VecDeque::new()),
            capture_enabled: AtomicBool::new(false),
            output_enabled: AtomicBool::new(false),
            stop: AtomicBool::new(false),
        });
        #[cfg(windows)]
        if driver == "wasapi" || driver == "auto" {
            start_windows_threads(shared.clone());
        }
        #[cfg(not(windows))]
        {
            if driver != "none" {
                logger.log(
                    LogLevel::Warn,
                    "audio",
                    "WASAPI backend unavailable on this host build; use --audio-driver none",
                );
            }
        }
        Self { shared }
    }

    pub fn apply_route(&self, state: State, role: Role, gateway_id: u32, mode: AudioRoutingMode) {
        let routing_on = mode != AudioRoutingMode::Off;
        let active_state = matches!(state, State::Up | State::Degraded | State::Migrating);
        let capture = routing_on && role != Role::Gateway && gateway_id != 0 && active_state;
        let output =
            routing_on && role == Role::Gateway && matches!(state, State::Up | State::Degraded);
        let was_output = self.shared.output_enabled.swap(output, Ordering::SeqCst);
        self.shared.capture_enabled.store(capture, Ordering::SeqCst);
        if !output {
            if let Ok(mut q) = self.shared.output.lock() {
                q.clear();
            }
        }
        if was_output != output {
            self.shared.logger.log(
                LogLevel::Info,
                "audio",
                &format!(
                    "route state={} role={} epoch/gateway={} capture={} output={} mode={}",
                    state_name(state),
                    role_name(role),
                    gateway_id,
                    capture,
                    output,
                    mode.as_str()
                ),
            );
        }
    }

    pub fn drain_capture(&self) -> Vec<PcmChunk> {
        let mut out = Vec::new();
        if let Ok(mut q) = self.shared.capture.lock() {
            while let Some(c) = q.pop_front() {
                out.push(c);
            }
        }
        out
    }

    pub fn write_program(
        &self,
        samples: &[i16],
        frames: usize,
        channels: u8,
        sample_rate: u32,
    ) -> Result<(), String> {
        if frames == 0 {
            return Ok(());
        }
        if !self.shared.output_enabled.load(Ordering::SeqCst) {
            return Ok(());
        }
        let mut stereo = Vec::with_capacity(frames * 2);
        if channels == 1 {
            for i in 0..frames {
                let s = *samples.get(i).unwrap_or(&0);
                stereo.push(s);
                stereo.push(s);
            }
        } else if channels == 2 {
            let n = (frames * 2).min(samples.len());
            stereo.extend_from_slice(&samples[..n]);
            while stereo.len() < frames * 2 {
                stereo.push(0);
            }
        } else {
            return Err(format!("unsupported program channels={channels}"));
        }
        // Core/mix uses 48 kHz stereo on this adapter; ignore mismatched rates safely.
        if sample_rate != SAMPLE_RATE {
            return Ok(());
        }
        if let Ok(mut q) = self.shared.output.lock() {
            q.extend(stereo);
            while q.len() > OUTPUT_QUEUE_SAMPLES {
                q.pop_front();
            }
        }
        Ok(())
    }

    pub fn shutdown(&self) {
        self.shared.stop.store(true, Ordering::SeqCst);
        self.shared.capture_enabled.store(false, Ordering::SeqCst);
        self.shared.output_enabled.store(false, Ordering::SeqCst);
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

#[cfg(windows)]
mod win {
    use super::*;
    use windows::core::{Result as WinResult, PWSTR};
    use windows::Win32::Media::Audio::{
        eConsole, eRender, IAudioCaptureClient, IAudioClient, IAudioRenderClient, IMMDevice,
        IMMDeviceEnumerator, MMDeviceEnumerator, AUDCLNT_BUFFERFLAGS_SILENT,
        AUDCLNT_SHAREMODE_SHARED, AUDCLNT_STREAMFLAGS_LOOPBACK, WAVEFORMATEX, WAVEFORMATEXTENSIBLE,
    };
    use windows::Win32::System::Com::{
        CoCreateInstance, CoInitializeEx, CoTaskMemFree, CoUninitialize, CLSCTX_ALL,
        COINIT_MULTITHREADED,
    };

    const WAVE_FORMAT_PCM: u16 = 1;
    const WAVE_FORMAT_IEEE_FLOAT: u16 = 3;
    const WAVE_FORMAT_EXTENSIBLE: u16 = 0xFFFE;

    #[derive(Clone, Copy, Debug)]
    struct MixFormat {
        rate: u32,
        channels: u16,
        bits: u16,
        block_align: u16,
        float: bool,
    }

    struct Stream {
        client: IAudioClient,
        format: MixFormat,
        device_id: String,
    }

    fn pwstr_to_string(p: PWSTR) -> String {
        if p.0.is_null() {
            return String::new();
        }
        let s = unsafe { p.to_string() }.unwrap_or_default();
        unsafe { CoTaskMemFree(Some(p.0 as _)) };
        s
    }

    fn parse_format(fmt: *const WAVEFORMATEX) -> MixFormat {
        let wf = unsafe { &*fmt };
        let mut float = wf.wFormatTag == WAVE_FORMAT_IEEE_FLOAT;
        if wf.wFormatTag == WAVE_FORMAT_EXTENSIBLE {
            let ext = unsafe { &*(fmt as *const WAVEFORMATEXTENSIBLE) };
            // KSDATAFORMAT_SUBTYPE_IEEE_FLOAT data1 == 3, PCM == 1
            float = ext.SubFormat.data1 == WAVE_FORMAT_IEEE_FLOAT as u32;
        } else if wf.wFormatTag == WAVE_FORMAT_PCM {
            float = false;
        }
        MixFormat {
            rate: wf.nSamplesPerSec,
            channels: wf.nChannels,
            bits: wf.wBitsPerSample,
            block_align: wf.nBlockAlign,
            float,
        }
    }

    fn default_endpoint_id(enumerator: &IMMDeviceEnumerator) -> WinResult<(IMMDevice, String)> {
        let device = unsafe { enumerator.GetDefaultAudioEndpoint(eRender, eConsole)? };
        let id = unsafe { device.GetId()? };
        let id_s = pwstr_to_string(id);
        Ok((device, id_s))
    }

    fn open_client(loopback: bool) -> Result<Stream, String> {
        unsafe {
            let enumerator: IMMDeviceEnumerator =
                CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL)
                    .map_err(|e| format!("MMDeviceEnumerator: {e}"))?;
            let device = enumerator
                .GetDefaultAudioEndpoint(eRender, eConsole)
                .map_err(|e| format!("default render endpoint: {e}"))?;
            let id = device.GetId().map_err(|e| format!("endpoint id: {e}"))?;
            let device_id = pwstr_to_string(id);
            let client: IAudioClient = device
                .Activate(CLSCTX_ALL, None)
                .map_err(|e| format!("IAudioClient activate: {e}"))?;
            let mix = client
                .GetMixFormat()
                .map_err(|e| format!("GetMixFormat: {e}"))?;
            let format = parse_format(mix);
            let flags = if loopback {
                AUDCLNT_STREAMFLAGS_LOOPBACK
            } else {
                0
            };
            let init = client.Initialize(AUDCLNT_SHAREMODE_SHARED, flags, 10_000_000, 0, mix, None);
            CoTaskMemFree(Some(mix as _));
            init.map_err(|e| format!("IAudioClient Initialize: {e}"))?;
            Ok(Stream {
                client,
                format,
                device_id,
            })
        }
    }

    struct Resampler {
        src_rate: u32,
        dst_rate: u32,
        t: f64,
        prev: Option<(f32, f32)>,
    }

    impl Resampler {
        fn new(src_rate: u32, dst_rate: u32) -> Self {
            Self {
                src_rate,
                dst_rate,
                t: 0.0,
                prev: None,
            }
        }

        fn process(&mut self, input: &[(f32, f32)]) -> Vec<(f32, f32)> {
            if self.src_rate == self.dst_rate {
                return input.to_vec();
            }
            if input.is_empty() {
                return Vec::new();
            }
            let step = self.src_rate as f64 / self.dst_rate as f64;
            let first = self.prev.unwrap_or(input[0]);
            let mut buf = Vec::with_capacity(input.len() + 1);
            buf.push(first);
            buf.extend_from_slice(input);
            let max_index = (buf.len() - 1) as f64;
            let mut out = Vec::with_capacity(((input.len() as f64) / step).ceil() as usize + 2);
            while self.t <= max_index + 1e-9 {
                let i = self.t.floor() as usize;
                if i >= buf.len() {
                    break;
                }
                let frac = (self.t - i as f64) as f32;
                let a = buf[i];
                let b = if i + 1 < buf.len() { buf[i + 1] } else { a };
                out.push((a.0 + (b.0 - a.0) * frac, a.1 + (b.1 - a.1) * frac));
                self.t += step;
            }
            self.t -= max_index;
            if self.t < 0.0 {
                self.t = 0.0;
            }
            self.prev = buf.last().copied();
            out
        }
    }

    fn read_sample(bytes: &[u8], fmt: &MixFormat, channel: usize) -> f32 {
        let sample_bytes = (fmt.bits / 8) as usize;
        let offset = channel * sample_bytes;
        if offset + sample_bytes > bytes.len() {
            return 0.0;
        }
        match (fmt.float, fmt.bits) {
            (true, 32) => f32::from_le_bytes([
                bytes[offset],
                bytes[offset + 1],
                bytes[offset + 2],
                bytes[offset + 3],
            ]),
            (true, 64) => f64::from_le_bytes([
                bytes[offset],
                bytes[offset + 1],
                bytes[offset + 2],
                bytes[offset + 3],
                bytes[offset + 4],
                bytes[offset + 5],
                bytes[offset + 6],
                bytes[offset + 7],
            ]) as f32,
            (false, 16) => i16::from_le_bytes([bytes[offset], bytes[offset + 1]]) as f32 / 32768.0,
            (false, 24) => {
                let v = (bytes[offset] as i32)
                    | ((bytes[offset + 1] as i32) << 8)
                    | ((bytes[offset + 2] as i8 as i32) << 16);
                v as f32 / 8_388_608.0
            }
            (false, 32) => {
                i32::from_le_bytes([
                    bytes[offset],
                    bytes[offset + 1],
                    bytes[offset + 2],
                    bytes[offset + 3],
                ]) as f32
                    / 2_147_483_648.0
            }
            _ => 0.0,
        }
    }

    fn write_sample(dst: &mut [u8], fmt: &MixFormat, channel: usize, value: f32) {
        let sample_bytes = (fmt.bits / 8) as usize;
        let offset = channel * sample_bytes;
        if offset + sample_bytes > dst.len() {
            return;
        }
        let v = value.clamp(-1.0, 1.0);
        match (fmt.float, fmt.bits) {
            (true, 32) => dst[offset..offset + 4].copy_from_slice(&v.to_le_bytes()),
            (false, 16) => {
                let s = (v * 32767.0) as i16;
                dst[offset..offset + 2].copy_from_slice(&s.to_le_bytes());
            }
            (false, 24) => {
                let s = (v * 8_388_607.0) as i32;
                let b = s.to_le_bytes();
                dst[offset] = b[0];
                dst[offset + 1] = b[1];
                dst[offset + 2] = b[2];
            }
            (false, 32) => {
                let s = (v * 2_147_483_647.0) as i32;
                dst[offset..offset + 4].copy_from_slice(&s.to_le_bytes());
            }
            _ => {}
        }
    }

    fn push_capture(shared: &Shared, samples: Vec<i16>, frames: usize) {
        if frames == 0 {
            return;
        }
        if let Ok(mut q) = shared.capture.lock() {
            while q.len() >= CAPTURE_QUEUE_LIMIT {
                q.pop_front();
            }
            q.push_back(PcmChunk {
                samples,
                frames,
                channels: CHANNELS,
                rate: SAMPLE_RATE,
            });
        }
    }

    fn capture_loop(shared: Arc<Shared>) {
        let _ = unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) };
        let mut stream: Option<(Stream, IAudioCaptureClient, Resampler)> = None;
        let mut warn_once = false;
        while !shared.stop.load(Ordering::SeqCst) {
            if !shared.capture_enabled.load(Ordering::SeqCst) {
                if let Some((s, _, _)) = stream.take() {
                    let _ = unsafe { s.client.Stop() };
                }
                thread::sleep(Duration::from_millis(80));
                continue;
            }
            if stream.is_none() {
                match open_client(true).and_then(|s| {
                    let capture: IAudioCaptureClient = unsafe {
                        s.client
                            .GetService()
                            .map_err(|e| format!("GetService capture: {e}"))?
                    };
                    unsafe { s.client.Start() }.map_err(|e| format!("Start capture: {e}"))?;
                    let rate = s.format.rate;
                    Ok((s, capture, Resampler::new(rate, SAMPLE_RATE)))
                }) {
                    Ok(v) => {
                        shared.logger.log(
                            LogLevel::Info,
                            "audio",
                            &format!(
                                "WASAPI loopback capture ready rate={} channels={} bits={} float={}",
                                v.0.format.rate, v.0.format.channels, v.0.format.bits, v.0.format.float
                            ),
                        );
                        stream = Some(v);
                    }
                    Err(e) => {
                        if !warn_once {
                            warn_once = true;
                            shared.logger.log(
                                LogLevel::Warn,
                                "audio",
                                &format!("capture open failed: {e}"),
                            );
                        }
                        thread::sleep(Duration::from_millis(500));
                        continue;
                    }
                }
            }
            let Some((s, capture, resampler)) = stream.as_mut() else {
                continue;
            };
            // Reopen when the default render endpoint changes.
            if let Ok(enumerator) = unsafe {
                CoCreateInstance::<_, IMMDeviceEnumerator>(&MMDeviceEnumerator, None, CLSCTX_ALL)
            } {
                if let Ok((_dev, id)) = default_endpoint_id(&enumerator) {
                    if !s.device_id.is_empty() && id != s.device_id {
                        let _ = unsafe { s.client.Stop() };
                        stream = None;
                        continue;
                    }
                }
            }
            let mut got_any = false;
            loop {
                let packet_frames = match unsafe { capture.GetNextPacketSize() } {
                    Ok(v) => v,
                    Err(_) => {
                        stream = None;
                        break;
                    }
                };
                if packet_frames == 0 {
                    break;
                }
                let mut data: *mut u8 = std::ptr::null_mut();
                let mut frames = 0u32;
                let mut flags = 0u32;
                if unsafe { capture.GetBuffer(&mut data, &mut frames, &mut flags, None, None) }
                    .is_err()
                {
                    stream = None;
                    break;
                }
                if frames > 0 && !data.is_null() && flags & AUDCLNT_BUFFERFLAGS_SILENT.0 as u32 == 0
                {
                    let fmt = s.format;
                    let bytes_len = frames as usize * fmt.block_align as usize;
                    let bytes = unsafe { std::slice::from_raw_parts(data, bytes_len) };
                    let mut decoded = Vec::with_capacity(frames as usize);
                    for i in 0..frames as usize {
                        let frame = &bytes[i * fmt.block_align as usize..];
                        let l = read_sample(frame, &fmt, 0);
                        let r = if fmt.channels > 1 {
                            read_sample(frame, &fmt, 1)
                        } else {
                            l
                        };
                        decoded.push((l, r));
                    }
                    let resampled = resampler.process(&decoded);
                    if !resampled.is_empty() {
                        let out_frames = resampled.len();
                        let mut out = Vec::with_capacity(out_frames * 2);
                        for (l, r) in resampled {
                            out.push((l.clamp(-1.0, 1.0) * 32767.0) as i16);
                            out.push((r.clamp(-1.0, 1.0) * 32767.0) as i16);
                        }
                        push_capture(&shared, out, out_frames);
                        got_any = true;
                    }
                }
                let _ = unsafe { capture.ReleaseBuffer(frames) };
            }
            if !got_any {
                thread::sleep(Duration::from_millis(10));
            }
        }
        if let Some((s, _, _)) = stream.take() {
            let _ = unsafe { s.client.Stop() };
        }
        unsafe { CoUninitialize() };
    }

    struct RenderState {
        stream: Stream,
        render: IAudioRenderClient,
        resampler: Resampler,
        pending: VecDeque<(f32, f32)>,
    }

    fn open_render() -> Result<RenderState, String> {
        let s = open_client(false)?;
        let render: IAudioRenderClient = unsafe {
            s.client
                .GetService()
                .map_err(|e| format!("GetService render: {e}"))?
        };
        unsafe { s.client.Start() }.map_err(|e| format!("Start render: {e}"))?;
        let rate = s.format.rate;
        Ok(RenderState {
            stream: s,
            render,
            resampler: Resampler::new(SAMPLE_RATE, rate),
            pending: VecDeque::new(),
        })
    }

    fn pop_program_frames(shared: &Shared, max_frames: usize) -> Vec<(f32, f32)> {
        let mut out = Vec::new();
        if let Ok(mut q) = shared.output.lock() {
            while out.len() < max_frames && q.len() >= 2 {
                let l = q.pop_front().unwrap_or(0) as f32 / 32768.0;
                let r = q.pop_front().unwrap_or(0) as f32 / 32768.0;
                out.push((l, r));
            }
        }
        out
    }

    fn render_loop(shared: Arc<Shared>) {
        let _ = unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) };
        let mut state: Option<RenderState> = None;
        let mut warn_once = false;
        while !shared.stop.load(Ordering::SeqCst) {
            if !shared.output_enabled.load(Ordering::SeqCst) {
                if let Some(st) = state.take() {
                    let _ = unsafe { st.stream.client.Stop() };
                }
                thread::sleep(Duration::from_millis(80));
                continue;
            }
            if state.is_none() {
                match open_render() {
                    Ok(st) => {
                        shared.logger.log(
                            LogLevel::Info,
                            "audio",
                            &format!(
                                "WASAPI render ready rate={} channels={} bits={} float={}",
                                st.stream.format.rate,
                                st.stream.format.channels,
                                st.stream.format.bits,
                                st.stream.format.float
                            ),
                        );
                        state = Some(st);
                    }
                    Err(e) => {
                        if !warn_once {
                            warn_once = true;
                            shared.logger.log(
                                LogLevel::Warn,
                                "audio",
                                &format!("render open failed: {e}"),
                            );
                        }
                        thread::sleep(Duration::from_millis(500));
                        continue;
                    }
                }
            }
            let Some(st) = state.as_mut() else {
                continue;
            };
            let (padding, buffer_frames) =
                match (unsafe { st.stream.client.GetCurrentPadding() }, unsafe {
                    st.stream.client.GetBufferSize()
                }) {
                    (Ok(p), Ok(b)) => (p, b),
                    _ => {
                        state = None;
                        continue;
                    }
                };
            let available = buffer_frames.saturating_sub(padding);
            if available == 0 {
                thread::sleep(Duration::from_millis(10));
                continue;
            }
            let available = available.min(2048);
            let fmt = st.stream.format;
            if fmt.rate == SAMPLE_RATE {
                let frames = pop_program_frames(&shared, available as usize);
                let data = match unsafe { st.render.GetBuffer(available) } {
                    Ok(d) => d,
                    Err(_) => {
                        state = None;
                        continue;
                    }
                };
                let bytes_len = available as usize * fmt.block_align as usize;
                let bytes = unsafe { std::slice::from_raw_parts_mut(data, bytes_len) };
                bytes.fill(0);
                for (i, (l, r)) in frames.iter().enumerate() {
                    let frame_off = i * fmt.block_align as usize;
                    let frame = &mut bytes[frame_off..frame_off + fmt.block_align as usize];
                    if fmt.channels == 1 {
                        write_sample(frame, &fmt, 0, (l + r) * 0.5);
                    } else {
                        write_sample(frame, &fmt, 0, *l);
                        write_sample(frame, &fmt, 1, *r);
                    }
                }
                let _ = unsafe { st.render.ReleaseBuffer(available, 0) };
            } else {
                while st.pending.len() < available as usize {
                    let need = available as usize - st.pending.len();
                    let in_frames =
                        ((need as f64) * SAMPLE_RATE as f64 / fmt.rate as f64).ceil() as usize + 4;
                    let raw = pop_program_frames(&shared, in_frames);
                    if raw.is_empty() {
                        for _ in 0..need {
                            st.pending.push_back((0.0, 0.0));
                        }
                        break;
                    }
                    let res = st.resampler.process(&raw);
                    st.pending.extend(res);
                    if st.pending.len() > available as usize * 4 {
                        break;
                    }
                }
                let data = match unsafe { st.render.GetBuffer(available) } {
                    Ok(d) => d,
                    Err(_) => {
                        state = None;
                        continue;
                    }
                };
                let bytes_len = available as usize * fmt.block_align as usize;
                let bytes = unsafe { std::slice::from_raw_parts_mut(data, bytes_len) };
                bytes.fill(0);
                for i in 0..available as usize {
                    let (l, r) = st.pending.pop_front().unwrap_or((0.0, 0.0));
                    let frame_off = i * fmt.block_align as usize;
                    let frame = &mut bytes[frame_off..frame_off + fmt.block_align as usize];
                    if fmt.channels == 1 {
                        write_sample(frame, &fmt, 0, (l + r) * 0.5);
                    } else {
                        write_sample(frame, &fmt, 0, l);
                        write_sample(frame, &fmt, 1, r);
                    }
                }
                let _ = unsafe { st.render.ReleaseBuffer(available, 0) };
            }
            thread::sleep(Duration::from_millis(8));
        }
        if let Some(st) = state.take() {
            let _ = unsafe { st.stream.client.Stop() };
        }
        unsafe { CoUninitialize() };
    }

    pub(super) fn start_threads(shared: Arc<Shared>) {
        let cap_shared = shared.clone();
        let _ = thread::Builder::new()
            .name("mesh-audio-wasapi-capture".into())
            .spawn(move || capture_loop(cap_shared));
        let out_shared = shared;
        let _ = thread::Builder::new()
            .name("mesh-audio-wasapi-render".into())
            .spawn(move || render_loop(out_shared));
    }
}

#[cfg(windows)]
fn start_windows_threads(shared: Arc<Shared>) {
    win::start_threads(shared);
}
