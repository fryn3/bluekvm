//! Store the paired host and viewer preferences in config.json. Preserve unknown keys and compatibility with
//! older versions.

use std::fs;
use std::io;
use std::path::PathBuf;

use serde_json::{Map, Value};

pub type Config = Map<String, Value>;

/// Recover the invoking user's UID under sudo or pkexec.
#[cfg(target_os = "linux")]
fn invoking_uid() -> Option<u32> {
    if unsafe { libc::geteuid() } != 0 {
        return None;
    }
    std::env::var("SUDO_UID").or_else(|_| std::env::var("PKEXEC_UID")).ok().and_then(|uid| uid.parse().ok())
}

/// Resolve the invoking user's home directory even during elevated pairing.
#[cfg(target_os = "linux")]
fn home() -> PathBuf {
    if let Some(uid) = invoking_uid() {
        unsafe {
            let pw = libc::getpwuid(uid);
            if !pw.is_null() {
                let dir = std::ffi::CStr::from_ptr((*pw).pw_dir);
                return PathBuf::from(dir.to_string_lossy().into_owned());
            }
        }
    }
    std::env::var_os("HOME").map(PathBuf::from).unwrap_or_else(|| PathBuf::from("/"))
}

#[cfg(target_os = "linux")]
pub fn config_path() -> PathBuf {
    home().join(".config").join("bluekvm").join("config.json")
}

/// Linux state directory for logs and diagnostic frames.
#[cfg(target_os = "linux")]
pub fn state_dir() -> PathBuf {
    match std::env::var_os("XDG_STATE_HOME") {
        Some(dir) if !dir.is_empty() => PathBuf::from(dir).join("bluekvm"),
        _ => home().join(".local").join("state").join("bluekvm"),
    }
}

#[cfg(windows)]
pub fn config_path() -> PathBuf {
    known_folder("APPDATA").join("bluekvm").join("config.json")
}

/// Windows state directory for logs and diagnostic frames.
#[cfg(windows)]
pub fn state_dir() -> PathBuf {
    known_folder("LOCALAPPDATA").join("bluekvm")
}

#[cfg(windows)]
fn known_folder(var: &str) -> PathBuf {
    std::env::var_os(var).map(PathBuf::from).unwrap_or_default()
}

pub fn log_path() -> PathBuf {
    state_dir().join("bluekvm.log")
}

pub fn load() -> Config {
    fs::read_to_string(config_path())
        .ok()
        .and_then(|text| serde_json::from_str::<Value>(&text).ok())
        .and_then(|value| match value {
            Value::Object(map) => Some(map),
            _ => None,
        })
        .unwrap_or_default()
}

pub fn save(config: &Config) -> io::Result<PathBuf> {
    let path = config_path();
    if let Some(dir) = path.parent() {
        fs::create_dir_all(dir)?;
    }
    // Keep the previous two-space, UTF-8 JSON formatting.
    let mut text = serde_json::to_string_pretty(config).map_err(io::Error::other)?;
    text.push('\n');
    let part = path.with_extension("json.part");
    fs::write(&part, text)?;
    fs::rename(&part, &path)?;
    #[cfg(target_os = "linux")]
    if let Some(uid) = invoking_uid() {
        let gid = std::env::var("SUDO_GID").ok().and_then(|g| g.parse().ok()).unwrap_or(uid);
        for p in [path.parent().unwrap_or(&path).to_path_buf(), path.clone()] {
            let c = std::ffi::CString::new(p.as_os_str().as_encoded_bytes()).map_err(io::Error::other)?;
            unsafe { libc::chown(c.as_ptr(), uid, gid) };
        }
    }
    Ok(path)
}

/// Update one value without replacing unrelated configuration keys.
pub fn set(key: &str, value: Value) -> io::Result<()> {
    let mut config = load();
    if config.get(key) != Some(&value) {
        config.insert(key.to_owned(), value);
        save(&config)?;
    }
    Ok(())
}
