//! Temporarily advertise a Linux laptop as a discoverable keyboard for macOS pairing.
//!
//! Elevated privileges allow the helper to listen on reserved HID PSMs 17 and 19 and temporarily restart
//! bluetoothd without its input plugin.
//!
//! Restore system Bluetooth settings on exit. The normal viewer runs unprivileged.
//!
//! Use readable terminal prompts or the line-based viewer protocol in UI mode.

use std::io::{BufRead, Write};
use std::os::fd::{AsRawFd, OwnedFd};
use std::process::Command;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Receiver, RecvTimeoutError};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use zbus::{ObjectPath, OwnedObjectPath, Variant as Value};

use crate::bt::{self, ADAPTER, BLUEZ, DEVICE, HidLink, PSM_CTRL, PSM_INTR};
use crate::link::{PairAnswer, PairLine};
use crate::{config, hid};

const DROPIN: &str = "/run/systemd/system/bluetooth.service.d/bluekvm-pair.conf";
const AGENT_PATH: &str = "/org/bluekvm/agent";
const CLASS_MAJOR_PERIPHERAL: u32 = 0x05;
const CLASS_MINOR_KEYBOARD_POINTING: u32 = 0xC0;
/// BlueZ deadline for entering the Mac's passkey.
const PASSKEY_WAIT: Duration = Duration::from_secs(60);

/// Interrupt waiting on SIGINT, SIGTERM, a cancellation message or the end of the UI pipe.
static CANCEL: AtomicBool = AtomicBool::new(false);
/// Machine-readable output and replies on stdin.
static UI: AtomicBool = AtomicBool::new(false);
/// Switch the agent to KeyboardOnly when the wizard requests passkey entry.
static WITH_CODE: AtomicBool = AtomicBool::new(false);

extern "C" fn on_signal(_: libc::c_int) {
    CANCEL.store(true, Ordering::Release);
}

/// Send a protocol record to the viewer.
fn tell(line: &PairLine) {
    let mut out = std::io::stdout();
    let _ = writeln!(out, "{line}");
    let _ = out.flush();
}

/// Use human-readable status on a terminal and framed records in the viewer.
fn say(text: &str) {
    if UI.load(Ordering::Acquire) {
        tell(&PairLine::Status(text.into()));
        return;
    }
    let mut out = std::io::stdout();
    let _ = writeln!(out, "{text}");
    let _ = out.flush();
}

/// Read viewer responses on a dedicated thread and route passkeys to the agent.
fn read_answers() -> Receiver<u32> {
    let (codes, received) = std::sync::mpsc::channel();
    let started = std::thread::Builder::new().name("answers".into()).spawn(move || {
        for line in std::io::stdin().lock().lines() {
            let Ok(line) = line else { break };
            match PairAnswer::parse(&line) {
                Some(PairAnswer::Passkey(code)) => {
                    let _ = codes.send(code);
                }
                Some(PairAnswer::WithCode) => WITH_CODE.store(true, Ordering::Release),
                Some(PairAnswer::Cancel) => break,
                None => log::debug!("unrecognized window response: {line}"),
            }
        }
        CANCEL.store(true, Ordering::Release);
    });
    if let Err(e) = started {
        log::warn!("cannot read window responses: {e}");
    }
    received
}

fn run_cmd(program: &str, args: &[&str]) -> Result<String, String> {
    let out = Command::new(program).args(args).output().map_err(|e| format!("{program}: {e}"))?;
    if !out.status.success() {
        return Err(format!("{program} {}: {}", args.join(" "), String::from_utf8_lossy(&out.stderr).trim()));
    }
    Ok(String::from_utf8_lossy(&out.stdout).into_owned())
}

fn restart_bluetoothd() -> Result<(), String> {
    run_cmd("systemctl", &["daemon-reload"])?;
    run_cmd("systemctl", &["restart", "bluetooth"]).map(|_| ())
}

/// Check whether bluetoothd started with the input plugin disabled.
fn input_plugin_disabled() -> bool {
    let Ok(pid) = run_cmd("systemctl", &["show", "-p", "MainPID", "--value", "bluetooth"]) else { return false };
    let pid = pid.trim();
    if pid.is_empty() || pid == "0" {
        return false;
    }
    let Ok(cmdline) = std::fs::read(format!("/proc/{pid}/cmdline")) else { return false };
    let argv: Vec<String> = cmdline.split(|b| *b == 0).map(|a| String::from_utf8_lossy(a).into_owned()).collect();
    for (i, arg) in argv.iter().enumerate() {
        let names = if let Some(n) = arg.strip_prefix("--noplugin=") {
            n.to_owned()
        } else if (arg == "-P" || arg == "--noplugin") && i + 1 < argv.len() {
            argv[i + 1].clone()
        } else if let Some(n) = arg.strip_prefix("-P") {
            n.to_owned()
        } else {
            continue;
        };
        if names.split(',').any(|n| n == "input") {
            return true;
        }
    }
    false
}

