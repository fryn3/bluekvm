//! Linux Classic Bluetooth HID transport using BlueZ.
//!
//! Monitor adapter power and bonding over D-Bus. Run the HID control and interrupt channels separately.

use std::collections::HashMap;
use std::io::{self, Write};
use std::os::fd::{AsRawFd, FromRawFd, OwnedFd};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Receiver, RecvTimeoutError, SyncSender, TrySendError};
use std::sync::{Arc, Condvar, Mutex, OnceLock};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use zbus::{ObjectPath, OwnedObjectPath, OwnedVariant as OwnedValue, Variant as Value};

use crate::hid::{self, Report};
use crate::link::{Link, LinkState, Radio, Status, Unpaired, Why};

pub const PSM_CTRL: u16 = 0x11;
pub const PSM_INTR: u16 = 0x13;
const AF_BLUETOOTH: i32 = 31;
const BTPROTO_L2CAP: i32 = 0;
const SOL_BLUETOOTH: i32 = 274;
const BT_SECURITY: i32 = 4;
/// Require a paired peer and an encrypted channel.
const BT_SECURITY_MEDIUM: u8 = 2;
/// Keep the interrupt send buffer small to limit queued input.
const INTR_SNDBUF: i32 = 1;
/// Backoff between initial connection attempts.
const RETRY_DELAYS: [u64; 2] = [2, 5];
const QUEUE: usize = 256;
/// Radio poll and recovery intervals.
const POWER_CHECK: Duration = Duration::from_secs(1);
const RESTART_DELAY: Duration = Duration::from_secs(3);

// HIDP message types occupy the high nibble.
const HANDSHAKE: u8 = 0x0;
const HID_CONTROL: u8 = 0x1;
const GET_REPORT: u8 = 0x4;
const SET_REPORT: u8 = 0x5;
const GET_PROTOCOL: u8 = 0x6;
const SET_PROTOCOL: u8 = 0x7;
const GET_IDLE: u8 = 0x8;
const SET_IDLE: u8 = 0x9;
const DATA: u8 = 0xA;
const HS_OK: u8 = 0x0;
const HS_INVALID_REPORT_ID: u8 = 0x2;
const HS_UNSUPPORTED: u8 = 0x3;
const CTRL_VIRTUAL_CABLE_UNPLUG: u8 = 0x5;
const REPORT_TYPE_INPUT: u8 = 0x1;
pub(crate) const REPORT_TYPE_FEATURE: u8 = 0x3;
const INPUT_REPORT: u8 = DATA << 4 | REPORT_TYPE_INPUT; // 0xA1

#[repr(C)]
pub(crate) struct SockaddrL2 {
    family: u16,
    psm: u16,
    pub(crate) bdaddr: [u8; 6],
    cid: u16,
    bdaddr_type: u8,
}

/// Convert a colon-separated address to BlueZ byte order.
pub fn parse_address(text: &str) -> Option<[u8; 6]> {
    let parts: Vec<u8> = text.split(':').map(|p| u8::from_str_radix(p, 16).ok()).collect::<Option<_>>()?;
    let mut addr: [u8; 6] = parts.try_into().ok()?;
    addr.reverse();
    Some(addr)
}

pub(crate) fn format_address(addr: &[u8; 6]) -> String {
    addr.iter().rev().map(|b| format!("{b:02X}")).collect::<Vec<_>>().join(":")
}

pub(crate) fn l2cap_socket() -> io::Result<OwnedFd> {
    let fd = unsafe { libc::socket(AF_BLUETOOTH, libc::SOCK_SEQPACKET | libc::SOCK_CLOEXEC, BTPROTO_L2CAP) };
    if fd < 0 {
        return Err(io::Error::last_os_error());
    }
    let fd = unsafe { OwnedFd::from_raw_fd(fd) };
    let security = [BT_SECURITY_MEDIUM, 0u8];
    setsockopt(&fd, SOL_BLUETOOTH, BT_SECURITY, &security)?;
    Ok(fd)
}

