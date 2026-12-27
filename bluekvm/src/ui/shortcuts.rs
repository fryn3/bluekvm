//! Tap to switch control, hold for help or combine with a physical letter key for a command.

use crate::i18n::{message, tr};
use egui::{
    Align, Align2, Color32, Context, Frame, Id, Layout, Margin, Order, Rect, RichText, Sense, Shadow, Stroke, Ui, pos2,
    vec2,
};

use super::{Command, Dialog, menu, status, theme, widgets};
use crate::hid::MacKey;

/// Preferred width, column spacing and row height.
pub const WIDTH: f32 = 640.0;
const GAP: f32 = 24.0;
const ROW: f32 = 30.0;
/// Overlay clearance and padding.
const INSET: f32 = 16.0;
const MARGIN: Margin = Margin { left: 24, right: 24, top: 18, bottom: 18 };

/// Shortcut reference in row-major order.
pub const LETTERS: [(char, &str); 10] = [
    ('F', "Toggle full screen"),
    ('V', "Type clipboard text"),
    ('P', "Take screenshot"),
    ('N', "Mini window"),
    ('M', "Mac audio"),
    ('W', "Keep Mac awake"),
    ('L', "Lock Mac"),
    ('K', "Mac shortcuts menu"),
    ('S', "Settings"),
    ('Q', "Quit bluekvm"),
];

/// Current state determines both the displayed and requested toggle values.
#[derive(Clone, Copy, Debug, Default)]
pub struct Now {
    pub fullscreen: bool,
    pub mini: bool,
    /// Mac has control.
    pub control: bool,
    /// Reuse menu state for audio, wake, connectivity and capture.
    pub menu: menu::State,
}

/// Map the physical key position to an optional command.
pub fn command(letter: char, now: &Now) -> Option<Command> {
    Some(match letter {
        'F' => Command::Fullscreen(!now.fullscreen),
        'V' => Command::Open(Dialog::TypeText),
        'P' => Command::Snapshot,
        'N' => Command::Mini(!now.mini),
        'M' => Command::Sound(!now.menu.sound),
        'W' => Command::StayAwake(!now.menu.awake),
        'L' => Command::MacKey(MacKey::Lock),
        'K' => Command::MacKeys,
        'S' => Command::Open(Dialog::Settings),
        'Q' => Command::Quit,
        _ => return None,
    })
}

/// Data used by the reference overlay.
pub struct State<'a> {
    /// Configured key name, e.g. Right Ctrl.
    pub key: &'a str,
    /// Show the same device identity as the toolbar without its mode hint.
    pub mac: &'a str,
    pub line: &'a status::Line,
    pub now: Now,
}

/// Explain unavailable actions and show current toggle values.
fn note(letter: char, now: &Now) -> (&'static str, Color32, bool) {
    let switch = |on| if on { ("on", theme::ACCENT_TEXT, true) } else { ("off", theme::TEXT_FAINT, true) };
    match letter {
        'M' => switch(now.menu.sound),
        'W' => switch(now.menu.awake),
        'P' if !now.menu.picture => (tr("no video"), theme::TEXT_FAINT, false),
        'L' if !now.menu.online => (tr("Mac disconnected"), theme::TEXT_FAINT, false),
        _ => ("", theme::TEXT_FAINT, true),
    }
}

/// Dim the image and show shortcuts above every dialog without intercepting the pointer.
pub fn hint(ctx: &Context, picture: Rect, state: &State) {
    let screen = ctx.content_rect();
    let frame = Frame::new()
        .fill(theme::HINT)
        .stroke(Stroke::new(1.0, theme::EDGE))
        .corner_radius(theme::RADIUS_DIALOG)
        .shadow(Shadow { offset: [0, 30], blur: 70, spread: 0, color: Color32::from_black_alpha(140) })
        .inner_margin(MARGIN);
    // Include padding and border.
    let width =
        WIDTH.min(picture.width() - 2.0 * INSET).min(screen.width() - 2.0 * INSET) - frame.total_margin().sum().x;
    egui::Area::new(Id::unique("bluekvm-key-hint"))
        .order(Order::Tooltip)
        .interactable(false)
        .pivot(Align2::CENTER_CENTER)
        .fixed_pos(picture.center())
        .show(ctx, |ui| {
            ui.painter().rect_filled(picture, 0.0, theme::DIM);
            frame.show(ui, |ui| {
                ui.set_width(width);
                show(ui, state, true);
            });
        });
}

