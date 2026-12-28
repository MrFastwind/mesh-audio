use std::io::{BufRead, BufReader, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::sync::mpsc::{self, Sender, SyncSender};
use std::thread;
use std::time::Duration;

use mesh_audio_core::LogLevel;

use crate::logging::Logger;

const UI_HTML: &str = include_str!("../../linux-ui/ui.html");

pub struct RefreshData {
    pub status: String,
    pub peers: String,
    pub logs: String,
}

pub enum UiRequest {
    Refresh {
        reply: SyncSender<RefreshData>,
    },
    Command {
        command: String,
        reply: SyncSender<String>,
    },
}

pub fn bind_ui_server(port: u16) -> Result<TcpListener, String> {
    let listener = TcpListener::bind(("127.0.0.1", port))
        .map_err(|e| format!("UI HTTP bind 127.0.0.1:{port} failed: {e}"))?;
    listener
        .set_nonblocking(true)
        .map_err(|e| format!("UI HTTP nonblocking failed: {e}"))?;
    Ok(listener)
}

pub fn spawn_ui_server(listener: TcpListener, req_tx: Sender<UiRequest>, logger: Logger) {
    let _ = thread::Builder::new()
        .name("mesh-audio-ui-http".into())
        .spawn(move || {
            logger.log(
                LogLevel::Info,
                "ui",
                "HTTP dashboard listening on http://127.0.0.1 (loopback only)",
            );
            loop {
                match listener.accept() {
                    Ok((stream, _)) => {
                        let tx = req_tx.clone();
                        let _ = thread::spawn(move || handle_connection(stream, tx));
                    }
                    Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => {
                        thread::sleep(Duration::from_millis(10));
                    }
                    Err(_) => break,
                }
            }
        });
}

fn handle_connection(stream: TcpStream, tx: Sender<UiRequest>) {
    let _ = stream.set_read_timeout(Some(Duration::from_secs(5)));
    let _ = stream.set_write_timeout(Some(Duration::from_secs(5)));
    let Ok(clone) = stream.try_clone() else {
        return;
    };
    let mut reader = BufReader::new(clone);
    let mut request_line = String::new();
    if reader.read_line(&mut request_line).unwrap_or(0) == 0 {
        return;
    }
    let mut parts = request_line.split_whitespace();
    let method = parts.next().unwrap_or("");
    let path = parts.next().unwrap_or("/");
    let mut content_length = 0usize;
    loop {
        let mut line = String::new();
        if reader.read_line(&mut line).unwrap_or(0) == 0 {
            break;
        }
        let trimmed = line.trim_end_matches(['\r', '\n']);
        if trimmed.is_empty() {
            break;
        }
        if let Some(v) = trimmed.strip_prefix("Content-Length:") {
            content_length = v.trim().parse::<usize>().unwrap_or(0).min(4096);
        } else if let Some(v) = trimmed.strip_prefix("content-length:") {
            content_length = v.trim().parse::<usize>().unwrap_or(0).min(4096);
        }
    }
    let mut body = vec![0u8; content_length];
    if content_length > 0 {
        let _ = reader.read_exact(&mut body);
    }
    let mut out = stream;
    match (method, path) {
        ("GET", "/") | ("GET", "/index.html") => {
            respond(
                &mut out,
                200,
                "text/html; charset=utf-8",
                UI_HTML.as_bytes(),
            );
        }
        ("GET", "/favicon.ico") => respond(&mut out, 204, "image/x-icon", b""),
        ("GET", "/api/refresh") => {
            let (rtx, rrx) = mpsc::sync_channel(1);
            if tx.send(UiRequest::Refresh { reply: rtx }).is_err() {
                respond(&mut out, 503, "text/plain", b"daemon stopping");
                return;
            }
            match rrx.recv_timeout(Duration::from_secs(3)) {
                Ok(data) => {
                    let json = format!(
                        "{{\"status\":{},\"peers\":{},\"logs\":{}}}",
                        json_quote(&data.status),
                        json_quote(&data.peers),
                        json_quote(&data.logs)
                    );
                    respond(&mut out, 200, "application/json", json.as_bytes());
                }
                Err(_) => respond(&mut out, 504, "text/plain", b"daemon timeout"),
            }
        }
        ("POST", "/api/command") => {
            let command = String::from_utf8_lossy(&body).trim().to_string();
            let (rtx, rrx) = mpsc::sync_channel(1);
            if tx
                .send(UiRequest::Command {
                    command,
                    reply: rtx,
                })
                .is_err()
            {
                respond(&mut out, 503, "text/plain", b"daemon stopping");
                return;
            }
            match rrx.recv_timeout(Duration::from_secs(5)) {
                Ok(resp) => respond(&mut out, 200, "text/plain; charset=utf-8", resp.as_bytes()),
                Err(_) => respond(&mut out, 504, "text/plain", b"daemon timeout"),
            }
        }
        _ => respond(&mut out, 404, "text/plain", b"not found"),
    }
}

fn respond(stream: &mut TcpStream, code: u16, content_type: &str, body: &[u8]) {
    let reason = match code {
        200 => "OK",
        204 => "No Content",
        404 => "Not Found",
        503 => "Service Unavailable",
        504 => "Gateway Timeout",
        _ => "Error",
    };
    let head = format!(
        "HTTP/1.1 {code} {reason}\r\nContent-Type: {content_type}\r\nContent-Length: {}\r\nCache-Control: no-store\r\nConnection: close\r\n\r\n",
        body.len()
    );
    let _ = stream.write_all(head.as_bytes());
    if !body.is_empty() {
        let _ = stream.write_all(body);
    }
    let _ = stream.flush();
}

pub fn json_quote(s: &str) -> String {
    let mut out = String::with_capacity(s.len() + 2);
    out.push('"');
    for c in s.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c if (c as u32) < 0x20 => out.push_str(&format!("\\u{:04x}", c as u32)),
            c => out.push(c),
        }
    }
    out.push('"');
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn json_quote_escapes() {
        assert_eq!(json_quote("a\"b\n"), "\"a\\\"b\\n\"");
    }
}
