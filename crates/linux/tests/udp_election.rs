use std::io::{BufRead, BufReader};
use std::process::{Child, Command, Stdio};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, Instant};

struct Proc {
    child: Child,
    log: Arc<Mutex<String>>,
}

impl Proc {
    fn spawn(args: &[&str]) -> Self {
        let mut child = Command::new(env!("CARGO_BIN_EXE_mesh-audio-linux"))
            .args(args)
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .expect("spawn mesh-audio-linux");
        let stdout = child.stdout.take().expect("stdout");
        let log = Arc::new(Mutex::new(String::new()));
        let log_clone = log.clone();
        thread::spawn(move || {
            let reader = BufReader::new(stdout);
            for line in reader.lines().map_while(Result::ok) {
                let mut guard = log_clone.lock().unwrap();
                guard.push_str(&line);
                guard.push('\n');
            }
        });
        Self { child, log }
    }

    fn log(&self) -> String {
        self.log.lock().unwrap().clone()
    }

    fn wait_for(&self, needle: &str, timeout: Duration) -> bool {
        let start = Instant::now();
        while start.elapsed() < timeout {
            if self.log().contains(needle) {
                return true;
            }
            thread::sleep(Duration::from_millis(20));
        }
        false
    }

    fn kill(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

impl Drop for Proc {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

fn port_base() -> u16 {
    let pid = std::process::id() as u16;
    20000 + (pid % 400) * 20
}

#[test]
fn udp_election_and_failover_between_two_nodes() {
    let base = port_base();
    let a_ctrl = base;
    let a_audio = base + 1;
    let b_ctrl = base + 10;
    let b_audio = base + 11;
    let a_peer = format!("127.0.0.1:{b_ctrl}");
    let b_peer = format!("127.0.0.1:{a_ctrl}");
    let paired_dir = std::env::temp_dir().join(format!("mesh-audio-pair-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&paired_dir);
    std::fs::create_dir_all(&paired_dir).unwrap();
    let a_paired = paired_dir.join("a.paired");
    let b_paired = paired_dir.join("b.paired");
    std::fs::write(&a_paired, "2\n").unwrap();
    std::fs::write(&b_paired, "1\n").unwrap();
    let a_paired_s = a_paired.display().to_string();
    let b_paired_s = b_paired.display().to_string();
    let a_ctrl_s = a_ctrl.to_string();
    let a_audio_s = a_audio.to_string();
    let b_ctrl_s = b_ctrl.to_string();
    let b_audio_s = b_audio.to_string();

    let a_args = vec![
        "--device-id",
        "1",
        "--bt-capable",
        "--bt-endpoint",
        "AA:BB:CC:DD:EE:01",
        "--bt-driver",
        "noop",
        "--bt-quality",
        "100",
        "--control-port",
        &a_ctrl_s,
        "--audio-port",
        &a_audio_s,
        "--peer",
        &a_peer,
        "--paired-file",
        &a_paired_s,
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
        "--no-ipc",
        "--run-ms",
        "6000",
    ];
    let b_args = vec![
        "--device-id",
        "2",
        "--bt-capable",
        "--bt-endpoint",
        "AA:BB:CC:DD:EE:02",
        "--bt-driver",
        "noop",
        "--bt-quality",
        "30",
        "--control-port",
        &b_ctrl_s,
        "--audio-port",
        &b_audio_s,
        "--peer",
        &b_peer,
        "--paired-file",
        &b_paired_s,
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
        "--no-ipc",
        "--run-ms",
        "5000",
    ];

    let mut a = Proc::spawn(&a_args);
    let mut b = Proc::spawn(&b_args);

    assert!(
        a.wait_for(
            "EVENT state=UP role=GATEWAY epoch=1",
            Duration::from_secs(2)
        ),
        "A did not become gateway: {}",
        a.log()
    );
    assert!(
        b.wait_for(
            "EVENT state=UP role=CANDIDATE epoch=1",
            Duration::from_secs(2)
        ),
        "B did not adopt A: {}",
        b.log()
    );

    a.kill();
    assert!(
        b.wait_for("role=GATEWAY epoch=2", Duration::from_secs(2)),
        "B did not fail over to gateway epoch 2: {}",
        b.log()
    );
    b.kill();
}
