//! Abstract Classic Bluetooth on Linux and BLE on Windows behind the same input transport.
//!
//! Return structured states so the UI can supply context-specific messages.

use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Instant;

use crate::hid::Report;

/// Current Mac link state.
#[derive(Clone, Debug, Default, PartialEq)]
pub enum LinkState {
    /// Connecting at startup or following a user request.
    #[default]
    Connecting,
    /// Schedule another connection attempt after the stated delay.
    Retrying { why: Why, retry: u64 },
    /// Connected since the recorded time.
    Connected { since: Instant },
    /// Disconnected until an explicit retry or an incoming connection.
    Lost(Why),
    /// Local Bluetooth is off.
    BluetoothOff(Radio),
    /// No local Bluetooth adapter.
    NoAdapter,
    /// Missing adapter capability, such as BLE peripheral mode on Windows.
    Unsupported,
    /// The Mac has never been paired.
    NotPaired,
    /// The existing pairing is missing or unusable.
    Unpaired(Unpaired),
    /// Pairing is in progress.
    Pairing(Pairing),
    /// System Bluetooth error with automatic retry.
    Error(String),
    /// Input disabled by --no-bt.
    Disabled,
}

impl LinkState {
    pub fn connected(&self) -> bool {
        matches!(self, LinkState::Connected { .. })
    }

    /// The wizard's status text can include a pairing code.
    fn for_log(&self) -> impl std::fmt::Display {
        std::fmt::from_fn(move |f| match self {
            Self::Pairing(Pairing::Confirm(_)) => f.write_str("pairing (confirmation requested)"),
            Self::Pairing(Pairing::Step(_)) => f.write_str("pairing"),
            _ => write!(f, "{self}"),
        })
    }
}

/// Reason for a disconnected link.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Why {
    /// Previously connected Mac went to sleep, powered off or moved out of range.
    Dropped,
    /// No response from the Mac.
    NoAnswer,
    /// The Mac rejected the connection.
    Refused,
    /// Access denied, possibly after the Mac forgot the bond.
    Denied,
    /// Other platform error.
    Os(String),
}

/// Local radio power state.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Radio {
    /// Software power toggle available.
    Off,
    /// Software rfkill block that the application can clear.
    Blocked,
    /// Physical switch or hardware block requiring manual action.
    Switch,
    /// The OS denied the application's power request.
    Denied,
    /// Power-on request in progress.
    TurningOn,
}

/// Reason a fresh pairing is needed.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Unpaired {
    /// The Mac forgot the controller.
    ByMac,
    /// The laptop no longer has a usable bond for this Mac.
    ByLaptop,
    /// Windows paired as a computer instead of an HID keyboard.
    AsComputer,
    /// The Mac immediately disconnects from the Windows HID service.
    Unrecognized,
}

/// Pairing progress.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Pairing {
    /// Linux is waiting for administrator authorization.
    Password,
    /// Human-readable Linux helper status.
    Step(String),
    /// Windows is removing the previous pairing.
    Forgetting,
    /// Windows could not remove the existing bond.
    NotForgotten(String),
    /// Discoverable and waiting for the Mac to connect.
    Waiting,
    /// Prompt for the six digits shown by macOS.
    Passkey,
    /// The laptop has accepted the comparison code. Check it on the Mac.
    Confirm(u32),
    /// New Classic computer pairing without a BLE keyboard bond.
    AsComputer(String),
}

/// One line from the elevated Linux pairing helper to the viewer.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum PairLine {
    /// Human-readable progress update.
    Status(String),
    /// Discoverable with a timeout in seconds.
    Waiting(u64),
    /// Request the six digits shown on the Mac.
    Passkey,
    /// Passkey to compare with the number displayed by macOS.
    Confirm(u32),
    /// Mac canceled the attempt. Continue waiting for another connection.
    Canceled,
    /// Pairing is complete, the host is saved and Bluetooth settings are restored.
    Done(String),
    /// Failure with diagnostic detail.
    Fail(String),
}

impl PairLine {
    /// Parse a protocol record from the pairing helper.
    pub fn parse(line: &str) -> Option<PairLine> {
        let line = line.trim_end();
        let (word, rest) = line.split_once(' ').unwrap_or((line, ""));
        Some(match word {
            "status" => PairLine::Status(rest.into()),
            "waiting" => PairLine::Waiting(rest.parse().ok()?),
            "passkey?" if rest.is_empty() => PairLine::Passkey,
            "confirm" => PairLine::Confirm(rest.parse().ok()?),
            "canceled" if rest.is_empty() => PairLine::Canceled,
            "done" if !rest.is_empty() => PairLine::Done(rest.into()),
            "fail" => PairLine::Fail(rest.into()),
            _ => return None,
        })
    }
}

