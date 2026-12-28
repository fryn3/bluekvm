//! Read MJPEG capture frames and decode changed strips.
//!
//! The video worker reads and decodes frames. The window consumes only the freshest available result.

use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use crate::jpeg::{Changes, Frame, StripDecoder, Update};
use crate::metrics::{Timing, monotonic};

#[cfg(windows)]
mod mf;
#[cfg(target_os = "linux")]
mod v4l2;
#[cfg(windows)]
use mf::Camera;
#[cfg(windows)]
pub use mf::DEFAULT_DEVICE;
#[cfg(target_os = "linux")]
use v4l2::Camera;
#[cfg(target_os = "linux")]
pub use v4l2::DEFAULT_DEVICE;

/// Capture device and stream status.
#[derive(Clone, Debug, Default, PartialEq)]
pub enum VideoState {
    /// Opening the card.
    #[default]
    Starting,
    /// Receiving frames.
    Running(Format),
    /// A sustained run of identical dark frames suggests the Mac display is asleep.
    ScreenOff,
    /// The open device stopped delivering frames.
    NoSignal,
    /// Capture device absent or unplugged.
    Unplugged,
    /// Another application owns the card.
    Busy,
    /// A stalled stream is being reopened.
    Stalled,
    /// The card negotiated a non-MJPEG format. Include the FourCC when available.
    NoMjpeg(String),
    /// Other device error with system detail.
    Failed(String),
}

/// Negotiated format.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Format {
    pub width: u32,
    pub height: u32,
    pub fps: f64,
}

/// Original JPEG bytes and optional capture start timestamp.
type Next<'a> = Option<(&'a [u8], Option<f64>)>;
/// Parallel decoding strips for 1080p frames.
const STRIPS: usize = 4;
/// Limit each wait for a frame so the worker can respond to shutdown.
const STEP: Duration = Duration::from_millis(250);
/// Report signal loss before reopening a persistently stalled stream.
const SILENCE: Duration = Duration::from_secs(1);
const STALLED: Duration = Duration::from_secs(10);
/// Minimum duration of identical dark frames for sleep detection.
const SCREEN_OFF: Duration = Duration::from_secs(2);
/// Limit the fraction of pixels above the dark luma threshold.
const DARK_LUMA: u8 = 48;
const DARK_SHARE: f64 = 0.005;
/// Bound shutdown time even if Media Foundation is blocked.
const STOP_WAIT: Duration = Duration::from_secs(2);

/// Latest decoded frame awaiting pickup.
#[derive(Default)]
struct Latest {
    seq: u64,
    frame: Option<Frame>,
    /// Capture start on the monotonic clock, when available.
    stamp: Option<f64>,
}

#[derive(Default)]
pub struct Shared {
    latest: Mutex<Latest>,
    /// Recycle buffers from frames already uploaded to the GPU.
    recycle: Mutex<Option<Frame>>,
    state: Mutex<VideoState>,
    /// All received frames, including duplicates.
    pub received: AtomicU64,
    /// Newly decoded frames.
    pub fresh: AtomicU64,
    pub decode: Timing,
    /// Keep reading frames while background decoding is paused.
    pub paused: AtomicBool,
    /// Maximum decode rate. Skip intermediate frames before decoding.
    pub rate: AtomicU32,
    /// Request a complete frame to initialize the GPU image.
    want_full: AtomicBool,
    stopping: AtomicBool,
    reopen: Mutex<Option<((u32, u32), u32)>>,
    /// Directory for the next diagnostic snapshot.
    snapshot: Mutex<Option<PathBuf>>,
    /// Keep original JPEG bytes for screenshots.
    last: Mutex<Vec<u8>>,
    /// Most recently reported device name.
    card: Mutex<String>,
}

pub struct Grabber {
    pub shared: Arc<Shared>,
    thread: Option<JoinHandle<()>>,
}

impl Grabber {
    /// Wake the viewer whenever the worker publishes a frame.
    pub fn start(device: String, size: (u32, u32), fps: u32, wake: impl Fn() + Send + 'static) -> Grabber {
        let shared = Arc::new(Shared::default());
        let s = shared.clone();
        let thread = std::thread::Builder::new()
            .name("video".into())
            .spawn(move || run(&s, &device, size, fps, &wake))
            .expect("failed to start video thread");
        Grabber { shared, thread: Some(thread) }
    }

