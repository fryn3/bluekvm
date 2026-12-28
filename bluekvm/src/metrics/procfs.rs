//! Read Linux thread CPU times from procfs and GPU activity from DRM counters.

use std::collections::HashMap;

use super::{GpuSample, group};

const NVIDIA_UNKNOWN: &str = "NVIDIA GPU: driver does not report per-process usage";

/// Use the same monotonic clock as uvcvideo.
pub fn monotonic() -> f64 {
    clock(libc::CLOCK_MONOTONIC)
}

/// Elapsed process CPU time in seconds.
pub fn process_cpu() -> f64 {
    clock(libc::CLOCK_PROCESS_CPUTIME_ID)
}

fn clock(id: libc::clockid_t) -> f64 {
    let mut ts = libc::timespec { tv_sec: 0, tv_nsec: 0 };
    unsafe { libc::clock_gettime(id, &mut ts) };
    ts.tv_sec as f64 + ts.tv_nsec as f64 / 1e9
}

/// The Linux main thread ID equals the process ID.
pub fn remember_main_thread() {}

/// Group cumulative CPU times for live threads. Account for lost or unnamed threads separately.
pub fn thread_times() -> HashMap<&'static str, f64> {
    let pid = std::process::id() as i32;
    let mut times = HashMap::new();
    let Ok(dir) = std::fs::read_dir("/proc/self/task") else { return times };
    for entry in dir.flatten() {
        let Some(tid) = entry.file_name().to_str().and_then(|t| t.parse::<i32>().ok()) else { continue };
        let task = entry.path();
        let name = std::fs::read_to_string(task.join("comm")).unwrap_or_default();
        let Some(g) = group(tid == pid, name.trim_end()) else { continue };
        let seconds = match std::fs::read_to_string(task.join("schedstat")) {
            Ok(s) => s.split_whitespace().next().and_then(|n| n.parse::<f64>().ok()).map(|n| n / 1e9),
            Err(_) => None,
        };
        if let Some(s) = seconds {
            *times.entry(g).or_insert(0.0) += s;
        }
    }
    times
}

/// Engine busy time or cycles, with optional total cycles for xe.
type Engines = HashMap<String, (u64, Option<u64>, u64)>;

/// Parse DRM client, PCI, driver and engine fields from fdinfo.
fn parse_fdinfo(text: &str) -> Option<(String, String, String, Engines)> {
    let fields: HashMap<&str, &str> =
        text.lines().filter_map(|l| l.split_once(':')).map(|(k, v)| (k.trim(), v.trim())).collect();
    let client = fields.get("drm-client-id")?;
    let mut engines = Engines::new();
    for (key, value) in &fields {
        if let Some(name) = key.strip_prefix("drm-engine-") {
            if name.starts_with("capacity-") {
                continue;
            }
            let busy = value.split_whitespace().next().and_then(|v| v.parse().ok()).unwrap_or(0);
            engines.insert(name.to_owned(), (busy, None, 1));
        } else if let Some(name) = key.strip_prefix("drm-cycles-") {
            let total = fields.get(format!("drm-total-cycles-{name}").as_str()).and_then(|v| v.parse().ok());
            engines.insert(name.to_owned(), (value.parse().unwrap_or(0), total, 1));
        }
    }
    for (name, e) in engines.iter_mut() {
        e.2 = fields.get(format!("drm-engine-capacity-{name}").as_str()).and_then(|v| v.parse().ok()).unwrap_or(1);
    }
    let get = |k: &str| fields.get(k).unwrap_or(&"").to_string();
    Some((get("drm-pdev"), get("drm-driver"), client.to_string(), engines))
}

type Clients = HashMap<(String, String), Engines>;