/// Use a temporary runtime override and restore the previous daemon settings when dropped.
struct WithoutInputPlugin {
    restore: bool,
}

impl WithoutInputPlugin {
    fn start() -> Result<WithoutInputPlugin, String> {
        let dropin = std::path::Path::new(DROPIN);
        if dropin.exists() || input_plugin_disabled() {
            return Ok(WithoutInputPlugin { restore: dropin.exists() });
        }
        let out = run_cmd("systemctl", &["show", "-p", "ExecStart", "--value", "bluetooth"])?;
        // { path=/usr/libexec/bluetooth/bluetoothd ; argv[]=/usr/libexec/bluetooth/bluetoothd ; … }
        let argv = out
            .split("argv[]=")
            .nth(1)
            .and_then(|rest| rest.split(';').next())
            .map(|a| a.trim().to_owned())
            .unwrap_or_else(|| "/usr/libexec/bluetooth/bluetoothd".into());
        say("Restarting bluetoothd without the input plugin. Bluetooth devices will briefly disconnect…");
        std::fs::create_dir_all(dropin.parent().expect("drop-in directory")).map_err(|e| e.to_string())?;
        std::fs::write(dropin, format!("[Service]\nExecStart=\nExecStart={argv} --noplugin=input\n"))
            .map_err(|e| e.to_string())?;
        let guard = WithoutInputPlugin { restore: true };
        restart_bluetoothd()?;
        Ok(guard)
    }
}

impl Drop for WithoutInputPlugin {
    fn drop(&mut self) {
        if self.restore && std::fs::remove_file(DROPIN).is_ok() {
            let _ = std::fs::remove_dir(std::path::Path::new(DROPIN).parent().expect("drop-in directory"));
            say("Restoring bluetoothd to normal operation…");
            if let Err(e) = restart_bluetoothd() {
                say(&format!("Could not restart bluetoothd: {e}"));
            }
        }
    }
}

fn btmgmt(index: &str, args: &[&str]) -> Result<(), String> {
    let mut all = vec!["--index", index];
    all.extend_from_slice(args);
    run_cmd("btmgmt", &all).map(|_| ())
}

#[derive(zbus::DBusError, Debug)]
#[zbus(prefix = "org.bluez.Error")]
enum AgentError {
    #[zbus(error)]
    ZBus(zbus::Error),
    Rejected(String),
}

/// Use NoInputNoOutput for Just Works or KeyboardOnly for passkey entry.
struct Agent {
    passkey: Arc<AtomicBool>,
    codes: Option<Mutex<Receiver<u32>>>,
}

impl Agent {
    /// Stop waiting for the passkey at BlueZ's deadline.
    fn passkey_from_window(&self, codes: &Mutex<Receiver<u32>>) -> Result<u32, AgentError> {
        let codes = codes.lock().unwrap();
        while codes.try_recv().is_ok() {} // Discard replies from earlier attempts.
        tell(&PairLine::Passkey);
        let deadline = Instant::now() + PASSKEY_WAIT;
        while !CANCEL.load(Ordering::Acquire) && Instant::now() < deadline {
            match codes.recv_timeout(Duration::from_millis(250)) {
                Ok(code) => return Ok(code),
                Err(RecvTimeoutError::Timeout) => {}
                Err(RecvTimeoutError::Disconnected) => break,
            }
        }
        Err(AgentError::Rejected("missing code".into()))
    }
}

#[zbus::interface(name = "org.bluez.Agent1")]
impl Agent {
    fn release(&self) {}

    fn request_pin_code(&self, _device: OwnedObjectPath) -> Result<String, AgentError> {
        Err(AgentError::Rejected("Rejected".into()))
    }

    fn display_pin_code(&self, _device: OwnedObjectPath, pincode: String) {
        say(&format!("PIN: {pincode}"));
    }

