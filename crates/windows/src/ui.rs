use std::net::TcpStream;
use std::process::Command;
use std::thread;
use std::time::{Duration, Instant};

fn usage() -> &'static str {
    "mesh-audio-ui [--ui-port N] [--url URL]\nOpens the MeshAudio Windows dashboard; starts mesh-audio-windows.exe if needed."
}

fn main() {
    let mut ui_port: u16 = 47102;
    let mut explicit_url: Option<String> = None;
    let args: Vec<String> = std::env::args().skip(1).collect();
    let mut i = 0;
    while i < args.len() {
        match args[i].as_str() {
            "--help" | "-h" => {
                println!("{}", usage());
                return;
            }
            "--ui-port" => {
                i += 1;
                if let Some(v) = args.get(i) {
                    ui_port = v.parse().unwrap_or(47102);
                }
            }
            "--url" => {
                i += 1;
                explicit_url = args.get(i).cloned();
            }
            _ => {}
        }
        i += 1;
    }
    let url = explicit_url.unwrap_or_else(|| format!("http://127.0.0.1:{ui_port}/"));
    let addr = format!("127.0.0.1:{ui_port}");
    if !port_open(&addr) {
        start_daemon();
        let deadline = Instant::now() + Duration::from_secs(8);
        while Instant::now() < deadline && !port_open(&addr) {
            thread::sleep(Duration::from_millis(150));
        }
    }
    open_browser(&url);
}

fn port_open(addr: &str) -> bool {
    TcpStream::connect_timeout(
        &addr
            .parse()
            .unwrap_or_else(|_| "127.0.0.1:47102".parse().unwrap()),
        Duration::from_millis(250),
    )
    .is_ok()
}

fn start_daemon() {
    let Ok(exe) = std::env::current_exe() else {
        return;
    };
    let daemon = exe.with_file_name(if cfg!(windows) {
        "mesh-audio-windows.exe"
    } else {
        "mesh-audio-windows"
    });
    if !daemon.exists() {
        return;
    }
    let mut cmd = Command::new(daemon);
    cmd.arg("--bt-capable").arg("--audio-driver").arg("auto");
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        cmd.creation_flags(CREATE_NO_WINDOW);
    }
    let _ = cmd.spawn();
}

fn open_browser(url: &str) {
    #[cfg(windows)]
    {
        let _ = Command::new("cmd").args(["/C", "start", "", url]).spawn();
    }
    #[cfg(not(windows))]
    {
        let mut out = std::io::stdout();
        let _ = std::io::Write::write_fmt(&mut out, format_args!("MeshAudio dashboard: {url}\n"));
    }
}
