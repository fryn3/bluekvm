//! Borderless Mac preview. Hover to show the device name, frame rate and window actions. Click the picture to
//! resume control in the main window.

use crate::i18n::tr;
use std::sync::Arc;

use egui::text::{LayoutJob, TextWrapping};
use egui::{Align, Color32, Galley, Layout, Rect, Response, Sense, Ui, UiBuilder, pos2, vec2};

use super::overlay::Center;
use super::widgets::{IconButton, Pill};
use super::{Command, icons, theme};

/// Width in points. A 16:9 image yields 400 × 225.
pub const WIDTH: f32 = 400.0;
/// Keep refreshing even in the background.
pub const RATE: u32 = 10;
/// On Wayland, suggest Always on Top in the GNOME window menu.
pub const ON_TOP_HINT: &str = "Right-click for Always on Top";
/// Translucent toolbar height and fill.
const STRIP: f32 = 40.0;
const FILL: Color32 = Color32::from_rgba_unmultiplied_const(14, 16, 20, 209);
/// Insets and connection indicator.
const PAD: f32 = 10.0;
const DOT: f32 = 7.0;
/// Fade time in seconds.
const FADE: f32 = 0.15;
/// Distance above the bottom edge.
const BOTTOM: f32 = 10.0;

/// Preview state.
pub struct State<'a> {
    /// Fall back to Mac when the device name is unknown.
    pub mac: &'a str,
    /// Connection indicator.
    pub dot: Color32,
    /// Replace live video with a status message when present.
    pub center: Option<&'a Center>,
    pub mute: bool,
    /// Show the toolbar and click hint on hover.
    pub hovered: bool,
    /// An explicit hint remains visible even without hover.
    pub hint: Option<&'a str>,
    /// Show manual pinning instructions when automatic pinning is unavailable.
    pub on_top_by_hand: bool,
}

/// Geometry returned after drawing.
pub struct Shown {
    pub commands: Vec<Command>,
    /// The empty toolbar area remains draggable when hidden.
    pub strip: Rect,
    /// Exclude buttons from drag hit tests.
    pub controls: Vec<Rect>,
}

/// Render the window and its video area in egui points.
pub fn show(ui: &mut Ui, screen: Rect, picture: Rect, state: &State) -> Shown {
    if let Some(center) = state.center {
        ui.painter().rect_filled(picture, 0.0, theme::NO_PICTURE);
        Pill::new(&reason(center)).icon(icons::MONITOR_OFF).show_at(ui, picture.center());
    }
    let shown_t = ui.ctx().animate_bool_with_time(egui::Id::unique("mini-strip"), state.hovered, FADE);
    let shown = strip(ui, Rect::from_min_size(screen.min, vec2(screen.width(), STRIP)), shown_t, state);
    let at = pos2(picture.center().x, picture.bottom() - BOTTOM - theme::BUTTON_HEIGHT / 2.0);
    if let Some(hint) = state.hint {
        Pill::new(hint).show_at(ui, at);
    } else if shown_t > 0.0 {
        let mut bottom = ui.new_child(UiBuilder::new().id_salt("mini-click"));
        bottom.set_opacity(shown_t);
        Pill::new(tr("Click to restore and control")).show_at(&mut bottom, at);
    }
    shown
}

/// Place actions from right to left. Keep their hit boxes stable throughout the fade.
fn strip(ui: &mut Ui, rect: Rect, t: f32, state: &State) -> Shown {
    let mut shown = Shown { commands: Vec::new(), strip: rect, controls: Vec::new() };
    let mut bar = ui.new_child(
        UiBuilder::new()
            .id_salt("mini-strip")
            .max_rect(rect.shrink2(vec2(5.0, 0.0)))
            .layout(Layout::right_to_left(Align::Center)),
    );
    bar.set_opacity(t);
    bar.spacing_mut().item_spacing.x = 2.0;
    bar.painter().rect_filled(rect, 0.0, FILL);
    if button(&mut bar, &mut shown, icons::X, tr("Quit bluekvm")).clicked() {
        shown.commands.push(Command::Quit);
    }
    if button(&mut bar, &mut shown, icons::MAXIMIZE_2, tr("Restore previous window")).clicked() {
        shown.commands.push(Command::Mini(false));
    }
    let (icon, tip) =
        if state.mute { (icons::VOLUME_X, tr("Unmute Mac audio")) } else { (icons::VOLUME_2, tr("Mute Mac audio")) };
    let sound = button(&mut bar, &mut shown, icon, tip);
    if sound.clicked() {
        shown.commands.push(Command::Sound(state.mute));
    }
    // Truncate device details before they reach the buttons.
    let right = sound.rect.left() - theme::GAP;
    let painter = bar.painter();
    let mut x = rect.left() + PAD;
    painter.circle_filled(pos2(x + DOT / 2.0, rect.center().y), DOT / 2.0, state.dot);
    x += DOT + 7.0;
    let rate = if state.center.is_none() { format!("{RATE} fps") } else { String::new() };
    let rate = line(&bar, &rate, theme::mono(11.0), theme::TEXT_DIM, (right - x).max(0.0));
    let name_width = (right - x - rate.size().x - 6.0).max(0.0);
    let name = line(&bar, state.mac, theme::bold(12.5), Color32::WHITE, name_width);
    painter.galley(pos2(x, rect.center().y - name.size().y / 2.0), name.clone(), Color32::WHITE);
    x += name.size().x + 6.0;
    painter.galley(pos2(x, rect.center().y - rate.size().y / 2.0), rate, theme::TEXT_DIM);
    // Constrain wide tooltips explicitly.
    let tip = if state.on_top_by_hand {
        tr("Drag to move\nRight-click for window options\nincluding Always on Top")
    } else {
        tr("Drag to move\nRight-click for window options")
    };
    let free = Rect::from_min_max(rect.min, pos2(right, rect.max.y));
    bar.interact(free, bar.scope_id().with("drag"), Sense::hover()).on_hover_text(tip);
    shown
}