    fn request_passkey(&self, _device: OwnedObjectPath) -> Result<u32, AgentError> {
        if !self.passkey.load(Ordering::Acquire) {
            return Err(AgentError::Rejected("Rejected".into()));
        }
        if let Some(codes) = &self.codes {
            return self.passkey_from_window(codes);
        }
        loop {
            print!("Enter the six digits shown on the Mac: ");
            let _ = std::io::stdout().flush();
            let mut line = String::new();
            if std::io::stdin().lock().read_line(&mut line).unwrap_or(0) == 0 {
                return Err(AgentError::Rejected("no input".into()));
            }
            if let Ok(code) = line.trim().parse() {
                return Ok(code);
            }
        }
    }

    fn display_passkey(&self, _device: OwnedObjectPath, passkey: u32, _entered: u16) {
        say(&format!("Pairing code: {passkey:06}"));
    }

    fn request_confirmation(&self, _device: OwnedObjectPath, passkey: u32) {
        if UI.load(Ordering::Acquire) {
            tell(&PairLine::Confirm(passkey));
        } else {
            say(&format!("Confirming pairing code {passkey:06}. Check that the Mac shows the same code."));
        }
    }

    fn request_authorization(&self, _device: OwnedObjectPath) {
        say("Accepting Mac pairing request");
    }

    fn authorize_service(&self, _device: OwnedObjectPath, _uuid: String) {}

    fn cancel(&self) {
        if UI.load(Ordering::Acquire) {
            tell(&PairLine::Canceled);
        } else {
            say("Pairing canceled");
        }
    }
}

/// Register the selected pairing capability as the default agent.
async fn register_agent(bus: &zbus::Connection, passkey: bool) -> Result<(), String> {
    let agent = ObjectPath::try_from(AGENT_PATH).map_err(|e| e.to_string())?;
    let _ = call(bus, "/org/bluez", "org.bluez.AgentManager1", "UnregisterAgent", &(agent.clone(),)).await;
    let capability = if passkey { "KeyboardOnly" } else { "NoInputNoOutput" };
    call(bus, "/org/bluez", "org.bluez.AgentManager1", "RegisterAgent", &(agent.clone(), capability)).await?;
    call(bus, "/org/bluez", "org.bluez.AgentManager1", "RequestDefaultAgent", &(agent,)).await
}

async fn call(
    bus: &zbus::Connection,
    path: &str,
    iface: &str,
    method: &str,
    body: &(impl serde::Serialize + zbus::DynamicType),
) -> Result<(), String> {
    bus.call_method(Some(BLUEZ), path, Some(iface), method, body).await.map(|_| ()).map_err(|e| match e {
        zbus::Error::MethodError(name, text, _) => text.unwrap_or_else(|| name.to_string()),
        e => e.to_string(),
    })
}

async fn set_prop(bus: &zbus::Connection, path: &str, iface: &str, name: &str, value: bool) -> Result<(), String> {
    call(bus, path, "org.freedesktop.DBus.Properties", "Set", &(iface, name, Value::from(value))).await
}

/// Manage transient Pairable or Discoverable state while BlueZ updates the adapter.
async fn set_adapter_mode(bus: &zbus::Connection, adapter: &str, name: &str, value: bool) -> Result<(), String> {
    let mut last = String::new();
    for _ in 0..20 {
        match set_prop(bus, adapter, ADAPTER, name, value).await {
            Ok(()) => return Ok(()),
            Err(e) => last = e,
        }
        std::thread::sleep(Duration::from_millis(100));
    }
    Err(last)
}

/// Wait for the adapter to reappear after restarting bluetoothd.
async fn wait_adapter_powered(bus: &zbus::Connection) -> Result<String, String> {
    let deadline = Instant::now() + Duration::from_secs(15);
    loop {
        if let Ok(adapter) = bt::find_adapter(bus).await {
            let powered = bt::get_prop(bus, &adapter, ADAPTER, "Powered").await.ok();
            if powered.and_then(|v| bool::try_from(v).ok()) == Some(true) {
                return Ok(adapter);
            }
        }
        if Instant::now() > deadline {
            return Err("Bluetooth adapter did not turn on".into());
        }
        std::thread::sleep(Duration::from_millis(500));
    }
}

fn listen(psm: u16) -> std::io::Result<OwnedFd> {
    let fd = bt::l2cap_socket()?;
    let sa = bt::sockaddr([0; 6], psm);
    let fdr = fd.as_raw_fd();
    let len = size_of_val(&sa) as u32;
    if unsafe { libc::bind(fdr, &sa as *const _ as *const libc::sockaddr, len) } < 0
        || unsafe { libc::listen(fdr, 1) } < 0
    {
        return Err(std::io::Error::last_os_error());
    }
    Ok(fd)
}

