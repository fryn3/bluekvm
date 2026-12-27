//! Generate pointer traffic and check that the window coalesces redraws.
//!
//! Run `HOME=DIR cargo run --release --example redrawcheck -- [EVENTS_PER_SECOND] [SECONDS]`.
//!
//! Enable verbose logging in the test configuration. Use zero events per second as a baseline.

use std::time::{Duration, Instant};

use bluekvm::link::Link;
use sdl3::event::Event;
use sdl3::mouse::MouseState;

fn main() -> Result<(), String> {
    let arg = |n: usize, default: f64| std::env::args().nth(n).and_then(|a| a.parse().ok()).unwrap_or(default);
    let (rate, seconds) = (arg(1, 125.0), arg(2, 35.0));
    let opts = bluekvm::settings::Options::load();
    bluekvm::logger::init(opts.verbose, true);
    log::info!(target: "bluekvm.redrawcheck", "pointer over window, {rate} events/s, {seconds} s");
    #[cfg(target_os = "linux")]
    let link: Box<dyn Link> = {
        let host = bluekvm::config::load().get("host").and_then(|v| v.as_str()).map(str::to_owned);
        Box::new(bluekvm::bt::BluetoothLink::start(host.as_deref(), opts.keyboard_type)?)
    };
    #[cfg(windows)]
    let link: Box<dyn Link> = {
        let host = bluekvm::config::load().get("ble_host").and_then(|v| v.as_str()).map(str::to_owned);
        Box::new(bluekvm::ble::BleLink::start(host, opts.keyboard_type, None))
    };
    let device = bluekvm::capture::DEFAULT_DEVICE.to_string();
    let mut app = bluekvm::app::App::new(opts, link, true, device, bluekvm::audio::DEFAULT_SOURCE.into())?;
    let sdl = sdl3::init().map_err(|e| e.to_string())?;
    let sender = sdl.event().map_err(|e| e.to_string())?.event_sender();
    std::thread::spawn(move || {
        let start = Instant::now();
        let step = Duration::from_secs_f64(if rate > 0.0 { 1.0 / rate } else { 0.1 });
        let mut n = 0.0f32;
        while start.elapsed().as_secs_f64() < seconds {
            if rate > 0.0 {
                // Sweep the 1440 × 856 window across both header and video.
                let (x, y) = (20.0 + (n * 3.0) % 1400.0, 10.0 + (n * 5.0) % 830.0);
                let mousestate = MouseState::from_sdl_state(0);
                let motion =
                    Event::MouseMotion { timestamp: 0, window_id: 0, which: 0, mousestate, x, y, xrel: 3.0, yrel: 5.0 };
                let _ = sender.push_event(motion);
                n += 1.0;
            }
            std::thread::sleep(step);
        }
        let _ = sender.push_event(Event::Quit { timestamp: 0 });
    });
    app.run();
    drop(sdl);
    Ok(())
}