/// Lay out the title, Mac status, shortcut grid and switch instructions. The same view works in a dialog.
pub fn show(ui: &mut Ui, state: &State, held: bool) {
    ui.spacing_mut().item_spacing.y = 0.0;
    let width = ui.available_width();
    ui.allocate_ui_with_layout(vec2(width, 28.0), Layout::left_to_right(Align::Center), |ui| {
        ui.add(widgets::Key(state.key));
        let what = if held { "held" } else { tr("plus a letter for a shortcut") };
        ui.label(RichText::new(what).font(theme::bold(theme::BODY)).color(theme::TEXT));
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| mac(ui, state));
    });
    rule(ui);
    let column = (width - GAP) / 2.0;
    for pair in LETTERS.chunks(2) {
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = GAP;
            for (letter, what) in pair {
                cell(ui, column, *letter, tr(what), &state.now);
            }
        });
    }
    rule(ui);
    let input = if state.now.control { tr("return to laptop") } else { tr("control Mac") };
    let about = message(
        "Tap {0} to {1}. Hold for shortcuts. Letter keys use their physical positions in any layout.",
        &[&state.key, &input],
    );
    ui.add(egui::Label::new(RichText::new(about).font(theme::body(theme::SMALL)).color(theme::TEXT_DIM)).wrap());
    ui.add_space(8.0);
    ui.horizontal_wrapped(|ui| {
        ui.spacing_mut().item_spacing = vec2(4.0, 4.0);
        let faint = |text: &str| RichText::new(text).font(theme::body(theme::SMALL)).color(theme::TEXT_FAINT);
        ui.label(faint(tr("In View mode")));
        let keys = [("F11", tr("full screen")), ("Esc", tr("exit full screen")), ("F10", "menu")];
        for (n, (key, what)) in keys.iter().enumerate() {
            ui.add_space(if n > 0 { 8.0 } else { 2.0 });
            ui.add(widgets::Key(key));
            ui.label(faint(what));
        }
    });
}

/// Truncate the device summary to fit the upper right corner.
fn mac(ui: &mut Ui, state: &State) {
    ui.spacing_mut().item_spacing.x = 5.0;
    let line = RichText::new(format!("· {}", state.line.text)).font(theme::body(theme::SMALL)).color(state.line.color);
    ui.add(egui::Label::new(line).truncate().selectable(false));
    let name = RichText::new(state.mac).font(theme::body(theme::SMALL)).color(theme::TEXT);
    ui.add(egui::Label::new(name).selectable(false));
    let (dot, _) = ui.allocate_exact_size(vec2(8.0, 8.0), Sense::hover());
    ui.painter().circle_filled(dot.center(), 4.0, state.line.dot);
}

/// Dim unavailable shortcuts and show the reason beside them.
fn cell(ui: &mut Ui, width: f32, letter: char, what: &str, now: &Now) {
    let (rect, _) = ui.allocate_exact_size(vec2(width, ROW), Sense::hover());
    let (note, note_color, can) = note(letter, now);
    let color = if can { theme::TEXT } else { theme::TEXT_FAINT };
    let key = Rect::from_center_size(pos2(rect.left() + 13.0, rect.center().y), vec2(26.0, 24.0));
    widgets::paint_key(ui, key, &letter.to_string(), color);
    let painter = ui.painter();
    painter.text(pos2(key.right() + 12.0, rect.center().y), Align2::LEFT_CENTER, what, theme::body(13.5), color);
    if !note.is_empty() {
        painter.text(pos2(rect.right(), rect.center().y), Align2::RIGHT_CENTER, note, theme::body(12.0), note_color);
    }
}

/// Full-width section separator.
fn rule(ui: &mut Ui) {
    let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), 17.0), Sense::hover());
    ui.painter().hline(rect.x_range(), rect.center().y, Stroke::new(1.0, theme::EDGE));
}

#[cfg(test)]
mod tests {
    use super::*;
    use egui::{Pos2, RawInput};

    fn now() -> Now {
        let menu = menu::State { awake: true, sound: false, online: true, picture: true, key: "Right Ctrl" };
        Now { fullscreen: false, mini: false, control: false, menu }
    }

