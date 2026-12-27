//! Lucide 1.67.0 icon font. See assets/Lucide-LICENSE.txt.
//!
//! Icons are single glyphs for widgets and inline text. Take new codepoints from font/codepoints.json in the
//! matching lucide-static release.

use std::sync::Arc;

use egui::{FontData, FontDefinitions, FontFamily, FontId};

/// Back in setup.
pub const ARROW_LEFT: &str = "\u{e048}";
/// Mac shortcut arrows are missing from Noto Sans.
pub const ARROW_UP: &str = "\u{e04a}";
/// Shift in the keyboard diagram.
pub const ARROW_BIG_UP: &str = "\u{e1e4}";
pub const BLUETOOTH: &str = "\u{e05c}";
/// Bluetooth off or connection lost.
pub const BLUETOOTH_OFF: &str = "\u{e1b9}";
/// Mac screenshot.
pub const CAMERA: &str = "\u{e064}";
/// Copy confirmed.
pub const CHECK: &str = "\u{e06c}";
pub const CHEVRON_DOWN: &str = "\u{e06d}";
pub const CHEVRON_RIGHT: &str = "\u{e06f}";
/// Control in Mac shortcuts.
pub const CHEVRON_UP: &str = "\u{e070}";
/// Copy report.
pub const CLIPBOARD_COPY: &str = "\u{e225}";
/// Clipboard typing has its own icon to distinguish it from Control mode.
pub const CLIPBOARD_TYPE: &str = "\u{e309}";
/// ⌘ — Command
pub const COMMAND: &str = "\u{e09a}";
/// Restore window.
pub const COPY: &str = "\u{e09e}";
/// Open folder.
pub const FOLDER_OPEN: &str = "\u{e247}";
/// Represent the Mac mini in Settings.
pub const HARD_DRIVE: &str = "\u{e0ed}";
/// Example nearby devices in setup.
pub const HEADPHONES: &str = "\u{e0f1}";
pub const INFO: &str = "\u{e0f9}";
pub const KEYBOARD: &str = "\u{e284}";
/// Pointer over Connect.
pub const MOUSE_POINTER: &str = "\u{e1c3}";
/// Full screen.
pub const MAXIMIZE: &str = "\u{e112}";
/// Restore from mini window.
pub const MAXIMIZE_2: &str = "\u{e113}";
pub const MENU: &str = "\u{e115}";
/// Exit full screen.
pub const MINIMIZE: &str = "\u{e11a}";
/// Minimize.
pub const MINUS: &str = "\u{e11c}";
/// Video settings.
pub const MONITOR: &str = "\u{e11d}";
pub const MONITOR_OFF: &str = "\u{e1dc}";
/// Sleeping display.
pub const MOON: &str = "\u{e11e}";
/// Mouse and scrolling.
pub const MOUSE: &str = "\u{e28e}";
/// ⌥ — Option
pub const OPTION: &str = "\u{e1f8}";
/// Paused video and full-screen toolbar pinning.
pub const PIN: &str = "\u{e259}";
pub const PIN_OFF: &str = "\u{e2b6}";
pub const PAUSE: &str = "\u{e12e}";
/// Capture card disconnected.
pub const PLUG: &str = "\u{e37f}";
/// Power button for an unresponsive Mac.
pub const POWER: &str = "\u{e140}";
pub const SMARTPHONE: &str = "\u{e163}";
/// Maximize.
pub const SQUARE: &str = "\u{e167}";
/// Developer settings.
pub const TERMINAL: &str = "\u{e181}";
pub const TRIANGLE_ALERT: &str = "\u{e193}";
/// Capture card in use.
pub const VIDEO_OFF: &str = "\u{e1a6}";
pub const VOLUME_2: &str = "\u{e1ab}";
pub const VOLUME_X: &str = "\u{e1ac}";
pub const X: &str = "\u{e1b2}";

/// Complete set for font coverage tests.
pub const ALL: [&str; 43] = [
    ARROW_LEFT,
    ARROW_UP,
    ARROW_BIG_UP,
    BLUETOOTH,
    BLUETOOTH_OFF,
    CAMERA,
    CHECK,
    CHEVRON_DOWN,
    CHEVRON_RIGHT,
    CHEVRON_UP,
    CLIPBOARD_COPY,
    CLIPBOARD_TYPE,
    COMMAND,
    COPY,
    FOLDER_OPEN,
    HARD_DRIVE,
    HEADPHONES,
    INFO,
    KEYBOARD,
    MAXIMIZE,
    MAXIMIZE_2,
    MENU,
    MINIMIZE,
    MINUS,
    MONITOR,
    MONITOR_OFF,
    MOON,
    MOUSE,
    MOUSE_POINTER,
    OPTION,
    PAUSE,
    PIN,
    PIN_OFF,
    PLUG,
    POWER,
    SMARTPHONE,
    SQUARE,
    TERMINAL,
    TRIANGLE_ALERT,
    VIDEO_OFF,
    VOLUME_2,
    VOLUME_X,
    X,
];

/// Use a dedicated family so the icon square centers precisely.
const FAMILY: &str = "icons";
/// Lower inline glyphs slightly to align with the Noto Sans x-height.
pub const INLINE: &str = "lucide-inline";

pub fn font(size: f32) -> FontId {
    FontId::new(size, FontFamily::Name(FAMILY.into()))
}

/// Register Lucide separately and as the inline fallback.
pub fn add_to_fonts(fonts: &mut FontDefinitions) {
    let bytes: &'static [u8] = include_bytes!("../../assets/Lucide.ttf");
    // Offset by half of Lucide’s 0.09 em line gap.
    let centered = egui::FontTweak { y_offset_factor: 0.045, ..Default::default() };
    let inline = egui::FontTweak { y_offset_factor: 0.08, ..Default::default() };
    fonts.font_data.insert("lucide".into(), Arc::new(FontData::from_static(bytes).tweak(centered)));
    fonts.font_data.insert(INLINE.into(), Arc::new(FontData::from_static(bytes).tweak(inline)));
    fonts.families.insert(FontFamily::Name(FAMILY.into()), vec!["lucide".into()]);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn all_in_font() {
        let ctx = egui::Context::default();
        crate::ui::theme::install(&ctx);
        let _ = ctx.run_ui(egui::RawInput::default(), |_| {});
        ctx.fonts_mut(|fonts| {
            for icon in ALL {
                assert!(fonts.has_glyphs(&font(18.0), icon), "Missing icon {:x}", icon.chars().next().unwrap() as u32);
                assert!(fonts.has_glyphs(&egui::FontId::proportional(14.0), icon), "Icon missing from text");
            }
        });
    }
}
