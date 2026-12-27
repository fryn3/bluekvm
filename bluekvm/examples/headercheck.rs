//! Verify that moving to the top edge reveals the full-screen header in View mode only.
//!
//! Run `HOME=DIR BLUEKVM_SCREENSHOT=test.ppm cargo run --release --example headercheck -- MODE`.
//!
//! Use `top` for a visible header, `away` to let it hide or `control` to keep input on the Mac.

use std::time::{Duration, Instant};

use bluekvm::link::Link;
use sdl3::event::Event;
use sdl3::keyboard::{Keycode, Mod, Scancode};
use sdl3::mouse::{MouseButton, MouseState};

fn main() -> Result<(), String> {
    let mode = std::env::args().nth(1).unwrap_or_else(|| "top".into());
    let opts = bluekvm::settings::Options::load();
    let (release, _) = bluekvm::settings::release_key(opts.release_key);
    bluekvm::logger::init(opts.verbose, true);
    log::info!(target: "bluekvm.headercheck", "full-screen toolbar: {mode}");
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
        let at = |seconds: f64| std::thread::sleep(Duration::from_secs_f64(seconds).saturating_sub(start.elapsed()));
        // SDL requires both a keycode and a scancode.
        let key = |scancode: Scancode, keycode: Keycode, down| {
            let (timestamp, window_id, which, raw, repeat) = (0, 0, 0, 0, false);
            let (keycode, scancode, keymod) = (Some(keycode), Some(scancode), Mod::NOMOD);
            if down {
                Event::KeyDown { timestamp, window_id, keycode, scancode, keymod, repeat, which, raw }
            } else {
                Event::KeyUp { timestamp, window_id, keycode, scancode, keymod, repeat, which, raw }
            }
        };
        let f = |down| key(Scancode::F11, Keycode::F11, down);
        // Nonprinting keycodes use the scancode with bit 30 set.
        let exit = Scancode::from_i32(release as i32).zip(Keycode::from_u32(release as u32 | 1 << 30));
        let mousestate = MouseState::from_sdl_state(0);
        let motion =
            |x, y| Event::MouseMotion { timestamp: 0, window_id: 0, which: 0, mousestate, x, y, xrel: 0.0, yrel: 0.0 };
        let click = |down| {
            let (timestamp, window_id, which, mouse_btn, clicks, x, y) = (0, 0, 0, MouseButton::Left, 1, 960.0, 600.0);
            if down {
                Event::MouseButtonDown { timestamp, window_id, which, mouse_btn, clicks, x, y }
            } else {
                Event::MouseButtonUp { timestamp, window_id, which, mouse_btn, clicks, x, y }
            }
        };
        let send = |events: &[Event]| {
            for e in events {
                let _ = sender.push_event(e.clone());
            }
        };
        at(1.5);
        send(&[f(true), f(false), motion(960.0, 600.0)]);
        at(2.5);
        if mode == "control" {
            send(&[click(true), click(false)]);
        }
        at(3.0);
        send(&[motion(960.0, 2.0)]);
        if mode == "away" {
            at(4.0);
            send(&[motion(960.0, 600.0)]);
        }
        at(7.0);
        if mode == "control"
            && let Some((scancode, keycode)) = exit
        {
            send(&[key(scancode, keycode, true), key(scancode, keycode, false)]);
        }
        send(&[f(true), f(false)]);
        at(8.0);
        let _ = sender.push_event(Event::Quit { timestamp: 0 });
    });
    app.run();
    drop(sdl);
    Ok(())
}