impl std::fmt::Display for PairLine {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        // Strip line breaks inside messages to preserve framing.
        let one = |text: &str| text.replace(['\n', '\r'], " ");
        match self {
            PairLine::Status(text) => write!(f, "status {}", one(text)),
            PairLine::Waiting(seconds) => write!(f, "waiting {seconds}"),
            PairLine::Passkey => f.write_str("passkey?"),
            PairLine::Confirm(code) => write!(f, "confirm {code:06}"),
            PairLine::Canceled => f.write_str("canceled"),
            PairLine::Done(address) => write!(f, "done {}", one(address)),
            PairLine::Fail(text) => write!(f, "fail {}", one(text)),
        }
    }
}

/// One line sent to the pairing helper's stdin.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PairAnswer {
    /// Six-digit reply to a passkey request.
    Passkey(u32),
    /// Retry using passkey entry.
    WithCode,
    /// Cancel or close stdin to stop and restore Bluetooth.
    Cancel,
}

impl PairAnswer {
    /// Parse recognized replies from stdin.
    pub fn parse(line: &str) -> Option<PairAnswer> {
        match line.trim() {
            "passkey" => Some(PairAnswer::WithCode),
            "cancel" => Some(PairAnswer::Cancel),
            code if code.len() == 6 && code.bytes().all(|b| b.is_ascii_digit()) => {
                code.parse().ok().map(PairAnswer::Passkey)
            }
            _ => None,
        }
    }
}

impl std::fmt::Display for PairAnswer {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        match self {
            PairAnswer::Passkey(code) => write!(f, "{code:06}"),
            PairAnswer::WithCode => f.write_str("passkey"),
            PairAnswer::Cancel => f.write_str("cancel"),
        }
    }
}

pub trait Link: Send {
    /// Link state shared by the header, banners and settings.
    fn state(&self) -> LinkState;
    /// BlueZ alias or Windows BLE name, when available.
    fn name(&self) -> Option<String> {
        None
    }
    fn connected(&self) -> bool;
    /// Check for a saved host address on Linux or device ID on Windows.
    fn paired(&self) -> bool {
        true
    }
    /// Send a keyboard or mouse report.
    fn send(&self, report: Report);
    /// Request reconnection on user input.
    fn wake(&self);
    /// Whether the laptop initiates connections. On Windows the Mac does.
    fn can_reconnect(&self) -> bool {
        false
    }
    /// Request immediate reconnection without waiting for retry.
    fn reconnect(&self) {
        self.wake();
    }
    /// Request radio power and expose progress through the link state.
    fn power_on(&self) {}
    /// Expose a changed physical keyboard type at the next connection.
    fn set_keyboard_type(&self, _keyboard_type: &'static str) {}
    /// Windows handles pairing inside the transport. Linux uses a separate command.
    fn can_repair(&self) -> bool {
        false
    }
    /// Forget the previous host and wait for a fresh bond.
    fn repair(&self) {}
    /// Whether the transport is waiting for a new pairing.
    fn repairing(&self) -> bool {
        false
    }
    /// Release all input and close the connection.
    fn stop(&mut self) {}
}

/// State written by Bluetooth workers and read by the window.
#[derive(Default)]
pub struct Status {
    state: Mutex<LinkState>,
    /// Reason the local radio is off, if any.
    off: Mutex<Option<Radio>>,
    /// Power activation pending.
    pub powering: AtomicBool,
    /// OS denied radio activation.
    pub denied: AtomicBool,
    /// System device name.
    name: Mutex<Option<String>>,
}

impl Status {
    pub fn set(&self, state: LinkState) {
        let mut s = self.state.lock().unwrap();
        if *s != state {
            log::info!("Mac: {}", state.for_log());
            *s = state;
        }
    }

    /// Record a local radio transition.
    pub fn set_off(&self, off: Option<Radio>) {
        let mut o = self.off.lock().unwrap();
        if *o != off {
            match off {
                Some(radio) => log::info!("Mac: {}", LinkState::BluetoothOff(radio)),
                None => log::info!("Laptop Bluetooth is on"),
            }
            if off.is_none() {
                self.denied.store(false, Ordering::Release);
            }
            *o = off;
        }
    }

