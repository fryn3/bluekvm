//! Convert typed device states to user-facing summaries, tooltips and log lines.

use crate::i18n::{message, tr};
use std::fmt;
use std::time::Instant;

use egui::Color32;

use super::theme;
use crate::audio::AudioState;
use crate::capture::{Format, VideoState};
use crate::link::{LinkState, Pairing, Radio, Unpaired, Why};

/// System location for enabling Bluetooth manually.
pub const SYSTEM_BLUETOOTH: &str =
    if cfg!(windows) { "in Settings → Bluetooth & devices" } else { "in system settings" };

/// Calculate local HH:MM with millisecond precision to avoid flicker at minute boundaries.
fn clock(at: Instant) -> String {
    let ((h, m, s, ms), _) = crate::logger::local_time();
    let now = ((h * 3600 + m * 60 + s) as i64) * 1000 + ms as i64;
    let then = (now - at.elapsed().as_millis() as i64).rem_euclid(24 * 3600 * 1000) / 1000;
    format!("{:02}:{:02}", then / 3600, then / 60 % 60)
}

impl fmt::Display for Why {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        f.write_str(match self {
            Why::Dropped => tr("Mac asleep, off or out of range"),
            Why::NoAnswer => tr("Mac is not responding. It may be asleep, off or out of range"),
            Why::Refused => tr("Mac refused the connection"),
            Why::Denied => tr("Mac denied access. The pairing may have been removed"),
            Why::Os(text) => text,
        })
    }
}

impl fmt::Display for Unpaired {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        let laptop = if cfg!(windows) { "Windows" } else { tr("Laptop") };
        match self {
            Unpaired::ByMac => f.write_str(tr("Mac removed the pairing. Pair again")),
            Unpaired::ByLaptop => f.write_str(&message("{0} forgot this Mac. Pair again", &[&laptop])),
            Unpaired::AsComputer => f.write_str(tr("Paired as a computer. Pair again as a keyboard")),
            Unpaired::Unrecognized => f.write_str(tr("Mac disconnects immediately. Pair again")),
        }
    }
}

impl fmt::Display for Pairing {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        match self {
            Pairing::Password => f.write_str(tr("waiting for administrator password")),
            Pairing::Step(line) => f.write_str(line),
            Pairing::Forgetting => f.write_str(tr("Windows is forgetting the previous Mac…")),
            Pairing::NotForgotten(result) => f.write_str(&message("Windows could not forget the previous Mac ({0}). Remove it in Settings → Bluetooth & devices", &[&result])),
            Pairing::Waiting if cfg!(windows) => {
                f.write_str(tr("On the Mac, open System Settings → Bluetooth and click Connect next to Bluetooth Device"))
            }
            Pairing::Waiting => {
                f.write_str(tr("On the Mac, open System Settings → Bluetooth and click Connect next to this laptop"))
            }
            Pairing::Passkey => f.write_str(tr("Enter the six-digit code from the Mac in bluekvm")),
            Pairing::Confirm(code) => f.write_str(&message("Confirm on the Mac if the code matches {0}", &[&format_args!("{:06}",code)])),
            Pairing::AsComputer(name) => f.write_str(&message("{0} paired as a computer. If input does not work, close Bluetooth & devices in Windows Settings and pair again.", &[&name])),
        }
    }
}

