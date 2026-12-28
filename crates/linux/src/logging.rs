use std::collections::VecDeque;
use std::fs::{self, File, OpenOptions};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::{SystemTime, UNIX_EPOCH};

use mesh_audio_core::LogLevel;

struct LoggerInner {
    level: LogLevel,
    file_path: Option<PathBuf>,
    file: Option<File>,
    max_bytes: u64,
    backups: usize,
    recent: VecDeque<String>,
}

#[derive(Clone)]
pub struct Logger {
    inner: Arc<Mutex<LoggerInner>>,
}

impl Logger {
    pub fn new(
        level: LogLevel,
        file_path: Option<PathBuf>,
        max_bytes: u64,
    ) -> Result<Self, String> {
        let mut file = None;
        if let Some(path) = file_path.as_ref() {
            if let Some(parent) = path.parent() {
                if !parent.as_os_str().is_empty() {
                    fs::create_dir_all(parent)
                        .map_err(|e| format!("create log dir {}: {e}", parent.display()))?;
                }
            }
            file = Some(open_append(path)?);
        }
        Ok(Self {
            inner: Arc::new(Mutex::new(LoggerInner {
                level,
                file_path,
                file,
                max_bytes: max_bytes.max(1024),
                backups: 3,
                recent: VecDeque::new(),
            })),
        })
    }

    pub fn recent_lines(&self, max: usize) -> Vec<String> {
        let Ok(inner) = self.inner.lock() else {
            return Vec::new();
        };
        let from = inner.recent.len().saturating_sub(max);
        inner.recent.iter().skip(from).cloned().collect()
    }

    pub fn clear(&self) {
        let Ok(mut inner) = self.inner.lock() else {
            return;
        };
        inner.recent.clear();
        let Some(path) = inner.file_path.clone() else {
            return;
        };
        inner.file.take();
        let _ = fs::remove_file(&path);
        for n in 1..=inner.backups {
            let _ = fs::remove_file(backup_path(&path, n));
        }
        inner.file = open_append(&path).ok();
    }

    pub fn log(&self, level: LogLevel, component: &str, message: &str) {
        let Ok(mut inner) = self.inner.lock() else {
            return;
        };
        if level as i32 > inner.level as i32 {
            return;
        }
        let line = format_line(level, component, message);
        {
            use std::io::Write as _;
            let _ = writeln!(std::io::stderr(), "{line}");
        }
        inner.recent.push_back(line.clone());
        while inner.recent.len() > 2000 {
            inner.recent.pop_front();
        }
        if let Some(path) = inner.file_path.clone() {
            let needed = line.len() as u64 + 1;
            let too_big = fs::metadata(&path)
                .map(|m| m.len() + needed > inner.max_bytes)
                .unwrap_or(false);
            if too_big {
                let _ = inner.file.take();
                rotate(&path, inner.backups);
                inner.file = open_append(&path).ok();
            }
            if let Some(file) = inner.file.as_mut() {
                let _ = writeln!(file, "{line}");
                let _ = file.flush();
            }
        }
    }
}

fn open_append(path: &Path) -> Result<File, String> {
    OpenOptions::new()
        .create(true)
        .append(true)
        .open(path)
        .map_err(|e| format!("open log {}: {e}", path.display()))
}

fn backup_path(path: &Path, n: usize) -> PathBuf {
    let mut s = path.as_os_str().to_os_string();
    s.push(format!(".{n}"));
    PathBuf::from(s)
}

fn rotate(path: &Path, backups: usize) {
    if backups == 0 {
        let _ = fs::remove_file(path);
        return;
    }
    let _ = fs::remove_file(backup_path(path, backups));
    for n in (1..backups).rev() {
        let from = backup_path(path, n);
        let to = backup_path(path, n + 1);
        if from.exists() {
            let _ = fs::rename(from, to);
        }
    }
    if path.exists() {
        let _ = fs::rename(path, backup_path(path, 1));
    }
}

fn format_line(level: LogLevel, component: &str, message: &str) -> String {
    let ts = timestamp_utc();
    let msg = message
        .replace('\\', "\\\\")
        .replace('"', "\\\"")
        .replace('\n', "\\n")
        .replace('\r', "\\r");
    format!(
        "{} {} component={} msg=\"{}\"",
        ts,
        level.as_str(),
        sanitize(component),
        msg
    )
}

fn sanitize(s: &str) -> String {
    s.chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || matches!(c, '_' | '-' | '.') {
                c
            } else {
                '_'
            }
        })
        .collect()
}

fn timestamp_utc() -> String {
    let dur = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default();
    let secs = dur.as_secs() as i64;
    let millis = dur.subsec_millis();
    let days = secs.div_euclid(86_400);
    let sod = secs.rem_euclid(86_400);
    let (y, m, d) = civil_from_days(days);
    let h = sod / 3600;
    let min = (sod % 3600) / 60;
    let sec = sod % 60;
    format!("{y:04}-{m:02}-{d:02}T{h:02}:{min:02}:{sec:02}.{millis:03}Z")
}

fn civil_from_days(z: i64) -> (i64, u32, u32) {
    let z = z + 719_468;
    let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let y = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = mp + if mp < 10 { 3 } else { -9 };
    (y + if m <= 2 { 1 } else { 0 }, m as u32, d as u32)
}