/// Accept a connection with a timeout and return the peer address.
fn accept(server: &OwnedFd, timeout: Duration, tick: &dyn Fn()) -> Result<(OwnedFd, [u8; 6]), String> {
    let deadline = Instant::now() + timeout;
    loop {
        if CANCEL.load(Ordering::Acquire) {
            return Err("canceled".into());
        }
        if Instant::now() > deadline {
            return Err("Mac did not connect".into());
        }
        tick();
        let mut pfd = libc::pollfd { fd: server.as_raw_fd(), events: libc::POLLIN, revents: 0 };
        if unsafe { libc::poll(&mut pfd, 1, 500) } <= 0 {
            continue;
        }
        let mut sa = bt::sockaddr([0; 6], 0);
        let mut len = size_of_val(&sa) as u32;
        let fd = unsafe { libc::accept(server.as_raw_fd(), &mut sa as *mut _ as *mut libc::sockaddr, &mut len) };
        if fd < 0 {
            continue;
        }
        log::debug!("incoming connection from {}", bt::format_address(&sa.bdaddr));
        return Ok((unsafe { <OwnedFd as std::os::fd::FromRawFd>::from_raw_fd(fd) }, sa.bdaddr));
    }
}

/// Wait for the Mac to open both HID channels during pairing.
fn accept_host(timeout: Duration, keyboard_type: &'static str, tick: &dyn Fn()) -> Result<Arc<HidLink>, String> {
    let srv_ctrl = listen(PSM_CTRL).map_err(|e| e.to_string())?;
    let srv_intr = listen(PSM_INTR).map_err(|e| e.to_string())?;
    let (ctrl, peer) = accept(&srv_ctrl, timeout, tick)?;
    let (intr, peer_intr) = accept(&srv_intr, Duration::from_secs(30), &|| {})?;
    if peer != peer_intr {
        return Err("control and interrupt channels opened by different devices".into());
    }
    let get_report: bt::GetReport = Arc::new(move |report_type, id| {
        if report_type == bt::REPORT_TYPE_FEATURE {
            hid::feature_report(id, keyboard_type)
        } else {
            hid::idle_report(id).map(|r| r.as_bytes().to_vec())
        }
    });
    Ok(HidLink::start(ctrl, intr, bt::format_address(&peer), get_report))
}