/// Register the button and its tooltip.
fn button(ui: &mut Ui, shown: &mut Shown, icon: &str, tip: &str) -> Response {
    let response = ui.add(IconButton::new(icon).small());
    shown.controls.push(response.rect);
    response.on_hover_text(tip)
}

/// Ellipsize text that exceeds the available width.
fn line(ui: &Ui, text: &str, font: egui::FontId, color: Color32, width: f32) -> Arc<Galley> {
    let mut job = LayoutJob::simple_singleline(text.to_owned(), font, color);
    job.wrap = TextWrapping::truncate_at_width(width);
    ui.painter().layout_job(job)
}

/// Show a short explanation here and recovery controls in the main window.
fn reason(center: &Center) -> String {
    match center {
        Center::ScreenOff { .. } => tr("Mac display asleep").into(),
        Center::Silent(_) => tr("Mac is not responding").into(),
        Center::NoCard { .. } => tr("No capture card").into(),
        Center::Pill(text) => text.clone(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use egui::{Event, PointerButton, Pos2, RawInput};

    /// Reference 16:9 mini window.
    const SCREEN: Rect = Rect { min: Pos2::ZERO, max: pos2(400.0, 225.0) };

    fn state() -> State<'static> {
        State {
            mac: "Mac mini",
            dot: theme::SUCCESS,
            center: None,
            mute: false,
            hovered: true,
            hint: None,
            on_top_by_hand: true,
        }
    }

    fn frame(ctx: &egui::Context, time: &mut f64, events: Vec<Event>, state: &State) -> Shown {
        *time += 0.1;
        let input = RawInput { screen_rect: Some(SCREEN), time: Some(*time), events, ..Default::default() };
        let mut shown = None;
        let _ = ctx.run_ui(input, |ui| shown = Some(show(ui, SCREEN, SCREEN, state)));
        shown.expect("Frame rendered")
    }

    /// Separate press and release frames. Return commands on release.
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
    fn strip_leaves_room_to_drag() {
        let ctx = context();
        let mut time = 0.0;
        for hovered in [true, false] {
            let shown = frame(&ctx, &mut time, vec![], &State { hovered, ..state() });
            assert_eq!(shown.strip, Rect::from_min_size(Pos2::ZERO, vec2(400.0, STRIP)));
            assert_eq!(shown.controls.len(), 3, "Button positions remain stable when hidden");
            for (n, a) in shown.controls.iter().enumerate() {
                assert!(shown.strip.contains_rect(*a), "{a:?} outside the bar");
                for b in &shown.controls[n + 1..] {
                    assert!(!a.intersects(*b), "{a:?} and {b:?} overlap");
                }
            }
            // The name and space before the buttons are draggable.
            let left = shown.controls.iter().map(|r| r.left()).fold(f32::MAX, f32::min);
            assert!(left > SCREEN.width() / 2.0, "Buttons on right half of the bar");
        }
    }

    #[test]
    fn buttons_send_commands() {
        let ctx = context();
        let mut time = 0.0;
        let state = state();
        let controls = frame(&ctx, &mut time, vec![], &state).controls;
        // Right to left: close, restore, audio.
        let [close, restore, sound] = controls[..] else { panic!("{controls:?}") };
        assert_eq!(click(&ctx, &mut time, close.center(), &state), [Command::Quit]);
        assert_eq!(click(&ctx, &mut time, restore.center(), &state), [Command::Mini(false)]);
        assert_eq!(click(&ctx, &mut time, sound.center(), &state), [Command::Sound(false)]);
        let muted = State { mute: true, ..state };
        assert_eq!(click(&ctx, &mut time, sound.center(), &muted), [Command::Sound(true)]);
        // A video click restores the main window in Control mode.
        assert!(click(&ctx, &mut time, SCREEN.center(), &muted).is_empty());
        let center = Center::ScreenOff { wake: true };
        let dark = State { center: Some(&center), hint: Some(ON_TOP_HINT), ..muted };
        assert!(click(&ctx, &mut time, pos2(200.0, 200.0), &dark).is_empty());
    }

    #[test]
    fn texts_in_font() {
        let ctx = context();
        let _ = ctx.run_ui(RawInput::default(), |_| {});
        ctx.fonts_mut(|fonts| {
            let texts = [ON_TOP_HINT, "Click to restore and control", "No capture card"];
            for text in texts {
                assert!(fonts.has_glyphs(&theme::body(theme::SMALL), text), "{text}");
            }
        });
    }
}
