//! The client-side title bar shows the input mode, Mac status and window controls. Return button bounds for
//! window drag hit testing. Send commands to the app rather than changing its state here.

use crate::i18n::{message, tr};
use egui::text::{LayoutJob, TextWrapping};
use egui::{Align, Color32, Layout, Rect, Response, RichText, Sense, Stroke, Ui, UiBuilder, pos2, vec2};

use super::widgets::{self, IconButton, Segment, Segments};
use super::{Command, Dialog, icons, menu, theme};

/// Horizontal insets.
const PAD: f32 = 8.0;
/// Spacing between toolbar and window buttons.
const BUTTON_GAP: f32 = 2.0;
const WINDOW_GAP: f32 = 10.0;
/// Status dot next to the Mac name.
const DOT: f32 = 7.0;

/// Data supplied by the application.
pub struct State<'a> {
    pub control: bool,
    pub fullscreen: bool,
    /// Keep the toolbar visible in full screen.
    pub pinned: bool,
    pub maximized: bool,
    pub mute: bool,
    /// Enable screenshots only while a live image is available.
    pub picture: bool,
    /// Menu contents.
    pub menu: menu::State,
    pub release_name: &'a str,
    /// Fall back to Mac when the device name is unknown.
    pub mac: &'a str,
    /// Show connection and video status or the key to release control.
    pub status: &'a str,
    /// Indicator and subtitle color.
    pub dot: Color32,
    pub status_color: Color32,
    /// Animate the indicator during connection.
    pub busy: bool,
    /// Detailed connection, video and audio tooltip.
    pub details: &'a [(String, Option<Color32>)],
}

/// Toolbar output for the current frame.
#[derive(Default)]
pub struct Shown {
    pub commands: Vec<Command>,
    /// Exclude these controls from the draggable area.
    pub controls: Vec<Rect>,
}

/// Draw the toolbar within the supplied bounds.
pub fn show(ui: &mut Ui, rect: Rect, state: &State) -> Shown {
    let mut shown = Shown::default();
    let painter = ui.painter();
    painter.rect_filled(rect, 0.0, theme::HEADER);
    painter.hline(rect.x_range(), rect.bottom() - 0.5, Stroke::new(1.0, theme::HEADER_EDGE));
    let inner = rect.shrink2(vec2(PAD, 0.0));
    let mut left = ui.new_child(
        UiBuilder::new().id_salt("header-left").max_rect(inner).layout(Layout::left_to_right(Align::Center)),
    );
    let left_end = mode(&mut left, state, &mut shown);
    let mut right = ui.new_child(
        UiBuilder::new().id_salt("header-right").max_rect(inner).layout(Layout::right_to_left(Align::Center)),
    );
    right.spacing_mut().item_spacing.x = 0.0;
    let right_start = buttons(&mut right, state, &mut shown);
    title(ui, rect, left_end, right_start, state);
    shown
}

/// Highlight Control when active and return the right edge of the selector.
fn mode(ui: &mut Ui, state: &State, shown: &mut Shown) -> f32 {
    let mut mode = state.control as usize;
    let modes = [Segment::new(tr("View")), Segment::new(tr("Control")).icon(icons::KEYBOARD).accent()];
    let tip = if state.control {
        message("Return input to the laptop — {0}", &[&state.release_name])
    } else {
        message("Click the video or press {0} to control the Mac", &[&state.release_name])
    };
    let response = ui.add(Segments::new(&mut mode, &modes).flat()).on_hover_text(tip);
    if response.changed() {
        shown.commands.push(Command::Control(mode == 1));
    }
    shown.controls.push(response.rect);
    response.rect.right()
}

/// Register button bounds for hit testing and add a tooltip.
fn button(ui: &mut Ui, shown: &mut Shown, button: IconButton, tip: &str) -> Response {
    let response = ui.add(button);
    shown.controls.push(response.rect);
    response.on_hover_text(tip)
}