fn setsockopt<T>(fd: &OwnedFd, level: i32, name: i32, value: &T) -> io::Result<()> {
    let r = unsafe {
        libc::setsockopt(fd.as_raw_fd(), level, name, value as *const T as *const libc::c_void, size_of::<T>() as u32)
    };
    if r < 0 { Err(io::Error::last_os_error()) } else { Ok(()) }
}

pub(crate) fn sockaddr(addr: [u8; 6], psm: u16) -> SockaddrL2 {
    SockaddrL2 { family: AF_BLUETOOTH as u16, psm: psm.to_le(), bdaddr: addr, cid: 0, bdaddr_type: 0 }
}

/// Connect to the requested L2CAP PSM with a bounded timeout.
fn connect(addr: [u8; 6], psm: u16, timeout: Duration) -> io::Result<OwnedFd> {
    let fd = l2cap_socket()?;
    let tv = libc::timeval { tv_sec: timeout.as_secs() as libc::time_t, tv_usec: 0 };
    setsockopt(&fd, libc::SOL_SOCKET, libc::SO_SNDTIMEO, &tv)?;
    let sa = sockaddr(addr, psm);
    let r = unsafe {
        libc::connect(fd.as_raw_fd(), &sa as *const SockaddrL2 as *const libc::sockaddr, size_of::<SockaddrL2>() as u32)
    };
    if r < 0 {
        let e = io::Error::last_os_error();
        // SO_SNDTIMEO expired during connect.
        if e.raw_os_error() == Some(libc::EINPROGRESS) {
            return Err(io::Error::from_raw_os_error(libc::ETIMEDOUT));
        }
        return Err(e);
    }
    let none = libc::timeval { tv_sec: 0, tv_usec: 0 };
    setsockopt(&fd, libc::SOL_SOCKET, libc::SO_SNDTIMEO, &none)?;
    Ok(fd)
}

/// Classify a connection or send failure.
fn why(e: &io::Error) -> Why {
    match e.raw_os_error() {
        Some(libc::EHOSTDOWN | libc::EHOSTUNREACH | libc::ETIMEDOUT) => Why::NoAnswer,
        Some(libc::ECONNREFUSED | libc::ECONNRESET) => Why::Refused,
        // The Mac may have forgotten the pairing while offline.
        Some(libc::EACCES) => Why::Denied,
        _ => Why::Os(e.to_string()),
    }
}

fn send(fd: &OwnedFd, data: &[u8]) -> io::Result<()> {
    let r = unsafe { libc::send(fd.as_raw_fd(), data.as_ptr() as *const libc::c_void, data.len(), 0) };
    if r < 0 { Err(io::Error::last_os_error()) } else { Ok(()) }
}

fn recv(fd: &OwnedFd, buf: &mut [u8]) -> io::Result<usize> {
    let r = unsafe { libc::recv(fd.as_raw_fd(), buf.as_mut_ptr() as *mut libc::c_void, buf.len(), 0) };
    if r < 0 { Err(io::Error::last_os_error()) } else { Ok(r as usize) }
}

/// Answer host queries with recent input or the configured keyboard feature report.
pub(crate) type GetReport = Arc<dyn Fn(u8, u8) -> Option<Vec<u8>> + Send + Sync>;

/// Serve HID control requests and send input on the interrupt channel.
pub struct HidLink {
    ctrl: OwnedFd,
    intr: OwnedFd,
    pub peer: String,
    closed: AtomicBool,
    /// The host removed its bond.
    unplugged: AtomicBool,
}

impl HidLink {
    pub(crate) fn start(ctrl: OwnedFd, intr: OwnedFd, peer: String, get_report: GetReport) -> Arc<HidLink> {
        let _ = setsockopt(&intr, libc::SOL_SOCKET, libc::SO_SNDBUF, &INTR_SNDBUF);
        let link =
            Arc::new(HidLink { ctrl, intr, peer, closed: AtomicBool::new(false), unplugged: AtomicBool::new(false) });
        let l = link.clone();
        let _ = std::thread::Builder::new().name("hidp-ctrl".into()).spawn(move || l.serve_ctrl(&get_report));
        let l = link.clone();
        let _ = std::thread::Builder::new().name("hidp-intr".into()).spawn(move || l.drain_intr());
        link
    }