/// Long descriptions for Settings, tooltips and logs.
impl fmt::Display for LinkState {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        match self {
            LinkState::Connecting => f.write_str(tr("connecting…")),
            LinkState::Retrying { why, retry } => f.write_str(&message("{0} · retrying in {1} s", &[&why, &retry])),
            LinkState::Connected { since } => f.write_str(&message("connected since {0}", &[&clock(*since)])),
            // Windows waits for the Mac.
            LinkState::Lost(Why::Dropped) if cfg!(windows) => {
                f.write_str(tr("disconnected. The Mac will reconnect when it wakes up"))
            }
            LinkState::Lost(_) if cfg!(windows) => f.write_str(tr("waiting for Mac to wake and reconnect")),
            LinkState::Lost(why @ Why::Denied) => f.write_str(&message("disconnected. {0}. Pair again", &[&why])),
            LinkState::Lost(why) => {
                f.write_str(&message("disconnected. {0}. Click Reconnect or click the video in Control mode", &[&why]))
            }
            LinkState::BluetoothOff(radio) => {
                f.write_str(tr("Bluetooth is off"))?;
                match radio {
                    Radio::Off => Ok(()),
                    Radio::Blocked => f.write_str(tr(" in system settings")),
                    Radio::Switch => f.write_str(tr(" at the hardware switch")),
                    Radio::Denied => f.write_str(&message(" — turn it on {0}", &[&tr(SYSTEM_BLUETOOTH)])),
                    Radio::TurningOn => f.write_str(tr(" — turning on…")),
                }
            }
            LinkState::NoAdapter => f.write_str(tr("no Bluetooth adapter")),
            LinkState::Unsupported => f.write_str(tr("Bluetooth adapter does not support BLE peripheral mode")),
            LinkState::NotPaired if cfg!(windows) => f.write_str(tr("not paired. Choose Pair again… in the menu")),
            LinkState::NotPaired => f.write_str(tr("not paired. Choose Pair again… or run bluekvm pair")),
            LinkState::Unpaired(why) => write!(f, "{why}"),
            LinkState::Pairing(step) => f.write_str(&message("pairing · {0}", &[&step])),
            LinkState::Error(text) => f.write_str(&message("Bluetooth error: {0} — retrying", &[&text])),
            LinkState::Disabled => f.write_str(tr("Input disabled (--no-bt)")),
        }
    }
}

impl fmt::Display for Format {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        write!(f, "{} × {}, {:.0} fps", self.width, self.height, self.fps)
    }
}

impl fmt::Display for VideoState {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        match self {
            VideoState::Starting => f.write_str(tr("starting…")),
            VideoState::Running(format) => write!(f, "{format}"),
            VideoState::ScreenOff => {
                f.write_str(tr("Mac display asleep. The capture card is showing its no-signal frame"))
            }
            VideoState::NoSignal => f.write_str(tr("no signal")),
            VideoState::Unplugged => f.write_str(tr("capture card disconnected")),
            VideoState::Busy => f.write_str(tr("capture card in use. Close the other app")),
            VideoState::Stalled => f.write_str(tr("no frames received. Reopening capture card")),
            VideoState::NoMjpeg(fourcc) if fourcc.is_empty() => f.write_str(tr("capture card does not support MJPEG")),
            VideoState::NoMjpeg(fourcc) => f.write_str(&message("capture card only offers {0}, not MJPEG", &[&fourcc])),
            VideoState::Failed(text) => f.write_str(text),
        }
    }
}

/// Shared status indicator color.
pub fn link_color(link: &LinkState) -> Color32 {
    match link {
        LinkState::Connected { .. } => theme::SUCCESS,
        LinkState::Unpaired(_) | LinkState::Error(_) | LinkState::NoAdapter | LinkState::Unsupported => theme::ERROR,
        LinkState::Disabled => theme::TEXT_FAINT,
        _ => theme::WARNING,
    }
}