    /// Take a new frame with its sequence number and timestamp.
    pub fn take(&self) -> Option<(u64, Frame, Option<f64>)> {
        let mut latest = self.shared.latest.lock().unwrap();
        let frame = latest.frame.take()?;
        Some((latest.seq, frame, latest.stamp))
    }

    /// Request a full refresh before accepting incremental updates.
    pub fn want_full(&self) {
        self.shared.want_full.store(true, Ordering::Relaxed);
    }

    /// Return uploaded frame buffers for reuse.
    pub fn give_back(&self, frame: Frame) {
        *self.shared.recycle.lock().unwrap() = Some(frame);
    }

    /// Current capture state.
    pub fn state(&self) -> VideoState {
        self.shared.state.lock().unwrap().clone()
    }

    pub fn reconfigure(&self, size: (u32, u32), fps: u32) {
        *self.shared.reopen.lock().unwrap() = Some((size, fps));
    }

    pub fn snapshot(&self, folder: PathBuf) {
        *self.shared.snapshot.lock().unwrap() = Some(folder);
    }

    /// Return the original JPEG associated with the displayed video.
    pub fn jpeg(&self) -> Option<Vec<u8>> {
        let last = self.shared.last.lock().unwrap();
        (!last.is_empty()).then(|| last.clone())
    }

    /// Last opened device name, if reported by the driver.
    pub fn card(&self) -> Option<String> {
        let card = self.shared.card.lock().unwrap();
        (!card.is_empty()).then(|| card.clone())
    }

    /// Stop capture and wait only up to the shutdown budget.
    pub fn stop(&mut self) {
        self.shared.stopping.store(true, Ordering::Relaxed);
        let deadline = Instant::now() + STOP_WAIT;
        if let Some(t) = self.thread.take() {
            while !t.is_finished() && Instant::now() < deadline {
                std::thread::sleep(Duration::from_millis(10));
            }
            if t.is_finished() {
                let _ = t.join();
            } // The process will reclaim a worker blocked in the driver.
        }
    }
}

/// Remove the duplicate model suffix reported by uvcvideo.
pub fn card_name(raw: &str) -> String {
    let raw = raw.trim();
    match raw.split_once(": ") {
        Some((name, again)) if !again.is_empty() && name.starts_with(again) => name.to_string(),
        _ => raw.to_string(),
    }
}

impl Drop for Grabber {
    fn drop(&mut self) {
        self.stop();
    }
}

fn set(shared: &Shared, state: VideoState) {
    let mut s = shared.state.lock().unwrap();
    if *s != state {
        if matches!(state, VideoState::ScreenOff) || matches!(*s, VideoState::ScreenOff) {
            log::info!("video: {state}");
        }
        *s = state;
    }
}

/// Check for a nearly black image while accounting for the card's own no-signal pattern.
fn dark(frame: &Frame) -> bool {
    let (mut samples, mut bright) = (0usize, 0usize);
    for strip in &frame.strips {
        let rows = (strip.bottom - strip.top) as usize;
        let width = strip.y.len() / rows.max(1);
        for line in strip.y.chunks_exact(width.max(1)).step_by(8) {
            for &y in line.iter().step_by(8) {
                samples += 1;
                bright += (y > DARK_LUMA) as usize;
            }
        }
    }
    samples > 0 && (bright as f64) <= samples as f64 * DARK_SHARE
}

/// Decide if this frame is due under the requested decode rate.
fn thin(next: &mut Instant, now: Instant, rate: u32) -> bool {
    const EARLY: Duration = Duration::from_millis(5);
    if rate == 0 {
        return true;
    }
    if now + EARLY < *next {
        return false;
    }
    let step = Duration::from_secs(1) / rate;
    *next = if now - *next > step { now + step } else { *next + step };
    true
}

/// Return false when shutdown interrupts the wait.
fn pause(shared: &Shared, time: Duration) -> bool {
    let step = Duration::from_millis(50);
    let mut left = time;
    while !left.is_zero() {
        if shared.stopping.load(Ordering::Relaxed) {
            return false;
        }
        std::thread::sleep(step.min(left));
        left = left.saturating_sub(step);
    }
    !shared.stopping.load(Ordering::Relaxed)
}