    pub fn is_off(&self) -> bool {
        self.off.lock().unwrap().is_some()
    }

    /// A disabled radio takes priority over host status.
    pub fn get(&self) -> LinkState {
        match *self.off.lock().unwrap() {
            Some(radio) => LinkState::BluetoothOff(if self.powering.load(Ordering::Acquire) {
                Radio::TurningOn
            } else if self.denied.load(Ordering::Acquire) && radio != Radio::Switch {
                Radio::Denied
            } else {
                radio
            }),
            None => self.state.lock().unwrap().clone(),
        }
    }

    pub fn name(&self) -> Option<String> {
        self.name.lock().unwrap().clone()
    }

    pub fn set_name(&self, name: Option<&str>) {
        *self.name.lock().unwrap() = name.map(str::to_owned);
    }
}

/// Video-only link for use without Bluetooth.
pub struct NullLink(pub LinkState);

impl Link for NullLink {
    fn state(&self) -> LinkState {
        self.0.clone()
    }

    fn connected(&self) -> bool {
        false
    }

    fn paired(&self) -> bool {
        self.0 != LinkState::NotPaired
    }

    fn send(&self, _report: Report) {}

    fn wake(&self) {}
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bluetooth_off_wins() {
        let status = Status::default();
        status.set(LinkState::Connected { since: Instant::now() });
        assert!(status.get().connected());
        status.set_off(Some(Radio::Blocked));
        assert_eq!(status.get(), LinkState::BluetoothOff(Radio::Blocked), "Only this state while off");
        status.powering.store(true, Ordering::Release);
        assert_eq!(status.get(), LinkState::BluetoothOff(Radio::TurningOn));
        status.powering.store(false, Ordering::Release);
        status.denied.store(true, Ordering::Release);
        assert_eq!(status.get(), LinkState::BluetoothOff(Radio::Denied), "System denied the request");
        status.set_off(Some(Radio::Switch));
        assert_eq!(status.get(), LinkState::BluetoothOff(Radio::Switch), "Hardware switch differs from denied access");
        status.set_off(None);
        assert!(!status.denied.load(Ordering::Acquire), "Turning on clears the denial");
        assert!(status.get().connected());
    }

    #[test]
    fn pairing_log_omits_codes_shown_in_the_wizard() {
        for (step, code) in [
            (Pairing::Confirm(42), "000042"),
            (Pairing::Step("PIN: 4931".into()), "4931"),
            (Pairing::Step("Pairing code: 752419".into()), "752419"),
        ] {
            let state = LinkState::Pairing(step);
            assert!(state.to_string().contains(code));
            assert!(!state.for_log().to_string().contains(code));
        }
    }

    /// Round-trip Linux pairing records and reject unrelated lines.
    #[test]
    fn pair_lines_round_trip() {
        let lines = [
            PairLine::Status("Laptop “laptop” is discoverable over Bluetooth".into()),
            PairLine::Waiting(180),
            PairLine::Passkey,
            PairLine::Confirm(42),
            PairLine::Canceled,
            PairLine::Done("02:12:34:56:78:9A".into()),
            PairLine::Fail("Mac did not connect".into()),
        ];
        for line in lines {
            assert_eq!(PairLine::parse(&line.to_string()), Some(line.clone()), "{line}");
        }
        assert_eq!(PairLine::Confirm(42).to_string(), "confirm 000042", "Passkeys always contain six digits");
        assert_eq!(PairLine::Status("two\nlines".into()).to_string(), "status two lines");
        assert_eq!(PairLine::parse("waiting\r\n"), None);
        assert_eq!(PairLine::parse("Pairing code: 123456"), None);
        assert_eq!(PairLine::parse("done"), None, "Incomplete without an address");
        for answer in [PairAnswer::Passkey(7), PairAnswer::WithCode, PairAnswer::Cancel] {
            assert_eq!(PairAnswer::parse(&answer.to_string()), Some(answer));
        }
        assert_eq!(PairAnswer::Passkey(7).to_string(), "000007");
        assert_eq!(PairAnswer::parse(" 123456\n"), Some(PairAnswer::Passkey(123456)));
        assert_eq!(PairAnswer::parse("12345"), None, "Five digits are insufficient");
        assert_eq!(PairAnswer::parse("12345a"), None);
    }
}