    pub fn send(&self, report: &Report) -> io::Result<()> {
        let mut data = [0u8; 10];
        let bytes = report.as_bytes();
        data[0] = INPUT_REPORT;
        data[1..=bytes.len()].copy_from_slice(bytes);
        send(&self.intr, &data[..=bytes.len()])
    }

    pub fn is_closed(&self) -> bool {
        self.closed.load(Ordering::Acquire)
    }

    pub fn close(&self) {
        if self.closed.swap(true, Ordering::AcqRel) {
            return;
        }
        for fd in [&self.intr, &self.ctrl] {
            unsafe { libc::shutdown(fd.as_raw_fd(), libc::SHUT_RDWR) };
        }
    }

    fn serve_ctrl(&self, get_report: &GetReport) {
        let mut buf = [0u8; 64];
        while let Ok(n) = recv(&self.ctrl, &mut buf) {
            if n == 0 {
                break;
            }
            let msg = &buf[..n];
            log::debug!("control <- {}", hex(msg));
            if let Some(reply) = self.handle_ctrl(msg, get_report) {
                log::debug!("control -> {}", hex(&reply));
                if send(&self.ctrl, &reply).is_err() {
                    break;
                }
            }
        }
        self.close();
    }

    fn handle_ctrl(&self, msg: &[u8], get_report: &GetReport) -> Option<Vec<u8>> {
        let (kind, param) = (msg[0] >> 4, msg[0] & 0x0F);
        match kind {
            HID_CONTROL => {
                if param == CTRL_VIRTUAL_CABLE_UNPLUG {
                    log::info!("Mac removed the pairing (virtual cable unplug)");
                    self.unplugged.store(true, Ordering::Release);
                    self.close();
                }
                None // Suspend and resume require no reply.
            }
            GET_REPORT => {
                let report_type = param & 0x03;
                let report = msg.get(1).and_then(|&id| match report_type {
                    REPORT_TYPE_INPUT | REPORT_TYPE_FEATURE => get_report(report_type, id),
                    _ => None,
                });
                Some(match report {
                    Some(r) => [&[DATA << 4 | report_type][..], &r].concat(),
                    None => vec![HANDSHAKE << 4 | HS_INVALID_REPORT_ID],
                })
            }
            GET_PROTOCOL => Some(vec![DATA << 4, 0x01]), // report protocol
            GET_IDLE => Some(vec![DATA << 4, 0x00]),
            SET_REPORT | SET_PROTOCOL | SET_IDLE => Some(vec![HANDSHAKE << 4 | HS_OK]),
            DATA => None,
            _ => Some(vec![HANDSHAKE << 4 | HS_UNSUPPORTED]),
        }
    }

    fn drain_intr(&self) {
        let mut buf = [0u8; 64];
        // Ignore host output reports such as keyboard LEDs.
        while let Ok(n) = recv(&self.intr, &mut buf) {
            if n == 0 {
                break;
            }
        }
        self.close();
    }
}

fn hex(data: &[u8]) -> String {
    data.iter().map(|b| format!("{b:02x}")).collect()
}

/// Initiate the keyboard connection and forward reports.
struct HostConnection {
    addr: [u8; 6],
    status: Arc<Status>,
    queue: SyncSender<Report>,
    link: Mutex<Option<Arc<HidLink>>>,
    last_reports: Mutex<HashMap<u8, Report>>,
    keyboard_type: Mutex<&'static str>,
    wake: (Mutex<bool>, Condvar),
    stop: AtomicBool,
}

impl HostConnection {
    fn connected(&self) -> bool {
        self.link.lock().unwrap().as_ref().is_some_and(|l| !l.is_closed())
    }

