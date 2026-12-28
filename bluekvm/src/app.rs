//! Mac video and keyboard and mouse control in the desktop window.
//!
//! View keeps input local. A video click or a tap of the switch key enters Control. A second tap or loss of
//! focus returns input to the laptop. Holding the key shows shortcuts. Chords are handled locally.
//!
//! The borderless window layers the header, menu, banners and dialogs over the video. Local controls keep their
//! mouse events in both modes. All UI commands pass through `apply`. The main loop schedules typing reports and
//! watches the video, link and session state. A worker handles screenshots. The compact preview reuses this
//! window.

use crate::i18n::{message, tr};
use std::collections::VecDeque;
use std::process::Stdio;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use egui::Color32;
use sdl3::event::{Event, WindowEvent};
use sdl3::keyboard::{Keycode, Mod, Scancode};
use sdl3::mouse::MouseButton;
use sdl3::video::{HitTestResult, WindowPos};

use crate::audio::Audio;
use crate::capture::{Grabber, VideoState};
use crate::gui::Gui;
use crate::hid::{self, KeyboardState, MacKey, Report};
use crate::link::{Link, LinkState, PairAnswer, PairLine};
use crate::lock;
use crate::metrics::{Counters, Metrics, Timing};
use crate::render::{Renderer, View};
use crate::settings::{self, Options};
use crate::snapshot::{self, Snapshots};
use crate::typer::{Pause, Plan, Speed};
use crate::ui::setup::{self, Step};
use crate::ui::toast::Toasts;
use crate::ui::typetext::{self, End, Progress};
use crate::ui::{self, Command, Dialog, banner, header, menu, mini, overlay, shortcuts, status, theme, widgets};

const MIN_WINDOW: (u32, u32) = (640, 360);
/// Resize strips and longer corner targets, in egui points.
const EDGE_GRIP: f32 = 6.0;
const CORNER_GRIP: f32 = 16.0;
/// Full-screen header animation and hide delay.
const REVEAL_ZONE: f32 = 10.0;
const SLIDE: f32 = 0.18;
const HIDE_DELAY: Duration = Duration::from_millis(350);
/// Highlight duration on entering Control.
const GLOW: f32 = 1.4;
/// Fade the screenshot flash to transparent.
const FLASH: f32 = 0.38;
/// Default wake key and deadline for reconnecting before the key expires.
const WAKE_KEY: (u8, &str) = (0xE1, "Shift");
const WAKE_WAIT: Duration = Duration::from_secs(20);
/// Limit pointer motion to 125 reports per second.
const MOUSE_INTERVAL: Duration = Duration::from_millis(8);
/// Poll state ten times per second even while idle.
const IDLE_WAIT: Duration = Duration::from_millis(100);
/// Dim frozen video to 40% brightness.
const DIMMED: f32 = 0.4;
/// Coalesce UI-only redraws. Live video drives its own refreshes.
const REDRAW_STEP: Duration = Duration::from_millis(20);
/// Move by 1/400 of the screen width and stay clear of hot corners.
const NUDGE: u16 = hid::ABS_MAX / 400;
const EDGE: u16 = hid::ABS_MAX / 100;
/// A large size jump usually means the compositor snapped or maximized the window.
const DRAG_STEP: i32 = 120;
/// A pause in GNOME resize events starts a new drag.
const DRAG_PAUSE: Duration = Duration::from_millis(300);
/// Log capture and rendering throughput at this interval.
const FRAME_STATS_INTERVAL: Duration = Duration::from_secs(10);
const SWAP_ALT_CMD: [(u8, u8); 4] = [(0xE2, 0xE3), (0xE3, 0xE2), (0xE6, 0xE7), (0xE7, 0xE6)];
/// Timing for modifier presses, key down, key up and modifier releases.
const CHORD_STEPS: [Duration; 4] =
    [Duration::ZERO, Duration::from_millis(100), Duration::from_millis(200), Duration::from_millis(260)];
/// Throttle text progress updates so redraws do not delay the next report.
const PROGRESS_STEP: Duration = Duration::from_millis(100);
/// Duration of the copy confirmation.
const COPIED: Duration = Duration::from_secs(2);
/// Inset for automatic mini window placement and duration of the first-use hint.
const MINI_MARGIN: f32 = 24.0;
const MINI_HINT: Duration = Duration::from_secs(8);
const MINI_HINT_KEY: &str = "mini_hint_shown";
/// Poll the Linux configuration for pairing completed from the terminal.
const HOST_CHECK: Duration = Duration::from_secs(1);
/// Coalesce a laptop lock and a suspend that occur together.
const LOCK_AGAIN: Duration = Duration::from_secs(5);
/// Short taps switch input. Longer presses display the command list.
const HOLD: Duration = Duration::from_millis(400);

/// Center the largest rectangle with the content aspect ratio inside the available area.
fn fit(content: (u32, u32), area: (u32, u32)) -> View {
    let scale = (area.0 as f64 / content.0 as f64).min(area.1 as f64 / content.1 as f64);
    let w = ((content.0 as f64 * scale).round() as u32).max(1);
    let h = ((content.1 as f64 * scale).round() as u32).max(1);
    View { x: area.0.saturating_sub(w) / 2, y: area.1.saturating_sub(h) / 2, w, h }
}

/// Preserve the video aspect ratio as an edge or corner moves. The dragged edge determines which dimension
/// takes priority.
pub(crate) fn keep_aspect(
    mode: Drag,
    size: (i32, i32),
    content: (u32, u32),
    largest: (u32, u32),
    extra: (i32, i32),
) -> (i32, i32) {
    let (cw, ch) = (content.0 as f64, content.1 as f64);
    let (width, height) = ((size.0 - extra.0) as f64, (size.1 - extra.1) as f64);
    let scale = match mode {
        Drag::Width => width / cw,
        Drag::Height => height / ch,
        Drag::Corner | Drag::None => (width * cw + height * ch) / (cw * cw + ch * ch),
    };
    let scale = scale
        .min((largest.0 as f64 - extra.0 as f64) / cw)
        .min((largest.1 as f64 - extra.1 as f64) / ch)
        .max(MIN_WINDOW.0 as f64 / cw)
        .max(MIN_WINDOW.1 as f64 / ch);
    ((cw * scale).round() as i32 + extra.0, (ch * scale).round() as i32 + extra.1)
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub(crate) enum Drag {
    None,
    Width,
    Height,
    Corner,
}

/// Preserve the video aspect ratio during interactive Wayland resizing.
///
/// GNOME can accept a different size during a drag even though Wayland has no fixed aspect ratio request.
struct AspectLock {
    asked: (i32, i32),
    shown: (i32, i32),
    mode: Drag,
    last: Instant,
    largest: (u32, u32),
}

impl AspectLock {
    fn new(size: (i32, i32), largest: (u32, u32)) -> AspectLock {
        AspectLock { asked: size, shown: size, mode: Drag::None, last: Instant::now(), largest }
    }

    fn reset(&mut self, size: (i32, i32)) {
        (self.asked, self.shown, self.mode) = (size, size, Drag::None);
    }

    fn resize(&mut self, size: (i32, i32), content: (u32, u32), extra: (i32, i32)) -> (i32, i32) {
        let (asked, shown) = (self.asked, self.shown);
        let near = |(w, h): (i32, i32)| (size.0 - w).abs() <= DRAG_STEP && (size.1 - h).abs() <= DRAG_STEP;
        if !near(asked) && !near(shown) {
            self.reset(size); // GNOME determines the size of a tiled or maximized window.
            return size;
        }
        if self.last.elapsed() > DRAG_PAUSE {
            self.mode = Drag::None;
        }
        (self.asked, self.last) = (size, Instant::now());
        let w_moved = size.0 != asked.0 && size.0 != shown.0;
        let h_moved = size.1 != asked.1 && size.1 != shown.1;
        if self.mode == Drag::None && (w_moved || h_moved) {
            self.mode = match (w_moved, h_moved) {
                (true, true) => Drag::Corner,
                (true, false) => Drag::Width,
                _ => Drag::Height,
            };
        }
        self.shown = keep_aspect(self.mode, size, content, self.largest, extra);
        self.shown
    }
}

/// SDL hit testing for the draggable header and resize handles.
#[derive(Clone, Debug, Default)]
struct Grips {
    size: (f32, f32),
    /// Disable dragging in full screen or when a menu or dialog covers the header.
    header: Option<egui::Rect>,
    /// Reserve interactive header controls for egui.
    controls: Vec<egui::Rect>,
    /// Only resize a normal window in View. The Mac needs its screen edges for the Dock and hot corners.
    edges: bool,
    /// Edge thickness and corner reach.
    edge: f32,
    corner: f32,
}

impl Grips {
    fn at(&self, x: f32, y: f32) -> HitTestResult {
        let (w, h) = self.size;
        if self.edges && (0.0..w).contains(&x) && (0.0..h).contains(&y) {
            // Negative for left or top, positive for right or bottom.
            let side = |pos: f32, len: f32, grip: f32| (pos >= len - grip) as i32 - (pos < grip) as i32;
            let (sx, sy) = (side(x, w, self.edge), side(y, h, self.edge));
            // Extend corner hits along both edges.
            let dx = if sx != 0 || sy == 0 { sx } else { side(x, w, self.corner) };
            let dy = if sy != 0 || sx == 0 { sy } else { side(y, h, self.corner) };
            match (dx, dy) {
                (-1, -1) => return HitTestResult::ResizeTopLeft,
                (0, -1) => return HitTestResult::ResizeTop,
                (1, -1) => return HitTestResult::ResizeTopRight,
                (1, 0) => return HitTestResult::ResizeRight,
                (1, 1) => return HitTestResult::ResizeBottomRight,
                (0, 1) => return HitTestResult::ResizeBottom,
                (-1, 1) => return HitTestResult::ResizeBottomLeft,
                (-1, 0) => return HitTestResult::ResizeLeft,
                _ => {}
            }
        }
        let p = egui::pos2(x, y);
        match &self.header {
            Some(header) if header.contains(p) && !self.controls.iter().any(|c| c.contains(p)) => {
                HitTestResult::Draggable
            }
            _ => HitTestResult::Normal,
        }
    }
}

/// Convert mini window width from points to window units and preserve the aspect ratio.
fn mini_size(content: (u32, u32), scale: f32) -> (u32, u32) {
    let w = (mini::WIDTH * scale).round();
    let h = (w * content.1 as f32 / content.0.max(1) as f32).round();
    (w as u32, h as u32)
}

/// Place the mini window near the lower right of the work area.
fn mini_corner(bounds: sdl3::rect::Rect, size: (u32, u32), margin: i32) -> (i32, i32) {
    (bounds.right() - size.0 as i32 - margin, bounds.bottom() - size.1 as i32 - margin)
}

/// Restore this state when leaving the mini window.
#[derive(Clone, Copy, Debug)]
struct Before {
    /// Preserve normal bounds even while maximized.
    size: (u32, u32),
    position: (i32, i32),
    maximized: bool,
    fullscreen: bool,
}

/// Edge glow intensity after entering Control.
fn glow_strength(t: f32) -> f32 {
    let peak = 0.15 * GLOW;
    if t < peak { t / peak } else { (1.0 - (t - peak) / (GLOW - peak)).max(0.0) }
}

/// Screenshot flash opacity starts at 80% and decays.
fn flash_strength(t: f32) -> f32 {
    let left = (1.0 - t / FLASH).max(0.0);
    0.8 * left * left
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum CopyKind {
    PairCommand,
    Report,
}

/// Only the latest copy attempt can confirm a button.
#[derive(Default)]
struct CopyConfirmation {
    last: Option<(CopyKind, Instant)>,
}

impl CopyConfirmation {
    fn record<E>(&mut self, kind: CopyKind, result: &Option<Result<(), E>>, now: Instant) {
        self.last = matches!(result, Some(Ok(()))).then_some((kind, now));
    }

    fn current(&self, now: Instant) -> Option<CopyKind> {
        let (kind, at) = self.last?;
        (now.duration_since(at) < COPIED).then_some(kind)
    }
}

/// Typing plan, reports already sent and next deadline.
struct Typist {
    plan: Plan,
    sent: usize,
    next_at: Instant,
    speed: Speed,
    /// Last progress refresh.
    shown_at: Instant,
    /// Whether the summary should include a final Return.
    enter: bool,
    /// Reason for stopping. Only cleanup reports remain.
    stopped: Option<End>,
}

/// Read the elevated Linux pairing helper's status over a pipe.
struct Pairing {
    shared: Arc<Mutex<PairShared>>,
    stdin: Option<std::process::ChildStdin>,
    /// A passkey attempt has already been requested.
    with_code: bool,
    /// Treat a user cancellation as a normal exit.
    canceled: bool,
}

/// Status records from the Linux pairing helper.
struct PairShared {
    state: crate::link::Pairing,
    /// Start of discoverability.
    since: Option<Instant>,
    /// Final address or failure reason.
    outcome: Option<Result<String, String>>,
    /// Exit status of pkexec.
    exit: Option<i32>,
}

/// Even status messages and malformed helper output can contain a PIN.
fn pairing_event(line: Option<&PairLine>) -> &'static str {
    match line {
        Some(PairLine::Status(_)) => "status",
        Some(PairLine::Waiting(_)) => "waiting",
        Some(PairLine::Passkey) => "passkey requested",
        Some(PairLine::Confirm(_)) => "confirmation requested",
        Some(PairLine::Canceled) => "canceled",
        Some(PairLine::Done(_)) => "done",
        Some(PairLine::Fail(_)) => "failed",
        None => "unrecognized response",
    }
}

/// Keep the entered passkey out of verbose command traces.
fn command_for_log(command: Command) -> impl std::fmt::Display {
    std::fmt::from_fn(move |f| match command {
        Command::Passkey(_) => f.write_str("Passkey"),
        _ => write!(f, "{command:?}"),
    })
}

impl PairShared {
    /// Parse one status line.
    fn take(&mut self, line: PairLine) {
        use crate::link::Pairing as P;
        match line {
            PairLine::Status(text) => self.state = P::Step(text),
            PairLine::Waiting(_) | PairLine::Canceled => {
                self.state = P::Waiting;
                self.since.get_or_insert_with(Instant::now);
            }
            PairLine::Passkey => self.state = P::Passkey,
            PairLine::Confirm(code) => self.state = P::Confirm(code),
            PairLine::Done(host) => self.outcome = Some(Ok(host)),
            PairLine::Fail(why) => self.outcome = Some(Err(why)),
        }
    }
}

/// A tap switches control, a hold displays the shortcut list and a chord triggers a local command.
#[derive(Debug, Default)]
struct HostKey {
    /// SDL press time or None while released.
    down: Option<Duration>,
    /// A chord, click or typing cancellation consumes the tap.
    used: bool,
    /// Shortcut overlay visibility.
    hint: bool,
    /// Suppress repeats and releases of chord keys too.
    with: Vec<Scancode>,
}

impl HostKey {
    /// Ignore a repeated press while the key is down.
    fn press(&mut self, at: Duration) -> bool {
        if self.down.is_some() {
            return false;
        }
        (self.down, self.used, self.hint) = (Some(at), false, false);
        true
    }

    /// Only a short, unused press counts as a tap.
    fn release(&mut self, at: Duration) -> bool {
        let Some(down) = self.down.take() else { return false };
        self.hint = false;
        !self.used && at.saturating_sub(down) < HOLD
    }

    /// Consume another key pressed with the switch key.
    fn chord(&mut self, scancode: Scancode) -> bool {
        if self.down.is_none() {
            // Recover a missing key release.
            self.with.retain(|s| *s != scancode);
            return false;
        }
        self.used = true;
        if !self.with.contains(&scancode) {
            self.with.push(scancode);
        }
        true
    }

    /// Suppress chord repeats and forget the key on release.
    fn swallows(&mut self, scancode: Scancode, down: bool) -> bool {
        let Some(n) = self.with.iter().position(|s| *s == scancode) else { return false };
        if !down {
            self.with.remove(n);
        }
        true
    }

    /// Reveal the hint once after an uninterrupted hold.
    fn hold(&mut self, now: Duration) -> bool {
        if self.hint_at().is_some_and(|at| now >= at) {
            self.hint = true;
            return true;
        }
        false
    }

    /// Next deadline for the event loop.
    fn hint_at(&self) -> Option<Duration> {
        self.down.filter(|_| !self.used && !self.hint).map(|down| down + HOLD)
    }
}

/// Time since SDL initialization.
fn sdl_now() -> Duration {
    Duration::from_nanos(unsafe { sdl3::sys::timer::SDL_GetTicksNS() })
}

/// Use the current time for events without a timestamp.
fn event_time(timestamp: u64) -> Duration {
    if timestamp == 0 { sdl_now() } else { Duration::from_nanos(timestamp) }
}

/// Map consecutive A–Z scancodes to their physical letters independently of the active layout.
fn letter(scancode: Option<Scancode>) -> Option<char> {
    let (code, a) = (scancode? as i32, Scancode::A as i32);
    (a..=Scancode::Z as i32).contains(&code).then(|| char::from(b'A' + (code - a) as u8))
}

/// Distinguish ISO from ANSI by the key beside Left Shift.
fn keyboard_type_beside_shift(scancode: Option<Scancode>) -> Option<&'static str> {
    match scancode? {
        Scancode::NonUsBackslash => Some("iso"),
        Scancode::Z => Some("ansi"),
        _ => None,
    }
}