/// Find each GPU's busiest engine over the sample interval.
fn drm_usage(before: &Clients, after: &Clients, wall: f64) -> HashMap<String, f64> {
    let mut busy: HashMap<(String, String), (f64, f64, u64)> = HashMap::new();
    for (client, engines) in after {
        for (name, (b, total, capacity)) in engines {
            let Some(old) = before.get(client).and_then(|e| e.get(name)) else { continue };
            let spent = busy.entry((client.0.clone(), name.clone())).or_insert((0.0, 0.0, *capacity));
            spent.0 += b.saturating_sub(old.0) as f64;
            let all = match (total, old.1) {
                (Some(t), Some(o)) => t.saturating_sub(o) as f64,
                _ => wall * 1e9,
            };
            spent.1 = spent.1.max(all);
        }
    }
    let mut usage = HashMap::new();
    for ((device, _), (b, total, capacity)) in busy {
        if total > 0.0 {
            let u = (b / (total * capacity as f64)).min(1.0);
            let e = usage.entry(device).or_insert(0.0f64);
            *e = e.max(u);
        }
    }
    usage
}

/// Rendering adapter and its measured utilization.
#[derive(Default)]
pub struct Gpu {
    before: Option<(f64, Clients)>,
}

impl Gpu {
    pub(super) fn sample(&mut self) -> GpuSample {
        let now = monotonic();
        let mut clients = Clients::new();
        let mut drivers = HashMap::new();
        let mut nvidia = false;
        if let Ok(dir) = std::fs::read_dir("/proc/self/fd") {
            for entry in dir.flatten() {
                let Ok(target) = std::fs::read_link(entry.path()) else { continue };
                let target = target.to_string_lossy();
                if target.starts_with("/dev/nvidia") && target[11..].chars().all(|c| c.is_ascii_digit()) {
                    nvidia = true;
                } else if target.starts_with("/dev/dri/") {
                    let fd = entry.file_name();
                    let info = std::fs::read_to_string(format!("/proc/self/fdinfo/{}", fd.to_string_lossy()));
                    if let Some((device, driver, client, engines)) = info.ok().as_deref().and_then(parse_fdinfo) {
                        drivers.insert(device.clone(), driver);
                        clients.insert((device, client), engines);
                    }
                }
            }
        }
        let before = self.before.replace((now, clients.clone()));
        let mut worked: HashMap<&str, u64> = HashMap::new();
        for ((device, _), engines) in &clients {
            *worked.entry(device).or_insert(0) += engines.values().map(|e| e.0).sum::<u64>();
        }
        let device = worked.iter().max_by_key(|(_, w)| **w).map(|(d, w)| (d.to_string(), *w));
        let device = match device {
            Some((d, w)) if w > 0 || !nvidia => d,
            _ if nvidia => return GpuSample::unavailable(NVIDIA_UNKNOWN),
            _ => return GpuSample::unavailable("GPU: no device opened by this process"),
        };
        let vendor = std::fs::read_to_string(format!("/sys/bus/pci/devices/{device}/vendor"))
            .ok()
            .and_then(|v| u32::from_str_radix(v.trim().trim_start_matches("0x"), 16).ok())
            .and_then(|v| match v {
                0x8086 => Some("Intel"),
                0x10DE => Some("NVIDIA"),
                0x1002 => Some("AMD"),
                _ => None,
            })
            .unwrap_or("DRM");
        let name = format!("GPU {vendor} ({})", drivers.get(&device).cloned().unwrap_or_default());
        match before {
            None => GpuSample::unavailable(format!("{name}: …")),
            Some((then, old)) => {
                let usage = drm_usage(&old, &clients, now - then).get(&device).copied().unwrap_or(0.0);
                GpuSample::measured(&name, usage * 100.0)
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fdinfo_i915() {
        let text = "pos:\t0\nflags:\t02100002\ndrm-driver:\ti915\ndrm-client-id:\t42\n\
                    drm-pdev:\t0000:00:02.0\ndrm-engine-render:\t1000 ns\ndrm-engine-capacity-video:\t2\n\
                    drm-engine-video:\t0 ns\n";
        let (dev, driver, client, engines) = parse_fdinfo(text).unwrap();
        assert_eq!((dev.as_str(), driver.as_str(), client.as_str()), ("0000:00:02.0", "i915", "42"));
        assert_eq!(engines["render"], (1000, None, 1));
        assert_eq!(engines["video"], (0, None, 2));
    }
}