    fn send(&self, report: Report) {
        self.last_reports.lock().unwrap().insert(report.id(), report);
        if !self.connected() {
            self.wake();
            return;
        }
        if let Err(TrySendError::Full(_)) = self.queue.try_send(report) {
            log::warn!("channel busy. Report dropped.");
        }
    }

    fn wake(&self) {
        if !self.connected() {
            let (flag, cv) = &self.wake;
            *flag.lock().unwrap() = true;
            cv.notify_all();
        }
    }

    /// Wait for a wake request until the deadline.
    fn wait_wake(&self, timeout: Option<Duration>) -> bool {
        let (flag, cv) = &self.wake;
        let mut woken = flag.lock().unwrap();
        match timeout {
            Some(t) => woken = cv.wait_timeout_while(woken, t, |w| !*w).unwrap().0,
            None => woken = cv.wait_while(woken, |w| !*w).unwrap(),
        }
        std::mem::take(&mut *woken)
    }

    fn get_report(self: &Arc<Self>) -> GetReport {
        let me = Arc::downgrade(self);
        Arc::new(move |report_type, id| {
            let me = me.upgrade()?;
            if report_type == REPORT_TYPE_FEATURE {
                return hid::feature_report(id, &me.keyboard_type.lock().unwrap());
            }
            let last = me.last_reports.lock().unwrap().get(&id).copied().or_else(|| hid::idle_report(id));
            last.map(|r| r.as_bytes().to_vec()) // Include the report ID as for feature reports.
        })
    }

    fn open(self: &Arc<Self>) -> io::Result<Arc<HidLink>> {
        let ctrl = connect(self.addr, PSM_CTRL, Duration::from_secs(15))?;
        let intr = connect(self.addr, PSM_INTR, Duration::from_secs(15))?;
        Ok(HidLink::start(ctrl, intr, format_address(&self.addr), self.get_report()))
    }

    /// Connect on startup, then wait for explicit wake requests.
    fn run(self: Arc<Self>, reports: Receiver<Report>) {
        let mut attempt = 0;
        let mut auto = true;
        while !self.stop.load(Ordering::Acquire) {
            if !auto {
                self.wait_wake(None);
                if self.stop.load(Ordering::Acquire) {
                    break;
                }
            }
            *self.wake.0.lock().unwrap() = false;
            self.status.set(LinkState::Connecting);
            let link = match self.open() {
                Ok(link) => link,
                Err(e) => {
                    log::debug!("connecting to {}: {e}", format_address(&self.addr));
                    let why = why(&e);
                    if let Some(&delay) = RETRY_DELAYS.get(attempt) {
                        attempt += 1;
                        self.status.set(LinkState::Retrying { why, retry: delay });
                        self.wait_wake(Some(Duration::from_secs(delay)));
                        auto = true;
                    } else {
                        (attempt, auto) = (0, false);
                        self.status.set(LinkState::Lost(why));
                    }
                    continue;
                }
            };
            attempt = 0;
            // Drop stale input on disconnect. The next report contains the current state.
            while reports.try_recv().is_ok() {}
            *self.link.lock().unwrap() = Some(link.clone());
            self.status.set(LinkState::Connected { since: Instant::now() });
            self.pump(&link, &reports);
            link.close();
            if link.unplugged.load(Ordering::Acquire) {
                self.status.set(LinkState::Unpaired(Unpaired::ByMac));
                return;
            }
            if !self.stop.load(Ordering::Acquire) {
                auto = false;
                // Distinguish radio shutdown from an unexpected disconnect.
                if radio() != Radio::Off {
                    self.status.set_off(Some(radio()));
                }
                self.status.set(LinkState::Lost(Why::Dropped));
            }
        }
    }

