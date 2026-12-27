//! Video, CPU and GPU measurements for the overlay and diagnostic log.
//!
//! Measure decode time across the video workers, preparation for GPU submission and presentation separately.
//!
//! Express CPU use in cores for the process and for named worker groups.

use std::collections::{HashMap, VecDeque};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

#[cfg(target_os = "linux")]
mod procfs;
#[cfg(windows)]
mod win32;
#[cfg(target_os = "linux")]
use procfs as os;
#[cfg(windows)]
use win32 as os;

pub use os::{monotonic, process_cpu};

/// Average over a rolling interval to smooth frame rate jitter.
const WINDOW: usize = 2;
/// Display thread groups in this order, including named idle groups.
const ORDER: [&str; 4] = ["video", "strips", "window", "Bluetooth"];
const ALWAYS: [&str; 2] = ["video", "window"];
const OTHER: &str = "other";
/// Keep numbers and units together when wrapping.
pub const NBSP: char = '\u{a0}';

/// Count operations and elapsed time with one writer and concurrent readers.
#[derive(Default)]
pub struct Timing {
    count: AtomicU64,
    nanos: AtomicU64,
}

impl Timing {
    pub fn add(&self, time: Duration) {
        self.nanos.fetch_add(time.as_nanos() as u64, Ordering::Relaxed);
        self.count.fetch_add(1, Ordering::Release);
    }

    pub fn add_seconds(&self, seconds: f64) {
        if seconds >= 0.0 {
            self.add(Duration::from_secs_f64(seconds));
        }
    }

    pub fn sums(&self) -> (u64, f64) {
        let count = self.count.load(Ordering::Acquire);
        (count, self.nanos.load(Ordering::Relaxed) as f64 / 1e9)
    }
}

/// Cumulative frame counts and processing times.
#[derive(Clone, Copy, Default)]
pub struct Counters {
    pub frames: [u64; 3],
    pub steps: [(u64, f64); 4],
}

struct Snapshot {
    wall: f64,
    counters: Counters,
    cpu: f64,
    threads: HashMap<&'static str, f64>,
    gpu: String,
}

pub struct Metrics {
    pub lines: Arc<Mutex<Vec<String>>>,
    stopping: Arc<AtomicBool>,
    thread: Option<std::thread::JoinHandle<()>>,
}

impl Metrics {
    /// Refresh overlay lines once a second while metrics are requested.
    pub fn start(
        counters: impl Fn() -> Counters + Send + 'static,
        wanted: impl Fn() -> bool + Send + 'static,
        on_update: impl Fn() + Send + 'static,
    ) -> Metrics {
        let lines = Arc::new(Mutex::new(Vec::new()));
        let stopping = Arc::new(AtomicBool::new(false));
        let (out, stop) = (lines.clone(), stopping.clone());
        os::remember_main_thread();
        let thread = std::thread::Builder::new()
            .name("metrics".into())
            .spawn(move || {
                let mut gpu = os::Gpu::default();
                let mut history: VecDeque<Snapshot> = VecDeque::new();
                while !stop.load(Ordering::Relaxed) {
                    if wanted() {
                        history.push_back(Snapshot {
                            wall: monotonic(),
                            counters: counters(),
                            cpu: process_cpu(),
                            threads: os::thread_times(),
                            gpu: gpu.line(),
                        });
                        if history.len() > WINDOW + 1 {
                            history.pop_front();
                        }
                        if history.len() > 1 {
                            let lines = describe(&history[0], &history[history.len() - 1]);
                            *out.lock().unwrap() = lines;
                            on_update();
                        }
                    } else if !history.is_empty() {
                        history.clear(); // Restart sampling after a pause to avoid stale averages.
                        out.lock().unwrap().clear();
                    }
                    // Wake the worker on shutdown to avoid waiting another second.
                    std::thread::park_timeout(Duration::from_secs(1));
                }
            })
            .expect("failed to start metrics thread");
        Metrics { lines, stopping, thread: Some(thread) }
    }

    pub fn lines(&self) -> Vec<String> {
        self.lines.lock().unwrap().clone()
    }
}

impl Drop for Metrics {
    fn drop(&mut self) {
        self.stopping.store(true, Ordering::Relaxed);
        if let Some(t) = self.thread.take() {
            t.thread().unpark();
            let _ = t.join();
        }
    }
}

fn describe(a: &Snapshot, b: &Snapshot) -> Vec<String> {
    let wall = b.wall - a.wall;
    let rate = |i: usize| (b.counters.frames[i] - a.counters.frames[i]) as f64 / wall;
    let mean = |i: usize| {
        let (n0, t0) = a.counters.steps[i];
        let (n1, t1) = b.counters.steps[i];
        (n1 > n0).then(|| (t1 - t0) / (n1 - n0) as f64)
    };
    let cores = (b.cpu - a.cpu) / wall;
    let groups: HashMap<&str, f64> =
        b.threads.iter().map(|(g, t)| (*g, (t - a.threads.get(g).unwrap_or(&0.0)).max(0.0) / wall)).collect();
    let mut shares: Vec<(&str, f64)> = ORDER
        .iter()
        .map(|g| (*g, *groups.get(g).unwrap_or(&0.0)))
        .filter(|(g, v)| ALWAYS.contains(g) || *v >= 0.005)
        .collect();
    let rest = cores - groups.values().sum::<f64>();
    if rest >= 0.005 {
        shares.push((OTHER, rest));
    }
    let mut lines = vec![
        format!(
            "fps: {}",
            join(&[
                format!("capture {:.0}", rate(0)),
                format!("new {:.0}", rate(1)),
                format!("displayed {:.0}", rate(2)),
            ])
        ),
        format!(
            "Per frame: {}",
            join(&[
                format!("decode {}", ms(mean(0))),
                format!("prepare {}", ms(mean(1))),
                format!("draw {}", ms(mean(2))),
            ])
        ),
    ];
    if let Some(age) = mean(3) {
        lines.push(format!("Capture to display: {}", ms(Some(age))));
    }
    let cpus = std::thread::available_parallelism().map_or(1, |n| n.get());
    lines.push(format!("CPU: {} of {cpus} cores", decimal(cores, 2)));
    lines.push(join(&shares.iter().map(|(g, v)| format!("{g} {}", decimal(*v, 2))).collect::<Vec<_>>()));
    lines.push(b.gpu.clone());
    lines
}

/// Wrap only between groups separated by middle dots.
fn join(items: &[String]) -> String {
    items.iter().map(|i| i.replace(' ', &NBSP.to_string())).collect::<Vec<_>>().join(&format!("{NBSP}· "))
}

fn ms(seconds: Option<f64>) -> String {
    match seconds {
        None => "—".into(),
        Some(s) => format!("{} ms", decimal(s * 1000.0, 1)),
    }
}

/// Format a fractional value with a decimal point.
pub fn decimal(value: f64, digits: usize) -> String {
    format!("{value:.digits$}")
}

/// Group worker names and account for the main window thread separately.
fn group(main: bool, name: &str) -> Option<&'static str> {
    if main {
        return Some("window");
    }
    if name.starts_with("video") {
        Some("video")
    } else if name.starts_with("strips") {
        Some("strips")
    } else if name.starts_with("bluez") || name.starts_with("hidp") || name.starts_with("ble") {
        Some("Bluetooth")
    } else {
        None
    }
}