/// Collect preparation and render times, frame age and display counts.
#[derive(Default)]
struct Steps {
    prepared: Timing,
    drawn: Timing,
    aged: Timing,
    shown: AtomicU64,
}

// Field order controls destruction. Release graphics resources and cursors before the SDL window.
pub struct App {
    renderer: Renderer,
    /// Local arrow or text cursor.
    cursor: Option<(egui::CursorIcon, sdl3::mouse::Cursor)>,
    /// Watch laptop lock and suspend events while linked locking is enabled.
    lock: Option<lock::Watcher>,
    window: sdl3::video::Window,
    pump: sdl3::EventPump,
    video: sdl3::VideoSubsystem,
    _sdl: sdl3::Sdl,
    wake_event: u32,
    gui: Gui,
    /// Current modal dialog.
    dialog: Option<Dialog>,
    opts: Options,
    link: Box<dyn Link>,
    grabber: Grabber,
    audio: Audio,
    steps: Arc<Steps>,
    metrics_wanted: Arc<AtomicBool>,
    metrics: Option<Metrics>,
    node: String,
    bt: bool,
    /// Linux no_new_privs prevents graphical pairing via pkexec.
    no_new_privs: bool,
    /// Active Linux pairing helper. Windows handles pairing through the link.
    pairing: Option<Pairing>,
    /// Return the latest pairing outcome to the wizard.
    pair_result: Option<Result<(), String>>,
    /// Optional substitute for the Linux pairing helper in tests.
    pair_program: Vec<String>,
    /// Start of a Windows pairing attempt.
    repair_since: Option<Instant>,
    /// Automatically open the wizard only once per launch.
    setup_offered: bool,
    /// Keyboard type inferred in the wizard.
    beside_shift: Option<&'static str>,
    /// The final step checks a complete input handoff and return.
    tried_key: bool,
    /// Last configured Linux host and next configuration check.
    config_host: Option<String>,
    host_checked: Instant,

    frame_size: (u32, u32),
    has_frame: bool,
    view: View,
    fullscreen: bool,
    maximized: bool,
    focused: bool,
    frozen_at: Option<Instant>,
    light: f32,
    aspect: Option<AspectLock>,
    /// Drag and resize regions shared with SDL's hit-test callback.
    grips: Arc<Mutex<Grips>>,
    /// Header controls from the previous frame, in egui points.
    header_rect: Option<egui::Rect>,
    header_controls: Vec<egui::Rect>,
    /// Previous window state for restoration.
    mini: Option<Before>,
    /// Previous mini window position on Windows or X11. Wayland chooses its own.
    mini_at: Option<(i32, i32)>,
    /// Previous mini window hover state.
    mini_hover: bool,
    /// Expiration time for the always-on-top hint.
    mini_hint: Option<Instant>,
    /// Full-screen header position and hide deadline.
    revealed: bool,
    hide_at: Option<Instant>,
    /// Whether the pointer is inside the window.
    pointer_in: bool,
    /// Start of the control highlight.
    glow_since: Option<Instant>,
    /// Pending screenshots and flash start time.
    snapshots: Snapshots,
    flash_since: Option<Instant>,
    /// One visible notification followed by queued messages.
    toasts: Toasts,
    /// Previous link and video state for transition detection.
    link_state: LinkState,
    video_state: VideoState,
    /// Keep the loss banner during a reconnect attempt.
    lost_banner: bool,
    /// Dismissed banners.
    hidden_banners: banner::Hidden,
    /// Pending wake request while waiting for a connection.
    wake_pending: Option<Instant>,
    /// Delay laptop suspend until the Mac receives the lock shortcut.
    sleep_delay: Option<lock::Delay>,
    /// Last synchronized lock request.
    locked_at: Option<Instant>,
    /// Do not slide the header over a banner button.
    banner_buttons: Vec<egui::Rect>,
    copy_confirmation: CopyConfirmation,
    /// Clipboard text, input source, speed and active typing progress.
    type_form: typetext::Form,
    typist: Option<Typist>,

    control: bool,
    /// Switch key scancode, display name and gesture state.
    release_scancode: u8,
    release_name: &'static str,
    host: HostKey,
    kbd: KeyboardState,
    buttons: u8,
    abs_pos: (u16, u16),
    mouse_dirty: bool,
    last_mouse_sent: Instant,
    last_sent: Instant,
    nudge: u16,
    wheel_acc: [f64; 2],
    /// Unsent Mac shortcut reports and their deadlines.
    chord: VecDeque<(Instant, Report)>,
    swallow_button: Option<MouseButton>,
    mouse: (f32, f32),

    running: bool,
    title: String,
    snapshot_at: Instant,
    ui_dirty: bool,
    /// Last paint time and pending redraw state.
    drawn_at: Instant,
    redraw_pending: bool,
    status: Vec<(String, Option<Color32>)>,
    metric_lines: Vec<String>,
    stats_at: Instant,
    stats_from: [u64; 3],
    stats_draws: (u32, f64, f64),
}

fn monotonic_now() -> f64 {
    crate::metrics::monotonic()
}

/// Laptop name advertised to the Mac.
#[cfg(target_os = "linux")]
pub fn hostname() -> String {
    let mut buf = [0u8; 256];
    unsafe { libc::gethostname(buf.as_mut_ptr() as *mut libc::c_char, buf.len()) };
    let end = buf.iter().position(|&b| b == 0).unwrap_or(buf.len());
    String::from_utf8_lossy(&buf[..end]).into_owned()
}

#[cfg(windows)]
pub use crate::win::hostname;

/// Check whether pkexec can elevate the pairing helper.
fn no_new_privs() -> bool {
    #[cfg(target_os = "linux")]
    return crate::pair::no_new_privs();
    #[cfg(windows)]
    return false;
}

impl App {
    /// When Bluetooth is enabled, the window can start the pairing wizard.
    pub fn new(
        opts: Options,
        link: Box<dyn Link>,
        bt: bool,
        device: String,
        audio_source: String,
    ) -> Result<App, String> {
        crate::i18n::select(opts.language);
        #[cfg(windows)]
        crate::win::prepare_process();
        sdl3::hint::set("SDL_APP_ID", "bluekvm");
        if std::env::var_os("WAYLAND_DISPLAY").is_some() {
            // Native Wayland lets GNOME pass system shortcuts to the window.
            sdl3::hint::set("SDL_VIDEO_DRIVER", "wayland,x11");
        }
        let sdl = sdl3::init().map_err(|e| e.to_string())?;
        let video = sdl.video().map_err(|e| e.to_string())?;
        let events = sdl.event().map_err(|e| e.to_string())?;
        let wake_event = unsafe { events.register_event() }.map_err(|e| e.to_string())?;
        log::debug!("SDL {}, driver {}", sdl3::version::version(), video.current_video_driver());

        let desktop = video
            .get_primary_display()
            .and_then(|d| d.get_mode())
            .map(|m| (m.w as u32, m.h as u32))
            .unwrap_or((1920, 1080));
        let frame_size = opts.size;
        // Express header height in window units, accounting for Windows display scaling.
        #[cfg(windows)]
        let scale = video.get_primary_display().and_then(|d| d.get_content_scale()).unwrap_or(1.0);
        #[cfg(not(windows))]
        let scale = 1.0;
        let top = (theme::HEADER_HEIGHT * scale).round() as i32;
        let mut size = (frame_size.0 as i32, frame_size.1 as i32);
        if frame_size.0 >= desktop.0 || frame_size.1 >= desktop.1 {
            let v = fit(frame_size, (desktop.0 * 3 / 4, desktop.1 * 3 / 4));
            size = (v.w as i32, v.h as i32);
        }
        size = keep_aspect(Drag::Height, (size.0, size.1 + top), frame_size, desktop, (0, top));
        // Draw the header inside a borderless SDL window.
        let mut window = video
            .window("bluekvm", size.0 as u32, size.1 as u32)
            .borderless()
            .resizable()
            .high_pixel_density()
            .hidden()
            .build()
            .map_err(|e| e.to_string())?;
        let _ = window.set_minimum_size(MIN_WINDOW.0, MIN_WINDOW.1);
        let grips = Arc::new(Mutex::new(Grips::default()));
        let hit = grips.clone();
        // SDL calls this on the event thread. Keep the critical section short.
        let hit_test = window
            .set_hit_test(move |p| hit.try_lock().map_or(HitTestResult::Normal, |g| g.at(p.x() as f32, p.y() as f32)));
        if let Err(e) = hit_test {
            log::warn!("cannot drag window by title bar: {e}");
        }
        let renderer = Renderer::new(&window)?;
        window.show();
        let pump = sdl.event_pump().map_err(|e| e.to_string())?;
        let aspect = (video.current_video_driver() == "wayland").then(|| AspectLock::new(size, desktop));
        #[cfg(windows)]
        {
            use wgpu::rwh::{HasWindowHandle, RawWindowHandle};
            if let Ok(handle) = window.window_handle()
                && let RawWindowHandle::Win32(h) = handle.as_raw()
            {
                crate::win::keep_aspect_while_sizing(h.hwnd.get(), frame_size, desktop, (0, top));
            }
        }

        let mut gui = Gui::new();
        gui.clipboard = Some(video.clipboard());
        ui::theme::install(&gui.ctx);
        gui.ctx.request_repaint();

        // Wake the event loop for new frames and metrics.
        let waker = || {
            let sender = events.event_sender();
            move || {
                let _ = sender.push_event(Event::User {
                    timestamp: 0,
                    window_id: 0,
                    type_: wake_event,
                    code: 0,
                    data1: std::ptr::null_mut(),
                    data2: std::ptr::null_mut(),
                });
            }
        };
        let grabber = Grabber::start(device, opts.size, opts.fps, waker());
        let mut audio = Audio::new(audio_source);
        audio.set(!opts.mute);

        let steps = Arc::new(Steps::default());
        let metrics_wanted = Arc::new(AtomicBool::new(false));
        let metrics = {
            let (shared, steps, wanted) = (grabber.shared.clone(), steps.clone(), metrics_wanted.clone());
            Metrics::start(
                move || Counters {
                    frames: [
                        shared.received.load(Ordering::Relaxed),
                        shared.fresh.load(Ordering::Relaxed),
                        steps.shown.load(Ordering::Relaxed),
                    ],
                    steps: [shared.decode.sums(), steps.prepared.sums(), steps.drawn.sums(), steps.aged.sums()],
                },
                move || wanted.load(Ordering::Relaxed),
                waker(),
            )
        };
        let (release_scancode, release_name) = settings::release_key(opts.release_key);
        let no_new_privs = no_new_privs();
        if bt && no_new_privs {
            log::info!("no_new_privs is set. Run bluekvm pair in a regular terminal to pair the Mac.");
        }
        let now = Instant::now();
        let mut app = App {
            _sdl: sdl,
            video,
            window,
            pump,
            wake_event,
            renderer,
            gui,
            dialog: None,
            cursor: None,
            lock: None,
            opts,
            link,
            grabber,
            audio,
            steps,
            metrics_wanted,
            metrics: Some(metrics),
            node: hostname(),
            bt,
            no_new_privs,
            pairing: None,
            pair_result: None,
            pair_program: Vec::new(),
            repair_since: None,
            setup_offered: false,
            beside_shift: None,
            tried_key: false,
            config_host: crate::config::load().get("host").and_then(|v| v.as_str()).map(str::to_owned),
            host_checked: now,
            frame_size,
            has_frame: false,
            view: View::default(),
            fullscreen: false,
            maximized: false,
            focused: true,
            frozen_at: None,
            light: 1.0,
            aspect,
            grips,
            header_rect: None,
            header_controls: Vec::new(),
            mini: None,
            mini_at: None,
            mini_hover: false,
            mini_hint: None,
            revealed: false,
            hide_at: None,
            pointer_in: false,
            glow_since: None,
            snapshots: Snapshots::new(),
            flash_since: None,
            toasts: Toasts::default(),
            link_state: LinkState::default(),
            video_state: VideoState::Starting,
            lost_banner: false,
            hidden_banners: banner::Hidden::default(),
            wake_pending: None,
            sleep_delay: None,
            locked_at: None,
            banner_buttons: Vec::new(),
            copy_confirmation: CopyConfirmation::default(),
            type_form: typetext::Form::default(),
            typist: None,
            control: false,
            release_scancode,
            release_name,
            host: HostKey::default(),
            kbd: KeyboardState::default(),
            buttons: 0,
            abs_pos: (hid::ABS_MAX / 2, hid::ABS_MAX / 2),
            mouse_dirty: false,
            last_mouse_sent: now,
            last_sent: now,
            nudge: 0,
            wheel_acc: [0.0; 2],
            chord: VecDeque::new(),
            swallow_button: None,
            mouse: (0.0, 0.0),
            running: true,
            title: String::new(),
            snapshot_at: now,
            ui_dirty: true,
            drawn_at: now,
            redraw_pending: false,
            status: Vec::new(),
            metric_lines: Vec::new(),
            stats_at: now,
            stats_from: [0; 3],
            stats_draws: (0, 0.0, 0.0),
        };
        if app.opts.fullscreen {
            app.set_fullscreen(true);
        }
        app.sync_lock();
        app.sync_rate();
        app.renderer.set_sharp(app.opts.scale == "sharp");
        app.layout();
        app.update_title();
        Ok(app)
    }