    fn pump(&self, link: &HidLink, reports: &Receiver<Report>) {
        loop {
            let first = match reports.recv_timeout(Duration::from_millis(200)) {
                Ok(r) => r,
                Err(RecvTimeoutError::Timeout) => {
                    if self.stop.load(Ordering::Acquire) || link.is_closed() {
                        return;
                    }
                    continue;
                }
                Err(RecvTimeoutError::Disconnected) => return,
            };
            // Drain reports accumulated while a previous send was blocked.
            let mut batch = vec![first];
            batch.extend(reports.try_iter());
            hid::drop_stale_motion(&mut batch);
            for report in &batch {
                if let Err(e) = link.send(report) {
                    log::info!("send failed: {e}");
                    return;
                }
            }
        }
    }
}

/// Linux Classic HID link.
pub struct BluetoothLink {
    status: Arc<Status>,
    host: Arc<OnceLock<Arc<HostConnection>>>,
    /// A stored address indicates a previous pairing.
    paired: bool,
    keyboard_type: Arc<Mutex<&'static str>>,
    stopping: Arc<AtomicBool>,
    threads: Vec<JoinHandle<()>>,
}

impl BluetoothLink {
    /// Without a configured host, just monitor adapter state.
    pub fn start(host: Option<&str>, keyboard_type: &'static str) -> Result<BluetoothLink, String> {
        let addr = match host {
            Some(host) => Some(parse_address(host).ok_or_else(|| format!("invalid Bluetooth address: {host}"))?),
            None => None,
        };
        let status = Arc::new(Status::default());
        let mut link = BluetoothLink {
            status: status.clone(),
            host: Arc::new(OnceLock::new()),
            paired: addr.is_some(),
            keyboard_type: Arc::new(Mutex::new(keyboard_type)),
            stopping: Arc::new(AtomicBool::new(false)),
            threads: Vec::new(),
        };
        let (slot, kbd, stopping) = (link.host.clone(), link.keyboard_type.clone(), link.stopping.clone());
        // Retry after temporary BlueZ or D-Bus failures.
        let thread = std::thread::Builder::new()
            .name("bluez".into())
            .spawn(move || {
                while let Err(e) = pollster::block_on(bluez(addr, &status, &slot, &kbd, &stopping)) {
                    log::error!("Bluetooth: {e}");
                    status.set(LinkState::Error(e));
                    if !idle(&stopping, RESTART_DELAY) {
                        break;
                    }
                }
            })
            .map_err(|e| e.to_string())?;
        link.threads.push(thread);
        Ok(link)
    }
}

impl Link for BluetoothLink {
    fn state(&self) -> LinkState {
        self.status.get()
    }

    fn name(&self) -> Option<String> {
        self.status.name()
    }

    fn connected(&self) -> bool {
        self.host.get().is_some_and(|h| h.connected())
    }

    fn paired(&self) -> bool {
        self.paired
    }

    fn send(&self, report: Report) {
        if let Some(h) = self.host.get() {
            h.send(report);
        }
    }

    fn wake(&self) {
        if let Some(h) = self.host.get() {
            h.wake();
        }
    }

    fn can_reconnect(&self) -> bool {
        self.paired
    }

    /// Unblock and power on the adapter asynchronously.
    fn power_on(&self) {
        let status = self.status.clone();
        if !status.is_off() || status.powering.swap(true, Ordering::AcqRel) {
            return;
        }
        status.denied.store(false, Ordering::Release);
        let started = std::thread::Builder::new().name("bt-power".into()).spawn(move || {
            match power_on() {
                Ok(()) => log::info!("Bluetooth enabled from the app"),
                Err(Radio::Switch) => log::info!("Bluetooth disabled by hardware switch"),
                Err(_) => status.denied.store(true, Ordering::Release),
            }
            status.powering.store(false, Ordering::Release);
        });
        if let Err(e) = started {
            log::warn!("cannot enable Bluetooth: {e}");
            self.status.powering.store(false, Ordering::Release);
        }
    }

    fn set_keyboard_type(&self, keyboard_type: &'static str) {
        *self.keyboard_type.lock().unwrap() = keyboard_type;
        if let Some(h) = self.host.get() {
            *h.keyboard_type.lock().unwrap() = keyboard_type;
        }
    }

