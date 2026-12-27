//! Watch for laptop locks and suspend requests to coordinate Mac locking.
//!
//! Linux listens to logind session lock, LockedHint and PrepareForSleep signals on the system bus.
//!
//! Windows delivers session lock and suspend notifications through window messages.
//!
//! The viewer consumes events and sends the actual Mac lock shortcut.

use std::sync::mpsc::{self, Receiver, Sender};

#[cfg(target_os = "linux")]
use std::os::fd::OwnedFd;
#[cfg(target_os = "linux")]
use std::sync::atomic::{AtomicBool, Ordering};
#[cfg(target_os = "linux")]
use std::sync::{Arc, OnceLock};
#[cfg(target_os = "linux")]
use std::time::Duration;

#[cfg(target_os = "linux")]
const LOGIND: &str = "org.freedesktop.login1";
#[cfg(target_os = "linux")]
const MANAGER_PATH: &str = "/org/freedesktop/login1";
#[cfg(target_os = "linux")]
const MANAGER: &str = "org.freedesktop.login1.Manager";
#[cfg(target_os = "linux")]
const SESSION: &str = "org.freedesktop.login1.Session";
#[cfg(target_os = "linux")]
const PROPERTIES: &str = "org.freedesktop.DBus.Properties";
/// Bound the wait for the lock chord before suspend.
#[cfg(target_os = "linux")]
const SLEEP_WAIT: Duration = Duration::from_secs(2);

/// Laptop event for the viewer.
#[derive(Debug)]
pub enum Event {
    /// Session locked.
    Locked,
    /// Suspending with a temporary delay guard.
    Sleep(Delay),
}

/// Dropping the guard allows suspend to proceed. The maximum wait is bounded.
#[derive(Debug)]
pub struct Delay {
    _done: Option<Sender<()>>,
}

/// Raw events from the operating system.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Signal {
    /// Session lock.
    Lock,
    /// Suspend request.
    Sleep,
    /// Reacquire the inhibitor after resume.
    #[cfg(target_os = "linux")]
    Resume,
}

/// Watch the session until dropped.
pub struct Watcher {
    events: Receiver<Event>,
    #[cfg(target_os = "linux")]
    shared: Arc<Shared>,
    #[cfg(windows)]
    hwnd: Option<isize>,
}

impl Watcher {
    /// Take the next queued event in arrival order.
    pub fn take(&self) -> Option<Event> {
        self.events.try_recv().ok()
    }
}

// ---------- Linux: logind ----------

/// State shared between the logind thread and the window.
#[cfg(target_os = "linux")]
#[derive(Default)]
struct Shared {
    /// Closing the bus connection stops the worker.
    bus: OnceLock<zbus::Connection>,
    stop: AtomicBool,
}

#[cfg(target_os = "linux")]
impl Watcher {
    /// Wake the UI thread when logind reports a change.
    pub fn start(_window: &sdl3::video::Window, wake: impl Fn() + Send + 'static) -> Watcher {
        let (events, receiver) = mpsc::channel();
        let shared = Arc::new(Shared::default());
        let ours = shared.clone();
        let started = std::thread::Builder::new().name("logind".into()).spawn(move || {
            if let Err(e) = pollster::block_on(watch(&ours, &events, &wake)) {
                log::warn!("cannot lock Mac with laptop: logind error: {e}");
            }
        });
        if let Err(e) = started {
            log::warn!("cannot lock Mac with laptop: {e}");
        }
        Watcher { events: receiver, shared }
    }
}

#[cfg(target_os = "linux")]
impl Drop for Watcher {
    /// Close the connection to unblock the worker and release the sleep inhibitor.
    fn drop(&mut self) {
        self.shared.stop.store(true, Ordering::SeqCst);
        if let Some(bus) = self.shared.bus.get() {
            let _ = pollster::block_on(bus.clone().close());
        }
    }
}

