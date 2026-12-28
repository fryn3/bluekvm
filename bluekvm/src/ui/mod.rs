//! Desktop UI components, including the title bar, menus, banners, dialogs and overlays.
//!
//! Views consume typed state and emit commands. App::apply owns their side effects.

pub mod banner;
pub mod dialog;
pub mod header;
pub mod icons;
mod language;
pub mod menu;
pub mod metrics;
pub mod mini;
pub mod overlay;
pub(crate) mod report;
pub mod settings;
pub mod setup;
pub mod shortcuts;
pub mod status;
pub mod theme;
pub mod toast;
pub mod typetext;
pub mod widgets;

use crate::hid::MacKey;

/// Actions requested by the UI.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Command {
    /// Route keyboard and pointer input to the Mac or back to the laptop.
    Control(bool),
    Fullscreen(bool),
    /// Maximize or restore.
    Maximize(bool),
    /// Minimize.
    Minimize,
    /// Show the mini window or return to the previous size.
    Mini(bool),
    /// Play Mac audio locally.
    Sound(bool),
    /// Prevent automatic sleep.
    StayAwake(bool),
    /// Send a complete macOS shortcut to a connected Mac.
    MacKey(MacKey),
    /// Save the original JPEG and copy the decoded image.
    Snapshot,
    /// Start or interrupt keyboard-based text entry.
    TypeText(bool),
    /// Open the toolbar menu from the keyboard or dismiss popups.
    Menu(bool),
    /// Jump to Mac shortcuts with switch key + K, including from Control, mini window or a dialog.
    MacKeys,
    /// Show a dialog.
    Open(Dialog),
    /// Dismiss the current dialog.
    Close,
    /// Launch the privileged Linux pairing helper or restart Windows BLE pairing.
    Pair,
    /// Send the six digits from the Mac to the Linux pairing helper.
    Passkey(u32),
    /// Ask the Linux helper to wait for passkey pairing.
    PairWithCode,
    /// Cancel pairing and restore Linux Bluetooth settings.
    StopPairing,
    /// Reconnect immediately.
    Reconnect,
    /// Enable the laptop adapter.
    BluetoothOn,
    /// Suppress related warnings until recovery or escalation.
    HideBanner(banner::Topic, banner::Tone),
    /// Reconnect if necessary and send a wake key.
    Wake,
    /// Choose a value by index in the setting’s option list.
    Set {
        key: &'static str,
        choice: usize,
    },
    /// Show diagnostic files in a file manager.
    OpenLogFolder,
    /// Copy a plain-text diagnostic summary.
    CopyReport,
    /// Copy a terminal command.
    Copy(&'static str),
    Quit,
}

/// Modal dialogs over the video.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Dialog {
    /// Navigation on the left and settings on the right.
    Settings,
    /// Type clipboard contents as HID key events.
    TypeText,
    /// Open automatically for an unpaired Mac. Pair again skips directly to pairing.
    Setup(setup::Step),
    /// Show the switch-key reference as a dialog.
    Shortcuts,
    /// Version, purpose and log location.
    About,
}
