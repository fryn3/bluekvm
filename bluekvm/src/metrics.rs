//! Video, CPU and GPU measurements for the overlay, diagnostic log and clipboard report.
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
    gpu: GpuSample,
}

/// Adapter and driver names belong only in the local overlay and log.
struct GpuSample {
    line: String,
    percent: Option<f64>,
}

impl GpuSample {
    fn measured(label: &str, percent: f64) -> Self {
        Self { line: format!("{label}: {percent:.0}%"), percent: Some(percent) }
    }

    fn unavailable(line: impl Into<String>) -> Self {
        Self { line: line.into(), percent: None }
    }
}

/// Only numeric measurements cross into the clipboard report.
#[derive(Clone, Copy)]
pub(crate) struct Performance {
    fps: [f64; 3],
    seconds: [Option<f64>; 4],
    cores: f64,
    cpus: usize,
    groups: [f64; ORDER.len()],
    gpu_percent: Option<f64>,
}

struct Output {
    lines: Vec<String>,
    performance: Performance,
}

pub struct Metrics {
    latest: Arc<Mutex<Option<Output>>>,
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
        let latest = Arc::new(Mutex::new(None));
        let stopping = Arc::new(AtomicBool::new(false));
        let (out, stop) = (latest.clone(), stopping.clone());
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
                            gpu: gpu.sample(),
                        });
                        if history.len() > WINDOW + 1 {
                            history.pop_front();
                        }
                        if history.len() > 1 {
                            let output = describe(&history[0], &history[history.len() - 1]);
                            *out.lock().unwrap() = Some(output);
                            on_update();
                        }
                    } else if !history.is_empty() {
                        history.clear(); // Restart sampling after a pause to avoid stale averages.
                        *out.lock().unwrap() = None;
                    }
                    // Wake the worker on shutdown to avoid waiting another second.
                    std::thread::park_timeout(Duration::from_secs(1));
                }
            })
            .expect("failed to start metrics thread");
        Metrics { latest, stopping, thread: Some(thread) }
    }

    pub fn lines(&self) -> Vec<String> {
        self.latest.lock().unwrap().as_ref().map(|o| o.lines.clone()).unwrap_or_default()
    }

    pub(crate) fn performance(&self) -> Option<Performance> {
        self.latest.lock().unwrap().as_ref().map(|o| o.performance)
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

fn describe(a: &Snapshot, b: &Snapshot) -> Output {
    let wall = b.wall - a.wall;
    let rate = |i: usize| (b.counters.frames[i] - a.counters.frames[i]) as f64 / wall;
    let mean = |i: usize| {
        let (n0, t0) = a.counters.steps[i];
        let (n1, t1) = b.counters.steps[i];
        (n1 > n0).then(|| (t1 - t0) / (n1 - n0) as f64)
    };
    let performance = Performance {
        fps: std::array::from_fn(rate),
        seconds: std::array::from_fn(mean),
        cores: (b.cpu - a.cpu) / wall,
        cpus: std::thread::available_parallelism().map_or(1, |n| n.get()),
        groups: ORDER.map(|g| b.threads.get(g).map_or(0.0, |t| (t - a.threads.get(g).unwrap_or(&0.0)).max(0.0) / wall)),
        gpu_percent: b.gpu.percent,
    };
    let mut lines = performance.lines();
    lines.push(b.gpu.line.clone());
    Output { lines, performance }
}

impl Performance {
    fn lines(&self) -> Vec<String> {
        let [capture, new, displayed] = self.fps;
        let [decode, prepare, draw, age] = self.seconds;
        let mut lines = vec![
            format!(
                "fps: {}",
                join(&[format!("capture {capture:.0}"), format!("new {new:.0}"), format!("displayed {displayed:.0}")])
            ),
            format!(
                "Per frame: {}",
                join(&[
                    format!("decode {}", ms(decode)),
                    format!("prepare {}", ms(prepare)),
                    format!("draw {}", ms(draw))
                ])
            ),
        ];
        if age.is_some() {
            lines.push(format!("Capture to display: {}", ms(age)));
        }
        lines.push(format!("CPU: {} of {} cores", decimal(self.cores, 2), self.cpus));
        let rest = self.cores - self.groups.iter().sum::<f64>();
        let shares: Vec<_> = ORDER
            .into_iter()
            .zip(self.groups)
            .chain([(OTHER, rest)])
            .filter(|(g, v)| ALWAYS.contains(g) || *v >= 0.005)
            .map(|(g, v)| format!("{g} {}", decimal(v, 2)))
            .collect();
        lines.push(join(&shares));
        lines
    }

    pub(crate) fn report_lines(&self) -> Vec<String> {
        let mut lines = self.lines();
        lines.push(match self.gpu_percent {
            Some(percent) => format!("GPU: {percent:.0}%"),
            None => "GPU: unavailable".into(),
        });
        lines
    }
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn report_keeps_measurements_but_excludes_local_gpu_and_thread_names() {
        use crate::audio::AudioState;
        use crate::capture::VideoState;
        use crate::link::LinkState;
        use crate::settings::Options;
        use crate::ui::{report, status::Facts};

        let a = Snapshot {
            wall: 1.0,
            counters: Counters::default(),
            cpu: 0.0,
            threads: HashMap::new(),
            gpu: GpuSample::unavailable("GPU: …"),
        };
        let mut b = Snapshot {
            wall: 3.0,
            counters: Counters { frames: [120, 90, 60], steps: [(90, 0.09), (60, 0.12), (60, 0.18), (60, 1.2)] },
            cpu: 0.5,
            threads: HashMap::from([("video", 0.2), ("private worker", 0.1)]),
            gpu: GpuSample::measured("GPU private adapter\nprivate driver", 41.8),
        };
        let output = describe(&a, &b);
        assert!(output.lines.last().unwrap().contains("private adapter\nprivate driver: 42%"));
        let facts = Facts {
            link: &LinkState::Connecting,
            video: &VideoState::Starting,
            audio: AudioState::Off,
            paused: false,
            control: false,
            release_name: "private key",
        };
        let mut opts = Options { metrics: false, verbose: true, ..Options::default() };
        let report = report::text(&facts, &opts, Some(output.performance));
        assert!(report.contains("fps: capture 60 · new 45 · displayed 30"));
        assert!(report.contains("decode 1.0 ms · prepare 2.0 ms · draw 3.0 ms"));
        assert!(report.contains("Capture to display: 20.0 ms"));
        assert!(report.contains("CPU: 0.25") && report.contains("video 0.10"));
        assert!(report.contains("GPU: 42%"));
        assert!(!report.contains("private"));

        // The worker may still have a sample just after monitoring was switched off.
        opts.verbose = false;
        let disabled = report::text(&facts, &opts, Some(output.performance));
        assert!(disabled.contains("disabled") && !disabled.contains("GPU:"));

        opts.metrics = true;
        b.gpu = GpuSample::unavailable("private error");
        let output = describe(&a, &b);
        assert_eq!(output.lines.last().unwrap(), "private error");
        let report = report::text(&facts, &opts, Some(output.performance));
        assert!(report.contains("GPU: unavailable") && !report.contains("private"));
    }
}
