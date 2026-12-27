//! Use a laptop to display HDMI capture and send keyboard and mouse input to a Mac over Bluetooth.

// Launch without a console on Windows. When started from a terminal, attach to its console in win.rs.
#![cfg_attr(windows, windows_subsystem = "windows")]

use clap::Parser;

use bluekvm::settings::{Options, RELEASE_KEYS};
use bluekvm::{app, audio, capture, config, hid, link, logger};

#[derive(Parser)]
#[command(
    name = "bluekvm",
    version,
    about = "View a Mac via HDMI capture and control it over Bluetooth. Setup opens automatically for an unpaired Mac. On Linux you can also run bluekvm pair.",
    after_help = "Click the video or tap the switch key (--release-key) to control the Mac. Tap again to return. Hold for shortcuts, or combine with F for full screen or Q to quit. In View mode, F11 toggles full screen and F10 opens the menu. Settings persist. Command-line options apply to this session only, except --keyboard-type."
)]
struct Args {
    /// Mac Bluetooth address on Linux (defaults to the address saved by bluekvm pair)
    #[arg(long)]
    host: Option<String>,
    /// Show video without sending keyboard or mouse input
    #[arg(long)]
    no_bt: bool,
    /// Tap to switch control, hold for shortcuts, or combine with a letter (default: rctrl)
    #[arg(long, value_parser = RELEASE_KEYS.map(|k| k.0))]
    release_key: Option<String>,
    /// Map Alt to Command and Super to Option
    #[arg(long, overrides_with = "no_swap_alt_cmd")]
    swap_alt_cmd: bool,
    #[arg(long, hide = true)]
    no_swap_alt_cmd: bool,
    /// Remember this keyboard type on the Mac side (default: ansi)
    #[arg(long, value_parser = hid::KEYBOARD_TYPES.map(|k| k.0))]
    keyboard_type: Option<String>,
    /// Scale scroll speed
    #[arg(long)]
    wheel_scale: Option<f64>,
    /// Start in full screen
    #[arg(long, overrides_with = "no_fullscreen")]
    fullscreen: bool,
    #[arg(long, hide = true)]
    no_fullscreen: bool,
    /// Capture resolution, such as 1920x1080 (default)
    #[arg(long, value_parser = parse_size)]
    size: Option<(u32, u32)>,
    /// Capture frame rate (default: 60)
    #[arg(long)]
    fps: Option<u32>,
    /// Capture device path on Linux or part of a camera name on Windows
    #[arg(long, default_value = capture::DEFAULT_DEVICE)]
    device: String,
    /// Part of the capture card’s audio device name
    #[arg(long, default_value = audio::DEFAULT_SOURCE)]
    audio_source: String,
    /// Disable audio playback
    #[arg(long, overrides_with = "no_mute")]
    mute: bool,
    #[arg(long, hide = true)]
    no_mute: bool,
    /// Enable detailed logging and save a Mac screenshot every two seconds
    #[arg(short, long, overrides_with = "no_verbose")]
    verbose: bool,
    #[arg(long, hide = true)]
    no_verbose: bool,
}

fn parse_size(text: &str) -> Result<(u32, u32), String> {
    let (w, h) = text.split_once('x').ok_or("expected WIDTHxHEIGHT, for example 1920x1080")?;
    Ok((w.parse().map_err(|_| "width must be a number")?, h.parse().map_err(|_| "height must be a number")?))
}

/// Convert a pair of opposing flags to an optional override.
fn flag(on: bool, off: bool) -> Option<bool> {
    if on {
        Some(true)
    } else if off {
        Some(false)
    } else {
        None
    }
}

#[derive(Parser)]
#[command(
    name = "bluekvm pair",
    bin_name = "bluekvm pair",
    about = "Pair this laptop as a Bluetooth keyboard and mouse. On Linux, pairing requests administrator access via sudo or pkexec. Windows forgets the previous Mac and waits for a new pairing."
)]
struct PairArgs {
    /// Seconds to wait for the Mac
    #[arg(long, default_value_t = 180)]
    timeout: u64,
    /// Request a six-digit passkey if pairing without one fails. Windows handles its own pairing dialog.
    #[arg(long)]
    passkey: bool,
    /// Remember this keyboard type on the Mac side (default: ansi)
    #[arg(long, value_parser = hid::KEYBOARD_TYPES.map(|k| k.0))]
    keyboard_type: Option<String>,
    #[arg(short, long)]
    verbose: bool,
    /// Linux setup wizard mode. Write status records to stdout and read the passkey from stdin.
    #[arg(long, hide = true)]
    ui: bool,
}

/// On Linux, pair as root. Relaunch via sudo from a terminal or pkexec from the GUI.
#[cfg(target_os = "linux")]
fn pair(argv: &[String]) -> i32 {
    let args = PairArgs::parse_from(argv);
    if unsafe { libc::geteuid() } != 0 {
        if bluekvm::pair::no_new_privs() {
            eprintln!("bluekvm pair: sudo cannot run under no_new_privs. Use a regular terminal.");
            return 1;
        }
        let exe = std::env::current_exe().map(|p| p.display().to_string()).unwrap_or_else(|_| argv[0].clone());
        let elevate = if unsafe { libc::isatty(0) } == 1 { "sudo" } else { "pkexec" };
        let err = std::os::unix::process::CommandExt::exec(std::process::Command::new(elevate).arg(exe).args(argv));
        eprintln!("{elevate}: {err}");
        return 1;
    }
    logger::init(args.verbose, false);
    let keyboard_type = remember_keyboard_type(&args.keyboard_type);
    bluekvm::pair::run(std::time::Duration::from_secs(args.timeout), args.passkey, keyboard_type, args.ui)
}

