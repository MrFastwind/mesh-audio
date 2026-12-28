use std::io::{BufRead, BufReader, Write};
use std::os::unix::net::UnixStream;
use std::path::PathBuf;
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};

struct Daemon {
    child: Child,
    socket: PathBuf,
}

impl Drop for Daemon {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
        let _ = std::fs::remove_file(&self.socket);
    }
}

fn connect_with_retry(socket: &PathBuf, timeout: Duration) -> Option<UnixStream> {
    let start = Instant::now();
    while start.elapsed() < timeout {
        if let Ok(stream) = UnixStream::connect(socket) {
            let _ = stream.set_read_timeout(Some(Duration::from_secs(2)));
            let _ = stream.set_write_timeout(Some(Duration::from_secs(2)));
            return Some(stream);
        }
        std::thread::sleep(Duration::from_millis(20));
    }
    None
}

fn request(stream: &mut UnixStream, line: &str) -> Vec<String> {
    stream.write_all(line.as_bytes()).unwrap();
    stream.write_all(b"\n").unwrap();
    stream.flush().unwrap();
    let mut reader = BufReader::new(stream);
    let mut out = Vec::new();
    loop {
        let mut buf = String::new();
        let n = reader.read_line(&mut buf).unwrap();
        if n == 0 {
            break;
        }
        let trimmed = buf.trim_end_matches(['\r', '\n']).to_string();
        if trimmed == "END" {
            break;
        }
        out.push(trimmed);
    }
    out
}

fn status_map(stream: &mut UnixStream) -> std::collections::HashMap<String, String> {
    let lines = request(stream, "STATUS");
    let mut map = std::collections::HashMap::new();
    for line in lines {
        if let Some((k, v)) = line.split_once(' ') {
            map.insert(k.to_string(), v.to_string());
        }
    }
    map
}

