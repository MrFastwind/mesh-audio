use std::collections::VecDeque;
use std::io::{BufReader, Read, Write};
use std::net::{SocketAddr, TcpListener, TcpStream};
use std::sync::mpsc::{self, Receiver, SyncSender, TrySendError};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::Duration;

const MAX_FRAME: usize = 4096;
const RECV_QUEUE_LIMIT: usize = 1024;
const SEND_QUEUE_LIMIT: usize = 128;

#[derive(Clone)]
pub struct TcpAudioSender {
    tx: SyncSender<(SocketAddr, Vec<u8>)>,
}

impl TcpAudioSender {
    #[allow(clippy::result_unit_err)]
    pub fn send(&self, dst: SocketAddr, packet: &[u8]) -> Result<(), ()> {
        if packet.len() > MAX_FRAME {
            return Err(());
        }
        match self.tx.try_send((dst, packet.to_vec())) {
            Ok(()) => Ok(()),
            Err(TrySendError::Full(_)) | Err(TrySendError::Disconnected(_)) => Err(()),
        }
    }
}

struct Shared {
    received: Mutex<VecDeque<(SocketAddr, Vec<u8>)>>,
    connections: Mutex<Vec<TcpStream>>,
    stop: std::sync::atomic::AtomicBool,
}

pub struct TcpAudioTransport {
    listener: TcpListener,
    sender: TcpAudioSender,
    shared: Arc<Shared>,
}

impl TcpAudioTransport {
    pub fn bind(bind_ip: &str, port: u16) -> Result<Self, String> {
        let listener = TcpListener::bind(format!("{bind_ip}:{port}"))
            .map_err(|e| format!("audio TCP bind {bind_ip}:{port} failed: {e}"))?;
        listener
            .set_nonblocking(true)
            .map_err(|e| format!("audio TCP nonblocking failed: {e}"))?;
        let shared = Arc::new(Shared {
            received: Mutex::new(VecDeque::new()),
            connections: Mutex::new(Vec::new()),
            stop: std::sync::atomic::AtomicBool::new(false),
        });
        let (tx, rx) = mpsc::sync_channel(SEND_QUEUE_LIMIT);
        let sender_shared = shared.clone();
        thread::Builder::new()
            .name("mesh-audio-audio-send".into())
            .spawn(move || sender_worker(rx, sender_shared))
            .map_err(|e| format!("spawn audio sender failed: {e}"))?;
        Ok(Self {
            listener,
            sender: TcpAudioSender { tx },
            shared,
        })
    }

    pub fn sender(&self) -> TcpAudioSender {
        self.sender.clone()
    }

    pub fn poll_accept(&self) {
        loop {
            match self.listener.accept() {
                Ok((stream, peer)) => {
                    let _ = stream.set_nodelay(true);
                    let _ = stream.set_read_timeout(Some(Duration::from_millis(500)));
                    let _ = stream.set_write_timeout(Some(Duration::from_millis(500)));
                    if let Ok(clone) = stream.try_clone() {
                        if let Ok(mut connections) = self.shared.connections.lock() {
                            connections.push(clone);
                        }
                    }
                    let shared = self.shared.clone();
                    let _ = thread::Builder::new()
                        .name("mesh-audio-audio-recv".into())
                        .spawn(move || reader_worker(stream, peer, shared));
                }
                Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => break,
                Err(e) if e.kind() == std::io::ErrorKind::Interrupted => continue,
                Err(_) => break,
            }
        }
    }

    pub fn drain_received(&self) -> Vec<(SocketAddr, Vec<u8>)> {
        let mut out = Vec::new();
        if let Ok(mut q) = self.shared.received.lock() {
            while let Some(item) = q.pop_front() {
                out.push(item);
            }
        }
        out
    }
}

impl Drop for TcpAudioTransport {
    fn drop(&mut self) {
        self.shared
            .stop
            .store(true, std::sync::atomic::Ordering::SeqCst);
        if let Ok(mut connections) = self.shared.connections.lock() {
            for stream in connections.drain(..) {
                let _ = stream.shutdown(std::net::Shutdown::Both);
            }
        }
    }
}

fn read_frame<R: Read>(reader: &mut R) -> std::io::Result<Option<Vec<u8>>> {
    let mut len_buf = [0u8; 4];
    match reader.read_exact(&mut len_buf) {
        Ok(()) => {}
        Err(e)
            if matches!(
                e.kind(),
                std::io::ErrorKind::UnexpectedEof
                    | std::io::ErrorKind::ConnectionReset
                    | std::io::ErrorKind::BrokenPipe
                    | std::io::ErrorKind::TimedOut
                    | std::io::ErrorKind::WouldBlock
            ) =>
        {
            return Ok(None);
        }
        Err(e) => return Err(e),
    }
    let len = u32::from_be_bytes(len_buf) as usize;
    if len == 0 || len > MAX_FRAME {
        return Ok(None);
    }
    let mut packet = vec![0u8; len];
    reader.read_exact(&mut packet)?;
    Ok(Some(packet))
}

fn reader_worker(stream: TcpStream, peer: SocketAddr, shared: Arc<Shared>) {
    let mut reader = BufReader::new(stream);
    while !shared.stop.load(std::sync::atomic::Ordering::Relaxed) {
        match read_frame(&mut reader) {
            Ok(Some(packet)) => {
                if let Ok(mut q) = shared.received.lock() {
                    if q.len() >= RECV_QUEUE_LIMIT {
                        q.pop_front();
                    }
                    q.push_back((peer, packet));
                }
            }
            Ok(None) => break,
            Err(_) => break,
        }
    }
}

struct ActiveConnection {
    addr: SocketAddr,
    stream: TcpStream,
}

fn write_frame(stream: &mut TcpStream, packet: &[u8]) -> std::io::Result<()> {
    let len = (packet.len() as u32).to_be_bytes();
    stream.write_all(&len)?;
    stream.write_all(packet)?;
    stream.flush()
}

fn sender_worker(rx: Receiver<(SocketAddr, Vec<u8>)>, shared: Arc<Shared>) {
    let mut active: Option<ActiveConnection> = None;
    loop {
        if shared.stop.load(std::sync::atomic::Ordering::Relaxed) {
            break;
        }
        let (dst, packet) = match rx.recv_timeout(Duration::from_millis(200)) {
            Ok(item) => item,
            Err(mpsc::RecvTimeoutError::Timeout) => continue,
            Err(mpsc::RecvTimeoutError::Disconnected) => break,
        };
        if active.as_ref().map(|c| c.addr) != Some(dst) {
            active = None;
            match TcpStream::connect_timeout(&dst, Duration::from_millis(500)) {
                Ok(stream) => {
                    let _ = stream.set_nodelay(true);
                    let _ = stream.set_write_timeout(Some(Duration::from_millis(500)));
                    let _ = stream.set_read_timeout(Some(Duration::from_millis(500)));
                    active = Some(ActiveConnection { addr: dst, stream });
                }
                Err(_) => continue,
            }
        }
        let Some(conn) = active.as_mut() else {
            continue;
        };
        if write_frame(&mut conn.stream, &packet).is_err() {
            active = None;
        }
    }
}