/// Subscribe to signals, identify the session and acquire a delay inhibitor.
#[cfg(target_os = "linux")]
async fn watch(shared: &Shared, events: &Sender<Event>, wake: &dyn Fn()) -> zbus::Result<()> {
    let bus = zbus::Connection::system().await?;
    let _ = shared.bus.set(bus.clone());
    if shared.stop.load(Ordering::SeqCst) {
        return Ok(());
    }
    let rule = zbus::MatchRule::builder()
        .msg_type(zbus::message::Type::Signal)
        .sender(LOGIND)
        .path_namespace(MANAGER_PATH)
        .build()?;
    let mut signals = zbus::MessageStream::for_match_rule(rule, &bus, None).await?;
    let session = match bus.call_method(Some(LOGIND), MANAGER_PATH, Some(MANAGER), "GetSession", &("auto",)).await {
        Ok(reply) => reply.body().deserialize::<zbus::OwnedObjectPath>()?.to_string(),
        Err(e) => {
            log::warn!("logind session missing. Only sleep events are available: {e}");
            String::new()
        }
    };
    log::info!("lock Mac with laptop via logind session {session}");
    let mut held = inhibit(&bus).await;
    while let Some(message) = next(&mut signals).await {
        let Ok(message) = message else { continue };
        match signal(&message, &session) {
            Some(Signal::Lock) => {
                if events.send(Event::Locked).is_err() {
                    break;
                }
                wake();
            }
            Some(Signal::Sleep) => {
                let (done, waiting) = mpsc::channel::<()>();
                if events.send(Event::Sleep(Delay { _done: Some(done) })).is_err() {
                    break;
                }
                wake();
                // Allow suspend after the lock report or the deadline, whichever comes first.
                let _ = waiting.recv_timeout(SLEEP_WAIT);
                drop(held.take());
            }
            Some(Signal::Resume) => held = inhibit(&bus).await,
            None => {}
        }
    }
    Ok(())
}

/// Read the next bus message until the connection closes.
#[cfg(target_os = "linux")]
async fn next(stream: &mut zbus::MessageStream) -> Option<zbus::Result<zbus::Message>> {
    use futures_core::Stream;
    std::future::poll_fn(|cx| std::pin::Pin::new(&mut *stream).poll_next(cx)).await
}

/// Keep the logind delay inhibitor alive by retaining the file descriptor.
#[cfg(target_os = "linux")]
async fn inhibit(bus: &zbus::Connection) -> Option<OwnedFd> {
    let what = ("sleep", "bluekvm", "Lock Mac before sleep", "delay");
    let reply = bus.call_method(Some(LOGIND), MANAGER_PATH, Some(MANAGER), "Inhibit", &what).await;
    match reply.and_then(|r| r.body().deserialize::<zbus::OwnedFd>()) {
        Ok(fd) => Some(fd.into()),
        Err(e) => {
            log::warn!("laptop will not wait for Mac lock before sleeping: {e}");
            None
        }
    }
}

/// Ignore unrelated signals and signals for other sessions.
#[cfg(target_os = "linux")]
fn signal(message: &zbus::Message, session: &str) -> Option<Signal> {
    let header = message.header();
    let path = header.path()?.as_str();
    match (header.interface()?.as_str(), header.member()?.as_str()) {
        (SESSION, "Lock") if path == session => Some(Signal::Lock),
        (PROPERTIES, "PropertiesChanged") if path == session => {
            type Changed = (String, std::collections::HashMap<String, zbus::OwnedVariant>, Vec<String>);
            let (interface, changed, _): Changed = message.body().deserialize().ok()?;
            let locked = changed.get("LockedHint").cloned().and_then(|v| bool::try_from(v).ok())?;
            (interface == SESSION && locked).then_some(Signal::Lock)
        }
        (MANAGER, "PrepareForSleep") if path == MANAGER_PATH => {
            let start: bool = message.body().deserialize().ok()?;
            Some(if start { Signal::Sleep } else { Signal::Resume })
        }
        _ => None,
    }
}

// Windows window messages

/// Destination and wake callback for the window procedure.
#[cfg(windows)]
type Sink = (Sender<Event>, Box<dyn Fn() + Send>);
#[cfg(windows)]
static SINK: std::sync::Mutex<Option<Sink>> = std::sync::Mutex::new(None);

#[cfg(windows)]
impl Watcher {
    /// Register for session notifications. Suspend notifications arrive automatically.
    pub fn start(window: &sdl3::video::Window, wake: impl Fn() + Send + 'static) -> Watcher {
        use windows::Win32::Foundation::HWND;
        use windows::Win32::System::RemoteDesktop::{NOTIFY_FOR_THIS_SESSION, WTSRegisterSessionNotification};
        let (events, receiver) = mpsc::channel();
        *SINK.lock().unwrap() = Some((events, Box::new(wake)));
        let hwnd = crate::win::hwnd(window);
        if let Some(hwnd) = hwnd {
            crate::win::subclass(hwnd);
            if let Err(e) = unsafe { WTSRegisterSessionNotification(HWND(hwnd as _), NOTIFY_FOR_THIS_SESSION) } {
                log::warn!("cannot monitor Windows lock events: {}", crate::win::error_text(&e));
            }
        }
        Watcher { events: receiver, hwnd }
    }
}

