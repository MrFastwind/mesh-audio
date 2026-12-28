use std::fs;
use std::io::{BufRead, BufReader};
use std::os::unix::fs::PermissionsExt;
use std::path::PathBuf;
use std::process::{Child, Command, Stdio};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, Instant};

struct Proc {
    child: Child,
    log: Arc<Mutex<String>>,
}

impl Proc {
    fn spawn(args: &[String], envs: &[(String, String)]) -> Self {
        let mut cmd = Command::new(env!("CARGO_BIN_EXE_mesh-audio-linux"));
        cmd.args(args).stdout(Stdio::piped()).stderr(Stdio::piped());
        for (k, v) in envs {
            cmd.env(k, v);
        }
        let mut child = cmd.spawn().expect("spawn mesh-audio-linux");
        let stdout = child.stdout.take().expect("stdout");
        let stderr = child.stderr.take().expect("stderr");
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
        let log_clone = log.clone();
        thread::spawn(move || {
            let reader = BufReader::new(stderr);
            for line in reader.lines().map_while(Result::ok) {
                let mut guard = log_clone.lock().unwrap();
                guard.push_str("ERR ");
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

fn write_script(path: &PathBuf, body: &str) {
    fs::write(path, body).unwrap();
    let mut perms = fs::metadata(path).unwrap().permissions();
    perms.set_mode(0o755);
    fs::set_permissions(path, perms).unwrap();
}

#[test]
fn pulse_capture_routes_audio_through_gateway_to_sink() {
    let base = 30000 + (std::process::id() % 300) as u16 * 20;
    let a_ctrl = base;
    let a_audio = base + 1;
    let b_ctrl = base + 10;
    let b_audio = base + 11;

    let tmp = std::env::temp_dir().join(format!("mesh-audio-audio-test-{}", std::process::id()));
    let _ = fs::remove_dir_all(&tmp);
    fs::create_dir_all(&tmp).unwrap();
    let pacat_out = tmp.join("out.pcm");
    write_script(
        &tmp.join("parec"),
        "#!/bin/sh\nsleep 0.6\ni=0\nwhile [ \"$i\" -lt 20 ]; do\n  head -c 1920 /dev/zero\n  sleep 0.1\n  i=$((i+1))\ndone\n",
    );
    write_script(&tmp.join("pacat"), "#!/bin/sh\ncat > \"$PACAT_OUT\"\n");
    let a_paired = tmp.join("a.paired");
    let b_paired = tmp.join("b.paired");
    fs::write(&a_paired, "2\n").unwrap();
    fs::write(&b_paired, "1\n").unwrap();
    let a_paired_s = a_paired.display().to_string();
    let b_paired_s = b_paired.display().to_string();
    let old_path = std::env::var("PATH").unwrap_or_default();
    let path_env = format!("{}:{}", tmp.display(), old_path);

    let common = vec![
        "--heartbeat-ms".to_string(),
        "100".into(),
        "--peer-timeout-ms".to_string(),
        "300".into(),
        "--dwell-ms".to_string(),
        "100".into(),
        "--cooldown-ms".to_string(),
        "200".into(),
        "--audio-driver".to_string(),
        "pulse".into(),
        "--sample-rate".to_string(),
        "48000".into(),
        "--channels".to_string(),
        "2".into(),
        "--broadcast-ip".to_string(),
        "127.0.0.1".into(),
        "--no-ipc".to_string(),
        "--run-ms".to_string(),
        "3000".into(),
    ];

    let mut a_args = common.clone();
    a_args.extend(
        [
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
            &a_ctrl.to_string(),
            "--audio-port",
            &a_audio.to_string(),
            "--peer",
            &format!("127.0.0.1:{b_ctrl}"),
            "--paired-file",
            &a_paired_s,
            "--pulse-sink",
            "fake-sink",
        ]
        .into_iter()
        .map(String::from),
    );
    let mut b_args = common;
    b_args.extend(
        [
            "--device-id",
            "2",
            "--bt-driver",
            "noop",
            "--control-port",
            &b_ctrl.to_string(),
            "--audio-port",
            &b_audio.to_string(),
            "--peer",
            &format!("127.0.0.1:{a_ctrl}"),
            "--paired-file",
            &b_paired_s,
            "--pulse-source",
            "fake-source",
        ]
        .into_iter()
        .map(String::from),
    );
    let b_pacat_out = tmp.join("b-out.pcm");
    let a_envs = vec![
        ("PATH".to_string(), path_env.clone()),
        ("PACAT_OUT".to_string(), pacat_out.display().to_string()),
    ];
    let b_envs = vec![
        ("PATH".to_string(), path_env),
        ("PACAT_OUT".to_string(), b_pacat_out.display().to_string()),
    ];

    let mut a = Proc::spawn(&a_args, &a_envs);
    let mut b = Proc::spawn(&b_args, &b_envs);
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

    let start = Instant::now();
    let mut got_audio = false;
    while start.elapsed() < Duration::from_secs(4) {
        if let Ok(meta) = fs::metadata(&pacat_out) {
            if meta.len() > 0 {
                got_audio = true;
                break;
            }
        }
        if a.log().contains("state=DOWN") && !got_audio {
            break;
        }
        thread::sleep(Duration::from_millis(50));
    }
    a.kill();
    b.kill();
    let meta = fs::metadata(&pacat_out).map(|m| m.len()).unwrap_or(0);
    let b_meta = fs::metadata(&b_pacat_out).map(|m| m.len()).unwrap_or(0);
    let a_log = a.log();
    let b_log = b.log();
    let _ = fs::remove_dir_all(&tmp);
    assert!(
        got_audio,
        "gateway did not write captured audio to pacat (size={meta})\nA:\n{a_log}\nB:\n{b_log}"
    );
    assert_eq!(
        b_meta, 0,
        "non-gateway device rendered local/remote audio\nB:\n{b_log}"
    );
}