fn run(shared: &Shared, device: &str, mut size: (u32, u32), mut fps: u32, wake: &dyn Fn()) {
    let mut decoder = StripDecoder::new(STRIPS);
    let mut reported = None; // Last reported open failure.
    while !shared.stopping.load(Ordering::Relaxed) {
        if let Some((s, f)) = shared.reopen.lock().unwrap().take() {
            (size, fps) = (s, f);
        }
        set(shared, VideoState::Starting);
        let result = read(shared, device, size, fps, &mut decoder, wake);
        shared.last.lock().unwrap().clear(); // No current image while the device is closed.
        match result {
            Ok(()) => {}
            Err(why) => {
                if reported.as_ref() != Some(&why) {
                    log::info!("video: {why}");
                    reported = Some(why.clone());
                }
                set(shared, why);
                if !pause(shared, Duration::from_secs(1)) {
                    return;
                }
            }
        }
    }
}

/// Read the stream until interrupted or reconfiguration is requested.
fn read(
    shared: &Shared,
    device: &str,
    size: (u32, u32),
    fps: u32,
    decoder: &mut StripDecoder,
    wake: &dyn Fn(),
) -> Result<(), VideoState> {
    let mut camera = Camera::open(device, size, fps)?;
    *shared.card.lock().unwrap() = camera.name().to_string();
    let (width, height, rate) = camera.format();
    log::info!("video: {width}x{height} @ {rate:.0} fps, MJPG, {}", Camera::BACKEND);
    let format = Format { width, height, fps: rate };

    let mut last_frame = Instant::now();
    // Track changed MCU rows for partial decoding.
    let mut changes = Changes::new();
    // Distinguish startup from a stalled live stream.
    let mut flowing = false;
    // Track the last byte-level change and the most recent luma test.
    let (mut changed, mut last_dark) = (Instant::now(), false);
    // Deadline for the next rate-limited frame.
    let mut next = Instant::now();
    while !shared.stopping.load(Ordering::Relaxed) {
        if shared.reopen.lock().unwrap().is_some() {
            return Ok(());
        }
        let Some((jpeg, stamp)) = camera.next(STEP)? else {
            let waited = last_frame.elapsed();
            if waited >= STALLED {
                return Err(VideoState::Stalled);
            }
            if flowing && waited >= SILENCE {
                set(shared, VideoState::NoSignal);
            }
            continue;
        };
        last_frame = Instant::now();
        flowing = true;
        shared.received.fetch_add(1, Ordering::Relaxed);
        if shared.paused.load(Ordering::Relaxed) {
            changes.reset();
            continue;
        }
        // Compare even skipped frames to preserve the Mac's dithering phase.
        changes.push(jpeg);
        if !changes.same() {
            changed = Instant::now();
        }
        // Carry changed rows forward when rate limiting drops a frame.
        if !thin(&mut next, last_frame, shared.rate.load(Ordering::Relaxed)) {
            continue;
        }
        if shared.want_full.swap(false, Ordering::Relaxed) {
            changes.want_full();
        }
        let update = changes.take();
        if update == Update::Nothing {
            let off = changes.same() && last_dark && changed.elapsed() >= SCREEN_OFF;
            set(shared, if off { VideoState::ScreenOff } else { VideoState::Running(format) });
            continue;
        }
        // Ignore timestamps from incompatible device clocks.
        let stamp = stamp.filter(|s| {
            let age = monotonic() - s;
            age > 0.0 && age < 1.0
        });
        let started = Instant::now();
        let reuse = shared.recycle.lock().unwrap().take();
        let decoded = match (&update, changes.layout()) {
            (Update::Rows(rows), Some(layout)) => decoder.decode_rows(jpeg, layout, rows, reuse),
            _ => decoder.decode(jpeg, reuse),
        };
        let frame = match decoded {
            Ok(frame) => frame,
            Err(e) => {
                log::debug!("frame decode failed: {e}");
                changes.want_full(); // Invalidate any row updates lost with this frame.
                continue;
            }
        };
        shared.decode.add(started.elapsed());
        last_dark = frame.full && dark(&frame);
        set(shared, VideoState::Running(format));
        {
            let mut last = shared.last.lock().unwrap();
            last.clear();
            last.extend_from_slice(jpeg);
        }
        if let Some(folder) = shared.snapshot.lock().unwrap().take() {
            save_snapshot(folder, jpeg.to_vec());
        }
        {
            let mut latest = shared.latest.lock().unwrap();
            latest.seq += 1;
            latest.stamp = stamp;
            if let Some(old) = latest.frame.replace(frame) {
                // Merge pending strips from an unconsumed frame so the GPU receives all outstanding changes.
                let new = latest.frame.as_mut().expect("frame was just stored");
                if !new.full && (old.width, old.height, old.chroma) == (new.width, new.height, new.chroma) {
                    let mut strips = old.strips;
                    strips.append(&mut new.strips);
                    new.strips = strips;
                    new.full = old.full;
                } else {
                    *shared.recycle.lock().unwrap() = Some(old);
                }
            }
        }
        shared.fresh.fetch_add(1, Ordering::Relaxed);
        wake();
    }
    Ok(())
}

