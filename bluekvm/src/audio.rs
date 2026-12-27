//! Play capture card audio through the laptop speakers using ALSA on Linux or WASAPI on Windows.

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc;
use std::thread::JoinHandle;
use std::time::Duration;

#[cfg(target_os = "linux")]
mod alsa;
#[cfg(windows)]
mod wasapi;

#[cfg(target_os = "linux")]
use self::alsa as backend;
#[cfg(windows)]
use self::wasapi as backend;

/// Substring used to find the capture audio device.
pub const DEFAULT_SOURCE: &str = "UGREEN 25854";

/// Playback queue thresholds in seconds. Add silence below the low mark and bound excess latency.
const TARGET: f64 = 0.03;
const LOW: f64 = 0.01;
const QUEUED: f64 = 0.06;
/// Idle time before releasing the speakers.
const HOLD: Duration = Duration::from_secs(5);
/// Retry interval after an interrupted audio stream.
const RETRY: Duration = Duration::from_secs(2);

/// Current audio state.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AudioState {
    Off,
    On,
    /// Startup failed. The log contains the reason.
    Failed,
}

pub struct Audio {
    source: String,
    running: Option<Loopback>,
    failed: bool,
}

impl Audio {
    pub fn new(source: String) -> Audio {
        Audio { source, running: None, failed: false }
    }

    pub fn set(&mut self, on: bool) {
        if on && self.running.is_none() {
            self.running = Loopback::start(&self.source).map_err(|e| log::warn!("audio disabled: {e}")).ok();
        } else if !on {
            self.running = None;
        }
        self.failed = on && self.running.is_none();
    }

    pub fn state(&self) -> AudioState {
        match (self.running.is_some(), self.failed) {
            (true, _) => AudioState::On,
            (false, true) => AudioState::Failed,
            (false, false) => AudioState::Off,
        }
    }
}

/// The audio worker forwards samples until a stop request.
struct Loopback {
    stop: Arc<AtomicBool>,
    thread: Option<JoinHandle<()>>,
}

impl Loopback {
    /// Route the matching capture device to the default speakers.
    fn start(source: &str) -> Result<Loopback, String> {
        let (ready, started) = mpsc::channel();
        let stop = Arc::new(AtomicBool::new(false));
        let (s, source) = (stop.clone(), source.to_owned());
        let thread = std::thread::Builder::new()
            .name("audio".into())
            .spawn(move || backend::run(&source, &s, ready))
            .map_err(|e| e.to_string())?;
        match started.recv_timeout(Duration::from_secs(5)) {
            Ok(Ok(card)) => {
                log::info!("audio: {card} → speakers while the Mac is playing");
                Ok(Loopback { stop, thread: Some(thread) })
            }
            Ok(Err(e)) => Err(e),
            Err(_) => {
                stop.store(true, Ordering::Release); // The worker exits independently.
                Err("device did not open within 5 s".into())
            }
        }
    }
}

impl Drop for Loopback {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Release);
        if let Some(t) = self.thread.take() {
            let _ = t.join();
        }
    }
}
