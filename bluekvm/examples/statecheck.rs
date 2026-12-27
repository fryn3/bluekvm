//! Exercise the viewer, banners, overlays and notifications with timed SDL events. The default link sends real
//! input to the paired Mac.
//!
//! Example with a mock link and two snapshots. `BLUEKVM_SCREENSHOT=1.ppm@4,2.ppm@9 cargo run --release
//! --example statecheck -- --link connected key:F10@3 quit@10`.
//!
//! Choose `--link real`, `connected`, `lost`, `retrying`, `bt-off`, `bt-blocked`, `bt-switch`, `bt-denied`,
//! `not-paired`, `unpaired`, `as-computer`, `unrecognized`, `error`, `no-adapter` or `disabled`. Mock links log
//! reports and reconnect after two seconds. Override the capture device with `--device` or substitute a local
//! pairing script with `--pair`.
//!
//! Append `@seconds` to each step. Use `click:X,Y`, `move:X,Y`, `key:NAME`, `combo:KEY+KEY`, `down:KEY`,
//! `up:KEY`, `blur`, `focus`, `text:TEXT`, `sh:COMMAND` or `quit`. Key names follow SDL. Without a quit step
//! the window closes after twelve seconds. Shell steps run local commands.
//!
//! On Linux use `--logind fake` with a mock link and `laptop:lock`, `locked`, `unlocked`, `sleep` or `resume`.
//! Windows accepts lock and sleep events.

use std::ffi::{CStr, CString};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use bluekvm::hid::Report;
use bluekvm::link::{Link, LinkState, Radio, Unpaired, Why};
use sdl3::event::{Event, WindowEvent};
use sdl3::keyboard::{Keycode, Mod, Scancode};
use sdl3::mouse::{MouseButton, MouseState};

/// Simulate a link state, including a short delay on reconnect or radio power-up.
struct Fake {
    state: Arc<Mutex<LinkState>>,
}

impl Fake {
    fn start(state: LinkState) -> Fake {
        Fake { state: Arc::new(Mutex::new(state)) }
    }

    /// Show the interim state for two seconds.
    fn connect_later(&self, meanwhile: LinkState) {
        *self.state.lock().unwrap() = meanwhile;
        let state = self.state.clone();
        std::thread::spawn(move || {
            std::thread::sleep(Duration::from_secs(2));
            *state.lock().unwrap() = LinkState::Connected { since: Instant::now() };
        });
    }
}

impl Link for Fake {
    fn state(&self) -> LinkState {
        self.state.lock().unwrap().clone()
    }

    fn name(&self) -> Option<String> {
        Some("Mac mini".into())
    }

    fn connected(&self) -> bool {
        self.state.lock().unwrap().connected()
    }

    fn send(&self, report: Report) {
        if report.id() == bluekvm::hid::KEYBOARD_ID {
            log::info!(target: "bluekvm.statecheck", "to Mac: {:02x?}", report.as_bytes());
        }
    }

    fn wake(&self) {}

    fn can_reconnect(&self) -> bool {
        true
    }

    fn reconnect(&self) {
        self.connect_later(LinkState::Connecting);
    }

    fn power_on(&self) {
        self.connect_later(LinkState::BluetoothOff(Radio::TurningOn));
    }
}

fn fake(name: &str) -> Option<LinkState> {
    Some(match name {
        "connected" => LinkState::Connected { since: Instant::now() },
        "lost" => LinkState::Lost(Why::Dropped),
        "retrying" => LinkState::Retrying { why: Why::NoAnswer, retry: 5 },
        "bt-off" => LinkState::BluetoothOff(Radio::Off),
        "bt-blocked" => LinkState::BluetoothOff(Radio::Blocked),
        "bt-switch" => LinkState::BluetoothOff(Radio::Switch),
        "bt-denied" => LinkState::BluetoothOff(Radio::Denied),
        "not-paired" => LinkState::NotPaired,
        "unpaired" => LinkState::Unpaired(Unpaired::ByMac),
        "as-computer" => LinkState::Unpaired(Unpaired::AsComputer),
        "unrecognized" => LinkState::Unpaired(Unpaired::Unrecognized),
        "error" => {
            LinkState::Error("org.freedesktop.DBus.Error.ServiceUnknown: The name org.bluez was not provided".into())
        }
        "no-adapter" => LinkState::NoAdapter,
        "disabled" => LinkState::Disabled,
        _ => return None,
    })
}