    // Main event loop

    pub fn run(&mut self) {
        while self.running {
            let timeout = self.wait_timeout();
            let first = self.pump.wait_event_timeout(timeout);
            let events: Vec<Event> = first.into_iter().chain(self.pump.poll_iter()).collect();
            let mut redraw = false;
            for ev in events {
                redraw |= self.handle(ev);
            }
            if self.host.hold(sdl_now()) {
                self.ui_dirty = true; // Show the held-key hint.
            }
            redraw |= self.freeze();
            self.poll_pairing();
            self.watch_host();
            self.poll_snapshots();
            self.flush_mouse();
            self.send_chord();
            self.watch_lock();
            self.send_typing();
            self.keep_awake();
            self.hide_header();
            self.watch_mini();

            let mut stamp = None;
            let mut new_frame = false;
            if let Some((_, frame, s)) = self.grabber.take() {
                let started = Instant::now();
                let uploaded = self.renderer.upload(&frame);
                self.steps.prepared.add(started.elapsed());
                if uploaded {
                    if (frame.width, frame.height) != self.frame_size {
                        self.frame_size = (frame.width, frame.height);
                        self.layout();
                    }
                    if !self.has_frame {
                        self.has_frame = true;
                        self.ui_dirty = true; // Clear the missing-video overlay.
                    }
                    (new_frame, stamp, redraw) = (true, s, true);
                } else {
                    // Wait for a full frame before applying partial updates to a new texture.
                    self.grabber.want_full();
                }
                self.grabber.give_back(frame);
            }

            let wanted = self.opts.metrics || self.opts.verbose;
            self.metrics_wanted.store(wanted, Ordering::Relaxed);
            self.watch_states();
            // Allow scheduled test captures even before video starts.
            if self.renderer.next_screenshot().is_some_and(|at| Instant::now() >= at) {
                self.redraw_pending = true;
            }
            let lines = if self.opts.metrics {
                let lines = self.metrics.as_ref().map(Metrics::lines).unwrap_or_default();
                if lines.is_empty() { vec![tr("Measuring…").to_string()] } else { lines }
            } else {
                Vec::new()
            };
            if lines != self.metric_lines {
                self.metric_lines = lines;
                self.ui_dirty = true;
            }
            let repaint_due = self.gui.repaint_at.is_some_and(|t| Instant::now() >= t);
            // Present new video immediately and throttle UI-only updates.
            let can_draw = new_frame || self.drawn_at.elapsed() >= REDRAW_STEP;
            let mut fresh = false;
            if can_draw && (self.ui_dirty || self.gui.has_input() || repaint_due) {
                self.run_gui();
                (fresh, redraw, self.ui_dirty) = (true, true, false);
            }
            self.redraw_pending |= redraw;
            if self.redraw_pending && can_draw {
                self.redraw_pending = false;
                let started = Instant::now();
                self.drawn_at = started;
                let view = self.has_frame.then_some(self.view);
                let ppp = self.pixels_per_point();
                if let Err(e) = self.renderer.render(view, self.light, &self.gui.primitives, fresh, ppp) {
                    log::warn!("failed to draw window: {e}");
                }
                if new_frame {
                    let drawn = started.elapsed();
                    self.steps.drawn.add(drawn);
                    self.steps.shown.fetch_add(1, Ordering::Relaxed);
                    if let Some(s) = stamp {
                        self.steps.aged.add_seconds(monotonic_now() - s);
                    }
                    let d = drawn.as_secs_f64();
                    self.stats_draws = (self.stats_draws.0 + 1, self.stats_draws.1 + d, self.stats_draws.2.max(d));
                }
            }
            self.frame_stats();
            self.update_title();
            self.snapshot();
        }
        self.show_closing();
        self.finish_typing();
        self.finish_chord();
        self.set_control(false);
        self.lock_on_close();
        self.link.stop();
        self.metrics.take();
        // Release input, capture and sound before hiding the window.
        self.grabber.stop();
        self.audio.set(false);
        let _ = self.window.hide();
    }

    fn wait_timeout(&self) -> Duration {
        let mut timeout = IDLE_WAIT;
        if self.control && self.mouse_dirty {
            // Wait for the next mouse report slot.
            timeout = (self.last_mouse_sent + MOUSE_INTERVAL).saturating_duration_since(Instant::now());
        } else if self.frozen_at.is_some() && self.light > DIMMED {
            timeout = REDRAW_STEP;
        }
        let typing = self.typist.as_ref().map(|t| t.next_at);
        let hint = self.host.hint_at().map(|at| Instant::now() + at.saturating_sub(sdl_now()));
        let chord = self.chord.front().map(|c| c.0);
        if let Some(at) = self.hide_at.into_iter().chain(chord).chain(typing).chain(hint).min() {
            timeout = timeout.min(at.saturating_duration_since(Instant::now()));
        }
        // Respect the minimum interval between redraws.
        let wanted = (self.redraw_pending || self.ui_dirty || self.gui.has_input()).then(Instant::now);
        let shot = self.renderer.next_screenshot();
        if let Some(at) = wanted.into_iter().chain(self.gui.repaint_at).chain(shot).min() {
            let at = at.max(self.drawn_at + REDRAW_STEP);
            timeout = timeout.min(at.saturating_duration_since(Instant::now()));
        }
        timeout.max(Duration::from_millis(1))
    }

    fn pixels_per_point(&self) -> f32 {
        self.window.display_scale().max(0.5)
    }

    /// Convert SDL window coordinates to physical pixels.
    fn to_pixels(&self, x: f32, y: f32) -> (f32, f32) {
        let d = self.window.pixel_density().max(0.5);
        (x * d, y * d)
    }

    fn to_points(&self, x: f32, y: f32) -> egui::Pos2 {
        let (px, py) = self.to_pixels(x, y);
        let ppp = self.pixels_per_point();
        egui::pos2(px / ppp, py / ppp)
    }

    /// Header height in pixels, accounting for the full-screen overlay.
    fn header_pixels(&self) -> u32 {
        if (self.fullscreen && !self.opts.pin_header) || self.mini.is_some() {
            0
        } else {
            (theme::HEADER_HEIGHT * self.pixels_per_point()).round() as u32
        }
    }

    /// Extra window size outside the video aspect ratio.
    fn extra(&self) -> (i32, i32) {
        let density = self.window.pixel_density().max(0.5);
        (0, (self.header_pixels() as f32 / density).round() as i32)
    }

    /// Check whether local controls, banners or dialogs own the pointer.
    fn ui_contains(&self, x: f32, y: f32) -> bool {
        self.gui.contains(self.to_points(x, y))
    }

    /// Test window dragging and resizing at this location.
    fn grip_at(&self, x: f32, y: f32) -> HitTestResult {
        self.grips.lock().map_or(HitTestResult::Normal, |g| g.at(x, y))
    }

    /// Supply SDL with the latest header and control rectangles.
    fn sync_grips(&self) {
        let scale = self.pixels_per_point() / self.window.pixel_density().max(0.5); // Convert points to window units.
        let to_window = |r: egui::Rect| {
            egui::Rect::from_min_max(
                egui::pos2(r.min.x * scale, r.min.y * scale),
                egui::pos2(r.max.x * scale, r.max.y * scale),
            )
        };
        let free = self.dialog.is_none() && !egui::Popup::is_any_open(&self.gui.ctx);
        let (w, h) = self.window.size();
        let grips = Grips {
            size: (w as f32, h as f32),
            header: self.header_rect.filter(|_| free && !self.fullscreen).map(to_window),
            controls: self.header_controls.iter().copied().map(to_window).collect(),
            edges: free && !self.control && !self.maximized && !self.fullscreen && self.mini.is_none(),
            edge: EDGE_GRIP * scale,
            corner: CORNER_GRIP * scale,
        };
        if let Ok(mut g) = self.grips.lock() {
            *g = grips;
        }
    }

    /// During Linux pairing show the helper's state.
    fn link_state(&self) -> LinkState {
        match &self.pairing {
            Some(p) => LinkState::Pairing(p.shared.lock().unwrap().state.clone()),
            None => self.link.state(),
        }
    }

    /// Require both a live stream and at least one frame.
    fn live(&self) -> bool {
        self.has_frame && matches!(self.video_state, VideoState::Running(_))
    }

    /// State for the header menu.
    fn menu_state(&self) -> menu::State {
        menu::State {
            awake: self.opts.stays_awake(),
            sound: !self.opts.mute,
            online: self.link_state.connected(),
            picture: self.live(),
            key: self.release_name,
        }
    }

    /// Derive shortcut hints and actions from the same state.
    fn now(&self) -> shortcuts::Now {
        shortcuts::Now {
            fullscreen: self.fullscreen,
            mini: self.mini.is_some(),
            control: self.control,
            menu: self.menu_state(),
        }
    }

