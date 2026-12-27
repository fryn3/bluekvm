//! Test the saved Mac connection without a window. Move to fractional screen coordinates and tap Shift.
//!
//!     cargo run --release --example bttest -- 0.25,0.25 0.75,0.75
//!
//! Linux only. On Windows the Mac initiates the connection.

#[cfg(not(target_os = "linux"))]
fn main() {
    eprintln!("bttest requires Linux");
}

#[cfg(target_os = "linux")]
fn main() {
    use std::time::{Duration, Instant};

    use bluekvm::hid::{self, ABS_MAX, KeyboardState};
    use bluekvm::link::Link;

    bluekvm::logger::init(true, false);
    let host = bluekvm::config::load().get("host").and_then(|v| v.as_str()).map(str::to_owned).expect("host");
    let mut link = bluekvm::bt::BluetoothLink::start(Some(&host), "ansi").unwrap();
    let start = Instant::now();
    while !link.connected() && start.elapsed() < Duration::from_secs(25) {
        std::thread::sleep(Duration::from_millis(100));
    }
    println!("connected to {} in {:?} — {}", link.connected(), start.elapsed(), link.state());
    let mut kbd = KeyboardState::default();
    kbd.press(0xE1);
    link.send(kbd.report());
    kbd.release(0xE1);
    link.send(kbd.report());
    for point in std::env::args().skip(1) {
        let (x, y) = point.split_once(',').unwrap();
        let (x, y) = (x.parse::<f64>().unwrap(), y.parse::<f64>().unwrap());
        let (x, y) = ((x * ABS_MAX as f64) as u16, (y * ABS_MAX as f64) as u16);
        link.send(hid::mouse_report(0, x, y, 0, 0));
        println!("{:>6.2} s: Mac pointer → ({x}, {y})", start.elapsed().as_secs_f64());
        std::thread::sleep(Duration::from_secs(3));
    }
    link.stop();
}