/// A scheduled action.
enum Step {
    Events(Vec<Event>),
    /// Keep text alive because SDL borrows the string.
    Text(&'static CStr),
    Shell(String),
    /// Screen lock or sleep event.
    Laptop(String),
    Quit,
}

/// Push a raw TextInput event. The SDL wrapper cannot enqueue this variant.
fn push_text(text: &'static CStr) {
    use sdl3::sys::events::{SDL_EVENT_TEXT_INPUT, SDL_Event, SDL_PushEvent, SDL_TextInputEvent};
    let event = SDL_TextInputEvent { r#type: SDL_EVENT_TEXT_INPUT, text: text.as_ptr(), ..Default::default() };
    let mut event = SDL_Event { text: event };
    if !unsafe { SDL_PushEvent(&mut event) } {
        log::warn!(target: "bluekvm.statecheck", "could not send text to window: {}", sdl3::get_error());
    }
}

/// Run a private D-Bus and mock logind for session discovery, sleep inhibition and laptop events.
#[cfg(target_os = "linux")]
mod logind {
    use std::collections::HashMap;
    use std::io::{BufRead, Read};
    use std::os::fd::OwnedFd;
    use std::sync::{Arc, Mutex};
    use std::time::Instant;

    const SESSION_PATH: &str = "/org/freedesktop/login1/session/_3";
    const MANAGER_PATH: &str = "/org/freedesktop/login1";
    const SESSION: &str = "org.freedesktop.login1.Session";
    const MANAGER: &str = "org.freedesktop.login1.Manager";

    /// The read end signals when the application releases its sleep inhibitor.
    type Held = Arc<Mutex<Vec<std::io::PipeReader>>>;

    struct Manager {
        held: Held,
    }

    #[zbus::interface(name = "org.freedesktop.login1.Manager")]
    impl Manager {
        fn get_session(&self, id: &str) -> zbus::OwnedObjectPath {
            log::info!(target: "bluekvm.statecheck", "logind: GetSession({id})");
            zbus::OwnedObjectPath::try_from(SESSION_PATH).unwrap()
        }

        fn inhibit(&self, what: &str, who: &str, why: &str, mode: &str) -> zbus::fdo::Result<zbus::OwnedFd> {
            log::info!(target: "bluekvm.statecheck", "logind: Inhibit({what}, {who}, «{why}», {mode})");
            let (reader, writer) = std::io::pipe().map_err(|e| zbus::fdo::Error::Failed(e.to_string()))?;
            self.held.lock().unwrap().push(reader);
            Ok(OwnedFd::from(writer).into())
        }
    }

    pub struct Fake {
        daemon: std::process::Child,
        bus: zbus::Connection,
        held: Held,
    }

    impl Fake {
        /// Use a private system bus for this process and serve the test logind on it.
        pub fn start() -> Result<Fake, String> {
            let mut daemon = std::process::Command::new("dbus-daemon")
                .args(["--session", "--nofork", "--print-address=1"])
                .stdout(std::process::Stdio::piped())
                .spawn()
                .map_err(|e| format!("dbus-daemon: {e}"))?;
            let mut address = String::new();
            let stdout = daemon.stdout.take().ok_or("dbus-daemon has no stdout")?;
            std::io::BufReader::new(stdout).read_line(&mut address).map_err(|e| e.to_string())?;
            // Set the address before starting any zbus worker threads.
            unsafe { std::env::set_var("DBUS_SYSTEM_BUS_ADDRESS", address.trim()) };
            let held = Held::default();
            let bus = zbus::connection::Builder::system()
                .name("org.freedesktop.login1")
                .serve_at(MANAGER_PATH, Manager { held: held.clone() })
                .build();
            let bus = pollster::block_on(bus).map_err(|e| format!("mock logind: {e}"))?;
            log::info!(target: "bluekvm.statecheck", "mock logind on {}", address.trim());
            Ok(Fake { daemon, bus, held })
        }

        /// Emit a logind signal. On sleep, wait for the inhibitor to be released.
        pub fn send(&self, what: &str) {
            let sent = match what {
                "lock" => self.emit(SESSION_PATH, SESSION, "Lock", &()),
                "locked" | "unlocked" => {
                    let changed = HashMap::from([("LockedHint", zbus::Variant::from(what == "locked"))]);
                    let body = (SESSION, changed, Vec::<&str>::new());
                    self.emit(SESSION_PATH, "org.freedesktop.DBus.Properties", "PropertiesChanged", &body)
                }
                "sleep" | "resume" => self.emit(MANAGER_PATH, MANAGER, "PrepareForSleep", &(what == "sleep",)),
                _ => Err(zbus::Error::Failure(format!("unknown action: {what}"))),
            };
            if let Err(e) = sent {
                log::warn!(target: "bluekvm.statecheck", "logind: {what} — {e}");
                return;
            }
            log::info!(target: "bluekvm.statecheck", "logind: {what}");
            if what == "sleep" {
                for mut reader in self.held.lock().unwrap().drain(..) {
                    let sent = Instant::now();
                    std::thread::spawn(move || {
                        let _ = reader.read(&mut [0; 1]);
                        let ms = sent.elapsed().as_millis();
                        log::info!(target: "bluekvm.statecheck", "logind: released sleep inhibitor after {ms} ms");
                    });
                }
            }
        }

        fn emit<B>(&self, path: &str, interface: &str, member: &str, body: &B) -> zbus::Result<()>
        where
            B: serde::Serialize + zbus::DynamicType,
        {
            pollster::block_on(self.bus.emit_signal(None::<&str>, path, interface, member, body))
        }
    }

    impl Drop for Fake {
        fn drop(&mut self) {
            let _ = self.daemon.kill();
            let _ = self.daemon.wait();
        }
    }
}

/// Simulate a Windows session lock or suspend notification.
#[cfg(windows)]
fn laptop(what: &str) {
    use windows::Win32::Foundation::{HWND, LPARAM, WPARAM};
    use windows::Win32::System::Threading::GetCurrentProcessId;
    use windows::Win32::UI::WindowsAndMessaging::{
        EnumWindows, GetWindowThreadProcessId, IsWindowVisible, PBT_APMSUSPEND, PostMessageW, WM_POWERBROADCAST,
        WM_WTSSESSION_CHANGE, WTS_SESSION_LOCK,
    };
    /// Find this process's visible bluekvm window.
    unsafe extern "system" fn ours(hwnd: HWND, found: LPARAM) -> windows::core::BOOL {
        let mut pid = 0;
        unsafe { GetWindowThreadProcessId(hwnd, Some(&mut pid)) };
        if pid == unsafe { GetCurrentProcessId() } && unsafe { IsWindowVisible(hwnd) }.as_bool() {
            unsafe { *(found.0 as *mut isize) = hwnd.0 as isize };
            return false.into();
        }
        true.into()
    }
    let (msg, wparam) = match what {
        "lock" => (WM_WTSSESSION_CHANGE, WTS_SESSION_LOCK),
        "sleep" => (WM_POWERBROADCAST, PBT_APMSUSPEND),
        _ => {
            log::warn!(target: "bluekvm.statecheck", "laptop: {what} is unavailable on Windows");
            return;
        }
    };
    let mut hwnd = 0isize;
    let _ = unsafe { EnumWindows(Some(ours), LPARAM(&mut hwnd as *mut isize as isize)) };
    let posted = unsafe { PostMessageW(Some(HWND(hwnd as _)), msg, WPARAM(wparam as usize), LPARAM(0)) };
    log::info!(target: "bluekvm.statecheck", "laptop: {what} → window {hwnd:#x}: {posted:?}");
}

/// Resolve both scancode and keycode from the SDL name.
fn key(name: &str) -> Result<(Scancode, Keycode), String> {
    let scancode = Scancode::from_name(name).ok_or_else(|| format!("unknown key {name}"))?;
    let keycode = Keycode::from_scancode(scancode, sdl3::sys::keycode::SDL_KMOD_NONE, true)
        .ok_or_else(|| format!("no scancode for {name}"))?;
    Ok((scancode, keycode))
}

fn key_event((scancode, keycode): (Scancode, Keycode), down: bool) -> Event {
    let (timestamp, window_id, which, raw, repeat) = (0, 0, 0, 0, false);
    let (keycode, scancode, keymod) = (Some(keycode), Some(scancode), Mod::NOMOD);
    if down {
        Event::KeyDown { timestamp, window_id, keycode, scancode, keymod, repeat, which, raw }
    } else {
        Event::KeyUp { timestamp, window_id, keycode, scancode, keymod, repeat, which, raw }
    }
}

fn point(text: &str) -> Result<(f32, f32), String> {
    let (x, y) = text.split_once(',').ok_or_else(|| format!("expected X,Y coordinates: {text}"))?;
    Ok((x.parse().map_err(|_| format!("X: {x}"))?, y.parse().map_err(|_| format!("Y: {y}"))?))
}

fn motion(x: f32, y: f32) -> Event {
    let mousestate = MouseState::from_sdl_state(0);
    Event::MouseMotion { timestamp: 0, window_id: 0, which: 0, mousestate, x, y, xrel: 0.0, yrel: 0.0 }
}

fn click(x: f32, y: f32, down: bool) -> Event {
    let (timestamp, window_id, which, mouse_btn, clicks) = (0, 0, 0, MouseButton::Left, 1);
    if down {
        Event::MouseButtonDown { timestamp, window_id, which, mouse_btn, clicks, x, y }
    } else {
        Event::MouseButtonUp { timestamp, window_id, which, mouse_btn, clicks, x, y }
    }
}

/// Parse an action and its timestamp in seconds.
fn step(text: &str) -> Result<(f64, Step), String> {
    let (what, at) = text.rsplit_once('@').ok_or_else(|| format!("missing @seconds: {text}"))?;
    let at: f64 = at.parse().map_err(|_| format!("seconds: {at}"))?;
    let (kind, arg) = what.split_once(':').unwrap_or((what, ""));
    let step = match kind {
        "click" => {
            let (x, y) = point(arg)?;
            Step::Events(vec![motion(x, y), click(x, y, true), click(x, y, false)])
        }
        "move" => {
            let (x, y) = point(arg)?;
            Step::Events(vec![motion(x, y)])
        }
        "key" => {
            let k = key(arg)?;
            Step::Events(vec![key_event(k, true), key_event(k, false)])
        }
        "down" | "up" => Step::Events(vec![key_event(key(arg)?, kind == "down")]),
        "combo" => {
            let keys = arg.split('+').map(key).collect::<Result<Vec<_>, _>>()?;
            let down = keys.iter().map(|k| key_event(*k, true));
            let up = keys.iter().rev().map(|k| key_event(*k, false));
            Step::Events(down.chain(up).collect())
        }
        "blur" | "focus" => {
            let win_event = if kind == "blur" { WindowEvent::FocusLost } else { WindowEvent::FocusGained };
            Step::Events(vec![Event::Window { timestamp: 0, window_id: 0, win_event }])
        }
        "text" => {
            let text = CString::new(arg).map_err(|_| format!("text contains a null byte: {arg}"))?;
            Step::Text(Box::leak(text.into_boxed_c_str()))
        }
        "sh" => Step::Shell(arg.to_string()),
        "laptop" => Step::Laptop(arg.to_string()),
        "quit" => Step::Quit,
        _ => return Err(format!("unknown step: {text}")),
    };
    Ok((at, step))
}

fn main() -> Result<(), String> {
    let mut args = std::env::args().skip(1);
    let (mut link_name, mut device, mut script) =
        ("real".to_string(), bluekvm::capture::DEFAULT_DEVICE.to_string(), Vec::new());
    let mut fake_logind = false;
    let mut pair = None;
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "--link" => link_name = args.next().ok_or("--link STATE")?,
            "--device" => device = args.next().ok_or("--device DEVICE")?,
            "--logind" => fake_logind = args.next().as_deref() == Some("fake"),
            "--pair" => pair = Some(args.next().ok_or("--pair SCRIPT")?),
            _ => script.push(arg),
        }
    }
    if link_name != "real" && fake(&link_name).is_none() {
        return Err(format!("unknown --link state: {link_name}"));
    }
    let opts = bluekvm::settings::Options::load();
    bluekvm::logger::init(opts.verbose, true);
    log::info!(target: "bluekvm.statecheck", "state: link {link_name}, capture {device}, steps {script:?}");
    #[cfg(target_os = "linux")]
    let logind = if fake_logind {
        if fake(&link_name).is_none() {
            return Err("--logind fake requires a mock connection because the private bus has no BlueZ service".into());
        }
        Some(std::sync::Arc::new(logind::Fake::start()?))
    } else {
        None
    };
    #[cfg(windows)]
    let _ = fake_logind;
    let link: Box<dyn Link> = match fake(&link_name) {
        Some(state) => Box::new(Fake::start(state)),
        #[cfg(target_os = "linux")]
        None => {
            let host = bluekvm::config::load().get("host").and_then(|v| v.as_str()).map(str::to_owned);
            Box::new(bluekvm::bt::BluetoothLink::start(host.as_deref(), opts.keyboard_type)?)
        }
        #[cfg(windows)]
        None => {
            let host = bluekvm::config::load().get("ble_host").and_then(|v| v.as_str()).map(str::to_owned);
            Box::new(bluekvm::ble::BleLink::start(host, opts.keyboard_type, None))
        }
    };
    let mut app = bluekvm::app::App::new(opts, link, true, device, bluekvm::audio::DEFAULT_SOURCE.into())?;
    if let Some(script) = pair {
        app.pair_with(vec!["sh".into(), script]);
    }
    let sdl = sdl3::init().map_err(|e| e.to_string())?;
    let sender = sdl.event().map_err(|e| e.to_string())?.event_sender();
    // Resolve SDL key names before starting the sender.
    let mut steps = script.iter().map(|s| step(s)).collect::<Result<Vec<_>, _>>()?;
    if !steps.iter().any(|(_, s)| matches!(s, Step::Quit)) {
        steps.push((12.0, Step::Quit));
    }
    steps.sort_by(|a, b| a.0.total_cmp(&b.0));
    #[cfg(target_os = "linux")]
    let fake_bus = logind.clone();
    std::thread::spawn(move || {
        let start = Instant::now();
        for (at, step) in steps {
            std::thread::sleep(Duration::from_secs_f64(at).saturating_sub(start.elapsed()));
            match step {
                Step::Events(events) => {
                    for e in events {
                        let _ = sender.push_event(e);
                    }
                }
                Step::Text(text) => push_text(text),
                Step::Shell(command) => {
                    let out = std::process::Command::new("sh").args(["-c", &command]).output();
                    match out {
                        Ok(o) => log::info!(
                            target: "bluekvm.statecheck",
                            "{command}: {} {}",
                            o.status,
                            String::from_utf8_lossy(&o.stderr).trim()
                        ),
                        Err(e) => log::warn!(target: "bluekvm.statecheck", "{command}: {e}"),
                    }
                }
                #[cfg(target_os = "linux")]
                Step::Laptop(what) => match &fake_bus {
                    Some(bus) => bus.send(&what),
                    None => log::warn!(target: "bluekvm.statecheck", "laptop:{what} requires --logind fake"),
                },
                #[cfg(windows)]
                Step::Laptop(what) => laptop(&what),
                Step::Quit => {
                    let _ = sender.push_event(Event::Quit { timestamp: 0 });
                }
            }
        }
    });
    app.run();
    drop(sdl);
    #[cfg(target_os = "linux")]
    drop(logind);
    Ok(())
}