    #[test]
    fn letters_and_commands() {
        let now = now();
        // Each listed letter must resolve to exactly one action.
        for letter in 'A'..='Z' {
            let listed = LETTERS.iter().any(|(l, _)| *l == letter);
            assert_eq!(command(letter, &now).is_some(), listed, "{letter}");
        }
        // Toggle from the current state.
        assert_eq!(command('F', &now), Some(Command::Fullscreen(true)));
        assert_eq!(command('F', &Now { fullscreen: true, ..now }), Some(Command::Fullscreen(false)));
        assert_eq!(command('M', &now), Some(Command::Sound(true)), "M unmutes audio");
        assert_eq!(command('W', &now), Some(Command::StayAwake(false)));
        assert_eq!(command('N', &now), Some(Command::Mini(true)));
        assert_eq!(command('N', &Now { mini: true, ..now }), Some(Command::Mini(false)), "Restore from mini window");
        assert_eq!(command('L', &now), Some(Command::MacKey(MacKey::Lock)));
        assert_eq!(command('S', &now), Some(Command::Open(Dialog::Settings)));
        assert_eq!(command('K', &now), Some(Command::MacKeys));
        // Disabled shortcuts explain why.
        let dark = Now { menu: menu::State { picture: false, online: false, ..now.menu }, ..now };
        assert_eq!(note('P', &dark), ("no video", theme::TEXT_FAINT, false));
        assert!(!note('L', &dark).2);
        assert_eq!(note('M', &now).0, "off");
        assert_eq!(note('W', &now).0, "on");
    }

    /// Test the smallest video area and centering at the preferred width.
    #[test]
    fn hint_fits_picture() {
        let line = status::Line {
            text: "connected · 1920 × 1080, 60 fps".into(),
            dot: theme::SUCCESS,
            color: theme::TEXT_DIM,
            busy: false,
        };
        let state = State { key: "Right Ctrl", mac: "Mac mini", line: &line, now: now() };
        for (screen, picture) in [
            (vec2(640.0, 406.0), Rect::from_min_size(pos2(0.0, 46.0), vec2(640.0, 360.0))),
            (vec2(1280.0, 766.0), Rect::from_min_size(pos2(0.0, 46.0), vec2(1280.0, 720.0))),
        ] {
            let ctx = Context::default();
            theme::install(&ctx);
            let mut rect = None;
            for n in 0..4 {
                let input = RawInput {
                    screen_rect: Some(Rect::from_min_size(Pos2::ZERO, screen)),
                    time: Some(n as f64),
                    ..Default::default()
                };
                let _ = ctx.run_ui(input, |ui| hint(ui.ctx(), picture, &state));
                rect = ctx.memory(|m| m.area_rect(Id::unique("bluekvm-key-hint")));
            }
            let rect = rect.expect("Shortcut overlay drawn");
            assert!(Rect::from_min_size(Pos2::ZERO, screen).contains_rect(rect), "{rect:?} inside window {screen:?}");
            assert!((rect.center() - picture.center()).length() < 1.0, "Centered on video: {rect:?}");
            assert!(rect.width() <= WIDTH + 0.5 && rect.width() <= picture.width() - 2.0 * INSET + 0.5);
            assert!(rect.height() <= picture.height(), "{rect:?} above video {picture:?}");
        }
    }

    /// Verify shortcut font coverage.
    #[test]
    fn texts_in_font() {
        let ctx = Context::default();
        theme::install(&ctx);
        let _ = ctx.run_ui(RawInput::default(), |_| {});
        ctx.fonts_mut(|fonts| {
            for (letter, what) in LETTERS {
                assert!(fonts.has_glyphs(&theme::body(13.5), what), "{what}");
                assert!(fonts.has_glyphs(&theme::mono(12.0), &letter.to_string()));
            }
            let words = "held plus a letter for a shortcut on off no video Mac disconnected Tap to control Mac return to laptop Hold for shortcuts Letter keys use their physical positions in any layout In View mode full screen exit full screen menu";
            assert!(fonts.has_glyphs(&theme::body(theme::SMALL), words));
            assert!(fonts.has_glyphs(&theme::bold(theme::BODY), "held plus a letter for a shortcut"));
        });
    }
}