async fn pair(
    timeout: Duration,
    passkey: bool,
    keyboard_type: &'static str,
    codes: Option<Receiver<u32>>,
) -> Result<String, String> {
    let bus = zbus::Connection::system().await.map_err(|e| e.to_string())?;
    let adapter = wait_adapter_powered(&bus).await?;
    // Let the hostname plugin finish setting the adapter's name and class.
    std::thread::sleep(Duration::from_secs(1));
    let index = adapter.rsplit("hci").next().unwrap_or("0").to_owned();
    let name: String = bt::get_prop(&bus, &adapter, ADAPTER, "Alias")
        .await
        .ok()
        .and_then(|v| String::try_from(v).ok())
        .unwrap_or_else(crate::app::hostname);
    let old_class: u32 =
        bt::get_prop(&bus, &adapter, ADAPTER, "Class").await.ok().and_then(|v| u32::try_from(v).ok()).unwrap_or(0);

    let result = async {
        // Handle a fresh Mac pairing request after the Mac forgot an older bond.
        if let Some(old) = config::load().get("host").and_then(|v| v.as_str()).map(str::to_owned) {
            let paired = bt::device_props(&bus, &adapter, &old)
                .await
                .and_then(|p| p.get("Paired").cloned())
                .and_then(|v| bool::try_from(v).ok())
                .unwrap_or(false);
            if paired {
                let path = ObjectPath::try_from(bt::device_path(&adapter, &old)).map_err(|e| e.to_string())?;
                call(&bus, &adapter, ADAPTER, "RemoveDevice", &(path,)).await?;
                say(&format!("Removed the previous pairing with {old}. Forget this laptop on the Mac as well."));
            }
        }
        if let Err(e) = bt::register_profile(&bus, &hid::sdp_record(&crate::app::hostname())).await {
            if e.contains("already registered") {
                return Err("HID service busy. The bluetoothd input plugin is still loaded.".to_string());
            }
            return Err(e);
        }
        let with_code = Arc::new(AtomicBool::new(passkey));
        let agent = Agent { passkey: with_code.clone(), codes: codes.map(Mutex::new) };
        bus.object_server().at(AGENT_PATH, agent).await.map_err(|e| e.to_string())?;
        register_agent(&bus, passkey).await?;
        btmgmt(&index, &["class", &CLASS_MAJOR_PERIPHERAL.to_string(), &CLASS_MINOR_KEYBOARD_POINTING.to_string()])?;
        set_adapter_mode(&bus, &adapter, "Pairable", true).await?;
        set_adapter_mode(&bus, &adapter, "Discoverable", true).await?;

        say(&format!(
            "Advertising “{name}” as a Bluetooth {} keyboard and mouse for {} s.",
            keyboard_type.to_uppercase(),
            timeout.as_secs()
        ));
        if UI.load(Ordering::Acquire) {
            tell(&PairLine::Waiting(timeout.as_secs()));
        } else {
            say(&format!("On the Mac, open System Settings → Bluetooth and click Connect next to “{name}”."));
        }
        // The wizard requested passkey entry.
        let switch = || {
            if !WITH_CODE.swap(false, Ordering::AcqRel) || with_code.swap(true, Ordering::AcqRel) {
                return;
            }
            match pollster::block_on(register_agent(&bus, true)) {
                Ok(()) => say("Click Connect again on the Mac to display a six-digit code."),
                Err(e) => {
                    with_code.store(false, Ordering::Release);
                    say(&format!("Passkey pairing failed: {e}"));
                }
            }
            // Resume the waiting indicator for the next attempt.
            tell(&PairLine::Waiting(timeout.as_secs()));
        };
        let link = accept_host(timeout, keyboard_type, &switch)?;
        say(&format!("Mac {} connected to the keyboard.", link.peer));
        if let Err(e) = set_prop(&bus, &bt::device_path(&adapter, &link.peer), DEVICE, "Trusted", true).await {
            log::warn!("could not mark the Mac as trusted: {e}");
        }
        config::set("host", serde_json::json!(link.peer)).map_err(|e| e.to_string())?;
        say(&format!("Address saved to {}", config::config_path().display()));
        std::thread::sleep(Duration::from_secs(3)); // Allow the Mac to finish protocol and LED setup.
        link.close();
        Ok(link.peer.clone())
    }
    .await;

    let _ = set_adapter_mode(&bus, &adapter, "Discoverable", false).await;
    if let Ok(agent) = ObjectPath::try_from(AGENT_PATH) {
        let _ = call(&bus, "/org/bluez", "org.bluez.AgentManager1", "UnregisterAgent", &(agent,)).await;
    }
    if let Ok(profile) = ObjectPath::try_from(bt::PROFILE_PATH) {
        let _ = call(&bus, "/org/bluez", "org.bluez.ProfileManager1", "UnregisterProfile", &(profile,)).await;
    }
    let _ = btmgmt(&index, &["class", &((old_class >> 8) & 0x1F).to_string(), &(old_class & 0xFC).to_string()]);
    result
}

/// Detect inherited no_new_privs restrictions on privilege elevation.
pub fn no_new_privs() -> bool {
    unsafe { libc::prctl(libc::PR_GET_NO_NEW_PRIVS, 0, 0, 0, 0) == 1 }
}

/// Run privileged Linux pairing and return an exit status.
pub fn run(timeout: Duration, passkey: bool, keyboard_type: &'static str, ui: bool) -> i32 {
    unsafe {
        libc::signal(libc::SIGINT, on_signal as *const () as libc::sighandler_t);
        libc::signal(libc::SIGTERM, on_signal as *const () as libc::sighandler_t);
    }
    UI.store(ui, Ordering::Release);
    let codes = ui.then(read_answers);
    let result =
        WithoutInputPlugin::start().and_then(|_guard| pollster::block_on(pair(timeout, passkey, keyboard_type, codes)));
    // Report the final result only after restoring Bluetooth.
    match result {
        Ok(host) if ui => {
            tell(&PairLine::Done(host));
            0
        }
        Ok(host) => {
            say(&format!("Paired with {host}. Run bluekvm to start."));
            0
        }
        Err(e) if CANCEL.load(Ordering::Acquire) => {
            if ui {
                tell(&PairLine::Fail(format!("interrupted ({e})")));
            } else {
                say(&format!("Interrupted ({e})."));
            }
            130
        }
        Err(e) => {
            if ui {
                tell(&PairLine::Fail(e));
            } else {
                say(&format!("Failed: {e}"));
            }
            1
        }
    }
}
