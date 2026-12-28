use std::io::{BufRead, BufReader, Write};
use std::os::unix::net::UnixStream;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};

struct Node {
    child: Child,
    socket: PathBuf,
}

impl Drop for Node {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
        let _ = std::fs::remove_file(&self.socket);
    }
}

fn request(stream: &mut UnixStream, cmd: &str) -> Vec<String> {
    stream.write_all(cmd.as_bytes()).unwrap();
    stream.write_all(b"\n").unwrap();
    stream.flush().unwrap();
    let mut reader = BufReader::new(stream);
    let mut out = Vec::new();
    loop {
        let mut line = String::new();
        let n = reader.read_line(&mut line).unwrap();
        if n == 0 {
            break;
        }
        let line = line.trim_end().to_string();
        if line == "END" {
            break;
        }
        out.push(line);
    }
    out
}

fn connect(path: &Path) -> UnixStream {
    let start = Instant::now();
    loop {
        if let Ok(stream) = UnixStream::connect(path) {
            let _ = stream.set_read_timeout(Some(Duration::from_secs(2)));
            let _ = stream.set_write_timeout(Some(Duration::from_secs(2)));
            return stream;
        }
        assert!(start.elapsed() < Duration::from_secs(2), "connect {path:?}");
        std::thread::sleep(Duration::from_millis(20));
    }
}

fn value(lines: &[String], key: &str) -> String {
    lines
        .iter()
        .find_map(|l| l.strip_prefix(&format!("{key} ")).map(String::from))
        .unwrap_or_default()
}

#[test]
fn manual_take_gateway_holds_between_devices() {
    let base = 37000 + (std::process::id() % 300) as u16 * 20;
    let dir = std::env::temp_dir().join(format!("mesh-audio-take-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let paired_a = dir.join("a.paired");
    let paired_b = dir.join("b.paired");
    std::fs::write(&paired_a, "2\n").unwrap();
    std::fs::write(&paired_b, "1\n").unwrap();
    let sock_a = dir.join("a.sock");
    let sock_b = dir.join("b.sock");

    let spawn = |id: &str,
                 quality: &str,
                 ctrl: u16,
                 audio: u16,
                 peer: u16,
                 paired: &Path,
                 sock: &Path|
     -> Node {
        let child = Command::new(env!("CARGO_BIN_EXE_mesh-audio-linux"))
            .args([
                "--device-id",
                id,
                "--bt-capable",
                "--bt-driver",
                "noop",
                "--bt-endpoint",
                if id == "1" {
                    "AA:BB:CC:DD:EE:01"
                } else {
                    "AA:BB:CC:DD:EE:02"
                },
                "--bt-quality",
                quality,
                "--control-port",
                &ctrl.to_string(),
                "--audio-port",
                &audio.to_string(),
                "--peer",
                &format!("127.0.0.1:{peer}"),
                "--paired-file",
                paired.to_str().unwrap(),
                "--heartbeat-ms",
                "100",
                "--peer-timeout-ms",
                "400",
                "--dwell-ms",
                "100",
                "--cooldown-ms",
                "200",
                "--audio-driver",
                "none",
                "--broadcast-ip",
                "127.0.0.1",
                "--ipc-socket",
                sock.to_str().unwrap(),
                "--log-level",
                "info",
            ])
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .expect("spawn mesh-audio-linux");
        Node {
            child,
            socket: sock.to_path_buf(),
        }
    };

    let _a = spawn("1", "100", base, base + 1, base + 10, &paired_a, &sock_a);
    let _b = spawn("2", "30", base + 10, base + 11, base, &paired_b, &sock_b);
    let mut a = connect(&sock_a);
    let mut b = connect(&sock_b);

    let start = Instant::now();
    loop {
        let snap = request(&mut a, "STATUS");
        if value(&snap, "STATE") == "UP" && value(&snap, "ROLE") == "GATEWAY" {
            break;
        }
        assert!(
            start.elapsed() < Duration::from_secs(2),
            "A did not become gateway: {snap:?}"
        );
        std::thread::sleep(Duration::from_millis(30));
    }
    assert_eq!(request(&mut b, "TAKE_LEADER"), vec!["OK"]);
    let start = Instant::now();
    loop {
        let a_snap = request(&mut a, "STATUS");
        let b_snap = request(&mut b, "STATUS");
        if value(&a_snap, "AUDIO_MODE") == "MANUAL" && value(&b_snap, "AUDIO_MODE") == "MANUAL" {
            break;
        }
        assert!(
            start.elapsed() < Duration::from_secs(2),
            "manual mode not propagated: A={a_snap:?} B={b_snap:?}"
        );
        std::thread::sleep(Duration::from_millis(30));
    }

    let start = Instant::now();
    loop {
        let b_snap = request(&mut b, "STATUS");
        let a_snap = request(&mut a, "STATUS");
        if value(&b_snap, "ROLE") == "GATEWAY"
            && value(&b_snap, "GATEWAY") == "2"
            && value(&a_snap, "GATEWAY") == "2"
        {
            break;
        }
        assert!(
            start.elapsed() < Duration::from_secs(2),
            "manual gateway not adopted: A={a_snap:?} B={b_snap:?}"
        );
        std::thread::sleep(Duration::from_millis(30));
    }
    // Old gateway keeps better BT quality; manual hold must block reclaim.
    for _ in 0..12 {
        std::thread::sleep(Duration::from_millis(100));
        let b_snap = request(&mut b, "STATUS");
        let a_snap = request(&mut a, "STATUS");
        assert_eq!(value(&b_snap, "ROLE"), "GATEWAY");
        assert_eq!(value(&b_snap, "GATEWAY"), "2");
        assert_eq!(value(&a_snap, "GATEWAY"), "2");
        assert_eq!(value(&a_snap, "EPOCH"), value(&b_snap, "EPOCH"));
    }

    // Non-gateway asks gateway to switch all routing off; gateway applies + relays.
    assert_eq!(request(&mut a, "AUDIO_ROUTE OFF"), vec!["OK"]);
    let start = Instant::now();
    loop {
        let a_snap = request(&mut a, "STATUS");
        let b_snap = request(&mut b, "STATUS");
        if value(&a_snap, "AUDIO_ROUTING") == "0"
            && value(&b_snap, "AUDIO_ROUTING") == "0"
            && value(&a_snap, "AUDIO_MODE") == "OFF"
            && value(&b_snap, "AUDIO_MODE") == "OFF"
        {
            break;
        }
        assert!(
            start.elapsed() < Duration::from_secs(2),
            "routing off not propagated: A={a_snap:?} B={b_snap:?}"
        );
        std::thread::sleep(Duration::from_millis(30));
    }
    // Gateway toggles on; sender receives relayed state.
    assert_eq!(request(&mut b, "AUDIO_ROUTE ON"), vec!["OK"]);
    let start = Instant::now();
    loop {
        let a_snap = request(&mut a, "STATUS");
        let b_snap = request(&mut b, "STATUS");
        if value(&a_snap, "AUDIO_ROUTING") == "1"
            && value(&b_snap, "AUDIO_ROUTING") == "1"
            && value(&a_snap, "AUDIO_MODE") == "AUTO"
            && value(&b_snap, "AUDIO_MODE") == "AUTO"
        {
            break;
        }
        assert!(
            start.elapsed() < Duration::from_secs(2),
            "routing on not propagated: A={a_snap:?} B={b_snap:?}"
        );
        std::thread::sleep(Duration::from_millis(30));
    }
    drop(a);
    drop(b);
    let _ = std::fs::remove_dir_all(&dir);
}