    /// Drain pending reports, including key releases, before shutdown.
    fn stop(&mut self) {
        self.stopping.store(true, Ordering::Release);
        if let Some(h) = self.host.get() {
            h.stop.store(true, Ordering::Release);
            let (flag, cv) = &h.wake;
            *flag.lock().unwrap() = true;
            cv.notify_all();
        }
        let deadline = std::time::Instant::now() + Duration::from_secs(2);
        for t in self.threads.drain(..) {
            while !t.is_finished() && std::time::Instant::now() < deadline {
                std::thread::sleep(Duration::from_millis(20));
            }
            if t.is_finished() {
                let _ = t.join();
            }
        }
        if let Some(link) = self.host.get().and_then(|h| h.link.lock().unwrap().clone()) {
            link.close();
        }
    }
}

// BlueZ D-Bus integration

pub const BLUEZ: &str = "org.bluez";
pub const ADAPTER: &str = "org.bluez.Adapter1";
pub const DEVICE: &str = "org.bluez.Device1";
const PROPERTIES: &str = "org.freedesktop.DBus.Properties";
pub const PROFILE_PATH: &str = "/org/bluekvm/profile";

type Objects = HashMap<OwnedObjectPath, HashMap<String, HashMap<String, OwnedValue>>>;

pub async fn find_adapter(bus: &zbus::Connection) -> Result<String, String> {
    adapter(bus).await?.ok_or_else(|| "Bluetooth adapter not found".into())
}

/// Look up the first BlueZ adapter.
async fn adapter(bus: &zbus::Connection) -> Result<Option<String>, String> {
    let reply = bus
        .call_method(Some(BLUEZ), "/", Some("org.freedesktop.DBus.ObjectManager"), "GetManagedObjects", &())
        .await
        .map_err(|e| e.to_string())?;
    let objects: Objects = reply.body().deserialize().map_err(|e| e.to_string())?;
    let mut adapters: Vec<String> =
        objects.iter().filter(|(_, ifaces)| ifaces.contains_key(ADAPTER)).map(|(p, _)| p.to_string()).collect();
    adapters.sort();
    Ok(adapters.into_iter().next())
}

/// An unavailable power property means BlueZ did not respond.
async fn powered(bus: &zbus::Connection, adapter: &str) -> Option<bool> {
    get_prop(bus, adapter, ADAPTER, "Powered").await.ok().and_then(|v| bool::try_from(v).ok())
}

/// Distinguish a hardware switch from a software radio block via rfkill.
fn radio() -> Radio {
    let mut radio = Radio::Off;
    for entry in std::fs::read_dir("/sys/class/rfkill").into_iter().flatten().flatten() {
        let read = |name| std::fs::read_to_string(entry.path().join(name)).unwrap_or_default();
        if read("type").trim() != "bluetooth" {
            continue;
        }
        if read("hard").trim() == "1" {
            return Radio::Switch;
        }
        if read("soft").trim() == "1" {
            radio = Radio::Blocked;
        }
    }
    radio
}

/// Remove software blocks from Bluetooth radios.
fn rfkill_unblock() -> io::Result<()> {
    // struct rfkill_event: idx (u32), type, op, soft, hard — RFKILL_TYPE_BLUETOOTH, RFKILL_OP_CHANGE_ALL
    const TYPE_BLUETOOTH: u8 = 2;
    const OP_CHANGE_ALL: u8 = 3;
    let event = [0, 0, 0, 0, TYPE_BLUETOOTH, OP_CHANGE_ALL, 0, 0];
    std::fs::OpenOptions::new().write(true).open("/dev/rfkill")?.write_all(&event)
}

