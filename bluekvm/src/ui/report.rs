//! Clipboard diagnostics. Use fixed labels and explicit fields here. Local status messages,
//! overlay text and logs may contain identifiers, pairing codes or arbitrary system errors.

use super::status::Facts;
use crate::audio::AudioState;
use crate::capture::VideoState;
use crate::hid::KEYBOARD_TYPES;
use crate::link::{LinkState, Pairing, Radio, Unpaired, Why};
use crate::metrics::{NBSP, Performance};
use crate::settings::{Options, SCALES};

pub(crate) fn text(f: &Facts, o: &Options, performance: Option<Performance>) -> String {
    let version = env!("CARGO_PKG_VERSION");
    let os = if cfg!(windows) { "Windows" } else { "Linux" };
    let mac = connection(f.link);
    let video = video(f.video, f.paused);
    let audio = match f.audio {
        AudioState::On => "on",
        AudioState::Off => "off",
        AudioState::Failed => "failed",
    };
    let mode = if f.control { "Control" } else { "View" };
    let metrics = match performance {
        _ if !o.metrics && !o.verbose => "disabled".into(),
        Some(sample) => sample.report_lines().join("\n  ").replace(NBSP, " "),
        None => "waiting for samples".into(),
    };
    let settings = settings(o);
    format!(
        "bluekvm {version}, {os}\n\n\
         Mac: {mac}\nVideo: {video}\nAudio: {audio}\nMode: {mode}\n\n\
         Metrics:\n  {metrics}\n\nSettings:\n  {settings}\n"
    )
}

fn reason(why: &Why) -> &'static str {
    match why {
        Why::Dropped => "connection dropped",
        Why::NoAnswer => "no answer",
        Why::Refused => "refused",
        Why::Denied => "access denied",
        Why::Os(_) => "system error",
    }
}

fn connection(link: &LinkState) -> String {
    match link {
        LinkState::Connecting => "connecting",
        LinkState::Retrying { why, retry } => return format!("retrying in {retry} s ({})", reason(why)),
        LinkState::Connected { .. } => "connected",
        LinkState::Lost(why) => return format!("disconnected ({})", reason(why)),
        LinkState::BluetoothOff(radio) => match radio {
            Radio::Off => "Bluetooth off",
            Radio::Blocked => "Bluetooth blocked by software",
            Radio::Switch => "Bluetooth blocked by hardware",
            Radio::Denied => "Bluetooth access denied",
            Radio::TurningOn => "turning Bluetooth on",
        },
        LinkState::NoAdapter => "no Bluetooth adapter",
        LinkState::Unsupported => "unsupported Bluetooth adapter",
        LinkState::NotPaired => "not paired",
        LinkState::Unpaired(why) => match why {
            Unpaired::ByMac => "pairing removed by Mac",
            Unpaired::ByLaptop => "pairing removed by laptop",
            Unpaired::AsComputer => "paired as computer",
            Unpaired::Unrecognized => "pairing unrecognized",
        },
        LinkState::Pairing(step) => match step {
            Pairing::Password => "pairing (awaiting authorization)",
            Pairing::Step(_) => "pairing",
            Pairing::Forgetting => "pairing (removing previous pairing)",
            Pairing::NotForgotten(_) => "pairing (previous pairing removal failed)",
            Pairing::Waiting => "pairing (waiting for Mac)",
            Pairing::Passkey => "pairing (passkey requested)",
            Pairing::Confirm(_) => "pairing (confirmation requested)",
            Pairing::AsComputer(_) => "pairing (paired as computer)",
        },
        LinkState::Error(_) => "Bluetooth error",
        LinkState::Disabled => "Bluetooth input disabled",
    }
    .into()
}

fn video(state: &VideoState, paused: bool) -> String {
    match state {
        VideoState::Starting => "starting",
        VideoState::Running(f) => {
            let state = if paused { "paused" } else { "running" };
            return format!("{state} ({}x{}, {:.0} fps)", f.width, f.height, f.fps);
        }
        VideoState::ScreenOff => "display asleep",
        VideoState::NoSignal => "no signal",
        VideoState::Unplugged => "capture card disconnected",
        VideoState::Busy => "capture card busy",
        VideoState::Stalled => "stalled",
        VideoState::NoMjpeg(_) => "MJPEG unavailable",
        VideoState::Failed(_) => "capture error",
    }
    .into()
}

