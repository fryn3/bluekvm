//! Use a laptop to display HDMI capture and send keyboard and mouse input to a Mac over Bluetooth.

#[cfg(not(any(target_os = "linux", windows)))]
compile_error!("bluekvm supports Linux and Windows");

pub mod app;
pub mod audio;
#[cfg(windows)]
pub mod ble;
#[cfg(target_os = "linux")]
pub mod bt;
pub mod capture;
pub mod config;
pub mod gui;
pub mod hid;
pub mod i18n;
pub mod jpeg;
pub mod link;
pub mod lock;
pub mod logger;
pub mod metrics;
#[cfg(target_os = "linux")]
pub mod pair;
pub mod render;
pub mod settings;
pub mod snapshot;
pub mod typer;
pub mod ui;
#[cfg(windows)]
pub mod win;