/// Unblock Bluetooth before asking BlueZ to power the adapter.
fn power_on() -> Result<(), Radio> {
    match radio() {
        Radio::Switch => return Err(Radio::Switch),
        Radio::Blocked => {
            if let Err(e) = rfkill_unblock() {
                log::warn!("rfkill: could not unblock Bluetooth: {e}");
                return Err(Radio::Denied);
            }
            let until = Instant::now() + Duration::from_secs(2);
            while radio() == Radio::Blocked && Instant::now() < until {
                std::thread::sleep(Duration::from_millis(50));
            }
        }
        _ => {}
    }
    // Allow for propagation of rfkill changes to BlueZ.
    let powered = pollster::block_on(async {
        let bus = zbus::Connection::system().await.map_err(|e| e.to_string())?;
        let adapter = find_adapter(&bus).await?;
        let mut last = String::new();
        for _ in 0..10 {
            let set = bus
                .call_method(
                    Some(BLUEZ),
                    adapter.as_str(),
                    Some(PROPERTIES),
                    "Set",
                    &(ADAPTER, "Powered", Value::from(true)),
                )
                .await;
            match set {
                Ok(_) => return Ok(()),
                Err(e) => last = e.to_string(),
            }
            std::thread::sleep(Duration::from_millis(300));
        }
        Err(last)
    });
    powered.map_err(|e| {
        log::warn!("failed to enable Bluetooth: {e}");
        if radio() == Radio::Switch { Radio::Switch } else { Radio::Denied }
    })
}

/// Wait unless shutdown interrupts the delay.
fn idle(stopping: &AtomicBool, time: Duration) -> bool {
    let until = Instant::now() + time;
    while !stopping.load(Ordering::Acquire) && Instant::now() < until {
        std::thread::sleep(Duration::from_millis(100));
    }
    !stopping.load(Ordering::Acquire)
}

pub async fn get_prop(bus: &zbus::Connection, path: &str, interface: &str, name: &str) -> zbus::Result<OwnedValue> {
    let reply = bus.call_method(Some(BLUEZ), path, Some(PROPERTIES), "Get", &(interface, name)).await?;
    reply.body().deserialize::<OwnedValue>()
}

pub fn device_path(adapter: &str, address: &str) -> String {
    format!("{adapter}/dev_{}", address.to_uppercase().replace(':', "_"))
}

/// Return the properties of a device known to BlueZ.
pub async fn device_props(bus: &zbus::Connection, adapter: &str, address: &str) -> Option<HashMap<String, OwnedValue>> {
    let path = device_path(adapter, address);
    let reply = bus.call_method(Some(BLUEZ), path.as_str(), Some(PROPERTIES), "GetAll", &(DEVICE,)).await.ok()?;
    reply.body().deserialize().ok()
}

/// Minimal Profile1 implementation for advertising the SDP record.
struct HidProfile;

#[zbus::interface(name = "org.bluez.Profile1")]
impl HidProfile {
    fn release(&self) {}

    fn new_connection(&self, device: OwnedObjectPath, _fd: zbus::OwnedFd, _properties: HashMap<String, OwnedValue>) {
        log::debug!("unexpected NewConnection from {device}. Closing.");
    }

    fn request_disconnection(&self, _device: OwnedObjectPath) {}
}

/// Register the HID service record, accounting for bluetoothd's input plugin.
pub async fn register_profile(bus: &zbus::Connection, record: &str) -> Result<(), String> {
    bus.object_server().at(PROFILE_PATH, HidProfile).await.map_err(|e| e.to_string())?;
    let options: HashMap<&str, Value> = HashMap::from([
        ("ServiceRecord", Value::from(record)),
        ("Role", Value::from("server")),
        ("RequireAuthentication", Value::from(true)),
        ("RequireAuthorization", Value::from(false)),
    ]);
    let path = ObjectPath::try_from(PROFILE_PATH).map_err(|e| e.to_string())?;
    bus.call_method(
        Some(BLUEZ),
        "/org/bluez",
        Some("org.bluez.ProfileManager1"),
        "RegisterProfile",
        &(path, hid::HID_UUID, options),
    )
    .await
    .map(|_| ())
    .map_err(|e| match e {
        zbus::Error::MethodError(_, Some(text), _) => text,
        e => e.to_string(),
    })
}