    /// Inputs to the connection and video status lines.
    fn facts(&self) -> status::Facts<'_> {
        status::Facts {
            link: &self.link_state,
            video: &self.video_state,
            audio: self.audio.state(),
            paused: self.frozen_at.is_some(),
            control: self.control,
            release_name: self.release_name,
        }
    }

    /// React to link and capture transitions, including pending wake requests.
    fn watch_states(&mut self) {
        let link = self.link_state();
        // Offer setup once for an unpaired Mac and surface passkey requests.
        let unpaired = !self.link.paired() || link == LinkState::NotPaired;
        if self.bt && unpaired && !self.setup_offered && self.dialog.is_none() && self.mini.is_none() {
            self.setup_offered = true;
            log::info!("Mac not paired. Opening setup.");
            self.apply(Command::Open(Dialog::Setup(Step::Check)));
        }
        let asks_code = link == LinkState::Pairing(crate::link::Pairing::Passkey);
        if asks_code && !matches!(self.dialog, Some(Dialog::Setup(_))) {
            self.apply(Command::Open(Dialog::Setup(Step::Pair)));
        }
        if link != self.link_state {
            if link.connected() && !self.link_state.connected() {
                if self.lost_banner && !self.control {
                    self.toasts.push("link", tr("Mac reconnected"));
                }
                if self.wake_pending.take().is_some_and(|at| at.elapsed() < WAKE_WAIT) {
                    self.press_wake_key();
                }
            }
            self.link_state = link;
            self.ui_dirty = true;
        }
        let video = self.grabber.state();
        if video != self.video_state {
            let woke = self.video_state == VideoState::ScreenOff && matches!(video, VideoState::Running(_));
            if woke && matches!(self.link_state, LinkState::Lost(_)) && self.link.can_reconnect() {
                log::info!("Mac display awake. Connecting…");
                self.link.reconnect();
            }
            self.video_state = video;
            self.ui_dirty = true;
        }
        self.lost_banner = match self.link_state {
            LinkState::Lost(_) | LinkState::Retrying { .. } | LinkState::BluetoothOff(_) | LinkState::Error(_) => true,
            LinkState::Connecting => self.lost_banner,
            _ => false,
        };
        let lines = status::lines(&self.facts());
        if lines != self.status {
            self.status = lines;
            self.ui_dirty = true;
        }
    }

    fn run_gui(&mut self) {
        let (w, h) = self.renderer.size();
        let ppp = self.pixels_per_point();
        let size = egui::vec2(w as f32 / ppp, h as f32 / ppp);
        let view = self.view;
        let picture = egui::Rect::from_min_size(
            egui::pos2(view.x as f32 / ppp, view.y as f32 / ppp),
            egui::vec2(view.w as f32 / ppp, view.h as f32 / ppp),
        );
        let line = status::header(&self.facts());
        let mac = self.link.name().unwrap_or_else(|| "Mac".into());
        let live = self.live();
        let bar = header::State {
            control: self.control,
            fullscreen: self.fullscreen,
            pinned: self.fullscreen && self.opts.pin_header,
            maximized: self.maximized,
            mute: self.opts.mute,
            picture: live,
            menu: self.menu_state(),
            release_name: self.release_name,
            mac: &mac,
            status: &line.text,
            dot: line.dot,
            status_color: line.color,
            busy: line.busy,
            details: &self.status,
        };
        // Center missing-video information and place errors under the header.
        let can_reconnect = self.link.can_reconnect();
        let center = overlay::center(&self.video_state, &self.link_state, self.has_frame, can_reconnect);
        let mini = self.mini.is_some().then(|| mini::State {
            mac: &mac,
            dot: line.dot,
            center: center.as_ref(),
            mute: self.opts.mute,
            hovered: self.mini_hover,
            hint: self.mini_hint.map(|_| tr(mini::ON_TOP_HINT)),
            on_top_by_hand: self.wayland(),
        });
        let running = matches!(self.video_state, VideoState::Running(_));
        let banners = self.hidden_banners.filter(banner::list(
            &self.link_state,
            &self.video_state,
            &banner::Context {
                can_reconnect,
                reconnecting: self.lost_banner,
                mac_silent: matches!(center, Some(overlay::Center::Silent(_))),
                picture: running,
            },
        ));
        let paused = running && self.frozen_at.is_some();
        // Keep the pinned header visible in full screen.
        let (fullscreen, revealed) = (self.fullscreen && !self.opts.pin_header, self.revealed);
        let glow = self.glow_since.map(|at| at.elapsed().as_secs_f32()).filter(|t| *t < GLOW);
        let flash = self.flash_since.map(|at| at.elapsed().as_secs_f32()).filter(|t| *t < FLASH);
        let toast = self.toasts.current().cloned();
        let folder = header::short_path(&crate::config::state_dir());
        // The setup preview uses a separate live texture.
        let thumbnail = match self.dialog {
            Some(Dialog::Setup(Step::Check)) if live => {
                let w = setup::THUMBNAIL_WIDTH;
                let h = (w * self.frame_size.1 as f32 / self.frame_size.0.max(1) as f32).round();
                let pixels = ((w * ppp).round() as u32, (h * ppp).round() as u32);
                self.renderer.thumbnail(Some(pixels)).map(|id| (id, egui::vec2(w, h)))
            }
            _ => self.renderer.thumbnail(None).map(|id| (id, egui::Vec2::ZERO)),
        };
        let card = self.grabber.card();
        let (pairing, since, with_code) = match &self.pairing {
            Some(p) => (true, p.shared.lock().unwrap().since, p.with_code),
            None => (self.link.repairing(), self.repair_since, false),
        };
        let copied = self.copy_confirmation.current(Instant::now());
        let wizard = setup::State {
            step: match self.dialog {
                Some(Dialog::Setup(step)) => step,
                _ => Step::Check,
            },
            first_run: self.setup_offered,
            video: &self.video_state,
            card: card.as_deref(),
            thumbnail,
            audio: self.audio.state(),
            link: &self.link_state,
            paired: self.link.paired() || self.pairing.is_some(),
            mac: &mac,
            node: &self.node,
            pair: setup::Pair {
                can: self.bt && (self.link.can_repair() || (cfg!(target_os = "linux") && !self.no_new_privs)),
                disabled: !self.bt,
                no_new_privs: self.no_new_privs && !self.link.can_repair(),
                running: pairing,
                since,
                with_code,
                result: self.pair_result.as_ref(),
            },
            options: &self.opts,
            beside_shift: self.beside_shift,
            control: self.control,
            tried: self.tried_key,
            release_name: self.release_name,
            folder: &folder,
            copied: copied == Some(CopyKind::PairCommand),
        };
        let settings = ui::settings::State {
            mac: &mac,
            link: &self.link_state,
            node: &self.node,
            audio: self.audio.state(),
            metrics: &self.metric_lines,
            folder: &folder,
            copied: copied == Some(CopyKind::Report),
        };
        let layouts = settings::mac_layouts(self.opts.mac_layouts);
        let type_text = typetext::State {
            layouts: &layouts,
            keyboard_type: self.opts.keyboard_type,
            release_name: self.release_name,
            online: self.link_state.connected(),
            busy: self.typist.is_some(),
        };
        // Reuse header status without the control mode.
        let mac_line = status::header(&status::Facts { control: false, ..self.facts() });
        let keys = shortcuts::State { key: self.release_name, mac: &mac, line: &mac_line, now: self.now() };
        let hint = self.host.hint;
        // Show the closing state and whether a Mac lock is pending.
        let closing = (!self.running).then(|| self.opts.lock_on_close && self.link.connected());
        let (dialog, metric_lines) = (self.dialog, &self.metric_lines);
        let (gui, opts, form) = (&mut self.gui, &self.opts, &mut self.type_form);
        let mut commands = Vec::new();
        let mut areas = Vec::new();
        let mut banner_buttons = Vec::new();
        let (mut header_rect, mut controls) = (None, Vec::new());
        let textures = gui.run(size, ppp, |ui| {
            let screen = ui.max_rect();
            // Use a dedicated top layer so the closing message covers modal dialogs.
            if let Some(lock) = closing {
                overlay::closing(ui, lock);
            }
            // The mini window exposes draggable controls on hover.
            if let Some(state) = &mini {
                let shown = mini::show(ui, screen, picture, state);
                areas.push(shown.strip);
                (header_rect, controls) = (Some(shown.strip), shown.controls);
                commands.extend(shown.commands);
                return;
            }
            // Slide the header over full-screen video.
            let slide =
                ui.ctx().animate_bool_with_time(egui::Id::unique("header-slide"), revealed || !fullscreen, SLIDE);
            let visible = if fullscreen { slide } else { 1.0 };
            let top = egui::pos2(0.0, (visible - 1.0) * theme::HEADER_HEIGHT);
            let bar_rect = egui::Rect::from_min_size(top, egui::vec2(screen.width(), theme::HEADER_HEIGHT));
            if let Some(center) = &center {
                let shown = overlay::show(ui, picture, center);
                areas.extend(shown.button);
                commands.extend(shown.command);
            }
            // Highlight the image and explain how to release control.
            if let Some(t) = glow {
                widgets::paint_glow(ui, picture, glow_strength(t));
                ui.ctx().request_repaint();
            }
            // Flash the video area after a snapshot.
            if let Some(t) = flash {
                ui.painter().rect_filled(picture, 0.0, Color32::WHITE.gamma_multiply(flash_strength(t)));
                ui.ctx().request_repaint();
            }
            // Metrics never intercept pointer input.
            ui::metrics::show(ui, picture, metric_lines);
            if let Some(toast) = &toast {
                toast.paint(ui, picture);
            }
            // Span the window below the moving header.
            let mut y = if visible > 0.0 { bar_rect.bottom().max(0.0) } else { 0.0 };
            for b in &banners {
                let shown = banner::show(ui, egui::pos2(0.0, y), screen.width(), b);
                areas.push(shown.rect);
                banner_buttons.extend(shown.button);
                banner_buttons.push(shown.close);
                commands.extend(shown.command);
                y = shown.rect.bottom();
            }
            if paused {
                overlay::paused(ui, picture, y.max(picture.top()));
            }
            // Paint the header above the full-screen video overlays.
            if visible > 0.0 {
                let drawn = header::show(ui, bar_rect, &bar);
                areas.push(bar_rect.intersect(screen));
                (header_rect, controls) = (Some(bar_rect), drawn.controls);
                commands.extend(drawn.commands);
            }
            // Dim the whole window behind the dialog.
            let close = match dialog {
                Some(Dialog::Settings) => {
                    let shown = ui::settings::show(ui.ctx(), opts, &settings);
                    commands.extend(shown.inner);
                    Some(shown.close)
                }
                Some(Dialog::TypeText) => {
                    let shown = typetext::show(ui.ctx(), form, &type_text);
                    commands.extend(shown.inner);
                    Some(shown.close)
                }
                Some(Dialog::Setup(_)) => {
                    let shown = setup::show(ui.ctx(), &wizard);
                    commands.extend(shown.inner);
                    Some(shown.close)
                }
                // Reuse the shortcut hint in a persistent dialog.
                Some(Dialog::Shortcuts) => {
                    let width = shortcuts::WIDTH;
                    let shown = ui::dialog::show(ui.ctx(), "shortcuts", tr("Keyboard shortcuts"), width, |ui| {
                        shortcuts::show(ui, &keys, false)
                    });
                    Some(shown.close)
                }
                Some(Dialog::About) => {
                    Some(ui::dialog::show(ui.ctx(), "about", tr("About bluekvm"), 460.0, header::about).close)
                }
                None => None,
            };
            if let Some(close) = close {
                areas.push(ui.ctx().content_rect());
                if close {
                    commands.push(Command::Close);
                }
            }
            // The held-key hint floats above dialogs and passes through mouse events.
            if hint {
                shortcuts::hint(ui.ctx(), picture, &keys);
            }
        });
        gui.areas = areas;
        (self.header_rect, self.header_controls, self.banner_buttons) = (header_rect, controls, banner_buttons);
        if glow.is_none() {
            self.glow_since = None;
        }
        if flash.is_none() {
            self.flash_since = None;
        }
        self.renderer.egui_textures(&textures);
        // Ignore commands while the closing overlay is visible.
        for command in commands {
            if self.running {
                self.apply(command);
            }
        }
        self.sync_text_input();
        self.update_cursor();
        self.sync_grips();
    }

    /// Paint the closing state immediately before blocking on shutdown.
    fn show_closing(&mut self) {
        log::info!("closing window");
        self.run_gui();
        let view = self.has_frame.then_some(self.view);
        let ppp = self.pixels_per_point();
        if let Err(e) = self.renderer.render(view, self.light, &self.gui.primitives, true, ppp) {
            log::warn!("failed to draw window: {e}");
        }
    }

    /// Dispatch commands from controls, dialogs and keyboard shortcuts.
    fn apply(&mut self, command: Command) {
        log::debug!("command: {}", command_for_log(command));
        match command {
            // Modal dialogs get keyboard input except during the wizard's switch test.
            Command::Control(on) => {
                let on = on
                    && (self.dialog.is_none() || self.dialog == Some(Dialog::Setup(Step::Done)))
                    && self.typist.is_none();
                if on {
                    self.set_mini(false);
                }
                self.set_control(on);
            }
            Command::Fullscreen(on) => {
                if on {
                    self.set_mini(false);
                }
                self.set_fullscreen(on);
                if on && !self.control && !self.opts.pin_header {
                    self.toasts.push("fullscreen", tr("Full screen — move to the top edge for controls"));
                }
            }
            // Wait for SDL to confirm maximization or restoration.
            Command::Maximize(on) => {
                let _ = if on { self.window.maximize() } else { self.window.restore() };
            }
            Command::Minimize => {
                let _ = self.window.minimize();
            }
            Command::Mini(on) => self.set_mini(on),
            // Settings already show the new value and would hide a notification.
            Command::Sound(on) => {
                self.opts.mute = !on;
                self.change("mute");
                let text = match self.audio.state() {
                    crate::audio::AudioState::On => tr("Mac audio on"),
                    crate::audio::AudioState::Off => tr("Mac audio muted"),
                    crate::audio::AudioState::Failed => tr("Mac audio failed to start. See log."),
                };
                if self.dialog.is_none() {
                    self.toasts.push("sound", text);
                }
            }
            Command::StayAwake(on) => {
                self.opts.set_stay_awake(on);
                self.change("stay_awake");
                if self.dialog.is_none() {
                    self.toasts.push("awake", menu::awake_toast(self.opts.stays_awake()));
                }
            }
            Command::MacKey(key) => self.press_mac_key(key),
            Command::Snapshot => self.take_snapshot(),
            Command::TypeText(true) => self.start_typing(),
            Command::TypeText(false) => self.stop_typing(End::Stopped),
            Command::Menu(open) => self.show_menu(open),
            // Allow the Mac shortcuts menu from any window mode.
            Command::MacKeys => {
                self.set_mini(false);
                self.set_control(false);
                self.dialog = None;
                menu::open_mac_keys(&self.gui.ctx);
                if self.fullscreen {
                    (self.revealed, self.hide_at) = (true, None);
                }
            }
            Command::Open(dialog) => {
                self.set_mini(false); // Restore the regular window before showing a dialog.
                self.set_control(false);
                // Read the clipboard when opening the typing dialog.
                if dialog == Dialog::TypeText && self.dialog != Some(dialog) {
                    let text = self.gui.clipboard.as_ref().and_then(|c| c.clipboard_text().ok());
                    self.type_form.load(text.unwrap_or_default());
                }
                self.dialog = Some(dialog);
            }
            Command::Close => self.dialog = None,
            Command::Pair => self.start_pairing(),
            Command::Passkey(code) => self.answer_pairing(PairAnswer::Passkey(code)),
            Command::PairWithCode => self.answer_pairing(PairAnswer::WithCode),
            Command::StopPairing => self.answer_pairing(PairAnswer::Cancel),
            Command::Reconnect => {
                log::info!("reconnecting to Mac");
                self.link.reconnect();
            }
            Command::BluetoothOn => {
                log::info!("turning on Bluetooth");
                self.link.power_on();
            }
            Command::HideBanner(topic, tone) => self.hidden_banners.hide(topic, tone),
            Command::Wake => self.wake_mac(),
            Command::Set { key, choice } => {
                settings::set_choice(&mut self.opts, key, choice);
                self.change(key);
            }
            Command::OpenLogFolder => self.open_log_folder(),
            Command::CopyReport => self.copy_report(),
            Command::Copy(text) => {
                let result = self.gui.clipboard.as_ref().map(|c| c.set_clipboard_text(text));
                self.copy_confirmation.record(CopyKind::PairCommand, &result, Instant::now());
                match result {
                    Some(Ok(())) => {}
                    Some(Err(e)) => log::warn!("clipboard copy failed: {e}"),
                    None => log::warn!("cannot copy without a clipboard"),
                }
            }
            Command::Quit => self.running = false,
        }
        self.ui_dirty = true;
    }

    /// Enable SDL text input only when egui expects it and control is local.
    fn sync_text_input(&mut self) {
        let scale = self.pixels_per_point() / self.window.pixel_density().max(0.5);
        self.gui.sync_text_input(&self.video.text_input(), &self.window, !self.control, scale);
    }

    /// Choose an I-beam for text fields and an arrow elsewhere.
    fn update_cursor(&mut self) {
        use sdl3::mouse::{Cursor, SystemCursor};
        let wanted =
            if self.gui.cursor == egui::CursorIcon::Text { egui::CursorIcon::Text } else { egui::CursorIcon::Default };
        if self.cursor.as_ref().map_or(egui::CursorIcon::Default, |(icon, _)| *icon) == wanted {
            return;
        }
        let system = if wanted == egui::CursorIcon::Text { SystemCursor::IBeam } else { SystemCursor::Arrow };
        match Cursor::from_system(system) {
            Ok(cursor) => {
                cursor.set();
                self.cursor = Some((wanted, cursor));
            }
            Err(e) => log::debug!("failed to change cursor: {e}"),
        }
    }

    /// Handle an event and report whether the window needs repainting.
    fn handle(&mut self, ev: Event) -> bool {
        match ev {
            Event::Quit { .. } => self.running = false,
            Event::Window { win_event, .. } => match win_event {
                WindowEvent::CloseRequested => self.running = false,
                WindowEvent::FocusLost => {
                    self.focused = false;
                    // Focus loss can swallow releases of the switch key and its chord.
                    self.ui_dirty |= self.host.hint;
                    self.host = HostKey::default();
                    self.set_control(false);
                    self.gui.focus(false);
                }
                WindowEvent::FocusGained => {
                    self.focused = true;
                    self.gui.focus(true);
                }
                WindowEvent::Resized(w, h) => {
                    self.on_resized((w, h));
                    self.sync_grips();
                }
                WindowEvent::PixelSizeChanged(w, h) => {
                    self.renderer.resize(w as u32, h as u32);
                    self.layout();
                    return true;
                }
                // Update the restore button and disable resize handles when maximized.
                WindowEvent::Maximized | WindowEvent::Restored => {
                    self.maximized = win_event == WindowEvent::Maximized;
                    if self.maximized && self.mini.is_some() {
                        // Treat maximizing the mini window as a restore request.
                        let _ = self.window.restore();
                        self.set_mini(false);
                    }
                    self.ui_dirty = true;
                    self.sync_grips();
                }
                WindowEvent::EnterFullscreen | WindowEvent::LeaveFullscreen => {
                    self.fullscreen = win_event == WindowEvent::EnterFullscreen;
                    self.revealed = false;
                    self.layout();
                    self.ui_dirty = true;
                }
                WindowEvent::MouseEnter => self.pointer_in = true,
                WindowEvent::MouseLeave => {
                    self.pointer_in = false;
                    self.gui.pointer_gone();
                }
                WindowEvent::Exposed | WindowEvent::Shown => return true,
                _ => {}
            },
            Event::KeyDown { timestamp, scancode, keycode, keymod, repeat, .. } => {
                self.on_key(scancode, keycode, keymod, true, repeat, event_time(timestamp))
            }
            Event::KeyUp { timestamp, scancode, keycode, keymod, repeat, .. } => {
                self.on_key(scancode, keycode, keymod, false, repeat, event_time(timestamp))
            }
            Event::MouseMotion { x, y, .. } => {
                (self.mouse, self.pointer_in) = ((x, y), true);
                self.reveal_header(x, y);
                if self.mac_has_mouse(x, y) {
                    self.abs_pos = self.to_mac(x, y);
                    self.mouse_dirty = true;
                } else {
                    let p = self.to_points(x, y);
                    self.gui.pointer_moved(p);
                }
            }
            Event::MouseButtonDown { mouse_btn, x, y, .. } => self.on_button(mouse_btn, true, x, y),
            Event::MouseButtonUp { mouse_btn, x, y, .. } => self.on_button(mouse_btn, false, x, y),
            Event::MouseWheel { integer_x, integer_y, direction, x, y, mouse_x, mouse_y, .. } => {
                if self.mac_has_mouse(mouse_x, mouse_y) {
                    self.on_wheel(integer_x, integer_y, direction == sdl3::mouse::MouseWheelDirection::Flipped);
                } else {
                    self.gui.wheel(x, y);
                }
            }
            // Route text to egui unless the switch key consumed the character.
            Event::TextInput { text, .. } if !self.control && self.host.down.is_none() => self.gui.text(&text),
            Event::User { type_, .. } if type_ == self.wake_event => {}
            _ => {}
        }
        false
    }

    fn on_resized(&mut self, size: (i32, i32)) {
        let extra = self.extra();
        let (maximized, fullscreen, mini) = (self.maximized, self.fullscreen, self.mini.is_some());
        let Some(aspect) = self.aspect.as_mut() else { return };
        if maximized || fullscreen || mini {
            // Use compositor-provided dimensions and allow letterboxing.
            aspect.reset(size);
            return;
        }
        let target = aspect.resize(size, self.frame_size, extra);
        log::debug!("window size: requested {size:?}, using {target:?}");
        if target != size {
            let _ = self.window.set_size(target.0 as u32, target.1 as u32);
        }
    }

    // Control and view modes

    fn set_control(&mut self, on: bool) {
        if on == self.control {
            return;
        }
        self.finish_chord(); // Release every key and button held on the Mac.
        if !on {
            self.release_all();
        }
        self.control = on;
        if !on && self.dialog == Some(Dialog::Setup(Step::Done)) {
            self.tried_key = true; // The wizard verifies that control went to the Mac and returned.
        }
        // Request Wayland shortcut inhibition. GNOME may ask for permission.
        if self.host.down.is_none() {
            self.window.set_keyboard_grab(on);
        }
        if on {
            self.link.wake();
            // Close menus and retract the unpinned full-screen header in Control.
            egui::Popup::close_all(&self.gui.ctx);
            (self.revealed, self.hide_at) = (false, None);
            self.glow_since = Some(Instant::now());
            self.toasts.clear();
            self.toasts.push("mode", message("Controlling Mac — press {0} to return", &[&self.release_name]));
        } else {
            self.glow_since = None;
            self.toasts.clear();
            if self.focused {
                self.toasts.push("mode", tr("View — keyboard and mouse back on laptop"));
            }
        }
        self.sync_text_input(); // Stop local text input while controlling the Mac.
        self.sync_grips(); // Give screen edges to the Mac too.
        self.ui_dirty = true;
        self.update_title();
        log::info!("mode: {}", if on { "control" } else { "view" });
    }

    /// Toggle the header menu with F10 and dismiss open popups.
    fn show_menu(&mut self, open: bool) {
        if !open {
            egui::Popup::close_all(&self.gui.ctx);
        } else if !self.control && self.dialog.is_none() {
            menu::open(&self.gui.ctx);
            if self.fullscreen {
                (self.revealed, self.hide_at) = (true, None);
            }
        }
    }

    /// Reveal the full-screen toolbar at the top in View only.
    fn reveal_header(&mut self, x: f32, y: f32) {
        let p = self.to_points(x, y);
        // Keep a hovered banner button stationary.
        if self.fullscreen
            && !self.opts.pin_header
            && !self.revealed
            && !self.control
            && self.dialog.is_none()
            && p.y <= REVEAL_ZONE
            && !self.banner_buttons.iter().any(|b| b.expand(4.0).contains(p))
        {
            (self.revealed, self.hide_at) = (true, None);
            self.ui_dirty = true;
        }
    }

    /// Delay hiding the toolbar while it or its menu is active.
    fn hide_header(&mut self) {
        if !self.revealed {
            return;
        }
        let over = self.pointer_in && self.to_points(self.mouse.0, self.mouse.1).y <= theme::HEADER_HEIGHT;
        if over || egui::Popup::is_any_open(&self.gui.ctx) {
            self.hide_at = None;
            return;
        }
        let at = *self.hide_at.get_or_insert_with(|| Instant::now() + HIDE_DELAY);
        if Instant::now() >= at {
            (self.revealed, self.hide_at) = (false, None);
            self.ui_dirty = true;
        }
    }

    /// Prevent stuck keys and buttons on the Mac.
    fn release_all(&mut self) {
        if self.kbd.clear() {
            self.send(self.kbd.report());
        }
        if self.buttons != 0 {
            self.buttons = 0;
            self.send_mouse(0, 0);
        }
        self.swallow_button = None;
    }

    /// Freeze and dim the last video frame when background decoding is disabled.
    fn freeze(&mut self) -> bool {
        let frozen = self.opts.freeze_unfocused && !self.focused && self.has_frame && self.mini.is_none();
        self.grabber.shared.paused.store(frozen, Ordering::Relaxed);
        if frozen != self.frozen_at.is_some() {
            self.frozen_at = frozen.then(Instant::now);
            log::debug!("video {}", if frozen { "paused while unfocused" } else { "resumed" });
            self.ui_dirty = true;
        }
        let light = match self.frozen_at {
            Some(at) => {
                let t = (at.elapsed().as_secs_f64() / settings::DIM_SECONDS).min(1.0) as f32;
                1.0 - (1.0 - DIMMED) * t * t * (3.0 - 2.0 * t) // Ease both ends.
            }
            None => 1.0,
        };
        let changed = light != self.light;
        self.light = light;
        changed
    }

    /// Taskbar and task switcher title. Detailed status stays in the header.
    fn update_title(&mut self) {
        let title = if self.control {
            message("bluekvm — Control — {0} to return", &[&self.release_name])
        } else if self.mini.is_some() {
            tr("bluekvm — Mini window").to_string()
        } else {
            tr("bluekvm — View").to_string()
        };
        if title != self.title {
            let _ = self.window.set_title(&title);
            self.title = title;
        }
    }

    // Mini window

    /// Shrink the same window to a fixed width, hide the header and preserve normal placement for restoration.
    fn set_mini(&mut self, on: bool) {
        if on == self.mini.is_some() {
            return;
        }
        if on {
            self.set_control(false);
            self.dialog = None;
            egui::Popup::close_all(&self.gui.ctx);
            let (maximized, fullscreen) = (self.maximized, self.fullscreen);
            if fullscreen {
                self.set_fullscreen(false);
            }
            if maximized {
                let _ = self.window.restore();
            }
            if maximized || fullscreen {
                self.window.sync(); // Read the restored bounds.
            }
            let (size, position) = (self.window.size(), self.window.position());
            self.mini = Some(Before { size, position, maximized, fullscreen });
            let scale = self.pixels_per_point() / self.window.pixel_density().max(0.5); // Convert points to window units.
            let small = mini_size(self.frame_size, scale);
            let _ = self.window.set_minimum_size(small.0, small.1);
            let _ = self.window.set_size(small.0, small.1);
            if self.wayland() {
                self.hint_on_top_once();
            } else {
                let margin = (MINI_MARGIN * scale).round() as i32;
                let corner = self.window.get_display().and_then(|d| d.get_usable_bounds()).ok();
                if let Some((x, y)) = self.mini_at.or(corner.map(|b| mini_corner(b, small, margin))) {
                    self.window.set_position(WindowPos::Positioned(x), WindowPos::Positioned(y));
                }
                self.set_on_top(true);
            }
            self.sync_rate();
        } else {
            let Some(before) = self.mini.take() else { return };
            self.sync_rate();
            self.mini_hint = None;
            if !self.wayland() {
                self.set_on_top(false);
                self.mini_at = Some(self.window.position());
            }
            // Set the size before the minimum to avoid an intermediate resize.
            let _ = self.window.set_size(before.size.0, before.size.1);
            let _ = self.window.set_minimum_size(MIN_WINDOW.0, MIN_WINDOW.1);
            if !self.wayland() {
                let (x, y) = before.position;
                self.window.set_position(WindowPos::Positioned(x), WindowPos::Positioned(y));
            }
            if before.maximized {
                let _ = self.window.maximize();
            }
            if before.fullscreen {
                self.set_fullscreen(true);
            }
        }
        log::info!("mini window: {}", if on { "yes" } else { "no, restored previous window" });
        // Accept the first click even when another application has focus.
        sdl3::hint::set("SDL_MOUSE_FOCUS_CLICKTHROUGH", if on { "1" } else { "0" });
        if let Some(a) = self.aspect.as_mut() {
            let (w, h) = self.window.size();
            a.reset((w as i32, h as i32));
        }
        self.mini_hover = false;
        self.gui.pointer_gone();
        self.layout();
        self.update_title();
        self.sync_grips();
        self.ui_dirty = true;
    }

    /// Explain how to pin the window once on Wayland.
    fn hint_on_top_once(&mut self) {
        if crate::config::load().get(MINI_HINT_KEY).and_then(|v| v.as_bool()) == Some(true) {
            return;
        }
        self.mini_hint = Some(Instant::now() + MINI_HINT);
        if let Err(e) = crate::config::set(MINI_HINT_KEY, true.into()) {
            log::warn!("failed to save mini window hint flag: {e}");
        }
    }

    /// Fade controls with pointer presence and expire the initial hint.
    fn watch_mini(&mut self) {
        if self.mini.is_none() {
            return;
        }
        let hover = self.mini_hovered();
        if hover != self.mini_hover {
            self.mini_hover = hover;
            self.ui_dirty = true;
        }
        if self.mini_hint.is_some_and(|until| Instant::now() >= until) {
            self.mini_hint = None;
            self.ui_dirty = true;
        }
    }

    /// Check screen coordinates on Windows because dragging can suppress enter and leave events.
    fn mini_hovered(&self) -> bool {
        #[cfg(windows)]
        {
            let (mut x, mut y) = (0.0, 0.0);
            unsafe { sdl3::sys::mouse::SDL_GetGlobalMouseState(&mut x, &mut y) };
            let (left, top) = self.window.position();
            let (w, h) = self.window.size();
            (left as f32..(left + w as i32) as f32).contains(&x) && (top as f32..(top + h as i32) as f32).contains(&y)
        }
        #[cfg(not(windows))]
        self.pointer_in
    }

    /// Request topmost placement directly on Windows and X11. Wayland delegates this to the compositor.
    fn set_on_top(&self, on: bool) {
        if !unsafe { sdl3::sys::video::SDL_SetWindowAlwaysOnTop(self.window.raw(), on) } {
            log::debug!("failed to keep window on top: {}", sdl3::get_error());
        }
    }

    fn wayland(&self) -> bool {
        self.video.current_video_driver() == "wayland"
    }

    // Settings

    /// Apply changes immediately and persist them.
    fn change(&mut self, key: &'static str) {
        for k in settings::keys(key) {
            let value = settings::value_of(&self.opts, k).map(|v| v.to_string()).unwrap_or_default();
            log::info!("setting {k}: {value}");
        }
        if let Err(e) = settings::save(&self.opts, key) {
            log::warn!("could not save setting: {e}"); // A failed save still leaves the current session updated.
        }
        match key {
            "language" => {
                crate::i18n::select(self.opts.language);
                self.update_title();
            }
            "release_key" => {
                (self.release_scancode, self.release_name) = settings::release_key(self.opts.release_key);
                self.host = HostKey::default(); // The previous switch key might still be held.
            }
            "quality" => {
                self.grabber.reconfigure(self.opts.size, self.opts.fps);
                self.sync_rate();
            }
            "max_fps" => self.sync_rate(),
            "scale" => self.renderer.set_sharp(self.opts.scale == "sharp"),
            "mute" => self.audio.set(!self.opts.mute),
            "verbose" => crate::logger::set_verbose(self.opts.verbose),
            "keyboard_type" => self.link.set_keyboard_type(self.opts.keyboard_type),
            "lock_with_laptop" => self.sync_lock(),
            // Persist Shift if enabling the feature required a fallback key.
            "stay_awake" => {
                if let Err(e) = settings::save(&self.opts, "stay_awake_key") {
                    log::warn!("could not save setting: {e}");
                }
            }
            "fullscreen" => {} // Only used at startup.
            // Update content geometry and retract an unpinned header.
            "pin_header" => {
                (self.revealed, self.hide_at) = (false, None);
                self.layout();
            }
            _ => {}
        }
        self.ui_dirty = true;
    }

    /// Use a lower decode rate for the mini window.
    fn sync_rate(&mut self) {
        let rate = if self.mini.is_some() {
            mini::RATE
        } else if self.opts.max_fps < self.opts.fps {
            self.opts.max_fps
        } else {
            0
        };
        self.grabber.shared.rate.store(rate, Ordering::Relaxed);
    }

    fn set_fullscreen(&mut self, on: bool) {
        let _ = self.window.set_fullscreen(on);
        self.fullscreen = on;
        (self.revealed, self.hide_at) = (false, None);
        self.layout(); // Reserve space for the header or overlay it.
        if let Some(a) = self.aspect.as_mut() {
            let (w, h) = self.window.size();
            a.reset((w as i32, h as i32));
        }
    }

    /// Open the log and screenshot directory in the system file manager.
    fn open_log_folder(&mut self) {
        let folder = crate::config::state_dir();
        let program = if cfg!(windows) { "explorer" } else { "xdg-open" };
        match std::process::Command::new(program).arg(&folder).spawn() {
            Ok(mut child) => {
                log::info!("log folder: {program} {}", folder.display());
                // Wait off the UI thread because Explorer may live as long as the folder window.
                let _ = std::thread::Builder::new().name("open".into()).spawn(move || child.wait());
            }
            Err(e) => {
                log::warn!("could not open log folder with {program}: {e}");
                self.toasts.push("folder", message("Could not open folder with {0}: {1}", &[&program, &e]));
            }
        }
    }

    /// Copy a diagnostic summary without reading local files or copying UI text.
    fn copy_report(&mut self) {
        let performance = self.metrics.as_ref().and_then(Metrics::performance);
        let text = ui::report::text(&self.facts(), &self.opts, performance);
        let result = self.gui.clipboard.as_ref().map(|c| c.set_clipboard_text(&text));
        self.copy_confirmation.record(CopyKind::Report, &result, Instant::now());
        match result {
            Some(Ok(())) => log::info!("copied report ({} lines)", text.lines().count()),
            Some(Err(e)) => log::warn!("could not copy report: {e}"),
            None => log::warn!("cannot copy report without a clipboard"),
        }
    }

    // Keyboard navigation.

    /// Handle switch commands locally and route other keys according to the control mode.
    fn on_key(
        &mut self,
        scancode: Option<Scancode>,
        keycode: Option<Keycode>,
        keymod: Mod,
        down: bool,
        repeat: bool,
        at: Duration,
    ) {
        let code = scancode.map_or(0, |s| s as i32);
        if code == self.release_scancode as i32 {
            self.on_host_key(down, at);
            return;
        }
        if let Some(scancode) = scancode {
            // Only letters form commands. Consume all other chord keys locally.
            if down && !repeat && self.host.chord(scancode) {
                let now = self.now();
                if let Some(command) = letter(Some(scancode)).and_then(|l| shortcuts::command(l, &now)) {
                    self.apply(command);
                }
                return;
            }
            if (repeat || !down) && self.host.swallows(scancode, down) {
                return;
            }
        }
        if !self.control {
            if down {
                self.on_local_key(scancode, keycode, keymod, repeat);
            } else {
                self.gui.key(keycode, keymod, false, false);
            }
            return;
        }
        let mut code = code;
        if self.opts.swap_alt_cmd
            && let Some((_, to)) = SWAP_ALT_CMD.iter().find(|(from, _)| *from as i32 == code)
        {
            code = *to as i32;
        }
        if !(1..=hid::MOD_LAST as i32).contains(&code) {
            return; // Ignore non-keyboard usages such as laptop brightness controls.
        }
        let changed = if down { self.kbd.press(code as u8) } else { self.kbd.release(code as u8) };
        if changed {
            self.send(self.kbd.report());
        }
    }

    /// Switch input on release. Pressing during automatic typing cancels it and consumes the tap.
    fn on_host_key(&mut self, down: bool, at: Duration) {
        if down {
            if self.host.press(at) && self.typist.is_some() {
                self.host.used = true;
                self.apply(Command::TypeText(false));
            }
            return;
        }
        let (held, used, hint) = (self.host.down.map(|d| at.saturating_sub(d)), self.host.used, self.host.hint);
        let tap = self.host.release(at);
        if let Some(held) = held {
            let what = match (tap, used) {
                (true, _) => "tap",
                (false, true) => "with a letter or click",
                (false, false) => "hold",
            };
            log::debug!("switch key: {what}, {} ms", held.as_millis());
        }
        if tap {
            self.apply(Command::Control(!self.control));
        }
        self.window.set_keyboard_grab(self.control); // Update the grab if the mode changed during the chord.
        self.ui_dirty |= hint; // Clear the hint.
    }

    /// In View, dispatch shortcuts before passing unused events to egui. Give dialogs and text fields priority.
    fn on_local_key(&mut self, scancode: Option<Scancode>, keycode: Option<Keycode>, keymod: Mod, repeat: bool) {
        if self.mini.is_some() {
            return; // Keep ordinary keys available to the active application.
        }
        // Detect ANSI or ISO using the key beside Left Shift.
        if self.dialog == Some(Dialog::Setup(Step::Keyboard))
            && !repeat
            && let Some(kind) = keyboard_type_beside_shift(scancode)
        {
            log::info!(
                "key next to Left Shift: {}. Keyboard type: {}",
                if kind == "iso" { "\\ |" } else { "Z" },
                kind.to_uppercase()
            );
            self.beside_shift = Some(kind);
            if let Some(choice) = hid::KEYBOARD_TYPES.iter().position(|k| k.0 == kind) {
                self.apply(Command::Set { key: "keyboard_type", choice });
            }
            return;
        }
        let to_gui = self.dialog.is_some() || self.gui.wants_text();
        let popup = egui::Popup::is_any_open(&self.gui.ctx);
        if let Some(command) = shortcut(keycode, repeat, to_gui, popup, self.fullscreen) {
            self.apply(command);
        } else {
            self.gui.key(keycode, keymod, true, repeat);
        }
    }

    // Mouse input

    /// Continue a Mac drag over local controls so its release reaches the correct target.
    fn mac_has_mouse(&self, x: f32, y: f32) -> bool {
        self.control && (self.buttons != 0 || !self.ui_contains(x, y))
    }

    fn on_button(&mut self, button: MouseButton, down: bool, x: f32, y: f32) {
        // A click consumes the current switch key press.
        if down && self.host.down.is_some() {
            self.host.used = true;
        }
        if button == MouseButton::Right
            && down
            && self.buttons == 0
            && (self.mini.is_some() || self.grip_at(x, y) == HitTestResult::Draggable)
        {
            // Right-click the title or mini window for system window actions.
            log::debug!("window menu");
            unsafe { sdl3::sys::video::SDL_ShowWindowSystemMenu(self.window.raw(), x as i32, y as i32) };
            return;
        }
        if !down && self.swallow_button == Some(button) {
            self.swallow_button = None; // The Mac never saw this press.
            return;
        }
        if !self.mac_has_mouse(x, y) {
            // Route both edges of a local click to the UI.
            if self.ui_contains(x, y) || !down {
                let p = self.to_points(x, y);
                self.gui.button(p, button, down);
            } else if button == MouseButton::Left {
                // Enter Control and position the pointer without sending the initial click.
                self.apply(Command::Control(true));
                if self.control {
                    self.swallow_button = Some(MouseButton::Left);
                    self.abs_pos = self.to_mac(x, y);
                    self.mouse_dirty = true;
                }
            }
            return;
        }
        let bit = match button {
            MouseButton::Left => 0x01,
            MouseButton::Right => 0x02,
            MouseButton::Middle => 0x04,
            MouseButton::X1 => 0x08,
            MouseButton::X2 => 0x10,
            MouseButton::Unknown => return,
        };
        if !down && self.buttons & bit == 0 {
            return; // The button was pressed over local controls.
        }
        self.abs_pos = self.to_mac(x, y);
        self.buttons = if down { self.buttons | bit } else { self.buttons & !bit };
        self.send_mouse(0, 0);
    }

    /// SDL accumulates fractional trackpad steps. Let macOS apply its own natural scrolling preference.
    fn on_wheel(&mut self, x: i32, y: i32, flipped: bool) {
        let (dx, dy) = if flipped { (-x, -y) } else { (x, y) };
        for (axis, delta) in [dx, dy].into_iter().enumerate() {
            let mut acc = self.wheel_acc[axis];
            if acc * (delta as f64) < 0.0 {
                acc = 0.0; // Discard the fractional remainder on direction changes.
            }
            self.wheel_acc[axis] = acc + delta as f64 * self.opts.wheel_scale;
        }
        let steps = self.wheel_acc.map(|v| v.trunc());
        if steps.iter().any(|s| *s != 0.0) {
            self.wheel_acc = [self.wheel_acc[0] - steps[0], self.wheel_acc[1] - steps[1]];
            let [pan, wheel] = steps.map(|s| s.clamp(-127.0, 127.0) as i8);
            log::debug!(
                "scroll: SDL ({x}, {y}){} → Mac wheel {wheel}, pan {pan}",
                if flipped { ", flipped" } else { "" }
            );
            self.send_mouse(wheel, pan);
        }
    }

    /// Map the video bounds to the Mac screen and clamp letterboxed positions to its edges.
    fn to_mac(&self, x: f32, y: f32) -> (u16, u16) {
        let (px, py) = self.to_pixels(x, y);
        let v = self.view;
        let max = hid::ABS_MAX as f64;
        let mx = (px as f64 - v.x as f64) * max / (v.w.max(2) - 1) as f64;
        let my = (py as f64 - v.y as f64) * max / (v.h.max(2) - 1) as f64;
        (mx.round().clamp(0.0, max) as u16, my.round().clamp(0.0, max) as u16)
    }

    fn send(&mut self, report: Report) {
        self.link.send(report);
        self.last_sent = Instant::now();
    }

    fn send_mouse(&mut self, wheel: i8, pan: i8) {
        self.send(hid::mouse_report(self.buttons, self.abs_pos.0, self.abs_pos.1, wheel, pan));
        self.mouse_dirty = false;
        self.last_mouse_sent = self.last_sent;
    }

    fn flush_mouse(&mut self) {
        if self.control && self.mouse_dirty && self.last_mouse_sent.elapsed() >= MOUSE_INTERVAL {
            self.send_mouse(0, 0);
        }
    }

    /// Tap a key now or after the link reconnects.
    fn wake_mac(&mut self) {
        if self.link.connected() {
            self.press_wake_key();
        } else {
            log::info!("wake Mac: connecting");
            self.wake_pending = Some(Instant::now());
            self.link.reconnect();
        }
    }

    /// Use the idle key or fall back to Shift.
    fn press_wake_key(&mut self) {
        if self.typist.is_some() {
            return; // A Shift tap could change case during typing.
        }
        self.finish_chord();
        let (usage, name) = match settings::stay_awake_key(self.opts.stay_awake_key) {
            (Some(usage), name) => (usage, name),
            (None, _) => WAKE_KEY,
        };
        self.kbd.press(usage);
        self.send(self.kbd.report());
        self.kbd.release(usage);
        self.send(self.kbd.report());
        log::info!("wake Mac: pressing {name}");
        self.toasts.push("wake", message("Sent {0} to wake the Mac display", &[&name]));
    }

    /// Queue a macOS shortcut while connected.
    fn press_mac_key(&mut self, key: MacKey) {
        if self.typist.is_some() {
            // A laptop lock request can interrupt automatic typing.
            log::info!("Mac shortcut {key:?}: stop typing first");
            self.finish_typing();
        }
        if !self.link.connected() {
            log::info!("Mac shortcut {key:?} skipped while disconnected");
            self.toasts.push("mac-key", tr(menu::OFFLINE));
            return;
        }
        self.finish_chord();
        self.release_all();
        let now = Instant::now();
        self.chord.extend(CHORD_STEPS.iter().zip(key.reports()).map(|(after, report)| (now + *after, report)));
        self.send_chord();
        log::info!("Mac shortcut: {key:?}");
        self.toasts.push("mac-key", menu::sent(key));
    }

    /// Save the displayed capture frame without window decoration.
    fn take_snapshot(&mut self) {
        let jpeg = matches!(self.video_state, VideoState::Running(_)).then(|| self.grabber.jpeg()).flatten();
        let Some(jpeg) = jpeg else {
            log::info!("screenshot unavailable without video");
            self.toasts.push("snapshot", tr(menu::NO_PICTURE));
            return;
        };
        self.flash_since = Some(Instant::now());
        self.snapshots.take(jpeg, snapshot::folder(), self.waker());
    }

    /// Wake the event loop for a completed snapshot or a laptop lock.
    fn waker(&self) -> impl Fn() + Send + 'static + use<> {
        let sender = self._sdl.event().map(|e| e.event_sender()).ok();
        let wake_event = self.wake_event;
        move || {
            if let Some(s) = &sender {
                let _ = s.push_event(Event::User {
                    timestamp: 0,
                    window_id: 0,
                    type_: wake_event,
                    code: 0,
                    data1: std::ptr::null_mut(),
                    data2: std::ptr::null_mut(),
                });
            }
        }
    }

    /// Publish completed images to the clipboard on the main thread and report the result.
    fn poll_snapshots(&mut self) {
        while let Some(shot) = self.snapshots.ready() {
            let copied = shot.image.and_then(|image| {
                let size = image.len();
                snapshot::copy(image).map(|()| size)
            });
            match (&shot.file, &copied) {
                (Ok(path), Ok(size)) => {
                    log::info!("Mac screenshot: {}, {} KB copied", path.display(), size / 1024)
                }
                (file, copied) => {
                    if let Err(e) = file {
                        log::warn!("could not save Mac screenshot: {e}");
                    }
                    if let Err(e) = copied {
                        log::warn!("could not copy Mac screenshot: {e}");
                    }
                }
            }
            self.toasts.push("snapshot", menu::snapshot_toast(shot.file.as_deref().ok(), copied.is_ok()));
            self.ui_dirty = true;
        }
    }

    /// Send the shortcut reports whose deadlines have passed.
    fn send_chord(&mut self) {
        while let Some(&(at, report)) = self.chord.front()
            && at <= Instant::now()
        {
            self.chord.pop_front();
            self.send(report);
        }
    }

    /// Finish the current chord before sending unrelated input.
    fn finish_chord(&mut self) {
        while let Some((_, report)) = self.chord.pop_front() {
            self.send(report);
        }
    }

    // Clipboard typing

    /// Plan keystrokes for the configured Mac input sources.
    fn start_typing(&mut self) {
        if self.typist.is_some() || self.dialog != Some(Dialog::TypeText) {
            return;
        }
        if !self.link.connected() {
            log::info!("typing unavailable while disconnected");
            return;
        }
        let layouts = settings::mac_layouts(self.opts.mac_layouts);
        let Some(plan) = self.type_form.plan(&layouts, self.opts.keyboard_type) else { return };
        let (current, other) = self.type_form.layouts(&layouts);
        let other = other.filter(|_| self.type_form.switch).map_or(String::new(), |l| format!(" ⇄ {}", l.name));
        let (speed, enter) = (self.type_form.speed, self.type_form.enter);
        log::info!(
            "typing: {} characters, layout {}{other}, {} switches, {} unsupported, ≈ {:.1} s{}{}",
            plan.total,
            current.name,
            plan.switches,
            plan.skipped.len(),
            plan.duration(speed).as_secs_f64(),
            if speed == Speed::Slow { ", slow" } else { "" },
            if enter { ", trailing Return" } else { "" },
        );
        self.finish_chord();
        self.release_all();
        self.send(KeyboardState::default().report());
        self.type_form.progress = Progress::Typing { done: 0, total: plan.total };
        let now = Instant::now();
        let next_at = now + speed.wait(Pause::Key);
        self.typist = Some(Typist { plan, sent: 0, next_at, speed, shown_at: now, enter, stopped: None });
        self.ui_dirty = true;
    }

    /// Send the next report at its deadline and periodically refresh progress.
    fn send_typing(&mut self) {
        let closed = self.dialog != Some(Dialog::TypeText);
        if closed && self.typist.as_ref().is_some_and(|t| t.stopped.is_none()) {
            self.stop_typing(End::Stopped);
        }
        if self.typist.is_some() && !self.link.connected() {
            self.end_typing(End::Lost);
            return;
        }
        let now = Instant::now();
        let Some(t) = self.typist.as_mut() else { return };
        if now < t.next_at {
            return;
        }
        let Some(&step) = t.plan.steps.get(t.sent) else {
            let end = t.stopped.unwrap_or(End::Done);
            self.end_typing(end);
            return;
        };
        t.sent += 1;
        t.next_at = now + t.speed.wait(step.pause);
        let (last, end) = (t.sent == t.plan.steps.len(), t.stopped.unwrap_or(End::Done));
        if let Progress::Typing { done, .. } = &mut self.type_form.progress
            && *done != step.done
            && now.duration_since(t.shown_at) >= PROGRESS_STEP
        {
            *done = step.done;
            (t.shown_at, self.ui_dirty) = (now, true);
        }
        self.send(step.report);
        if last {
            self.end_typing(end);
        }
    }

    /// Cancel pending characters while retaining required cleanup reports.
    fn stop_typing(&mut self, end: End) {
        let Some(t) = self.typist.as_mut() else { return };
        if t.stopped.is_some() {
            return;
        }
        t.plan.stop(t.sent);
        t.stopped = Some(end);
        let done = t.plan.steps[..t.sent].last().map_or(0, |s| s.done);
        log::info!("typing stopped after {done} of {} characters", t.plan.total);
        self.ui_dirty = true;
    }

    /// Show the outcome only if the dialog still represents this operation.
    fn end_typing(&mut self, end: End) {
        let Some(t) = self.typist.take() else { return };
        let done = t.plan.steps[..t.sent].last().map_or(0, |s| s.done);
        match end {
            End::Done => {
                log::info!("typing complete, {} characters{}", t.plan.total, if t.enter { " and Return" } else { "" })
            }
            End::Lost => log::info!("connection lost after typing {done} of {} characters", t.plan.total),
            End::Stopped => {} // Log when the operation stopped.
        }
        if matches!(self.type_form.progress, Progress::Typing { .. }) {
            let enter = t.enter && end == End::Done;
            self.type_form.progress = Progress::Finished { done, total: t.plan.total, enter, end };
        }
        self.ui_dirty = true;
    }

    /// Flush cleanup reports before closing the link.
    fn finish_typing(&mut self) {
        self.stop_typing(End::Stopped);
        while let Some(at) = self.typist.as_ref().map(|t| t.next_at) {
            std::thread::sleep(at.saturating_duration_since(Instant::now()));
            self.send_typing();
        }
    }

    /// After an idle interval, send the configured key or pointer movement to the connected Mac.
    fn keep_awake(&mut self) {
        let (usage, name) = settings::stay_awake_key(self.opts.stay_awake_key);
        let wiggle = self.opts.stay_awake_mouse;
        if !self.opts.stays_awake()
            || !self.link.connected()
            || self.typist.is_some()
            || self.buttons != 0
            || self.kbd.modifiers != 0
            || !self.kbd.keys.is_empty()
            || self.last_sent.elapsed().as_secs_f64() < settings::STAY_AWAKE_SECONDS
        {
            return;
        }
        if let Some(usage) = usage {
            self.kbd.press(usage);
            self.send(self.kbd.report());
            self.kbd.release(usage);
            self.send(self.kbd.report());
        }
        if wiggle {
            let (x, y) =
                (self.abs_pos.0.clamp(EDGE, hid::ABS_MAX - EDGE), self.abs_pos.1.clamp(EDGE, hid::ABS_MAX - EDGE));
            self.nudge = self.nudge % 2 + 1; // Move away from the previous position on each tick.
            let x = if x < hid::ABS_MAX / 2 { x + self.nudge * NUDGE } else { x - self.nudge * NUDGE };
            self.send(hid::mouse_report(0, x, y, 0, 0));
        }
        log::debug!("keep awake: key {name}, pointer {}", if wiggle { "moved" } else { "unchanged" });
    }

    /// Watch laptop session events only while synchronized locking is enabled.
    fn sync_lock(&mut self) {
        let wanted = self.bt && self.opts.lock_with_laptop;
        if wanted != self.lock.is_some() {
            self.lock = wanted.then(|| lock::Watcher::start(&self.window, self.waker()));
        }
    }

    /// Send Control + Command + Q on laptop lock or suspend.
    fn watch_lock(&mut self) {
        while let Some(event) = self.lock.as_ref().and_then(lock::Watcher::take) {
            let what = match event {
                lock::Event::Locked => "laptop locked",
                lock::Event::Sleep(delay) => {
                    self.sleep_delay = Some(delay);
                    "laptop going to sleep"
                }
            };
            if self.locked_at.is_some_and(|at| at.elapsed() < LOCK_AGAIN) {
                log::info!("{what}: Mac already locked");
            } else if !self.link.connected() {
                log::info!("{what}: cannot lock an offline Mac");
            } else {
                log::info!("{what}: locking Mac");
                self.locked_at = Some(Instant::now());
                self.apply(Command::MacKey(MacKey::Lock));
            }
        }
        if self.chord.is_empty() {
            self.sleep_delay = None; // The lock shortcut was sent. Release the suspend delay.
        }
    }

    /// Lock the connected Mac before closing the link when requested.
    fn lock_on_close(&mut self) {
        if !self.opts.lock_on_close || !self.link.connected() {
            return;
        }
        log::info!("closing window and locking Mac");
        self.apply(Command::MacKey(MacKey::Lock));
        while let Some(&(at, _)) = self.chord.front() {
            std::thread::sleep(at.saturating_duration_since(Instant::now()));
            self.send_chord();
        }
    }

    // Rendering

    /// Fit the video within the available rectangle while preserving aspect ratio.
    fn layout(&mut self) {
        let (w, h) = self.renderer.size();
        let top = self.header_pixels().min(h.saturating_sub(1));
        let area = (w.max(1), (h - top).max(1));
        let mut v = fit(self.frame_size, area);
        if area.0 - v.w <= 2 && area.1 - v.h <= 2 {
            v = View { x: 0, y: 0, w: area.0, h: area.1 }; // Absorb rounding differences of a pixel or two.
        }
        v.y += top;
        if v != self.view {
            self.view = v;
            self.ui_dirty = true;
        }
        #[cfg(windows)]
        crate::win::set_aspect(self.frame_size, self.extra());
    }

    // Pairing.

    /// Start Windows pairing through the link or launch the elevated Linux pairing helper.
    fn start_pairing(&mut self) {
        self.pair_result = None;
        if self.link.can_repair() {
            log::info!("pair again");
            if self.fullscreen {
                self.set_fullscreen(false); // Full screen may obscure the Windows pairing prompt.
            }
            self.link.repair();
            self.repair_since = Some(Instant::now());
            self.ui_dirty = true;
            return;
        }
        if self.pairing.is_some() || !self.bt || self.no_new_privs {
            return;
        }
        log::info!("pairing");
        if self.fullscreen {
            self.set_fullscreen(false); // GNOME can hide the authentication prompt in full screen.
        }
        self.link.stop();
        self.link = Box::new(crate::link::NullLink(LinkState::Connecting));
        // The helper's unstructured stderr may echo a code. The wizard gets failures over stdout.
        let started = self.pair_command().stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::null()).spawn();
        let mut child = match started {
            Ok(child) => child,
            Err(e) => {
                log::warn!("could not start pairing: {e}");
                self.pair_result = Some(Err(format!("could not start pkexec: {e}")));
                self.restart_link();
                return;
            }
        };
        let shared = Arc::new(Mutex::new(PairShared {
            state: crate::link::Pairing::Password,
            since: None,
            outcome: None,
            exit: None,
        }));
        let (stdin, out, lines) = (child.stdin.take(), child.stdout.take(), shared.clone());
        let sender = self._sdl.event().map(|e| e.event_sender()).ok();
        let wake_event = self.wake_event;
        let wake = move || {
            if let Some(s) = &sender {
                let _ = s.push_event(Event::User {
                    timestamp: 0,
                    window_id: 0,
                    type_: wake_event,
                    code: 0,
                    data1: std::ptr::null_mut(),
                    data2: std::ptr::null_mut(),
                });
            }
        };
        let _ = std::thread::Builder::new().name("pair".into()).spawn(move || {
            use std::io::BufRead;
            for line in out.into_iter().flat_map(|out| std::io::BufReader::new(out).lines().map_while(Result::ok)) {
                let line = line.trim();
                if line.is_empty() {
                    continue;
                }
                let parsed = PairLine::parse(line);
                log::info!("pairing: {}", pairing_event(parsed.as_ref()));
                if let Some(parsed) = parsed {
                    lines.lock().unwrap().take(parsed);
                }
                wake();
            }
            let code = child.wait().ok().and_then(|s| s.code()).unwrap_or(-1);
            lines.lock().unwrap().exit = Some(code);
            wake();
        });
        self.pairing = Some(Pairing { shared, stdin, with_code: false, canceled: false });
        self.ui_dirty = true;
    }

    /// Use the production pairing helper unless a test supplied a replacement.
    fn pair_command(&self) -> std::process::Command {
        if let Some((program, args)) = self.pair_program.split_first() {
            let mut command = std::process::Command::new(program);
            command.args(args);
            return command;
        }
        let exe = std::env::current_exe().map(|p| p.display().to_string()).unwrap_or_else(|_| "bluekvm".into());
        let mut command = std::process::Command::new("pkexec");
        command.args([exe.as_str(), "pair", "--ui", "--keyboard-type", self.opts.keyboard_type]);
        command
    }

    /// Allow statecheck to substitute a pairing helper.
    pub fn pair_with(&mut self, command: Vec<String>) {
        self.pair_program = command;
    }

    /// Send a code, passkey request or cancellation to the helper's stdin.
    fn answer_pairing(&mut self, answer: PairAnswer) {
        use std::io::Write;
        let Some(p) = self.pairing.as_mut() else { return };
        match answer {
            PairAnswer::Passkey(_) => {
                log::info!("pairing: Mac passkey entered in window");
                p.shared.lock().unwrap().state = crate::link::Pairing::Waiting; // Wait for the Mac's response.
            }
            PairAnswer::WithCode => {
                log::info!("pairing with passkey");
                p.with_code = true;
            }
            PairAnswer::Cancel => {
                log::info!("pairing canceled in window");
                p.canceled = true;
            }
        }
        let sent = p.stdin.as_mut().map(|stdin| writeln!(stdin, "{answer}").and_then(|()| stdin.flush()));
        if let Some(Err(e)) = sent {
            log::warn!("could not respond to pairing request: {e}");
        }
    }

    /// Resume the link using the new pairing or the previous configuration.
    fn poll_pairing(&mut self) {
        let exit = self.pairing.as_ref().and_then(|p| p.shared.lock().unwrap().exit);
        let Some(code) = exit else { return };
        let Some(p) = self.pairing.take() else { return };
        let outcome = p.shared.lock().unwrap().outcome.clone();
        log::info!("pairing finished: exit code {code}");
        self.pair_result = match outcome {
            Some(Ok(_)) => Some(Ok(())),
            _ if p.canceled => None,
            Some(Err(why)) => Some(Err(why)),
            // Exit 126 means a dismissed prompt and 127 means elevation failed.
            None if code == 126 => Some(Err(tr("pairing did not start. Administrator password required.").into())),
            None if code == 127 => Some(Err(tr("administrator access denied").into())),
            None => Some(Err(format!("bluekvm pair exited with code {code}"))),
        };
        self.restart_link();
    }

    /// Notice pairing completed in a Linux terminal while the viewer was open.
    fn watch_host(&mut self) {
        if !cfg!(target_os = "linux") || self.pairing.is_some() || !self.bt || self.host_checked.elapsed() < HOST_CHECK
        {
            return;
        }
        self.host_checked = Instant::now();
        if self.link.paired() && !matches!(self.link_state, LinkState::NotPaired | LinkState::Unpaired(_)) {
            return;
        }
        let host = crate::config::load().get("host").and_then(|v| v.as_str()).map(str::to_owned);
        if host.is_some() && host != self.config_host {
            log::info!("Mac paired from terminal. New device in config.json: {}", host.as_deref().unwrap_or_default());
            self.restart_link();
        }
    }

    /// Reload the configured Mac after a pairing attempt.
    fn restart_link(&mut self) {
        #[cfg(target_os = "linux")]
        {
            self.link.stop();
            let host = crate::config::load().get("host").and_then(|v| v.as_str()).map(str::to_owned);
            self.link = match crate::bt::BluetoothLink::start(host.as_deref(), self.opts.keyboard_type) {
                Ok(link) => Box::new(link),
                Err(e) => Box::new(crate::link::NullLink(LinkState::Error(e))),
            };
            self.config_host = host;
        }
        self.ui_dirty = true;
    }

    // Diagnostics

    /// When enabled, save a capture frame at each snapshot interval.
    fn snapshot(&mut self) {
        if !self.opts.verbose || !self.has_frame || self.frozen_at.is_some() || Instant::now() < self.snapshot_at {
            return;
        }
        self.snapshot_at = Instant::now() + Duration::from_secs_f64(settings::SNAPSHOT_SECONDS);
        self.grabber.snapshot(crate::config::state_dir().join("mac"));
    }

    /// Report throughput and metrics every ten seconds while diagnostics are active.
    fn frame_stats(&mut self) {
        let elapsed = self.stats_at.elapsed();
        if elapsed < FRAME_STATS_INTERVAL {
            return;
        }
        let s = &self.grabber.shared;
        let now = [
            s.received.load(Ordering::Relaxed),
            s.fresh.load(Ordering::Relaxed),
            self.steps.shown.load(Ordering::Relaxed),
        ];
        let t = elapsed.as_secs_f64();
        let rate = |i: usize| (now[i] - self.stats_from[i]) as f64 / t;
        let (n, total, worst) = self.stats_draws;
        log::debug!(
            "Mac video over {t:.0} s: {:.1} fps captured, {:.1} new, {:.1} displayed, render time {:.1} ms average, {:.1} ms max",
            rate(0),
            rate(1),
            rate(2),
            total / n.max(1) as f64 * 1000.0,
            worst * 1000.0
        );
        if let Some(m) = &self.metrics {
            let lines = m.lines();
            if !lines.is_empty() {
                log::debug!("metrics: {}", lines.join("; ").replace(crate::metrics::NBSP, " "));
            }
        }
        (self.stats_at, self.stats_from, self.stats_draws) = (Instant::now(), now, (0, 0.0, 0.0));
    }
}