#[cfg(windows)]
impl Drop for Watcher {
    fn drop(&mut self) {
        use windows::Win32::Foundation::HWND;
        use windows::Win32::System::RemoteDesktop::WTSUnRegisterSessionNotification;
        if let Some(hwnd) = self.hwnd {
            let _ = unsafe { WTSUnRegisterSessionNotification(HWND(hwnd as _)) };
        }
        *SINK.lock().unwrap() = None;
    }
}

/// Forward lock and suspend messages to the event queue.
#[cfg(windows)]
pub fn message(msg: u32, wparam: usize) {
    let event = match signal(msg, wparam) {
        Some(Signal::Lock) => Event::Locked,
        Some(Signal::Sleep) => Event::Sleep(Delay { _done: None }),
        None => return,
    };
    if let Some((events, wake)) = SINK.lock().unwrap().as_ref()
        && events.send(event).is_ok()
    {
        wake();
    }
}

/// Recognize WTS session locks and power broadcast suspend events.
#[cfg(windows)]
fn signal(msg: u32, wparam: usize) -> Option<Signal> {
    use windows::Win32::UI::WindowsAndMessaging::{
        PBT_APMSUSPEND, WM_POWERBROADCAST, WM_WTSSESSION_CHANGE, WTS_SESSION_LOCK,
    };
    match (msg, wparam as u32) {
        (WM_WTSSESSION_CHANGE, WTS_SESSION_LOCK) => Some(Signal::Lock),
        (WM_POWERBROADCAST, PBT_APMSUSPEND) => Some(Signal::Sleep),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[cfg(target_os = "linux")]
    #[test]
    fn logind_signals() {
        use std::collections::HashMap;
        let ours = "/org/freedesktop/login1/session/_33";
        let lock = |path| zbus::Message::signal(path, SESSION, "Lock").build(&()).unwrap();
        assert_eq!(signal(&lock(ours), ours), Some(Signal::Lock));
        assert_eq!(signal(&lock("/org/freedesktop/login1/session/_34"), ours), None, "unrelated session");
        let changed = |name: &str, on: bool| {
            let changed = HashMap::from([(name, zbus::Variant::from(on))]);
            let body = (SESSION, changed, Vec::<&str>::new());
            zbus::Message::signal(ours, PROPERTIES, "PropertiesChanged").build(&body).unwrap()
        };
        assert_eq!(signal(&changed("LockedHint", true), ours), Some(Signal::Lock), "GNOME locked the screen");
        assert_eq!(signal(&changed("LockedHint", false), ours), None, "Unlock leaves the Mac unchanged");
        assert_eq!(signal(&changed("IdleHint", true), ours), None);
        let sleep = |start: bool| zbus::Message::signal(MANAGER_PATH, MANAGER, "PrepareForSleep").build(&(start,));
        assert_eq!(signal(&sleep(true).unwrap(), ours), Some(Signal::Sleep));
        assert_eq!(signal(&sleep(false).unwrap(), ours), Some(Signal::Resume));
        // Without a session ID only suspend events are available.
        assert_eq!(signal(&lock(ours), ""), None);
        assert_eq!(signal(&sleep(true).unwrap(), ""), Some(Signal::Sleep));
    }

    #[cfg(windows)]
    #[test]
    fn window_messages() {
        use windows::Win32::UI::WindowsAndMessaging::{
            PBT_APMRESUMEAUTOMATIC, PBT_APMSUSPEND, WM_POWERBROADCAST, WM_WTSSESSION_CHANGE, WTS_SESSION_LOCK,
            WTS_SESSION_UNLOCK,
        };
        assert_eq!(signal(WM_WTSSESSION_CHANGE, WTS_SESSION_LOCK as usize), Some(Signal::Lock));
        assert_eq!(signal(WM_WTSSESSION_CHANGE, WTS_SESSION_UNLOCK as usize), None);
        assert_eq!(signal(WM_POWERBROADCAST, PBT_APMSUSPEND as usize), Some(Signal::Sleep));
        assert_eq!(signal(WM_POWERBROADCAST, PBT_APMRESUMEAUTOMATIC as usize), None);
    }
}