/// Retain approximately five minutes of diagnostic screenshots.
pub(crate) const SNAPSHOTS_KEPT: usize = 150;

/// Write a timestamped JPEG and prune older diagnostic images.
fn save_snapshot(folder: PathBuf, jpeg: Vec<u8>) {
    let _ = std::thread::Builder::new().name("snapshot".into()).spawn(move || {
        let result = (|| -> std::io::Result<()> {
            std::fs::create_dir_all(&folder)?;
            let ((h, m, s, _), date) = crate::logger::local_time();
            let name = format!("{}-{h:02}{m:02}{s:02}", date.replace('-', ""));
            let part = folder.join(format!("{name}.part")); // Publish complete files atomically.
            std::fs::write(&part, &jpeg)?;
            std::fs::rename(&part, folder.join(format!("{name}.jpg")))?;
            let mut old: Vec<_> = std::fs::read_dir(&folder)?
                .flatten()
                .map(|e| e.path())
                .filter(|p| p.extension().is_some_and(|e| e == "jpg"))
                .collect();
            old.sort();
            for p in old.iter().take(old.len().saturating_sub(SNAPSHOTS_KEPT)) {
                std::fs::remove_file(p)?;
            }
            Ok(())
        })();
        if let Err(e) = result {
            log::debug!("failed to save Mac screenshot: {e}");
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Count frames selected from a simulated capture stream.
    fn taken(next: &mut Instant, from: Instant, fps: f64, seconds: f64, rate: u32) -> usize {
        let frames = (fps * seconds) as usize;
        (0..frames).filter(|n| thin(next, from + Duration::from_secs_f64(*n as f64 / fps), rate)).count()
    }

    #[test]
    fn card_names() {
        assert_eq!(card_name("UGREEN 25854: UGREEN 25854"), "UGREEN 25854");
        assert_eq!(card_name("Integrated Camera: Integrated C"), "Integrated Camera");
        assert_eq!(card_name("USB Video: HDMI"), "USB Video: HDMI");
        assert_eq!(card_name(" UGREEN 25854 "), "UGREEN 25854");
    }

    #[test]
    fn thin_takes_rate_frames() {
        let start = Instant::now();
        let mut next = start;
        assert_eq!(taken(&mut next, start, 60.0, 3.0, 0), 180, "0 selects all frames");
        let mut next = start;
        assert_eq!(taken(&mut next, start, 60.0, 3.0, 10), 30, "60 fps should yield exactly 10 frames");
        let mut next = start;
        assert_eq!(taken(&mut next, start, 50.0, 2.0, 10), 20);
        // A 2 ms timing variation must preserve the intended average rate.
        let mut next = start;
        let jitter = |n: usize| if n % 3 == 1 { -0.002 } else { 0.002 };
        let at = |n: usize| start + Duration::from_secs_f64(1.0 + n as f64 / 60.0 + jitter(n));
        assert_eq!((0..180).filter(|n| thin(&mut next, at(*n), 30)).count(), 90);
        // Resume normally after a one-second gap without a burst of catch-up frames.
        let later = start + Duration::from_secs(4);
        assert!(thin(&mut next, later, 10));
        assert!(!thin(&mut next, later + Duration::from_millis(17), 10));
        assert!(!thin(&mut next, later + Duration::from_millis(83), 10));
        assert!(thin(&mut next, later + Duration::from_millis(100), 10));
    }
}