impl Drop for App {
    fn drop(&mut self) {
        self.audio.set(false);
    }
}

/// View shortcuts handle full screen and menus unless a local widget owns the key.
fn shortcut(keycode: Option<Keycode>, repeat: bool, to_gui: bool, popup: bool, fullscreen: bool) -> Option<Command> {
    if to_gui {
        return None;
    }
    if keycode == Some(Keycode::F10) {
        return (!repeat).then_some(Command::Menu(!popup));
    }
    if popup {
        return None;
    }
    match keycode {
        Some(Keycode::Escape) if fullscreen => Some(Command::Fullscreen(false)),
        Some(Keycode::F11) if !repeat => Some(Command::Fullscreen(!fullscreen)),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const COPY_OK: Option<Result<(), ()>> = Some(Ok(()));

    #[test]
    fn copy_confirmation_tracks_only_the_latest_kind() {
        let mut confirmation = CopyConfirmation::default();
        let mut now = Instant::now();
        assert_eq!(confirmation.current(now), None);
        for kind in [CopyKind::Report, CopyKind::PairCommand, CopyKind::Report] {
            confirmation.record(kind, &COPY_OK, now);
            now += Duration::from_secs(1);
            assert_eq!(confirmation.current(now), Some(kind));
        }
        assert_eq!(confirmation.current(now + Duration::from_secs(1)), None);
    }

    #[test]
    fn copy_confirmation_clears_on_failed_retry() {
        let mut confirmation = CopyConfirmation::default();
        let now = Instant::now();
        for kind in [CopyKind::Report, CopyKind::PairCommand] {
            for failure in [Some(Err(())), None] {
                confirmation.record(kind, &COPY_OK, now);
                assert_eq!(confirmation.current(now), Some(kind));
                confirmation.record(kind, &failure, now);
                assert_eq!(confirmation.current(now), None);
            }
        }
    }

    #[test]
    fn shortcuts() {
        let (f, q, s) = (Some(Keycode::F), Some(Keycode::Q), Some(Keycode::S));
        let (f11, esc, f10) = (Some(Keycode::F11), Some(Keycode::Escape), Some(Keycode::F10));
        assert_eq!(shortcut(f11, false, false, false, false), Some(Command::Fullscreen(true)));
        assert_eq!(shortcut(f11, false, false, false, true), Some(Command::Fullscreen(false)));
        assert_eq!(shortcut(esc, false, false, false, true), Some(Command::Fullscreen(false)));
        assert_eq!(shortcut(esc, false, false, false, false), None, "egui handles Esc in a dialog");
        assert_eq!(shortcut(f11, true, false, false, false), None, "key repeat");
        // Individual letters are inert without the switch key.
        for letter in [f, q, s] {
            assert_eq!(shortcut(letter, false, false, false, false), None);
        }
        // F10 toggles the menu.
        assert_eq!(shortcut(f10, false, false, false, true), Some(Command::Menu(true)));
        assert_eq!(shortcut(f10, false, false, true, true), Some(Command::Menu(false)));
        assert_eq!(shortcut(f10, true, false, false, false), None, "F10 repeat");
        // Escape dismisses the menu before leaving full screen.
        for keycode in [f11, esc] {
            assert_eq!(shortcut(keycode, false, false, true, true), None);
        }
        // Reserve keys for the active modal or text field.
        for keycode in [f11, esc, f10] {
            assert_eq!(shortcut(keycode, false, true, false, true), None);
        }
    }

    /// Classify taps and holds by event time, even when the event loop is busy.
    #[test]
    fn host_key_tap_hold_letter() {
        let ms = Duration::from_millis;
        let mut k = HostKey::default();
        // A short tap toggles input without showing the hint.
        assert!(k.press(ms(1000)));
        assert!(!k.hold(ms(1399)));
        assert!(k.release(ms(1150)), "0.15 s counts as a tap");
        // A long hold shows the hint until release and leaves input unchanged.
        assert!(k.press(ms(2000)));
        assert_eq!(k.hint_at(), Some(ms(2400)));
        assert!(!k.hold(ms(2399)));
        assert!(k.hold(ms(2400)) && k.hint);
        assert!(!k.hold(ms(2600)), "Overlay already visible");
        assert!(!k.release(ms(3000)));
        assert!(!k.hint && k.hint_at().is_none());
        // A delayed event batch must preserve the original hold duration.
        assert!(k.press(ms(4000)));
        assert!(!k.release(ms(4400)));
        // A command chord consumes the tap.
        assert!(k.press(ms(5000)));
        assert!(k.chord(Scancode::F));
        assert!(k.swallows(Scancode::F, true), "repeated letter");
        assert_eq!(k.hint_at(), None);
        assert!(!k.hold(ms(5600)) && !k.hint);
        assert!(!k.release(ms(5100)), "Quick press with a letter");
        assert!(k.swallows(Scancode::F, false), "Letter released after switch key");
        assert!(!k.swallows(Scancode::F, false), "State cleared");
        // A letter pressed after the hint appears keeps it visible until release.
        assert!(k.press(ms(6000)));
        assert!(k.hold(ms(6500)));
        assert!(k.chord(Scancode::M));
        assert!(k.hint && !k.release(ms(7000)));
        assert!(k.swallows(Scancode::M, false));
        // Ignore keys and repeats that predate the switch press.
        assert!(!k.chord(Scancode::F));
        assert!(k.press(ms(8000)));
        assert!(!k.swallows(Scancode::Up, true), "Previously held arrow continues to repeat");
        assert!(k.release(ms(8100)), "Tapping still works");
        // Repeated downs preserve the original timestamp.
        assert!(k.press(ms(9000)));
        assert!(!k.press(ms(9300)));
        assert!(!k.release(ms(9450)), "Held for 0.45 s");
        // Ignore a release whose press occurred outside the window.
        assert!(!k.release(ms(10_000)));
        // Recover when a chord release is missed.
        assert!(k.press(ms(11_000)) && k.chord(Scancode::Q));
        assert!(!k.release(ms(11_100)));
        assert!(!k.chord(Scancode::Q));
        assert!(!k.swallows(Scancode::Q, false));
    }

    #[test]
    fn letters_by_place() {
        assert_eq!(letter(Some(Scancode::A)), Some('A'));
        assert_eq!(letter(Some(Scancode::F)), Some('F'));
        assert_eq!(letter(Some(Scancode::Z)), Some('Z'));
        assert_eq!(letter(Some(Scancode::_1)), None);
        assert_eq!(letter(Some(Scancode::Escape)), None);
        assert_eq!(letter(None), None);
    }

    #[test]
    fn aspect_leaves_out_header() {
        let (content, desktop) = ((1920, 1080), (2560, 1440));
        // Horizontal resizing preserves 16:9 plus the header.
        assert_eq!(keep_aspect(Drag::Width, (1600, 900), content, desktop, (0, 46)), (1600, 946));
        // Exclude the header from the video height.
        assert_eq!(keep_aspect(Drag::Height, (1000, 720 + 46), content, desktop, (0, 46)), (1280, 766));
        // Respect minimum video size and available screen height.
        assert_eq!(keep_aspect(Drag::Corner, (300, 200), content, desktop, (0, 46)), (640, 406));
        assert_eq!(keep_aspect(Drag::Height, (4000, 3000), content, (1920, 1080), (0, 46)), (1838, 1080));
    }

    #[test]
    fn aspect_lock_while_dragging_side() {
        let (content, extra) = ((1920, 1080), (0, 46));
        let mut lock = AspectLock::new((1440, 856), (2560, 1440));
        // During a horizontal drag GNOME can keep reporting the initial height.
        assert_eq!(lock.resize((1500, 856), content, extra), (1500, 890));
        assert_eq!(lock.resize((1540, 856), content, extra), (1540, 912));
        // Honor GNOME's maximized bounds.
        assert_eq!(lock.resize((1920, 1032), content, extra), (1920, 1032));
    }

    fn grips(edges: bool) -> Grips {
        Grips {
            size: (1440.0, 856.0),
            header: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1440.0, 46.0))),
            controls: vec![egui::Rect::from_min_max(egui::pos2(8.0, 5.0), egui::pos2(224.0, 41.0))],
            edges,
            edge: EDGE_GRIP,
            corner: CORNER_GRIP,
        }
    }

    #[test]
    fn grips_drag_and_resize() {
        use HitTestResult as H;
        let g = grips(true);
        let at = |x, y| g.at(x, y);
        assert_eq!(at(700.0, 20.0), H::Draggable, "Empty area in title bar");
        assert_eq!(at(100.0, 20.0), H::Normal, "UI handles mode buttons");
        assert_eq!(at(700.0, 400.0), H::Normal, "image");
        assert_eq!(at(2.0, 400.0), H::ResizeLeft);
        assert_eq!(at(1437.0, 400.0), H::ResizeRight);
        assert_eq!(at(700.0, 2.0), H::ResizeTop, "Top edge resizes even over title bar");
        assert_eq!(at(700.0, 853.0), H::ResizeBottom);
        assert_eq!(at(2.0, 2.0), H::ResizeTopLeft);
        // Corners extend farther than the edge strip.
        assert_eq!(at(12.0, 853.0), H::ResizeBottomLeft);
        assert_eq!(at(1437.0, 845.0), H::ResizeBottomRight);
        assert_eq!(at(1430.0, 2.0), H::ResizeTopRight);
        assert_eq!(at(-1.0, 400.0), H::Normal, "Outside window");
        // Screen edges go to the Mac while the header remains draggable.
        let g = grips(false);
        assert_eq!(g.at(2.0, 400.0), H::Normal);
        assert_eq!(g.at(700.0, 2.0), H::Draggable);
        // Disable dragging in full screen and with an open menu.
        let g = Grips { header: None, ..grips(false) };
        assert_eq!(g.at(700.0, 20.0), H::Normal);
    }

    #[test]
    fn snapshot_flash_fades() {
        assert!((flash_strength(0.0) - 0.8).abs() < 1e-6);
        assert!(flash_strength(0.1) > flash_strength(0.2));
        assert!(
            flash_strength(0.1) - flash_strength(0.2) > flash_strength(0.2) - flash_strength(0.3),
            "Slows near the end"
        );
        assert_eq!(flash_strength(FLASH), 0.0);
    }

    #[test]
    fn mini_window() {
        use HitTestResult as H;
        // Scale a 400-point preview to physical pixels on Windows.
        assert_eq!(mini_size((1920, 1080), 1.0), (400, 225));
        assert_eq!(mini_size((1280, 720), 1.5), (600, 338));
        // Use the bottom right of the work area above the taskbar.
        let usable = sdl3::rect::Rect::new(0, 0, 1920, 1032);
        assert_eq!(mini_corner(usable, (400, 225), 24), (1496, 783));
        let second = sdl3::rect::Rect::new(1920, 0, 2560, 1400);
        assert_eq!(mini_corner(second, (600, 338), 36), (3844, 1026));
        // Only the mini toolbar background is draggable. Buttons and video remain clickable.
        let g = Grips {
            size: (400.0, 225.0),
            header: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(400.0, 40.0))),
            controls: vec![egui::Rect::from_min_max(egui::pos2(300.0, 5.0), egui::pos2(395.0, 35.0))],
            edges: false,
            edge: EDGE_GRIP,
            corner: CORNER_GRIP,
        };
        assert_eq!(g.at(100.0, 20.0), H::Draggable);
        assert_eq!(g.at(320.0, 20.0), H::Normal);
        assert_eq!(g.at(2.0, 200.0), H::Normal);
        assert_eq!(g.at(200.0, 120.0), H::Normal);
    }

    #[test]
    fn keyboard_type_by_key_beside_shift() {
        assert_eq!(keyboard_type_beside_shift(Some(Scancode::NonUsBackslash)), Some("iso"));
        assert_eq!(keyboard_type_beside_shift(Some(Scancode::Z)), Some("ansi"));
        assert_eq!(keyboard_type_beside_shift(Some(Scancode::X)), None);
        assert_eq!(keyboard_type_beside_shift(None), None);
    }

    #[test]
    fn pairing_log_omits_helper_payloads() {
        for (line, expected) in [
            ("confirm 000042", "confirmation requested"),
            ("status Pairing code: 752419", "status"),
            ("status PIN: 4931", "status"),
            ("passkey?", "passkey requested"),
            ("fail incorrect PIN: 4931", "failed"),
            ("done 752419", "done"),
            ("Pairing code: 752419", "unrecognized response"),
            ("confirm 000042 extra", "unrecognized response"),
        ] {
            assert_eq!(pairing_event(PairLine::parse(line).as_ref()), expected);
        }
    }

    #[test]
    fn pairing_log_omits_entered_passkey() {
        let code = 75123;
        assert_eq!(command_for_log(Command::Passkey(code)).to_string(), "Passkey");
        assert_eq!(PairAnswer::Passkey(code).to_string(), "075123");
    }

    /// Verify helper protocol transitions and timestamps.
    #[test]
    fn pairing_lines_drive_state() {
        use crate::link::Pairing as P;
        let mut s = PairShared { state: P::Password, since: None, outcome: None, exit: None };
        s.take(PairLine::Status("Restarting bluetoothd…".into()));
        assert_eq!(s.state, P::Step("Restarting bluetoothd…".into()));
        s.take(PairLine::Waiting(180));
        let since = s.since.expect("Start waiting here");
        assert_eq!(s.state, P::Waiting);
        s.take(PairLine::Passkey);
        assert_eq!(s.state, P::Passkey);
        s.take(PairLine::Canceled);
        assert_eq!((s.state.clone(), s.since), (P::Waiting, Some(since)), "Mac canceled. Resume waiting.");
        s.take(PairLine::Confirm(123456));
        assert_eq!(s.state, P::Confirm(123456));
        s.take(PairLine::Done("02:12:34:56:78:9A".into()));
        assert_eq!(s.outcome, Some(Ok("02:12:34:56:78:9A".to_string())));
    }

    #[test]
    fn glow_flashes_and_fades() {
        assert_eq!(glow_strength(0.0), 0.0);
        assert!((glow_strength(0.15 * GLOW) - 1.0).abs() < 1e-6);
        assert!(glow_strength(0.8) > glow_strength(1.2));
        assert_eq!(glow_strength(GLOW), 0.0);
    }
}