/// Short connection status for the toolbar.
fn short(link: &LinkState) -> String {
    match link {
        LinkState::Connecting => tr("connecting…").into(),
        LinkState::Retrying { retry, .. } => message("offline · retrying in {0} s", &[&retry]),
        LinkState::Connected { .. } => tr("connected").into(),
        LinkState::Lost(Why::NoAnswer) if cfg!(windows) => tr("waiting for Mac").into(),
        LinkState::Lost(_) => tr("offline").into(),
        LinkState::BluetoothOff(Radio::TurningOn) => tr("turning on Bluetooth…").into(),
        LinkState::BluetoothOff(_) => tr("Bluetooth off").into(),
        LinkState::NoAdapter => tr("no Bluetooth").into(),
        LinkState::Unsupported => tr("incompatible adapter").into(),
        LinkState::NotPaired => tr("not paired").into(),
        LinkState::Unpaired(Unpaired::ByMac) => tr("Mac forgot this laptop").into(),
        LinkState::Unpaired(Unpaired::ByLaptop) => tr("pairing removed").into(),
        LinkState::Unpaired(Unpaired::AsComputer) => tr("paired as computer").into(),
        LinkState::Unpaired(Unpaired::Unrecognized) => tr("laptop not recognized").into(),
        LinkState::Pairing(Pairing::Password) => tr("pairing · administrator password").into(),
        LinkState::Pairing(Pairing::Step(line)) => message("pairing · {0}", &[&line]),
        LinkState::Pairing(Pairing::Passkey) => tr("pairing · enter the Mac code").into(),
        LinkState::Pairing(Pairing::Confirm(code)) => message("pairing · code {0}", &[&format_args!("{:06}", code)]),
        LinkState::Pairing(Pairing::Forgetting) => tr("pairing · removing previous Mac").into(),
        LinkState::Pairing(Pairing::NotForgotten(_)) => tr("pairing · previous Mac still paired").into(),
        LinkState::Pairing(Pairing::Waiting) => tr("pairing · waiting for Mac").into(),
        LinkState::Pairing(Pairing::AsComputer(_)) => tr("pairing · paired as computer").into(),
        LinkState::Error(_) => tr("Bluetooth error").into(),
        LinkState::Disabled => tr("video only").into(),
    }
}

/// Short video status and capture health.
fn video_short(video: &VideoState, paused: bool) -> (String, bool) {
    match video {
        VideoState::Running(_) if paused => (tr("paused").into(), true),
        VideoState::Running(format) => (format.to_string(), true),
        VideoState::Starting => (tr("starting video…").into(), true),
        VideoState::ScreenOff => (tr("display asleep").into(), false),
        VideoState::NoSignal => (tr("no signal").into(), false),
        VideoState::Unplugged => (tr("no capture card").into(), false),
        VideoState::Busy => (tr("capture card busy").into(), false),
        VideoState::Stalled => (tr("no frames received").into(), false),
        VideoState::NoMjpeg(_) => (tr("capture card does not support MJPEG").into(), false),
        VideoState::Failed(_) => (tr("capture error").into(), false),
    }
}

/// Inputs to all status descriptions.
pub struct Facts<'a> {
    pub link: &'a LinkState,
    pub video: &'a VideoState,
    pub audio: AudioState,
    /// Frozen because the window lost focus.
    pub paused: bool,
    pub control: bool,
    pub release_name: &'a str,
}

/// Toolbar text, indicator color and connection spinner.
#[derive(Debug, PartialEq)]
pub struct Line {
    pub text: String,
    pub dot: Color32,
    pub color: Color32,
    pub busy: bool,
}

/// Show the release key during control and connection details in View.
pub fn header(f: &Facts) -> Line {
    let dot = link_color(f.link);
    let busy = matches!(f.link, LinkState::Connecting | LinkState::BluetoothOff(Radio::TurningOn));
    let line = |text, color| Line { text, dot, color, busy };
    if f.control && f.link.connected() {
        return line(message("control · {0} to return", &[&f.release_name]), theme::ACCENT_TEXT);
    }
    let (video, ok) = video_short(f.video, f.paused);
    let video_color = if ok { theme::TEXT_DIM } else { theme::WARNING_TEXT };
    match f.link {
        LinkState::Connected { .. } => line(message("connected · {0}", &[&video]), video_color),
        LinkState::Disabled => line(message("video only · {0}", &[&video]), video_color),
        link if dot == theme::ERROR => line(short(link), theme::ERROR_TEXT),
        link => line(short(link), theme::WARNING_TEXT),
    }
}