/// Lay out actions from right to left. Window controls disappear in full screen. Return the leftmost edge.
fn buttons(ui: &mut Ui, state: &State, shown: &mut Shown) -> f32 {
    ui.add_space(4.0);
    if !state.fullscreen {
        if button(ui, shown, IconButton::new(icons::X).circle(), tr("Close")).clicked() {
            shown.commands.push(Command::Quit);
        }
        ui.add_space(WINDOW_GAP);
        // Reduce the maximize icon to match the optical size of the other controls.
        let (icon, size, tip) =
            if state.maximized { (icons::COPY, 11.0, tr("Restore")) } else { (icons::SQUARE, 10.5, tr("Maximize")) };
        if button(ui, shown, IconButton::new(icon).circle().icon_size(size), tip).clicked() {
            shown.commands.push(Command::Maximize(!state.maximized));
        }
        ui.add_space(WINDOW_GAP);
        if button(ui, shown, IconButton::new(icons::MINUS).circle(), tr("Minimize")).clicked() {
            shown.commands.push(Command::Minimize);
        }
        ui.add_space(WINDOW_GAP);
    }
    let (icon, tip) = if state.fullscreen {
        (icons::MINIMIZE, tr("Exit full screen — F"))
    } else {
        (icons::MAXIMIZE, tr("Full screen — F"))
    };
    if button(ui, shown, IconButton::new(icon), tip).clicked() {
        shown.commands.push(Command::Fullscreen(!state.fullscreen));
    }
    ui.add_space(BUTTON_GAP);
    // A pinned toolbar reserves space above the video.
    if state.fullscreen {
        let (icon, tip) = if state.pinned {
            (icons::PIN_OFF, tr("Unpin the toolbar and show it at the top edge"))
        } else {
            (icons::PIN, tr("Keep the toolbar visible above the video"))
        };
        if button(ui, shown, IconButton::new(icon).selected(state.pinned), tip).clicked() {
            shown.commands.push(Command::Set { key: "pin_header", choice: (!state.pinned) as usize });
        }
        ui.add_space(BUTTON_GAP);
    }
    menu_button(ui, state, shown);
    ui.add_space(BUTTON_GAP);
    let tip = tr("Type clipboard text on the Mac");
    if button(ui, shown, IconButton::new(icons::CLIPBOARD_TYPE), tip).clicked() {
        shown.commands.push(Command::Open(Dialog::TypeText));
    }
    ui.add_space(BUTTON_GAP);
    // Disable screenshots while video is unavailable.
    let snapshot = ui.add_enabled(state.picture, IconButton::new(icons::CAMERA));
    shown.controls.push(snapshot.rect);
    let snapshot = snapshot
        .on_hover_text(tr("Save a Mac screenshot and copy it to the clipboard"))
        .on_disabled_hover_text(tr("No Mac video to capture"));
    if snapshot.clicked() {
        shown.commands.push(Command::Snapshot);
    }
    ui.add_space(BUTTON_GAP);
    let (icon, tip) =
        if state.mute { (icons::VOLUME_X, tr("Unmute Mac audio")) } else { (icons::VOLUME_2, tr("Mute Mac audio")) };
    let sound = button(ui, shown, IconButton::new(icon), tip);
    if sound.clicked() {
        shown.commands.push(Command::Sound(state.mute));
    }
    sound.rect.left()
}

/// Menu button and popup.
fn menu_button(ui: &mut Ui, state: &State, shown: &mut Shown) {
    let open = egui::Popup::is_id_open(ui.ctx(), menu::id());
    let response = ui.add(IconButton::new(icons::MENU).selected(open));
    shown.controls.push(response.rect);
    let response = if open { response } else { response.on_hover_text(tr("Menu — F10")) };
    shown.commands.extend(menu::show(&response, &state.menu));
}

/// Ellipsize text that exceeds the available width.
fn line(ui: &Ui, text: &str, font: egui::FontId, color: Color32, width: f32) -> std::sync::Arc<egui::Galley> {
    let mut job = LayoutJob::simple_singleline(text.to_owned(), font, color);
    job.wrap = TextWrapping::truncate_at_width(width);
    ui.painter().layout_job(job)
}

/// Center the status group in the space between controls. Keep the complete text available on hover.
fn title(ui: &mut Ui, rect: Rect, left: f32, right: f32, state: &State) {
    let center = rect.center().x;
    let width = 2.0 * ((center - left).min(right - center) - theme::GAP);
    if width < 4.0 * DOT {
        return;
    }
    let name = line(ui, state.mac, theme::bold(13.5), Color32::WHITE, width - 2.0 * DOT);
    let status = line(ui, state.status, theme::body(theme::CAPTION), state.status_color, width);
    let gap = 2.0;
    let height = name.size().y + gap + status.size().y;
    let top = rect.center().y - height / 2.0;
    let name_width = 2.0 * DOT + name.size().x;
    let x = center - name_width / 2.0;
    let painter = ui.painter();
    let dot = pos2(x + DOT / 2.0, top + name.size().y / 2.0);
    if state.busy {
        let size = DOT + 4.0;
        egui::Spinner::new().size(size).color(state.dot).paint_at(ui, Rect::from_center_size(dot, vec2(size, size)));
    } else {
        painter.circle_filled(dot, DOT / 2.0, state.dot);
    }
    painter.galley(pos2(x + 2.0 * DOT, top), name.clone(), Color32::WHITE);
    let status_at = pos2(center - status.size().x / 2.0, top + name.size().y + gap);
    painter.galley(status_at, status.clone(), state.status_color);
    let area = Rect::from_center_size(pos2(center, rect.center().y), vec2(name_width.max(status.size().x), height));
    let hover = ui.interact(area, ui.scope_id().with("header-title"), Sense::hover());
    if !state.details.is_empty() {
        hover.on_hover_ui(|ui| details(ui, state.details));
    }
}