#[test]
fn ipc_controls_daemon_status_up_down_logs_and_shutdown() {
    let base = 36000 + (std::process::id() % 300) as u16 * 20;
    let socket = std::env::temp_dir().join(format!("mesh-audio-ipc-{}.sock", std::process::id()));
    let _ = std::fs::remove_file(&socket);
    let paired =
        std::env::temp_dir().join(format!("mesh-audio-ipc-paired-{}.list", std::process::id()));
    let _ = std::fs::remove_file(&paired);
    std::fs::write(&paired, "9\n").unwrap();
    let child = Command::new(env!("CARGO_BIN_EXE_mesh-audio-linux"))
        .args([
            "--device-id",
            "7",
            "--bt-capable",
            "--bt-endpoint",
            "AA:BB:CC:DD:EE:07",
            "--bt-driver",
            "noop",
            "--bt-quality",
            "100",
            "--control-port",
            &base.to_string(),
            "--audio-port",
            &(base + 1).to_string(),
            "--heartbeat-ms",
            "100",
            "--peer-timeout-ms",
            "300",
            "--dwell-ms",
            "100",
            "--cooldown-ms",
            "200",
            "--audio-driver",
            "none",
            "--broadcast-ip",
            "127.0.0.1",
            "--ipc-socket",
            socket.to_str().unwrap(),
            "--paired-file",
            paired.to_str().unwrap(),
            "--log-level",
            "debug",
        ])
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .expect("spawn daemon");
    let mut daemon = Daemon { child, socket };

    let mut stream =
        connect_with_retry(&daemon.socket, Duration::from_secs(2)).expect("connect ipc socket");
    assert_eq!(request(&mut stream, "PING"), vec!["PONG"]);

    // Many short-lived clients must not leak server fds / block IPC.
    for _ in 0..64 {
        let mut one =
            connect_with_retry(&daemon.socket, Duration::from_secs(1)).expect("short IPC connect");
        assert_eq!(request(&mut one, "PING"), vec!["PONG"]);
    }
    assert_eq!(request(&mut stream, "PING"), vec!["PONG"]);

    let start = Instant::now();
    let mut snap = status_map(&mut stream);
    while start.elapsed() < Duration::from_secs(2) {
        snap = status_map(&mut stream);
        if snap.get("STATE").map(String::as_str) == Some("UP")
            && snap.get("ROLE").map(String::as_str) == Some("GATEWAY")
        {
            break;
        }
        std::thread::sleep(Duration::from_millis(30));
    }
    assert_eq!(snap.get("STATE").map(String::as_str), Some("UP"));
    assert_eq!(snap.get("ROLE").map(String::as_str), Some("GATEWAY"));
    assert_eq!(snap.get("GATEWAY").map(String::as_str), Some("7"));
    assert_eq!(snap.get("BT_CAPABLE").map(String::as_str), Some("1"));
    assert_eq!(snap.get("ELIGIBLE").map(String::as_str), Some("1"));
    assert_eq!(snap.get("DEVICE_ID").map(String::as_str), Some("7"));
    assert_eq!(snap.get("TRUSTED").map(String::as_str), Some("2"));

    assert_eq!(request(&mut stream, "PEERS"), Vec::<String>::new());
    assert_eq!(request(&mut stream, "DISCOVER"), vec!["OK"]);
    assert_eq!(request(&mut stream, "TAKE_LEADER"), vec!["OK"]);
    assert_eq!(request(&mut stream, "PLAYER next"), vec!["OK"]);
    assert_eq!(request(&mut stream, "PLAYER pause"), vec!["OK"]);
    assert_eq!(
        request(&mut stream, "SET_BT 1 80 -60 AA:BB:CC:DD:EE:07"),
        vec!["OK"]
    );
    assert_eq!(
        request(&mut stream, "SET_ENDPOINT AA:BB:CC:DD:EE:08"),
        vec!["OK"]
    );

    let logs = request(&mut stream, "LOGS 20");
    assert!(!logs.is_empty());
    assert!(logs.iter().any(|l| l.starts_with("LOG ")));

    assert_eq!(request(&mut stream, "AUDIO_ROUTE OFF"), vec!["OK"]);
    snap = status_map(&mut stream);
    assert_eq!(snap.get("AUDIO_ROUTING").map(String::as_str), Some("0"));
    assert_eq!(request(&mut stream, "AUDIO_ROUTE TOGGLE"), vec!["OK"]);
    snap = status_map(&mut stream);
    assert_eq!(snap.get("AUDIO_ROUTING").map(String::as_str), Some("1"));

    assert_eq!(request(&mut stream, "CLEAR_LOGS"), vec!["OK"]);
    let logs = request(&mut stream, "LOGS 20");
    assert_eq!(logs.len(), 1, "logs after clear: {logs:?}");
    assert!(logs[0].contains("logs cleared"));

    assert_eq!(request(&mut stream, "DOWN"), vec!["OK"]);
    let start = Instant::now();
    loop {
        snap = status_map(&mut stream);
        if snap.get("STATE").map(String::as_str) == Some("DOWN") {
            assert_eq!(snap.get("ELIGIBLE").map(String::as_str), Some("0"));
            break;
        }
        assert!(
            start.elapsed() < Duration::from_secs(2),
            "state not DOWN: {snap:?}"
        );
        std::thread::sleep(Duration::from_millis(20));
    }

    assert_eq!(request(&mut stream, "UP"), vec!["OK"]);
    let start = Instant::now();
    loop {
        snap = status_map(&mut stream);
        let state = snap.get("STATE").map(String::as_str).unwrap_or("");
        if state == "STARTING" || state == "UP" {
            break;
        }
        assert!(
            start.elapsed() < Duration::from_secs(2),
            "state not starting: {snap:?}"
        );
        std::thread::sleep(Duration::from_millis(20));
    }

    assert_eq!(request(&mut stream, "SHUTDOWN"), vec!["OK"]);
    drop(stream);
    let start = Instant::now();
    loop {
        if let Ok(Some(_)) = daemon.child.try_wait() {
            break;
        }
        assert!(
            start.elapsed() < Duration::from_secs(2),
            "daemon did not exit"
        );
        std::thread::sleep(Duration::from_millis(20));
    }
    assert!(!daemon.socket.exists(), "ipc socket not removed on exit");
    let saved = std::fs::read_to_string(&paired).unwrap_or_default();
    assert!(
        !saved.lines().any(|l| l == "7"),
        "self should not persist: {saved}"
    );
    assert!(
        saved.lines().any(|l| l == "9"),
        "paired not persisted: {saved}"
    );
    let _ = std::fs::remove_file(&paired);
}
