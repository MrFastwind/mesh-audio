use std::fs;
use std::path::{Path, PathBuf};

pub fn default_paired_path(device_id: u32) -> PathBuf {
    if let Ok(dir) = std::env::var("LOCALAPPDATA") {
        if !dir.is_empty() {
            return PathBuf::from(dir)
                .join("MeshAudio")
                .join(format!("paired-{device_id}.list"));
        }
    }
    if let Ok(dir) = std::env::var("XDG_STATE_HOME") {
        if !dir.is_empty() {
            return PathBuf::from(dir)
                .join("mesh-audio")
                .join(format!("paired-{device_id}.list"));
        }
    }
    if let Ok(home) = std::env::var("HOME") {
        if !home.is_empty() {
            return PathBuf::from(home)
                .join(".local/state/mesh-audio")
                .join(format!("paired-{device_id}.list"));
        }
    }
    std::env::temp_dir()
        .join("mesh-audio")
        .join(format!("paired-{device_id}.list"))
}

pub fn load_paired(path: &Path) -> Vec<u32> {
    let Ok(text) = fs::read_to_string(path) else {
        return Vec::new();
    };
    let mut ids: Vec<u32> = text
        .lines()
        .filter_map(|line| line.trim().parse::<u32>().ok())
        .filter(|id| *id != 0)
        .collect();
    ids.sort_unstable();
    ids.dedup();
    ids
}

pub fn save_paired(path: &Path, ids: &[u32]) -> Result<(), String> {
    if let Some(parent) = path.parent() {
        if !parent.as_os_str().is_empty() {
            fs::create_dir_all(parent)
                .map_err(|e| format!("create paired dir {}: {e}", parent.display()))?;
        }
    }
    let mut sorted = ids.to_vec();
    sorted.sort_unstable();
    sorted.dedup();
    let mut text = String::new();
    for id in sorted {
        text.push_str(&id.to_string());
        text.push('\n');
    }
    fs::write(path, text).map_err(|e| format!("write paired {}: {e}", path.display()))
}