fn settings(o: &Options) -> String {
    // Return only identifiers from the built-in tables, never a value supplied by the caller.
    let scale = SCALES.iter().find(|s| s.0 == o.scale).map_or("unknown", |s| s.0);
    let keyboard = KEYBOARD_TYPES.iter().find(|k| k.0 == o.keyboard_type).map_or("unknown", |k| k.0);
    let (width, height) = o.size;
    format!(
        "size={width}x{height} fps={} max_fps={} scale={scale}\n  \
         freeze_unfocused={} mute={}\n  \
         keyboard_type={keyboard} swap_alt_cmd={}\n  \
         metrics={} verbose={}",
        o.fps, o.max_fps, o.freeze_unfocused, o.mute, o.swap_alt_cmd, o.metrics, o.verbose
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::capture::Format;
    use std::time::Instant;

    const PRIVATE: &str = "Private Mac AA:BB:CC:DD:EE:FF\r\nC:\\Users\\Test\\secret /home/test/input";

    fn facts<'a>(link: &'a LinkState, video: &'a VideoState) -> Facts<'a> {
        Facts { link, video, audio: AudioState::Failed, paused: false, control: false, release_name: PRIVATE }
    }

    #[test]
    fn report_only_includes_selected_fields() {
        let opts = Options {
            language: PRIVATE,
            release_key: PRIVATE,
            mac_layouts: PRIVATE,
            stay_awake_key: PRIVATE,
            keyboard_type: PRIVATE,
            scale: PRIVATE,
            metrics: false,
            ..Options::default()
        };
        let link = LinkState::Pairing(Pairing::Confirm(752419));
        let video = VideoState::Failed(PRIVATE.into());
        let report = text(&facts(&link, &video), &opts, None);
        let os = if cfg!(windows) { "Windows" } else { "Linux" };
        assert_eq!(
            report,
            format!(
                "bluekvm {}, {os}\n\n\
                 Mac: pairing (confirmation requested)\nVideo: capture error\nAudio: failed\nMode: View\n\n\
                 Metrics:\n  disabled\n\nSettings:\n  size=1920x1080 fps=60 max_fps=0 scale=unknown\n  \
                 freeze_unfocused=false mute=false\n  keyboard_type=unknown swap_alt_cmd=false\n  \
                 metrics=false verbose=false\n",
                env!("CARGO_PKG_VERSION")
            )
        );
    }

    #[test]
    fn local_details_stay_out_even_with_diagnostics_enabled() {
        let opts = Options { metrics: false, verbose: true, ..Options::default() };
        for (link, expected) in [
            (LinkState::Error(PRIVATE.into()), "Bluetooth error"),
            (LinkState::Lost(Why::Os(PRIVATE.into())), "disconnected (system error)"),
            (LinkState::Retrying { why: Why::Os(PRIVATE.into()), retry: 3 }, "retrying in 3 s (system error)"),
            (LinkState::Pairing(Pairing::Step(PRIVATE.into())), "pairing"),
            (LinkState::Pairing(Pairing::NotForgotten(PRIVATE.into())), "pairing (previous pairing removal failed)"),
            (LinkState::Pairing(Pairing::AsComputer(PRIVATE.into())), "pairing (paired as computer)"),
        ] {
            let video = VideoState::NoMjpeg(PRIVATE.into());
            let report = text(&facts(&link, &video), &opts, None);
            assert!(report.contains(&format!("\nMac: {expected}\nVideo: MJPEG unavailable\n")));
            assert!(report.contains("waiting for samples"));
            for secret in ["Private Mac", "AA:BB", "C:\\", "/home/", "Options {", "Recent log entries"] {
                assert!(!report.contains(secret), "{report}");
            }
        }
    }

    #[test]
    fn distinguish_negotiated_video_from_requested_settings() {
        let opts = Options { fps: 30, max_fps: 15, scale: "economy", keyboard_type: "iso", ..Options::default() };
        let link = LinkState::Connected { since: Instant::now() };
        let video = VideoState::Running(Format { width: 1280, height: 720, fps: 59.94 });
        let mut f = Facts { control: true, audio: AudioState::On, ..facts(&link, &video) };
        let report = text(&f, &opts, None);
        assert!(report.contains("Mac: connected\nVideo: running (1280x720, 60 fps)\nAudio: on\nMode: Control\n"));
        assert!(report.contains("size=1920x1080 fps=30 max_fps=15 scale=economy"));
        assert!(report.contains("keyboard_type=iso"));
        f.paused = true;
        assert!(text(&f, &opts, None).contains("Video: paused (1280x720, 60 fps)"));
    }
}