/// Local tooltip rows with optional indicator colors. They can contain device names and pairing codes.
pub fn lines(f: &Facts) -> Vec<(String, Option<Color32>)> {
    let running = matches!(f.video, VideoState::Running(_));
    let video = if running && f.paused { tr("paused while out of focus").into() } else { f.video.to_string() };
    vec![
        (message("Mac: {0}", &[&f.link]), Some(link_color(f.link))),
        (message("Video: {0}", &[&video]), Some(if running { theme::SUCCESS } else { theme::WARNING })),
        match f.audio {
            AudioState::Failed => (tr("Audio: failed to start. See log.").into(), Some(theme::WARNING)),
            AudioState::Off => (tr("Audio: off").into(), None),
            AudioState::On => (tr("Audio: on").into(), Some(theme::SUCCESS)),
        },
        if f.control {
            (message("Control — press {0} to return to View", &[&f.release_name]), None)
        } else {
            (message("View — click the video or press {0} to control the Mac", &[&f.release_name]), None)
        },
    ]
}

#[cfg(test)]
mod tests {
    use super::*;

    fn facts<'a>(link: &'a LinkState, video: &'a VideoState) -> Facts<'a> {
        Facts { link, video, audio: AudioState::On, paused: false, control: false, release_name: "Right Alt" }
    }

    #[test]
    fn header_line() {
        let running = VideoState::Running(Format { width: 1920, height: 1080, fps: 60.0 });
        let connected = LinkState::Connected { since: Instant::now() };
        let line = header(&facts(&connected, &running));
        assert_eq!(
            (line.text.as_str(), line.dot, line.busy),
            ("connected · 1920 × 1080, 60 fps", theme::SUCCESS, false)
        );
        let line = header(&Facts { control: true, ..facts(&connected, &running) });
        assert_eq!(line.text, "control · Right Alt to return");
        // Display sleep leaves input connected.
        let line = header(&facts(&connected, &VideoState::ScreenOff));
        assert_eq!((line.text.as_str(), line.color), ("connected · display asleep", theme::WARNING_TEXT));
        // Show disconnection even in Control mode.
        let lost = LinkState::Lost(Why::Dropped);
        let line = header(&Facts { control: true, ..facts(&lost, &running) });
        assert_eq!((line.text.as_str(), line.dot), ("offline", theme::WARNING));
        let line = header(&facts(&LinkState::Connecting, &running));
        assert!(line.busy, "Show spinner while connecting");
        let line = header(&facts(&LinkState::Unpaired(Unpaired::ByMac), &running));
        assert_eq!((line.text.as_str(), line.color), ("Mac forgot this laptop", theme::ERROR_TEXT));
        let line = header(&facts(&LinkState::Disabled, &VideoState::Unplugged));
        assert_eq!(line.text, "video only · no capture card");
    }

    #[test]
    fn detail_lines() {
        let off = LinkState::BluetoothOff(Radio::Denied);
        let lines = lines(&Facts { paused: true, ..facts(&off, &VideoState::Busy) });
        assert_eq!(lines[0].0, format!("Mac: Bluetooth is off — turn it on {SYSTEM_BLUETOOTH}"));
        assert_eq!(lines[0].1, Some(theme::WARNING));
        // Only live video can be paused.
        assert_eq!(lines[1], ("Video: capture card in use. Close the other app".into(), Some(theme::WARNING)));
        assert_eq!(lines[3].0, "View — click the video or press Right Alt to control the Mac");
        let running = VideoState::Running(Format { width: 1280, height: 720, fps: 30.0 });
        let connected = LinkState::Connected { since: Instant::now() };
        let lines = super::lines(&Facts { paused: true, ..facts(&connected, &running) });
        assert_eq!(lines[1], ("Video: paused while out of focus".into(), Some(theme::SUCCESS)));
        assert!(lines[0].0.starts_with("Mac: connected since "), "{}", lines[0].0);
    }

    #[test]
    fn retrying_and_lost() {
        let retry = LinkState::Retrying { why: Why::NoAnswer, retry: 5 };
        assert_eq!(retry.to_string(), "Mac is not responding. It may be asleep, off or out of range · retrying in 5 s");
        assert_eq!(short(&retry), "offline · retrying in 5 s");
        if cfg!(windows) {
            assert_eq!(LinkState::Lost(Why::NoAnswer).to_string(), "waiting for Mac to wake and reconnect");
        } else {
            assert_eq!(
                LinkState::Lost(Why::Refused).to_string(),
                "disconnected. Mac refused the connection. Click Reconnect or click the video in Control mode"
            );
        }
    }
}