/// Poll adapter power while the connection is active.
async fn watch_power(
    bus: &zbus::Connection,
    adapter: &str,
    status: &Status,
    stopping: &AtomicBool,
    alive: impl Fn() -> bool,
    on: impl Fn(),
) {
    let mut checked = Instant::now();
    while !stopping.load(Ordering::Acquire) && alive() {
        std::thread::sleep(Duration::from_millis(100));
        if checked.elapsed() < POWER_CHECK {
            continue;
        }
        checked = Instant::now();
        match powered(bus, adapter).await {
            Some(false) => status.set_off(Some(radio())),
            Some(true) if status.is_off() => {
                status.set_off(None);
                on();
            }
            _ => {}
        }
    }
}

/// Wait for an enabled adapter and validate the saved pairing before starting HID.
async fn bluez(
    addr: Option<[u8; 6]>,
    status: &Arc<Status>,
    slot: &OnceLock<Arc<HostConnection>>,
    keyboard_type: &Mutex<&'static str>,
    stopping: &AtomicBool,
) -> Result<(), String> {
    let bus = zbus::Connection::system().await.map_err(|e| e.to_string())?;
    let adapter = loop {
        match adapter(&bus).await? {
            Some(adapter) if powered(&bus, &adapter).await == Some(true) => break adapter,
            Some(_) => status.set_off(Some(radio())),
            None => status.set(LinkState::NoAdapter),
        }
        if !idle(stopping, POWER_CHECK) {
            return Ok(());
        }
    };
    status.set_off(None);
    let Some(addr) = addr else {
        status.set(LinkState::NotPaired);
        watch_power(&bus, &adapter, status, stopping, || true, || {}).await;
        return Ok(());
    };
    let host = format_address(&addr);
    status.set(LinkState::Connecting);
    let props = device_props(&bus, &adapter, &host).await.unwrap_or_default();
    let paired = props.get("Paired").cloned().and_then(|v| bool::try_from(v).ok()).unwrap_or(false);
    // Use the BlueZ alias for the Mac in the header.
    let alias = props.get("Alias").cloned().and_then(|v| String::try_from(v).ok());
    if let Some(alias) = alias.filter(|a| !a.is_empty()) {
        log::debug!("Mac name: “{alias}”");
        status.set_name(Some(&alias));
    }
    if !paired {
        log::info!("{host} is not paired. Run bluekvm pair or choose Pair again…");
        status.set(LinkState::NotPaired);
        return Ok(());
    }
    // Keep the SDP record available if the Mac requests it again.
    if let Err(e) = register_profile(&bus, &hid::sdp_record(&crate::app::hostname())).await {
        log::info!("HID SDP registration failed ({e}). Continuing without it.");
    }
    let (queue, reports) = std::sync::mpsc::sync_channel(QUEUE);
    let conn = Arc::new(HostConnection {
        addr,
        status: status.clone(),
        queue,
        link: Mutex::new(None),
        last_reports: Mutex::new(HashMap::new()),
        keyboard_type: Mutex::new(*keyboard_type.lock().unwrap()),
        wake: (Mutex::new(false), Condvar::new()),
        stop: AtomicBool::new(false),
    });
    let _ = slot.set(conn.clone());
    let runner = conn.clone();
    let thread = std::thread::Builder::new()
        .name("hidp-conn".into())
        .spawn(move || runner.run(reports))
        .map_err(|e| e.to_string())?;
    // Enabling the radio explicitly is a request to reconnect.
    watch_power(&bus, &adapter, status, stopping, || !thread.is_finished(), || conn.wake()).await;
    conn.stop.store(true, Ordering::Release);
    conn.wake();
    let _ = thread.join();
    drop(bus);
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn address() {
        let addr = parse_address("02:12:34:56:78:9A").unwrap();
        assert_eq!(addr, [0x9A, 0x78, 0x56, 0x34, 0x12, 0x02]);
        assert_eq!(format_address(&addr), "02:12:34:56:78:9A");
        assert!(parse_address("02:12:34").is_none());
        assert_eq!(size_of::<SockaddrL2>(), 14);
    }
}