/// On Windows, use the same BLE pairing flow as Pair again in the window.
#[cfg(windows)]
fn pair(argv: &[String]) -> i32 {
    let args = PairArgs::parse_from(argv);
    logger::init(args.verbose, false);
    let keyboard_type = remember_keyboard_type(&args.keyboard_type);
    bluekvm::ble::pair(std::time::Duration::from_secs(args.timeout), keyboard_type)
}

/// Persist an explicit keyboard type or use the previous choice.
fn remember_keyboard_type(chosen: &Option<String>) -> &'static str {
    if let Some(t) = chosen {
        let _ = config::set("keyboard_type", serde_json::json!(t));
    }
    Options::load().keyboard_type
}

/// Connect to the Mac unless disabled by --no-bt.
fn connect(args: &Args, opts: &Options) -> Box<dyn link::Link> {
    if args.no_bt {
        return Box::new(link::NullLink(link::LinkState::Disabled));
    }
    bluetooth(args, opts)
}

/// Linux uses Classic HID. Monitor the adapter until pairing supplies an address.
#[cfg(target_os = "linux")]
fn bluetooth(args: &Args, opts: &Options) -> Box<dyn link::Link> {
    let saved = config::load().get("host").and_then(|v| v.as_str()).map(str::to_owned);
    let host = args.host.clone().or(saved);
    match bluekvm::bt::BluetoothLink::start(host.as_deref(), opts.keyboard_type) {
        Ok(link) => Box::new(link),
        Err(e) => {
            eprintln!("{e}");
            std::process::exit(2);
        }
    }
}

/// Windows stores the BLE device ID and waits for a pairing request if it is absent.
#[cfg(windows)]
fn bluetooth(args: &Args, opts: &Options) -> Box<dyn link::Link> {
    if args.host.is_some() {
        log::info!("Windows uses a saved device ID. The --host option is ignored.");
    }
    let host = config::load().get("ble_host").and_then(|v| v.as_str()).map(str::to_owned);
    Box::new(bluekvm::ble::BleLink::start(host, opts.keyboard_type, None))
}

fn main() {
    let argv: Vec<String> = std::env::args().collect();
    #[cfg(windows)]
    bluekvm::win::attach_console();
    if argv.get(1).map(String::as_str) == Some("pair") {
        std::process::exit(pair(&argv[1..]));
    }
    let args = Args::parse();
    // Adjust the process environment before starting any threads.
    #[cfg(target_os = "linux")]
    unsafe {
        bluekvm::render::keep_nvidia_asleep();
    }
    if let Some(t) = &args.keyboard_type {
        // Only the keyboard type persists across runs.
        let _ = config::set("keyboard_type", serde_json::json!(t));
    }
    let mut opts = Options::load();
    if let Some(k) = &args.release_key {
        opts.release_key = RELEASE_KEYS.iter().find(|r| r.0 == k).map_or("rctrl", |r| r.0);
    }
    if let Some(t) = &args.keyboard_type {
        opts.keyboard_type = hid::KEYBOARD_TYPES.iter().find(|k| k.0 == t).map_or("ansi", |k| k.0);
    }
    if let Some(v) = flag(args.swap_alt_cmd, args.no_swap_alt_cmd) {
        opts.swap_alt_cmd = v;
    }
    if let Some(v) = args.wheel_scale {
        opts.wheel_scale = v;
    }
    if let Some(v) = flag(args.fullscreen, args.no_fullscreen) {
        opts.fullscreen = v;
    }
    if let Some(v) = args.size {
        opts.size = v;
    }
    if let Some(v) = args.fps {
        opts.fps = v;
    }
    if let Some(v) = flag(args.mute, args.no_mute) {
        opts.mute = v;
    }
    if let Some(v) = flag(args.verbose, args.no_verbose) {
        opts.verbose = v;
    }
    logger::init(opts.verbose, true);
    // Log the date once per run. Each message has a time stamp.
    let (_, date) = logger::local_time();
    // Command-line arguments and raw config may contain Bluetooth identifiers.
    log::info!("{date}, bluekvm {} ({}); {opts:?}", env!("CARGO_PKG_VERSION"), std::env::consts::OS);

    #[cfg(windows)]
    if bluekvm::win::show_running() {
        log::info!("bluekvm is already running. Activating its window.");
        return;
    }
    let link = connect(&args, &opts);
    match app::App::new(opts, link, !args.no_bt, args.device, args.audio_source) {
        Ok(mut app) => app.run(),
        Err(e) => {
            log::error!("could not open window: {e}");
            std::process::exit(1);
        }
    }
    log::info!("window closed");
}