/// Show connection, video and audio status with matching indicators.
fn details(ui: &mut Ui, lines: &[(String, Option<Color32>)]) {
    // Override the default button-height minimum for text rows.
    ui.spacing_mut().interact_size.y = 18.0;
    ui.spacing_mut().item_spacing.y = 4.0;
    for (text, color) in lines {
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 6.0;
            let (dot, _) = ui.allocate_exact_size(vec2(8.0, 16.0), Sense::hover());
            if let Some(c) = color {
                ui.painter().circle_filled(dot.center(), 3.5, *c);
            }
            let color = if color.is_some() { theme::TEXT } else { theme::TEXT_DIM };
            ui.label(RichText::new(text).font(theme::body(theme::SMALL)).color(color));
        });
    }
}

/// Abbreviate the home directory with a tilde.
pub fn short_path(path: &std::path::Path) -> String {
    match std::env::var_os("HOME").and_then(|home| path.strip_prefix(home).ok().map(|p| p.display().to_string())) {
        Some(rest) => format!("~/{rest}"),
        None => path.display().to_string(),
    }
}

/// About dialog with version, file locations and font credits.
pub fn about(ui: &mut Ui) {
    let what = tr(
        "Use this laptop as your Mac’s display, keyboard and mouse. Connect an HDMI capture card and pair via Bluetooth. No software is required on the Mac.",
    );
    ui.add(egui::Label::new(RichText::new(what).font(theme::body(theme::BODY)).color(theme::TEXT_DIM)).wrap());
    ui.add_space(14.0);
    let log = short_path(&crate::config::state_dir());
    let snapshots = short_path(&crate::snapshot::folder());
    let rows = [
        (tr("Version"), env!("CARGO_PKG_VERSION")),
        (tr("Mac screenshots"), snapshots.as_str()),
        (tr("Logs and diagnostic frames"), log.as_str()),
        (tr("License"), "MIT"),
        (tr("Fonts"), "Noto Sans (SIL OFL 1.1), Lucide icons (ISC and MIT)"),
    ];
    widgets::card(ui, |ui| {
        for (n, (name, value)) in rows.iter().enumerate() {
            if n > 0 {
                widgets::separator(ui);
            }
            ui.add_space(8.0);
            ui.label(RichText::new(*name).font(theme::body(theme::BODY)).color(theme::TEXT));
            let value = RichText::new(*value).font(theme::body(theme::SMALL)).color(theme::TEXT_DIM);
            ui.add(egui::Label::new(value).wrap());
            ui.add_space(8.0);
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use egui::{Event, PointerButton, Pos2, RawInput};

    const WIDTH: f32 = 1280.0;

    fn state(fullscreen: bool) -> State<'static> {
        State {
            control: false,
            fullscreen,
            pinned: false,
            maximized: false,
            mute: false,
            picture: true,
            menu: menu::State::default(),
            release_name: "Right Ctrl",
            mac: "Mac mini",
            status: "connected · 1920 × 1080, 60 fps",
            dot: theme::SUCCESS,
            status_color: theme::TEXT_DIM,
            busy: false,
            details: &[],
        }
    }

    /// Render at the reference size of 1280 × 720.
    fn frame(ctx: &egui::Context, time: &mut f64, events: Vec<Event>, state: &State) -> Shown {
        *time += 0.1;
        let input = RawInput {
            screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(WIDTH, 720.0))),
            time: Some(*time),
            events,
            ..Default::default()
        };
        let mut shown = Shown::default();
        let _ = ctx.run_ui(input, |ui| {
            shown = show(ui, Rect::from_min_size(Pos2::ZERO, vec2(WIDTH, theme::HEADER_HEIGHT)), state);
        });
        shown
    }

    /// Press and release in separate frames. Return commands emitted on release.
    fn click(ctx: &egui::Context, time: &mut f64, pos: Pos2, state: &State) -> Vec<Command> {
        let press = |pressed| Event::PointerButton {
            pos,
            button: PointerButton::Primary,
            pressed,
            modifiers: Default::default(),
        };
        frame(ctx, time, vec![Event::PointerMoved(pos), press(true)], state);
        frame(ctx, time, vec![press(false)], state).commands
    }

    fn context() -> egui::Context {
        let ctx = egui::Context::default();
        theme::install(&ctx);
        ctx
    }

    #[test]
    fn controls_leave_room_to_drag() {
        let ctx = context();
        let mut time = 0.0;
        for (fullscreen, count) in [(false, 9), (true, 7)] {
            let state = state(fullscreen);
            let controls = frame(&ctx, &mut time, vec![], &state).controls;
            assert_eq!(
                controls.len(),
                count,
                "Mode, audio, screenshot, typing, menu, pin, full screen and window controls"
            );
            let header = Rect::from_min_size(Pos2::ZERO, vec2(WIDTH, theme::HEADER_HEIGHT));
            for (n, a) in controls.iter().enumerate() {
                assert!(header.contains_rect(*a), "{a:?} outside the toolbar");
                for b in &controls[n + 1..] {
                    assert!(!a.intersects(*b), "{a:?} and {b:?} overlap");
                }
            }
            // The center and gaps between controls remain draggable.
            let middle = header.center();
            assert!(!controls.iter().any(|r| r.contains(middle)));
            assert!(controls.iter().all(|r| r.top() > 2.0 && r.bottom() < theme::HEADER_HEIGHT - 2.0));
        }
    }

    #[test]
    fn buttons_send_commands() {
        let ctx = context();
        let mut time = 0.0;
        let state = state(false);
        let controls = frame(&ctx, &mut time, vec![], &state).controls;
        // Mode selector first, then window controls and actions from right to left.
        let [segments, close, maximize, minimize, fullscreen, _menu, type_text, snapshot, sound] = controls[..] else {
            panic!("{controls:?}")
        };
        let control = pos2(segments.right() - 20.0, segments.center().y);
        assert_eq!(click(&ctx, &mut time, control, &state), [Command::Control(true)]);
        assert_eq!(click(&ctx, &mut time, close.center(), &state), [Command::Quit]);
        assert_eq!(click(&ctx, &mut time, maximize.center(), &state), [Command::Maximize(true)]);
        assert_eq!(click(&ctx, &mut time, minimize.center(), &state), [Command::Minimize]);
        assert_eq!(click(&ctx, &mut time, fullscreen.center(), &state), [Command::Fullscreen(true)]);
        assert_eq!(click(&ctx, &mut time, type_text.center(), &state), [Command::Open(Dialog::TypeText)]);
        assert_eq!(click(&ctx, &mut time, snapshot.center(), &state), [Command::Snapshot]);
        assert_eq!(click(&ctx, &mut time, sound.center(), &state), [Command::Sound(false)]);
        // A disabled screenshot button still excludes window dragging.
        let dark = State { picture: false, ..self::state(false) };
        assert!(click(&ctx, &mut time, snapshot.center(), &dark).is_empty());
        assert_eq!(frame(&ctx, &mut time, vec![], &dark).controls[7], snapshot);
        // Clicking the draggable name sends no command.
        assert!(click(&ctx, &mut time, pos2(WIDTH / 2.0, 20.0), &state).is_empty());
    }

    /// The pin button sits beside Exit full screen and changes pin_header.
    #[test]
    fn pin_in_fullscreen() {
        let ctx = context();
        let mut time = 0.0;
        for pinned in [false, true] {
            let state = State { pinned, ..self::state(true) };
            let controls = frame(&ctx, &mut time, vec![], &state).controls;
            let [_segments, fullscreen, pin, ..] = controls[..] else { panic!("{controls:?}") };
            assert_eq!(click(&ctx, &mut time, fullscreen.center(), &state), [Command::Fullscreen(false)]);
            let set = Command::Set { key: "pin_header", choice: (!pinned) as usize };
            assert_eq!(click(&ctx, &mut time, pin.center(), &state), [set]);
        }
    }

    #[test]
    fn menu_opens_and_closes() {
        let ctx = context();
        let mut time = 0.0;
        let state = state(false);
        let button = frame(&ctx, &mut time, vec![], &state).controls[5];
        click(&ctx, &mut time, button.center(), &state);
        assert!(egui::Popup::is_id_open(&ctx, menu::id()), "Clicking ☰ opens the menu");
        click(&ctx, &mut time, pos2(200.0, 400.0), &state);
        assert!(!egui::Popup::is_id_open(&ctx, menu::id()), "Clicking outside closes the menu");
    }
}
