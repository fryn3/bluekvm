//! First-run and pairing wizard. Show a step rail beside the active page when space permits.
//!
//! Check capture, sound and input before pairing. Then identify the keyboard and let the user try the switch
//! key.
//!
//! Route actions and step changes through App::apply like other dialogs.

use crate::i18n::{message, tr};
use std::time::{Duration, Instant};

use egui::{
    Align2, Color32, CornerRadius, FontId, Frame, Galley, Id, Key, Label, Margin, Pos2, Rect, RichText, Sense, Stroke,
    StrokeKind, TextureId, Ui, UiBuilder, Vec2, pos2, vec2,
};

use super::status::SYSTEM_BLUETOOTH;
use super::widgets::{self, Button, IconButton, Segment, Segments, Switch};
use super::{Command, Dialog, dialog, icons, theme};
use crate::audio::AudioState;
use crate::capture::VideoState;
use crate::link::{LinkState, Pairing, Radio};
use crate::settings::{Options, RELEASE_KEYS, STAY_AWAKE_SECONDS};

/// Hide the step rail below RAIL_FROM.
const SIZE: Vec2 = vec2(960.0, 628.0);
const RAIL: f32 = 250.0;
const RAIL_FROM: f32 = 760.0;
/// Use smaller margins on narrow pages.
const PAGE: Margin = Margin { left: 36, right: 36, top: 30, bottom: 24 };
const NARROW: f32 = 20.0;
/// Only show the macOS Bluetooth illustration above MOCK_FROM.
const MOCK: f32 = 270.0;
const MOCK_FROM: f32 = 620.0;
/// Preserve the aspect ratio of the live thumbnail.
pub const THUMBNAIL_WIDTH: f32 = 112.0;

/// Step order.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum Step {
    #[default]
    Check,
    Pair,
    Keyboard,
    Done,
}

impl Step {
    pub const ALL: [Step; 4] = [Step::Check, Step::Pair, Step::Keyboard, Step::Done];

    fn index(self) -> usize {
        Step::ALL.iter().position(|s| *s == self).unwrap_or(0)
    }

    fn next(self) -> Option<Step> {
        Step::ALL.get(self.index() + 1).copied()
    }

    fn prev(self) -> Option<Step> {
        self.index().checked_sub(1).map(|i| Step::ALL[i])
    }

    /// Rail title and subtitle.
    fn label(self) -> (&'static str, String) {
        match self {
            Step::Check => (tr("Check"), tr("video, audio, Bluetooth").into()),
            Step::Pair => (tr("Pairing"), tr("one time").into()),
            Step::Keyboard => (tr("Keyboard"), message("type and {0}", &[&icons::COMMAND])),
            Step::Done => (tr("Done"), tr("switch key").into()),
        }
    }

    /// Page title and introduction.
    fn heading(self) -> (&'static str, &'static str) {
        match self {
            Step::Check => (
                tr("Check your devices"),
                tr("bluekvm looks for your capture card, audio input and Bluetooth adapter automatically."),
            ),
            Step::Pair => {
                (tr("Pair your Mac"), tr("Pair once and the Mac will remember this laptop as a keyboard and mouse."))
            }
            Step::Keyboard => {
                (tr("Keyboard"), tr("Choose your keyboard type and modifier keys so shortcuts feel familiar."))
            }
            Step::Done => (tr("Done"), tr("Learn how to switch control between your laptop and Mac.")),
        }
    }
}

/// Available pairing paths.
pub struct Pair<'a> {
    /// Pair directly via pkexec on Linux or BLE on Windows.
    pub can: bool,
    /// Input disabled by --no-bt.
    pub disabled: bool,
    /// Use a terminal when Linux blocks privilege elevation.
    pub no_new_privs: bool,
    /// Pairing underway.
    pub running: bool,
    /// Start of discoverability.
    pub since: Option<Instant>,
    /// Waiting for passkey entry.
    pub with_code: bool,
    /// Outcome of the pairing operation.
    pub result: Option<&'a Result<(), String>>,
}

/// Data supplied to the wizard.
pub struct State<'a> {
    pub step: Step,
    /// Opened automatically for an unpaired Mac.
    pub first_run: bool,
    pub video: &'a VideoState,
    /// Capture device name.
    pub card: Option<&'a str>,
    /// Live preview texture and dimensions in points.
    pub thumbnail: Option<(TextureId, Vec2)>,
    pub audio: AudioState,
    pub link: &'a LinkState,
    /// A stored Linux address or Windows device ID. Check the link for actual availability.
    pub paired: bool,
    /// Fall back to Mac when the device name is unknown.
    pub mac: &'a str,
    /// Laptop name shown on the Mac.
    pub node: &'a str,
    pub pair: Pair<'a>,
    pub options: &'a Options,
    /// Physical key beside Left Shift, if tested.
    pub beside_shift: Option<&'static str>,
    /// The user switched keyboard input to the Mac.
    pub control: bool,
    /// The user has switched to the Mac and back.
    pub tried: bool,
    pub release_name: &'a str,
    /// Abbreviated log path.
    pub folder: &'a str,
    /// Confirm the command was copied.
    pub copied: bool,
}

impl State<'_> {
    /// Neither side has removed the pairing.
    fn paired_ok(&self) -> bool {
        self.paired && !self.pair.running && !matches!(self.link, LinkState::NotPaired | LinkState::Unpaired(_))
    }

    /// Mark completed steps in the rail.
    fn passed(&self, step: Step) -> bool {
        match step {
            Step::Pair => self.paired_ok(),
            step => step.index() < self.step.index(),
        }
    }

    /// Primary label and command.
    fn primary(&self) -> (&'static str, Command) {
        match self.step {
            Step::Pair if !self.paired_ok() => (tr("Skip"), Command::Open(Dialog::Setup(Step::Keyboard))),
            Step::Done => (tr("Get started"), Command::Close),
            step => (tr("Next"), Command::Open(Dialog::Setup(step.next().unwrap_or(Step::Done)))),
        }
    }

    /// Default Enter action when no button has focus.
    fn enter(&self) -> Option<Command> {
        let idle = !self.pair.running && self.pair.can && !self.pair.disabled && !self.pair.no_new_privs;
        match self.step {
            Step::Pair if self.pair.running => None,
            Step::Pair if idle && !self.paired_ok() => Some(Command::Pair),
            _ => Some(self.primary().1),
        }
    }
}

/// Return requested actions and dismissal state.
pub fn show(ctx: &egui::Context, state: &State) -> dialog::Shown<Vec<Command>> {
    dialog::bare(ctx, "setup", SIZE, |ui| {
        let whole = ui.max_rect();
        let mut commands = Vec::new();
        let rail_width = if whole.width() >= RAIL_FROM { RAIL } else { 0.0 };
        if rail_width > 0.0 {
            rail(
                ui,
                Rect::from_min_max(whole.min, pos2(whole.left() + rail_width, whole.bottom())),
                state,
                &mut commands,
            );
        }
        let page_rect = Rect::from_min_max(pos2(whole.left() + rail_width, whole.top()), whole.max);
        page(ui, page_rect, state, rail_width == 0.0, &mut commands);
        // Match the close button position in Settings.
        let at = pos2(page_rect.right() - 14.0 - theme::BUTTON_HEIGHT, page_rect.top() + 14.0);
        let mut close_ui = ui.new_child(
            UiBuilder::new()
                .id_salt("setup-close")
                .max_rect(Rect::from_min_size(at, Vec2::splat(theme::BUTTON_HEIGHT))),
        );
        let close = close_ui.add(IconButton::new(icons::X)).on_hover_text(tr("Close — Esc"));
        let enter = ui.input(|i| i.key_pressed(Key::Enter)) && ui.memory(|m| m.focused().is_none());
        if enter && commands.is_empty() {
            commands.extend(state.enter());
        }
        (commands, close.clicked())
    })
}

// Step navigation.

/// Show clickable steps and a reminder that the Mac needs no software.
fn rail(ui: &mut Ui, rect: Rect, state: &State, commands: &mut Vec<Command>) {
    let r = theme::RADIUS_DIALOG - 1;
    let painter = ui.painter();
    painter.rect_filled(rect, CornerRadius { nw: r, sw: r, ne: 0, se: 0 }, theme::SIDEBAR);
    painter.vline(rect.right(), rect.y_range(), Stroke::new(1.0, theme::CARD_EDGE));
    let logo = Rect::from_min_size(rect.min + vec2(24.0, 26.0), Vec2::splat(36.0));
    painter.rect_filled(logo, CornerRadius::same(10), theme::SELECTED_EDGE);
    widgets::paint_icon(ui, logo.center(), icons::KEYBOARD, 20.0, theme::ON_ACCENT);
    let x = logo.right() + 11.0;
    let painter = ui.painter();
    painter.text(pos2(x, logo.top() + 1.0), Align2::LEFT_TOP, "bluekvm", theme::bold(16.0), theme::TEXT);
    let what = if state.first_run { tr("first run") } else { tr("pairing and keyboard") };
    painter.text(pos2(x, logo.bottom()), Align2::LEFT_BOTTOM, what, theme::body(12.0), theme::TEXT_FAINT);
    let mut y = logo.bottom() + 30.0;
    for (n, step) in Step::ALL.into_iter().enumerate() {
        let item = Rect::from_min_size(pos2(rect.left() + 16.0, y), vec2(rect.width() - 32.0, 52.0));
        y += 56.0;
        let response = ui.interact(item, Id::unique(("setup-step", n)), Sense::click());
        if response.clicked() && step != state.step {
            commands.push(Command::Open(Dialog::Setup(step)));
        }
        let current = step == state.step;
        let fill = if current {
            theme::SELECTED_CARD
        } else if response.hovered() {
            theme::BUTTON
        } else {
            Color32::TRANSPARENT
        };
        let painter = ui.painter();
        painter.rect_filled(item, CornerRadius::same(10), fill);
        let center = pos2(item.left() + 24.0, item.center().y);
        if !current && state.passed(step) {
            painter.circle_filled(center, 14.0, theme::SUCCESS);
            widgets::paint_icon(ui, center, icons::CHECK, 15.0, theme::ON_SUCCESS);
        } else {
            let (ring, number) = if current {
                (theme::SELECTED_EDGE, theme::ACCENT_TEXT)
            } else {
                (theme::KEYCAP_EDGE, theme::TEXT_FAINT)
            };
            painter.circle_stroke(center, 13.0, Stroke::new(2.0, ring));
            painter.text(center, Align2::CENTER_CENTER, (n + 1).to_string(), theme::bold(12.5), number);
        }
        let (title, hint) = step.label();
        let color = if current { Color32::WHITE } else { theme::BADGE_ICON };
        let at = pos2(center.x + 26.0, item.center().y);
        let painter = ui.painter();
        painter.text(at - vec2(0.0, 1.5), Align2::LEFT_BOTTOM, title, theme::bold(14.0), color);
        painter.text(at + vec2(0.0, 1.5), Align2::LEFT_TOP, hint, theme::body(12.0), theme::TEXT_FAINT);
    }
    let note = tr("The Mac sees a Bluetooth keyboard and mouse. No software installation is required.");
    let note = ui.painter().layout(note.into(), theme::body(12.5), theme::TEXT_FAINT, rect.width() - 48.0);
    let top = rect.bottom() - 22.0 - note.size().y;
    if top - 14.0 > y {
        let painter = ui.painter();
        painter.hline(rect.left() + 18.0..=rect.right() - 18.0, top - 14.0, Stroke::new(1.0, theme::CARD_EDGE));
        painter.galley(pos2(rect.left() + 24.0, top), note, theme::TEXT_FAINT);
    }
}

// Step content.

/// Keep the title and footer fixed while the body scrolls.
fn page(ui: &mut Ui, rect: Rect, state: &State, narrow: bool, commands: &mut Vec<Command>) {
    let side = if rect.width() < 520.0 { NARROW } else { PAGE.left as f32 };
    let inner = Rect::from_min_max(rect.min + vec2(side, PAGE.top as f32), rect.max - vec2(side, PAGE.bottom as f32));
    // Reserve space for Close.
    let width = inner.width() - theme::BUTTON_HEIGHT - 8.0;
    let (title, about) = state.step.heading();
    let painter = ui.painter();
    let mut y = inner.top();
    if narrow {
        // Show a step number when the rail is hidden.
        let n = message("Step {0} of {1}", &[&(state.step.index() + 1), &Step::ALL.len()]);
        let caption = painter.layout_no_wrap(n, theme::body(12.0), theme::TEXT_FAINT);
        y += caption.size().y + 4.0;
        painter.galley(inner.min, caption, theme::TEXT_FAINT);
    }
    let title = painter.layout(title.into(), theme::bold(22.0), Color32::WHITE, width);
    let about = painter.layout(about.into(), theme::body(14.0), theme::TEXT_DIM, width);
    let (title_height, about_height) = (title.size().y, about.size().y);
    painter.galley(pos2(inner.left(), y), title, Color32::WHITE);
    y += title_height + 6.0;
    painter.galley(pos2(inner.left(), y), about, theme::TEXT_DIM);
    y += about_height + 18.0;

    let footer = Rect::from_min_max(pos2(inner.left(), inner.bottom() - theme::BUTTON_HEIGHT), inner.max);
    let body = Rect::from_min_max(pos2(inner.left(), y), pos2(inner.right(), footer.top() - 14.0));
    let builder = UiBuilder::new().id_salt(("setup-body", state.step)).max_rect(body);
    let mut body_ui = ui.new_child(builder);
    egui::ScrollArea::vertical()
        .id_salt(("setup-scroll", state.step))
        .auto_shrink([false, false])
        .max_height(body.height())
        .show(&mut body_ui, |ui| {
            ui.set_width(ui.available_width());
            match state.step {
                Step::Check => check(ui, state, commands),
                Step::Pair => pair(ui, state, commands),
                Step::Keyboard => keyboard(ui, state, commands),
                Step::Done => done(ui, state, commands),
            }
        });
    buttons(ui, footer, state, commands);
}

/// Use the Back button position for the log location on the first page.
fn buttons(ui: &mut Ui, rect: Rect, state: &State, commands: &mut Vec<Command>) {
    let (label, command) = state.primary();
    let label = if state.step == Step::Done { label.to_string() } else { message("{0} →", &[&label]) };
    let next = Button::new(&label).suggested().width(150.0);
    let width = button_width(ui, &label, false).max(150.0);
    let at = Rect::from_min_size(pos2(rect.right() - width, rect.top()), vec2(width, rect.height()));
    if ui.put(at, next).clicked() {
        commands.push(command);
    }
    match state.step.prev() {
        Some(prev) => {
            let back = Rect::from_min_size(rect.min, vec2(button_width(ui, tr("Back"), true), rect.height()));
            if ui.put(back, Button::new(tr("Back")).icon(icons::ARROW_LEFT)).clicked() {
                commands.push(Command::Open(Dialog::Setup(prev)));
            }
        }
        None => {
            let text = message("For troubleshooting, check the log at {0}", &[&state.folder]);
            let galley = ui.painter().layout(text, theme::body(13.0), theme::TEXT_FAINT, rect.width() - width - 16.0);
            let at = pos2(rect.left(), rect.center().y - galley.size().y / 2.0);
            ui.painter().galley(at, galley, theme::TEXT_FAINT);
        }
    }
}

/// Measure label and optional icon.
fn button_width(ui: &Ui, text: &str, icon: bool) -> f32 {
    let text = ui.painter().layout_no_wrap(text.into(), theme::bold(13.5), theme::TEXT).size().x;
    text + if icon { 22.0 } else { 0.0 } + 2.0 * theme::PAD + 2.0
}

/// Body paragraph.
fn text(ui: &mut Ui, text: impl Into<String>, size: f32, color: Color32) {
    ui.add(Label::new(RichText::new(text.into()).font(theme::body(size)).color(color)).wrap().selectable(false));
}

/// Section heading.
fn heading(ui: &mut Ui, text: impl Into<String>) {
    ui.add(Label::new(RichText::new(text.into()).font(theme::bold(15.0)).color(theme::TEXT)).selectable(false));
    ui.add_space(2.0);
}

// Device checks.

/// Result of one check.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Mark {
    /// Ready.
    Ok,
    /// Automatic retry pending.
    Wait,
    /// Optional or deferred to another step.
    Todo,
    /// User intervention required.
    Problem,
}

/// Device, result and optional recovery action.
struct Check {
    icon: &'static str,
    title: &'static str,
    detail: String,
    mark: Mark,
    button: Option<(&'static str, Command)>,
}

impl Check {
    fn new(icon: &'static str, title: &'static str, (detail, mark): (String, Mark)) -> Check {
        Check { icon, title, detail, mark, button: None }
    }

    fn button(self, label: &'static str, command: Command) -> Check {
        Check { button: Some((label, command)), ..self }
    }
}

/// Capture availability and signal format.
fn video_check(state: &State) -> Check {
    let card = state.card.unwrap_or(tr("Capture card"));
    let found = match state.video {
        VideoState::Running(format) => (format!("{card} · {format}"), Mark::Ok),
        VideoState::Starting => (tr("Looking for a capture card…").into(), Mark::Wait),
        VideoState::Unplugged => {
            (tr("Connect the capture card to USB. Detection will resume automatically.").into(), Mark::Wait)
        }
        VideoState::ScreenOff => (message("{0} connected. The Mac display is asleep.", &[&card]), Mark::Ok),
        VideoState::NoSignal => (message("{0} connected. Check Mac power and the HDMI cable.", &[&card]), Mark::Wait),
        VideoState::Busy => (
            tr("Close the other app using this capture card. Detection will resume automatically.").into(),
            Mark::Problem,
        ),
        VideoState::Stalled => (tr("No frames received. Reopening capture card…").into(), Mark::Wait),
        other => (other.to_string(), Mark::Problem),
    };
    Check::new(icons::MONITOR, tr("Mac video"), found)
}

/// Audio playback status.
fn audio_check(state: &State) -> Check {
    let check = |found| Check::new(icons::VOLUME_2, tr("Mac audio"), found);
    match state.audio {
        AudioState::On if *state.video == VideoState::Unplugged => {
            check((tr("Available when the capture card is connected").into(), Mark::Todo))
        }
        AudioState::On => check((tr("Capture card → laptop speakers").into(), Mark::Ok)),
        AudioState::Off => check((tr("Off. Enable to hear the Mac through the laptop.").into(), Mark::Todo))
            .button(tr("Enable"), Command::Sound(true)),
        AudioState::Failed => check((tr("Could not start audio. See log.").into(), Mark::Problem)),
    }
}

/// Check adapter availability, radio state and keyboard support.
fn bluetooth_check(state: &State) -> Check {
    let check = |detail: String, mark| Check::new(icons::BLUETOOTH, "Bluetooth", (detail, mark));
    let on = if cfg!(windows) {
        tr("On · BLE keyboard supported").to_string()
    } else {
        message("On · Look for “{0}” on the Mac", &[&state.node])
    };
    match state.link {
        LinkState::Disabled => check(tr("Video only (--no-bt)").into(), Mark::Todo),
        LinkState::NoAdapter => {
            check(tr("No Bluetooth adapter. Video is available without control.").into(), Mark::Problem)
        }
        LinkState::Unsupported => check(LinkState::Unsupported.to_string(), Mark::Problem),
        LinkState::BluetoothOff(Radio::TurningOn) => check(tr("Turning on…").into(), Mark::Wait),
        LinkState::BluetoothOff(Radio::Off | Radio::Blocked) => {
            check(tr("Off").into(), Mark::Problem).button(tr("Enable"), Command::BluetoothOn)
        }
        LinkState::BluetoothOff(Radio::Switch) => {
            check(tr("Use the switch or key on your laptop to turn Bluetooth on").into(), Mark::Problem)
        }
        LinkState::BluetoothOff(Radio::Denied) => {
            check(message("Off. Turn it on {0}", &[&tr(SYSTEM_BLUETOOTH)]), Mark::Problem)
        }
        LinkState::Error(text) => check(message("Error: {0} — retrying", &[&text]), Mark::Wait),
        LinkState::Connecting if !state.paired => check(tr("Checking…").into(), Mark::Wait),
        _ => check(on, Mark::Ok),
    }
}

/// Pairing and connection status.
fn mac_check(state: &State) -> Check {
    let mac = state.mac;
    let todo = || (tr("Not paired yet. Pair in the next step.").to_string(), Mark::Todo);
    let found = match state.link {
        LinkState::Connected { .. } => (message("{0} · connected", &[&mac]), Mark::Ok),
        LinkState::Pairing(_) => (tr("Pairing in progress. Continue to the next step.").into(), Mark::Wait),
        LinkState::Disabled => (tr("Input disabled (--no-bt)").into(), Mark::Todo),
        LinkState::Unpaired(why) => (why.to_string(), Mark::Problem),
        LinkState::NotPaired => todo(),
        _ if !state.paired => todo(),
        LinkState::Connecting => (message("{0} · paired, connecting…", &[&mac]), Mark::Wait),
        _ => (message("{0} · paired, currently offline", &[&mac]), Mark::Wait),
    };
    Check::new(icons::HARD_DRIVE, "Mac", found)
}

/// List all four device checks.
fn check(ui: &mut Ui, state: &State, commands: &mut Vec<Command>) {
    ui.spacing_mut().item_spacing.y = 10.0;
    super::language::picker(ui, commands);
    let rows = [video_check(state), audio_check(state), bluetooth_check(state), mac_check(state)];
    for (n, row) in rows.iter().enumerate() {
        let thumbnail = if n == 0 && row.mark == Mark::Ok { state.thumbnail } else { None };
        if let Some(command) = check_row(ui, row, thumbnail) {
            commands.push(command);
        }
    }
    if !matches!(state.video, VideoState::Running(_) | VideoState::ScreenOff) {
        text(
            ui,
            tr(
                "You can continue without video. Keyboard and mouse use Bluetooth. Video starts when you plug in the capture card.",
            ),
            13.0,
            theme::TEXT_DIM,
        );
    }
}

/// Measure and paint the status indicator.
fn mark_width(ui: &Ui, mark: Mark) -> f32 {
    match mark {
        Mark::Wait => 18.0 + 8.0 + wait_label(ui).size().x,
        _ => 24.0,
    }
}

fn wait_label(ui: &Ui) -> std::sync::Arc<Galley> {
    ui.painter().layout_no_wrap(tr("waiting").into(), theme::body(12.5), theme::WARNING)
}

fn paint_mark(ui: &Ui, mark: Mark, right: Pos2) {
    let center = right - vec2(12.0, 0.0);
    let painter = ui.painter();
    match mark {
        Mark::Ok => {
            painter.circle_filled(center, 12.0, theme::SUCCESS);
            widgets::paint_icon(ui, center, icons::CHECK, 15.0, theme::ON_SUCCESS);
        }
        Mark::Wait => {
            let spinner = Rect::from_center_size(right - vec2(9.0, 0.0), Vec2::splat(18.0));
            egui::Spinner::new().size(18.0).color(theme::WARNING).paint_at(ui, spinner);
            let label = wait_label(ui);
            let at = pos2(spinner.left() - 8.0 - label.size().x, right.y - label.size().y / 2.0);
            ui.painter().galley(at, label, theme::WARNING);
        }
        Mark::Todo => {
            painter.circle_stroke(center, 11.0, Stroke::new(2.0, theme::RADIO));
        }
        Mark::Problem => widgets::paint_icon(ui, center, icons::TRIANGLE_ALERT, 20.0, theme::WARNING),
    }
}

/// Compose the status row and return any button action.
fn check_row(ui: &mut Ui, check: &Check, thumbnail: Option<(TextureId, Vec2)>) -> Option<Command> {
    const PAD: Vec2 = vec2(16.0, 10.0);
    let width = ui.available_width();
    let mark = mark_width(ui, check.mark);
    let button = check.button.map(|(label, _)| button_width(ui, label, false));
    let right = mark + thumbnail.map_or(0.0, |(_, size)| size.x + 14.0) + button.map_or(0.0, |w| w + 12.0);
    let text_width = (width - 2.0 * PAD.x - 40.0 - 14.0 - 14.0 - right).max(80.0);
    let color = match check.mark {
        Mark::Wait | Mark::Problem => theme::WARNING_TEXT,
        _ => theme::TEXT_DIM,
    };
    let painter = ui.painter();
    let title = painter.layout_no_wrap(check.title.into(), theme::bold(14.5), theme::TEXT);
    let detail = painter.layout(check.detail.clone(), theme::body(13.0), color, text_width);
    let text_height = title.size().y + 4.0 + detail.size().y;
    let inside = text_height.max(thumbnail.map_or(0.0, |(_, size)| size.y)).max(40.0);
    let (rect, _) = ui.allocate_exact_size(vec2(width, (inside + 2.0 * PAD.y).max(66.0)), Sense::hover());
    let painter = ui.painter();
    painter.rect(rect, CornerRadius::same(12), theme::CARD, Stroke::new(1.0, theme::CARD_EDGE), StrokeKind::Inside);
    let badge = Rect::from_min_size(pos2(rect.left() + PAD.x, rect.center().y - 20.0), Vec2::splat(40.0));
    painter.rect_filled(badge, CornerRadius::same(10), theme::SEPARATOR);
    widgets::paint_icon(ui, badge.center(), check.icon, 20.0, theme::BADGE_ICON);
    let at = pos2(badge.right() + 14.0, rect.center().y - text_height / 2.0);
    let title_height = title.size().y;
    let painter = ui.painter();
    painter.galley(at, title, theme::TEXT);
    painter.galley(at + vec2(0.0, title_height + 4.0), detail, color);
    let mut x = rect.right() - PAD.x;
    paint_mark(ui, check.mark, pos2(x, rect.center().y));
    x -= mark;
    if let Some((texture, size)) = thumbnail {
        x -= 14.0 + size.x;
        let place = Rect::from_min_size(pos2(x, rect.center().y - size.y / 2.0), size);
        let image = egui::Image::new(egui::load::SizedTexture::new(texture, size)).corner_radius(CornerRadius::same(6));
        image.paint_at(ui, place);
        let edge = Stroke::new(1.0, theme::EDGE);
        ui.painter().rect_stroke(place, CornerRadius::same(6), edge, StrokeKind::Outside);
    }
    let (label, command) = check.button?;
    let width = button?;
    let place = Rect::from_min_size(
        pos2(x - 12.0 - width, rect.center().y - theme::BUTTON_HEIGHT / 2.0),
        vec2(width, theme::BUTTON_HEIGHT),
    );
    // Use a separate UI for the button in the reserved space.
    let mut child = ui.new_child(UiBuilder::new().id_salt(("setup-check", check.title)).max_rect(place));
    child.add(Button::new(label)).clicked().then_some(command)
}

// Pairing.

/// Instructions and pairing status beside a macOS illustration.
fn pair(ui: &mut Ui, state: &State, commands: &mut Vec<Command>) {
    let width = ui.available_width();
    if width < MOCK_FROM || state.pair.disabled {
        pair_steps(ui, state, commands);
        return;
    }
    let top = ui.cursor().min;
    // The parent page handles vertical scrolling.
    let column = Rect::from_min_size(top, vec2(width - MOCK - 26.0, 10_000.0));
    let shown = ui.scope_builder(UiBuilder::new().max_rect(column), |ui| pair_steps(ui, state, commands));
    let mock = Rect::from_min_size(pos2(top.x + width - MOCK, top.y), vec2(MOCK, 0.0));
    let bottom = mac_panel(ui, mock, state);
    let left = shown.response.rect.bottom();
    ui.allocate_space(vec2(0.0, (bottom - left).max(0.0)));
}

/// Select the appropriate pairing flow for this platform.
fn pair_steps(ui: &mut Ui, state: &State, commands: &mut Vec<Command>) {
    let node = state.node;
    if state.pair.disabled {
        text(ui, tr("Input is disabled. Restart bluekvm without --no-bt to pair the Mac."), 14.0, theme::STEP_TEXT);
        return;
    }
    if cfg!(windows) {
        numbered(ui, &windows_steps(node));
        windows_status(ui, state, commands);
        return;
    }
    if state.pair.no_new_privs {
        terminal_steps(ui, state, commands);
        return;
    }
    numbered(
        ui,
        &[
            tr("On your Mac, open System Settings → Bluetooth.").into(),
            message("Click Start. Under Nearby Devices on the Mac, click Connect next to “{0}”.", &[&node]),
            tr("If the Mac shows a six-digit code, enter it here.").into(),
        ],
    );
    linux_status(ui, state, commands);
    ui.add_space(14.0);
    forget_note(ui, node);
}

/// Number the instructions.
fn numbered(ui: &mut Ui, steps: &[String]) {
    for (n, step) in steps.iter().enumerate() {
        ui.horizontal_top(|ui| {
            ui.spacing_mut().item_spacing.x = 12.0;
            let (number, _) = ui.allocate_exact_size(Vec2::splat(24.0), Sense::hover());
            ui.painter().circle_filled(number.center(), 12.0, theme::STEP_NUMBER);
            let digit = (n + 1).to_string();
            ui.painter().text(number.center(), Align2::CENTER_CENTER, digit, theme::bold(12.5), theme::ACCENT_TEXT);
            text(ui, step.as_str(), 14.0, theme::STEP_TEXT);
        });
        ui.add_space(6.0);
    }
}

/// Show a quiet reminder to remove any stale pairing.
fn forget_note(ui: &mut Ui, node: &str) {
    ui.horizontal_top(|ui| {
        ui.spacing_mut().item_spacing.x = 10.0;
        widgets::icon(ui, icons::INFO, 16.0, theme::TEXT_FAINT);
        let note = message("Already paired? On the Mac, click {0} next to “{1}” and select Forget This Device. bluekvm removes the old pairing on the laptop.", &[&icons::INFO,&node]);
        text(ui, note, 12.5, theme::TEXT_FAINT);
    });
}

/// Use blue for progress, green for success and red for failure.
fn status_frame<R>(ui: &mut Ui, fill: Color32, edge: Color32, content: impl FnOnce(&mut Ui) -> R) -> R {
    ui.add_space(8.0);
    Frame::new()
        .fill(fill)
        .stroke(Stroke::new(1.0, edge))
        .corner_radius(CornerRadius::same(12))
        .inner_margin(Margin::symmetric(16, 14))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            content(ui)
        })
        .inner
}

/// Progress label, spinner and optional explanation.
fn busy(ui: &mut Ui, what: &str, note: &str) {
    ui.horizontal_top(|ui| {
        ui.spacing_mut().item_spacing.x = 10.0;
        let (spot, _) = ui.allocate_exact_size(vec2(18.0, 20.0), Sense::hover());
        egui::Spinner::new()
            .size(18.0)
            .color(theme::SELECTED_EDGE)
            .paint_at(ui, Rect::from_center_size(spot.center(), Vec2::splat(18.0)));
        ui.vertical(|ui| {
            text(ui, what, 14.0, theme::STEP_TEXT);
            if !note.is_empty() {
                ui.add_space(2.0);
                text(ui, note, 12.5, theme::TEXT_FAINT);
            }
        });
    });
}

/// Format elapsed wait time as minutes and seconds.
fn elapsed(since: Option<Instant>) -> String {
    let seconds = since.map_or(0, |s| s.elapsed().as_secs());
    format!("{}:{:02}", seconds / 60, seconds % 60)
}

/// Linux pairing flow from administrator authorization through passkey and result.
fn linux_status(ui: &mut Ui, state: &State, commands: &mut Vec<Command>) {
    let p = &state.pair;
    if !p.running {
        pair_result(ui, state, commands);
        return;
    }
    match state.link {
        LinkState::Pairing(Pairing::Passkey) => passkey(ui, commands),
        LinkState::Pairing(Pairing::Confirm(code)) => status_frame(ui, theme::PAIR_BOX, theme::PAIR_EDGE, |ui| {
            text(ui, tr("Compare the pairing codes"), 14.0, theme::STEP_TEXT);
            let code = format!("{:03} {:03}", code / 1000, code % 1000);
            ui.add(Label::new(RichText::new(code).font(theme::mono(22.0)).color(Color32::WHITE)).selectable(false));
            text(ui, tr("Confirm on the Mac if the codes match."), 12.5, theme::TEXT_FAINT);
        }),
        LinkState::Pairing(Pairing::Password) => status_frame(ui, theme::PAIR_BOX, theme::PAIR_EDGE, |ui| {
            busy(
                ui,
                tr("Waiting for administrator password…"),
                tr(
                    "Pairing needs administrator access to Bluetooth HID ports. Enter your password once when prompted.",
                ),
            );
        }),
        LinkState::Pairing(Pairing::Waiting) => status_frame(ui, theme::PAIR_BOX, theme::PAIR_EDGE, |ui| {
            let what = message("Advertising keyboard “{0}”. Waiting for Mac… {1}", &[&state.node, &elapsed(p.since)]);
            let note = if p.with_code {
                tr("Click Connect again on the Mac, then enter the six-digit code here.")
            } else {
                tr("If pairing fails, click Connect again on the Mac.")
            };
            busy(ui, &what, note);
            ui.ctx().request_repaint_after(Duration::from_millis(500));
            ui.add_space(10.0);
            ui.horizontal_top(|ui| {
                ui.spacing_mut().item_spacing.x = 10.0;
                if ui.add(Button::new(tr("Cancel"))).clicked() {
                    commands.push(Command::StopPairing);
                }
                if !p.with_code {
                    if ui.add(Button::new(tr("Use code"))).clicked() {
                        commands.push(Command::PairWithCode);
                    }
                    text(ui, tr("if the Mac requests a code or pairing fails"), 12.5, theme::TEXT_FAINT);
                }
            });
        }),
        LinkState::Pairing(step) => status_frame(ui, theme::PAIR_BOX, theme::PAIR_EDGE, |ui| {
            busy(ui, &step.to_string(), "");
        }),
        _ => status_frame(ui, theme::PAIR_BOX, theme::PAIR_EDGE, |ui| busy(ui, tr("Pairing…"), "")),
    }
}

/// Offer to start, retry or continue after a successful pairing.
fn pair_result(ui: &mut Ui, state: &State, commands: &mut Vec<Command>) {
    let p = &state.pair;
    // A successful command without a retained pairing is a failure.
    let forgotten = (p.result == Some(&Ok(())) && !state.paired_ok())
        .then(|| tr("The laptop did not retain the pairing. Pair again.").to_string());
    if let Some(why) = forgotten.as_ref().or(p.result.and_then(|r| r.as_ref().err())) {
        status_frame(ui, theme::UNPAIRED_BOX, theme::ERROR_BANNER_EDGE, |ui| {
            text(ui, message("Pairing failed. {0}", &[&why]), 14.0, theme::ERROR_BANNER_TEXT);
            ui.add_space(10.0);
            if ui.add(Button::new(tr("Try again")).icon(icons::BLUETOOTH).suggested()).clicked() {
                commands.push(Command::Pair);
            }
        });
        return;
    }
    if state.paired_ok() {
        paired(ui, state, p.result.is_some(), commands);
        return;
    }
    ui.add_space(8.0);
    ui.horizontal_top(|ui| {
        ui.spacing_mut().item_spacing.x = 14.0;
        if p.can && ui.add(Button::new(tr("Start")).icon(icons::BLUETOOTH).suggested().width(140.0)).clicked() {
            commands.push(Command::Pair);
        }
        let note = if cfg!(windows) {
            tr("Windows will forget the previous Mac and wait for a new pairing.")
        } else {
            tr("Administrator access is required for Bluetooth HID ports. Enter your password when prompted.")
        };
        text(ui, note, 12.5, theme::TEXT_FAINT);
    });
}

/// Offer to pair again after success.
fn paired(ui: &mut Ui, state: &State, just: bool, commands: &mut Vec<Command>) {
    status_frame(ui, theme::PAIRED_BOX, theme::PAIRED_EDGE, |ui| {
        ui.horizontal_top(|ui| {
            ui.spacing_mut().item_spacing.x = 12.0;
            let (spot, _) = ui.allocate_exact_size(Vec2::splat(26.0), Sense::hover());
            ui.painter().circle_filled(spot.center(), 13.0, theme::SUCCESS);
            widgets::paint_icon(ui, spot.center(), icons::CHECK, 16.0, theme::ON_SUCCESS);
            ui.vertical(|ui| {
                let title =
                    RichText::new(message("Paired with {0}", &[&state.mac])).font(theme::bold(14.5)).color(theme::TEXT);
                ui.add(Label::new(title).wrap().selectable(false));
                let how = if cfg!(windows) {
                    message("The Mac reconnects automatically while bluekvm is open. Status: {0}", &[&state.link])
                } else {
                    message("bluekvm reconnects to the Mac automatically while open. Status: {0}", &[&state.link])
                };
                text(ui, how, 12.5, theme::PAIRED_TEXT);
            });
        });
        if !just && state.pair.can {
            ui.add_space(10.0);
            if ui.add(Button::new(tr("Pair again")).icon(icons::BLUETOOTH)).clicked() {
                commands.push(Command::Pair);
            }
        }
    });
}

/// Accept six digits via button or Enter.
fn passkey(ui: &mut Ui, commands: &mut Vec<Command>) {
    #[derive(Clone, Default)]
    struct Code {
        digits: String,
        /// Reject incomplete passkeys.
        short: bool,
    }
    let id = Id::unique("setup-code");
    let mut code: Code = ui.data(|d| d.get_temp(id)).unwrap_or_default();
    status_frame(ui, theme::PAIR_BOX, theme::PAIR_EDGE, |ui| {
        text(ui, tr("Enter the six digits shown on the Mac"), 14.0, theme::STEP_TEXT);
        ui.add_space(10.0);
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 10.0;
            let field = egui::TextEdit::singleline(&mut code.digits)
                .id_salt("setup-code-field")
                .font(theme::mono(22.0))
                .char_limit(6)
                .desired_width(150.0)
                .hint_text("000000")
                .margin(Margin::symmetric(14, 8));
            let field = ui.add(field);
            // Check Enter before restoring focus or egui loses the transition.
            let enter = field.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter));
            if field.changed() {
                code.digits.retain(|c| c.is_ascii_digit());
                code.short = false;
            }
            // Focus the field immediately.
            if !enter && ui.memory(|m| m.focused().is_none()) {
                field.request_focus();
            }
            let confirm = ui.add(Button::new(tr("Confirm")).suggested());
            if confirm.clicked() || enter {
                match code.digits.parse() {
                    Ok(n) if code.digits.len() == 6 => {
                        commands.push(Command::Passkey(n));
                        code = Code::default();
                    }
                    _ => code.short = true,
                }
            }
        });
        ui.add_space(8.0);
        if code.short {
            text(ui, tr("Enter all six digits from the Mac"), 12.5, theme::WARNING_TEXT);
        } else {
            text(
                ui,
                tr(
                    "Check the pairing dialog on the Mac. If the code is incorrect, click Connect again to get a new one.",
                ),
                12.5,
                theme::TEXT_FAINT,
            );
        }
    });
    ui.data_mut(|d| d.insert_temp(id, code));
}

/// When elevation is blocked, detect a pairing completed from a terminal.
fn terminal_steps(ui: &mut Ui, state: &State, commands: &mut Vec<Command>) {
    numbered(
        ui,
        &[
            tr("On your Mac, open System Settings → Bluetooth.").into(),
            tr("Open a terminal (Ctrl+Alt+T) and run this command. Enter your sudo password when prompted.").into(),
        ],
    );
    ui.horizontal(|ui| {
        ui.add_space(36.0);
        ui.spacing_mut().item_spacing.x = 10.0;
        Frame::new()
            .fill(theme::TROUGH)
            .stroke(Stroke::new(1.0, theme::TROUGH_EDGE))
            .corner_radius(CornerRadius::same(8))
            .inner_margin(Margin::symmetric(14, 8))
            .show(ui, |ui| {
                ui.add(Label::new(RichText::new(PAIR_COMMAND).font(theme::mono(15.0)).color(Color32::WHITE)));
            });
        let (icon, label) =
            if state.copied { (icons::CHECK, tr("Copied")) } else { (icons::CLIPBOARD_COPY, tr("Copy")) };
        if ui.add(Button::new(label).icon(icon).width(button_width(ui, tr("Copied"), true))).clicked() {
            commands.push(Command::Copy(PAIR_COMMAND));
        }
        if state.copied {
            ui.ctx().request_repaint_after(Duration::from_millis(250)); // Expire clipboard confirmation.
        }
    });
    ui.add_space(8.0);
    numbered_from(ui, 3, &message("Under Nearby Devices on the Mac, click Connect next to “{0}”.", &[&state.node]));
    status_frame(ui, theme::PAIR_BOX, theme::PAIR_EDGE, |ui| {
        if matches!(state.link, LinkState::NotPaired | LinkState::Unpaired(_)) || !state.paired {
            busy(
                ui,
                tr("Waiting for pairing to finish. This window will detect the Mac automatically."),
                tr("The launcher prevents bluekvm from requesting administrator access (no_new_privs)."),
            );
        } else {
            text(ui, message("Paired with “{0}” · {1}", &[&state.mac, &state.link]), 14.0, theme::STEP_TEXT);
        }
    });
}

/// Command for terminal pairing.
const PAIR_COMMAND: &str = "bluekvm pair";

/// Render another numbered instruction.
fn numbered_from(ui: &mut Ui, n: usize, step: &str) {
    ui.horizontal_top(|ui| {
        ui.spacing_mut().item_spacing.x = 12.0;
        let (number, _) = ui.allocate_exact_size(Vec2::splat(24.0), Sense::hover());
        ui.painter().circle_filled(number.center(), 12.0, theme::STEP_NUMBER);
        ui.painter().text(number.center(), Align2::CENTER_CENTER, n.to_string(), theme::bold(12.5), theme::ACCENT_TEXT);
        text(ui, step, 14.0, theme::STEP_TEXT);
    });
}

/// Windows initiates BLE pairing from the Start action.
fn windows_steps(node: &str) -> Vec<String> {
    vec![
        tr("Keep a separate mouse or keyboard handy for the Mac until pairing is complete.").into(),
        tr("Close Bluetooth & devices in Windows Settings so the Mac can find the keyboard profile.").into(),
        tr("Click Start to forget the previous Mac and wait for pairing.").into(),
        message(
            "On the Mac, open System Settings → Bluetooth. If “{0}” appears under My Devices, click {1} → Forget This Device. Then click Connect next to “Bluetooth Device”.",
            &[&node, &icons::INFO],
        ),
        tr("Compare the codes on the Mac and Windows. Confirm on both devices only if they match.").into(),
    ]
}

/// Reflect progress reported by Link::repair.
fn windows_status(ui: &mut Ui, state: &State, commands: &mut Vec<Command>) {
    if !state.pair.running {
        pair_result(ui, state, commands);
        return;
    }
    status_frame(ui, theme::PAIR_BOX, theme::PAIR_EDGE, |ui| match state.link {
        LinkState::Pairing(Pairing::Waiting) => {
            let what = message("Look for “Bluetooth Device” on the Mac. Waiting… {0}", &[&elapsed(state.pair.since)]);
            busy(ui, &what, "");
            ui.ctx().request_repaint_after(Duration::from_millis(500));
        }
        LinkState::Pairing(step @ (Pairing::NotForgotten(_) | Pairing::AsComputer(_))) => {
            text(ui, step.to_string(), 14.0, theme::WARNING_TEXT)
        }
        LinkState::Pairing(step) => busy(ui, &step.to_string(), ""),
        link => busy(ui, &link.to_string(), ""),
    });
}

/// Truncate a single line with an ellipsis.
fn elide(ui: &Ui, text: &str, font: FontId, width: f32) -> String {
    let fits = |t: &str| ui.painter().layout_no_wrap(t.to_owned(), font.clone(), theme::TEXT).size().x <= width;
    let mut chars: Vec<char> = text.chars().collect();
    if fits(text) {
        return text.to_owned();
    }
    while chars.pop().is_some() {
        let short = format!("{}…", chars.iter().collect::<String>().trim_end());
        if fits(&short) {
            return short;
        }
    }
    "…".into()
}

/// Pulse every 1.6 seconds around the click target.
fn pulse(ui: &Ui, rect: Rect, radius: u8) {
    let t = (ui.input(|i| i.time) % 1.6) as f32 / 1.6;
    let ring = theme::SELECTED_EDGE.gamma_multiply(0.55 * (1.0 - t));
    let stroke = Stroke::new(2.0, ring);
    ui.painter().rect_stroke(rect.expand(10.0 * t), CornerRadius::same(radius), stroke, StrokeKind::Outside);
    ui.ctx().request_repaint_after(Duration::from_millis(50));
}

/// Illustrate the Bluetooth Connect button in macOS. Return the lower edge.
fn mac_panel(ui: &mut Ui, place: Rect, state: &State) -> f32 {
    let laptop = if cfg!(windows) { tr("Bluetooth Device").to_string() } else { state.node.to_string() };
    let paired = state.paired_ok();
    let row = 38.0;
    let height =
        16.0 + 22.0 + 18.0 + 20.0 + row + 16.0 + 20.0 + if paired { 0.0 } else { row + 4.0 } + 2.0 * row + 12.0;
    let card = Rect::from_min_size(place.min, vec2(place.width(), height));
    let painter = ui.painter();
    painter.rect(card, CornerRadius::same(14), theme::MAC_PANEL, Stroke::new(1.0, theme::EDGE), StrokeKind::Inside);
    let left = card.left() + 16.0;
    let mut y = card.top() + 16.0;
    painter.text(pos2(left, y + 10.0), Align2::LEFT_CENTER, "Bluetooth", theme::bold(15.0), theme::TEXT);
    Switch::paint(ui, Rect::from_min_size(pos2(card.right() - 16.0 - 36.0, y), vec2(36.0, 21.0)), 1.0, false);
    y += 22.0;
    if state.mac != "Mac" {
        let visible = message("Mac appears as “{0}”", &[&state.mac]);
        ui.painter().text(pos2(left, y + 6.0), Align2::LEFT_CENTER, visible, theme::body(11.5), theme::TEXT_FAINT);
    }
    y += 18.0;
    painter.text(pos2(left, y + 10.0), Align2::LEFT_CENTER, tr("My Devices"), theme::bold(11.5), theme::TEXT_DIM);
    y += 20.0;
    // Constrain the name to the available space.
    let device = |ui: &Ui, y: f32, icon: &str, name: &str, dim: bool, room: f32| {
        let color = if dim { theme::TEXT_DIM } else { theme::TEXT };
        widgets::paint_icon(
            ui,
            pos2(left + 10.0, y + row / 2.0),
            icon,
            17.0,
            if dim { theme::TEXT_FAINT } else { theme::BADGE_ICON },
        );
        let name = elide(ui, name, theme::body(13.0), room - 28.0);
        ui.painter().text(pos2(left + 28.0, y + row / 2.0), Align2::LEFT_CENTER, name, theme::body(13.0), color);
    };
    let full = card.width() - 32.0;
    if paired {
        let line = Rect::from_min_size(pos2(left - 6.0, y), vec2(card.width() - 20.0, row));
        ui.painter().rect_filled(line, CornerRadius::same(8), theme::BUTTON);
        device(ui, y, icons::KEYBOARD, &laptop, false, full - 80.0);
        let at = pos2(line.right() - 10.0, y + row / 2.0);
        ui.painter().text(at, Align2::RIGHT_CENTER, tr("Connected"), theme::body(11.5), theme::SUCCESS);
    } else {
        ui.painter().text(
            pos2(left, y + row / 2.0),
            Align2::LEFT_CENTER,
            tr("No devices"),
            theme::body(12.0),
            theme::TEXT_FAINT,
        );
    }
    y += row + 16.0;
    ui.painter().text(
        pos2(left, y + 10.0),
        Align2::LEFT_CENTER,
        tr("Nearby Devices"),
        theme::bold(11.5),
        theme::TEXT_DIM,
    );
    y += 20.0;
    if !paired {
        let line = Rect::from_min_size(pos2(left - 6.0, y), vec2(card.width() - 20.0, row + 2.0));
        ui.painter().rect_filled(line, CornerRadius::same(8), theme::MAC_ROW);
        device(ui, y, icons::KEYBOARD, &laptop, false, full - 110.0);
        let button = Rect::from_min_size(pos2(line.right() - 8.0 - 96.0, line.center().y - 13.0), vec2(96.0, 26.0));
        // Highlight Connect while waiting for the Mac.
        if state.pair.running {
            pulse(ui, button, 7);
        }
        let painter = ui.painter();
        painter.rect_filled(button, CornerRadius::same(7), theme::MAC_BUTTON);
        painter.text(button.center(), Align2::CENTER_CENTER, tr("Connect"), theme::body(12.0), theme::TEXT);
        // Point at the corner without covering the label.
        widgets::paint_icon(ui, button.right_bottom() + vec2(-4.0, 6.0), icons::MOUSE_POINTER, 18.0, Color32::WHITE);
        y += row + 4.0;
    }
    device(ui, y, icons::SMARTPHONE, tr("Phone"), true, full);
    y += row;
    device(ui, y, icons::HEADPHONES, tr("Headphones"), true, full);
    let caption = pos2(card.center().x, card.bottom() + 8.0);
    ui.painter().text(caption, Align2::CENTER_TOP, tr("Preview of Mac settings"), theme::body(11.5), theme::TEXT_FAINT);
    card.bottom() + 26.0
}

// Keyboard navigation.

/// Identify ANSI or ISO from the key beside Shift. Offer JIS manually.
fn keyboard(ui: &mut Ui, state: &State, commands: &mut Vec<Command>) {
    heading(ui, tr("Keyboard type"));
    text(ui, tr("Press the key immediately to the right of Left Shift to detect ANSI or ISO."), 13.5, theme::TEXT_DIM);
    ui.add_space(12.0);
    // Stack controls under the diagram on narrow or high-DPI displays.
    let mut result = |ui: &mut Ui| {
        ui.spacing_mut().item_spacing.y = 10.0;
        match state.beside_shift {
            Some(kind) => ui.horizontal(|ui| {
                let (spot, _) = ui.allocate_exact_size(Vec2::splat(22.0), Sense::hover());
                ui.painter().circle_filled(spot.center(), 11.0, theme::SUCCESS);
                widgets::paint_icon(ui, spot.center(), icons::CHECK, 14.0, theme::ON_SUCCESS);
                let (name, note) = if kind == "iso" { ("ISO", tr(ISO_NOTE)) } else { ("ANSI", tr("— most laptops")) };
                ui.label(RichText::new(name).font(theme::bold(14.0)).color(theme::TEXT));
                ui.label(RichText::new(note).font(theme::body(14.0)).color(theme::TEXT_DIM));
            }),
            None => ui.horizontal(|ui| {
                ui.label(RichText::new(tr("Waiting for a key…")).font(theme::body(13.5)).color(theme::TEXT_FAINT));
            }),
        };
        let names = ["ANSI", "ISO", "JIS"];
        let segments: Vec<Segment> = names.iter().map(|n| Segment::new(n)).collect();
        let current = crate::hid::KEYBOARD_TYPES.iter().position(|k| k.0 == state.options.keyboard_type).unwrap_or(0);
        let mut chosen = current;
        if ui.add(Segments::new(&mut chosen, &segments)).changed() {
            commands.push(Command::Set { key: "keyboard_type", choice: chosen });
        }
        text(ui, tr("For a Japanese keyboard, select JIS manually."), 12.5, theme::TEXT_FAINT);
    };
    // Measure the longest result in advance to avoid shifting after a key press.
    let line = |text: &str, font| ui.painter().layout_no_wrap(text.into(), font, theme::TEXT).size().x;
    let widest = 22.0 + line("ISO", theme::bold(14.0)) + line(tr(ISO_NOTE), theme::body(14.0)) + 2.0 * 8.0;
    if ui.available_width() >= KEYS_PICTURE.x + 22.0 + widest {
        ui.horizontal_top(|ui| {
            ui.spacing_mut().item_spacing.x = 22.0;
            keys_picture(ui, state.beside_shift);
            ui.vertical(|ui| {
                ui.add_space(4.0);
                result(ui);
            });
        });
    } else {
        ui.vertical(|ui| {
            keys_picture(ui, state.beside_shift);
            ui.add_space(2.0);
            result(ui);
        });
    }
    ui.add_space(22.0);
    heading(ui, message("Choose the {0} Command key", &[&icons::COMMAND]));
    text(
        ui,
        message("Most Mac shortcuts use {0}. Choose the laptop key you want to use.", &[&icons::COMMAND]),
        13.5,
        theme::TEXT_DIM,
    );
    ui.add_space(12.0);
    // Use the same Command mapping as Settings.
    let titles = [tr("Mac layout").to_string(), tr("As labeled").to_string()];
    let selected = if state.options.swap_alt_cmd { 0 } else { 1 };
    let picked = super::settings::cards(ui, "setup-swap", &titles, Some(selected), 2, |ui, i| {
        super::settings::modifier_card(ui, i == 0);
    });
    if let Some(card) = picked.filter(|c| *c != selected) {
        commands.push(Command::Set { key: "swap_alt_cmd", choice: (card == 0) as usize });
    }
}

/// Draw a key edge, cap and label.
fn keycap(ui: &Ui, rect: Rect, label: &str, highlight: bool, dim: bool) {
    let alpha = if dim { 0.45 } else { 1.0 };
    let painter = ui.painter();
    let edge = if highlight { theme::SELECTED_EDGE } else { theme::KEYCAP_EDGE };
    painter.rect_filled(rect, CornerRadius::same(7), edge.gamma_multiply(alpha));
    let face = Rect::from_min_max(rect.min + vec2(1.5, 1.5), rect.max - vec2(1.5, 2.5));
    let fill = if highlight { theme::SELECTED.lerp_to_gamma(theme::TROUGH, 0.3) } else { theme::TROUGH };
    painter.rect_filled(face, CornerRadius::same(6), fill.gamma_multiply(alpha));
    let (font, color) = if highlight {
        (theme::bold(14.0), Color32::WHITE)
    } else {
        (theme::body(11.0), theme::BADGE_ICON.gamma_multiply(alpha))
    };
    painter.text(face.center(), Align2::CENTER_CENTER, label, font, color);
}

/// Explain the extra ISO key.
const ISO_NOTE: &str = "— extra key between Shift and Z";
const KEYS_PICTURE_KEY: f32 = 40.0;
const KEYS_PICTURE_GAP: f32 = 5.0;
/// Dimensions of the Shift key diagram.
const KEYS_PICTURE: Vec2 =
    vec2(88.0 + 4.0 * (KEYS_PICTURE_KEY + KEYS_PICTURE_GAP) + 20.0, 2.0 * KEYS_PICTURE_KEY + KEYS_PICTURE_GAP + 20.0);

/// Highlight the key beside Left Shift or show a pulsing placeholder.
fn keys_picture(ui: &mut Ui, beside: Option<&str>) {
    const KEY: f32 = KEYS_PICTURE_KEY;
    const GAP: f32 = KEYS_PICTURE_GAP;
    let (rect, _) = ui.allocate_exact_size(KEYS_PICTURE, Sense::hover());
    let painter = ui.painter();
    painter.rect(rect, CornerRadius::same(12), theme::SIDEBAR, Stroke::new(1.0, theme::CARD_EDGE), StrokeKind::Inside);
    let mut x = rect.left() + 10.0;
    let top = rect.top() + 10.0;
    for (label, width) in [("Caps", 70.0), ("A", KEY), ("S", KEY), ("D", KEY), ("F", KEY)] {
        keycap(ui, Rect::from_min_size(pos2(x, top), vec2(width, KEY)), label, false, true);
        x += width + GAP;
    }
    let row = top + KEY + GAP;
    let shift = Rect::from_min_size(pos2(rect.left() + 10.0, row), vec2(88.0, KEY));
    keycap(ui, shift, "", false, false);
    let painter = ui.painter();
    widgets::paint_icon(ui, shift.center() - vec2(22.0, 0.0), icons::ARROW_BIG_UP, 14.0, theme::BADGE_ICON);
    painter.text(shift.center() + vec2(8.0, 0.0), Align2::CENTER_CENTER, "Shift", theme::body(11.0), theme::BADGE_ICON);
    let key = Rect::from_min_size(pos2(shift.right() + GAP, row), vec2(KEY, KEY));
    let label = match beside {
        Some("iso") => "\\ |",
        Some(_) => "Z",
        None => "?",
    };
    if beside.is_none() {
        pulse(ui, key, 8); // Awaiting a physical key press.
    }
    keycap(ui, key, label, true, false);
    for n in 1..4 {
        let rest = Rect::from_min_size(pos2(key.left() + n as f32 * (KEY + GAP), row), vec2(KEY, KEY));
        keycap(ui, rest, "", false, true);
    }
}

// Final step.

/// Test the switch key and offer wake and full-screen settings.
fn done(ui: &mut Ui, state: &State, commands: &mut Vec<Command>) {
    let key = state.release_name;
    let (title, about) = if state.control {
        (
            tr("Mac has keyboard control").to_string(),
            message(
                "All keys, including Super and Alt+Tab, go to the Mac. Press {0} again to return to the laptop.",
                &[&key],
            ),
        )
    } else if state.tried {
        (
            tr("Laptop has keyboard control").to_string(),
            message(
                "Press {0} or click the video to control the Mac. Press {1} again to return. Hold {2} for shortcuts or press {3} with F for full screen or S for settings.",
                &[&key, &key, &key, &key],
            ),
        )
    } else {
        (
            message("Try tapping {0}", &[&key]),
            message(
                "Tap once to send keys to the Mac and again to switch back. Hold {0} for shortcuts. During setup the pointer stays on the laptop.",
                &[&key],
            ),
        )
    };
    Frame::new()
        .fill(theme::SIDEBAR)
        .stroke(Stroke::new(1.0, theme::CARD_EDGE))
        .corner_radius(CornerRadius::same(14))
        .inner_margin(Margin::same(18))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.horizontal_top(|ui| {
                ui.spacing_mut().item_spacing.x = 22.0;
                big_key(ui, key, state.control);
                ui.vertical(|ui| {
                    ui.add_space(4.0);
                    ui.add(
                        Label::new(RichText::new(title).font(theme::bold(15.0)).color(theme::TEXT))
                            .wrap()
                            .selectable(false),
                    );
                    ui.add_space(2.0);
                    text(ui, about, 13.5, theme::TEXT_DIM);
                });
            });
        });
    ui.add_space(10.0);
    ui.label(RichText::new(tr("Change key")).font(theme::body(13.0)).color(theme::TEXT_DIM));
    let names: Vec<&str> = RELEASE_KEYS.iter().map(|k| tr(k.2)).collect();
    let current = RELEASE_KEYS.iter().position(|k| k.0 == state.options.release_key).unwrap_or(0);
    if let Some(choice) = super::settings::chips(ui, &names, current).filter(|c| *c != current) {
        commands.push(Command::Set { key: "release_key", choice });
    }
    ui.add_space(8.0);
    let o = state.options;
    let awake = message(
        "After {0} s of inactivity, move the pointer or tap a key. Choose the action in Settings.",
        &[&STAY_AWAKE_SECONDS],
    );
    if switch_row(ui, "setup-awake", tr("Keep Mac awake while bluekvm is open"), &awake, o.stays_awake()) {
        commands.push(Command::StayAwake(!o.stays_awake()));
    }
    let laptop = if cfg!(windows) { "Windows" } else { "Linux" };
    let lock = message(
        "Send {0}{1}Q to the Mac when you lock {2} or the laptop sleeps.",
        &[&icons::CHEVRON_UP, &icons::COMMAND, &laptop],
    );
    if switch_row(ui, "setup-lock", tr("Lock Mac with laptop"), &lock, o.lock_with_laptop) {
        commands.push(Command::Set { key: "lock_with_laptop", choice: (!o.lock_with_laptop) as usize });
    }
    let full = tr("Start in full screen");
    if switch_row(
        ui,
        "setup-full",
        full,
        tr("A 1920 × 1080 display can show the Mac image pixel for pixel."),
        o.fullscreen,
    ) {
        commands.push(Command::Set { key: "fullscreen", choice: (!o.fullscreen) as usize });
    }
}

/// Highlight the switch key while the Mac has control.
fn big_key(ui: &mut Ui, name: &str, lit: bool) {
    let (rect, _) = ui.allocate_exact_size(vec2(150.0, 64.0), Sense::hover());
    let painter = ui.painter();
    if lit {
        for (grow, alpha) in [(14.0, 0.08), (9.0, 0.14), (5.0, 0.22)] {
            painter.rect_filled(rect.expand(grow), CornerRadius::same(16), theme::SELECTED_EDGE.gamma_multiply(alpha));
        }
        painter.rect_stroke(
            rect.expand(3.0),
            CornerRadius::same(14),
            Stroke::new(3.0, theme::SELECTED_EDGE),
            StrokeKind::Outside,
        );
    }
    painter.rect_filled(rect, CornerRadius::same(12), theme::HEADER_EDGE);
    let face = Rect::from_min_max(rect.min + vec2(1.0, 1.0), rect.max - vec2(1.0, 5.0));
    painter.rect(face, CornerRadius::same(11), theme::TROUGH, Stroke::new(1.0, theme::KEYCAP_EDGE), StrokeKind::Inside);
    painter.text(face.center(), Align2::CENTER_CENTER, name, theme::mono(16.0), Color32::WHITE);
}

/// Click anywhere on the row to toggle.
fn switch_row(ui: &mut Ui, salt: &str, title: &str, note: &str, on: bool) -> bool {
    let width = ui.available_width();
    let text_width = width - Switch::SIZE.x - 24.0;
    let painter = ui.painter();
    let title = painter.layout(title.into(), theme::body(14.0), theme::TEXT, text_width);
    let note = painter.layout(note.into(), theme::body(12.5), theme::TEXT_FAINT, text_width);
    let height = title.size().y + 3.0 + note.size().y + 20.0;
    let (rect, response) = ui.allocate_exact_size(vec2(width, height), Sense::click());
    let painter = ui.painter();
    if response.hovered() {
        painter.rect_filled(rect.expand2(vec2(6.0, 0.0)), CornerRadius::same(8), theme::BUTTON);
    }
    if response.has_focus() {
        let stroke = Stroke::new(2.0, theme::SELECTED_EDGE.gamma_multiply(0.85));
        painter.rect_stroke(rect.expand2(vec2(6.0, 0.0)), CornerRadius::same(8), stroke, StrokeKind::Inside);
    }
    let title_height = title.size().y;
    painter.galley(pos2(rect.left() + 4.0, rect.top() + 10.0), title, theme::TEXT);
    painter.galley(pos2(rect.left() + 4.0, rect.top() + 13.0 + title_height), note, theme::TEXT_FAINT);
    painter.hline(rect.x_range(), rect.bottom(), Stroke::new(1.0, theme::SEPARATOR));
    let switch = Rect::from_min_size(
        pos2(rect.right() - Switch::SIZE.x - 4.0, rect.center().y - Switch::SIZE.y / 2.0),
        Switch::SIZE,
    );
    let t = ui.ctx().animate_bool_responsive(Id::unique(("setup-switch", salt)), on);
    Switch::paint(ui, switch, t, response.hovered());
    response.clicked()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::capture::Format;
    use egui::{Event, Modifiers, PointerButton, RawInput};

    const SCREEN: Vec2 = vec2(1440.0, 856.0);

    /// Owned test data used to construct a borrowed wizard state.
    struct Setup {
        ctx: egui::Context,
        time: f64,
        step: Step,
        link: LinkState,
        video: VideoState,
        paired: bool,
        running: bool,
        result: Option<Result<(), String>>,
        options: Options,
    }

    impl Setup {
        fn new(step: Step) -> Setup {
            let ctx = egui::Context::default();
            theme::install(&ctx);
            let mut setup = Setup {
                ctx,
                time: 0.0,
                step,
                link: LinkState::NotPaired,
                video: VideoState::Running(Format { width: 1920, height: 1080, fps: 60.0 }),
                paired: false,
                running: false,
                result: None,
                options: Options::default(),
            };
            for _ in 0..3 {
                setup.frame(vec![]); // Measure and center before interacting.
            }
            setup
        }

        /// Return all commands, including dismissal.
        fn frame(&mut self, events: Vec<Event>) -> Vec<Command> {
            self.time += 0.1;
            let input = RawInput {
                screen_rect: Some(Rect::from_min_size(Pos2::ZERO, SCREEN)),
                time: Some(self.time),
                events,
                ..Default::default()
            };
            let result = self.result.clone();
            let state = State {
                step: self.step,
                first_run: true,
                video: &self.video,
                card: Some("UGREEN 25854"),
                thumbnail: None,
                audio: AudioState::On,
                link: &self.link,
                paired: self.paired,
                mac: "Mac mini",
                node: "laptop",
                pair: Pair {
                    can: true,
                    disabled: false,
                    no_new_privs: false,
                    running: self.running,
                    since: None,
                    with_code: false,
                    result: result.as_ref(),
                },
                options: &self.options,
                beside_shift: None,
                control: false,
                tried: false,
                release_name: "Right Ctrl",
                folder: "~/.local/state/bluekvm",
                copied: false,
            };
            let mut commands = Vec::new();
            let _ = self.ctx.run_ui(input, |ui| {
                let shown = show(ui.ctx(), &state);
                commands = shown.inner;
                if shown.close {
                    commands.push(Command::Close);
                }
            });
            commands
        }

        /// Press and release a key within one frame.
        fn press(&mut self, key: Key) -> Vec<Command> {
            let event =
                |pressed| Event::Key { key, physical_key: None, pressed, repeat: false, modifiers: Modifiers::NONE };
            self.frame(vec![event(true), event(false)])
        }

        /// Move, press and release on separate frames. Return commands on release.
        fn click(&mut self, pos: Pos2) -> Vec<Command> {
            let press = |pressed| Event::PointerButton {
                pos,
                button: PointerButton::Primary,
                pressed,
                modifiers: Modifiers::NONE,
            };
            self.frame(vec![Event::PointerMoved(pos)]);
            self.frame(vec![press(true)]);
            self.frame(vec![press(false)])
        }

        /// On-screen wizard bounds.
        fn dialog(&self) -> Rect {
            Rect::from_center_size(Rect::from_min_size(Pos2::ZERO, SCREEN).center(), SIZE)
        }

        /// Center of the requested rail entry.
        fn rail_step(&self, n: usize) -> Pos2 {
            let d = self.dialog();
            pos2(d.left() + RAIL / 2.0, d.top() + 26.0 + 36.0 + 30.0 + 56.0 * n as f32 + 26.0)
        }

        /// Footer button centers.
        fn primary(&self) -> Pos2 {
            let d = self.dialog();
            pos2(d.right() - PAGE.right as f32 - 40.0, d.bottom() - PAGE.bottom as f32 - theme::BUTTON_HEIGHT / 2.0)
        }

        fn back(&self) -> Pos2 {
            let d = self.dialog();
            pos2(
                d.left() + RAIL + PAGE.left as f32 + 30.0,
                d.bottom() - PAGE.bottom as f32 - theme::BUTTON_HEIGHT / 2.0,
            )
        }
    }

    fn open(step: Step) -> Command {
        Command::Open(Dialog::Setup(step))
    }

    /// Test sequential and direct navigation through completion.
    #[test]
    fn steps_in_order_and_by_rail() {
        let mut w = Setup::new(Step::Check);
        assert_eq!(w.press(Key::Enter), [open(Step::Pair)], "Enter without focus advances");
        assert_eq!(w.click(w.primary()), [open(Step::Pair)]);
        assert_eq!(w.click(w.rail_step(3)), [open(Step::Done)]);
        assert!(w.click(w.rail_step(0)).is_empty(), "Clicking the current step does nothing");
        w.step = Step::Keyboard;
        w.frame(vec![]);
        assert_eq!(w.click(w.back()), [open(Step::Pair)]);
        assert_eq!(w.click(w.primary()), [open(Step::Done)]);
        w.step = Step::Done;
        w.frame(vec![]);
        assert_eq!(w.click(w.primary()), [Command::Close], "Get started");
        assert_eq!(w.press(Key::Escape), [Command::Close]);
    }

    /// Enter starts pairing. Skip advances without pairing. Only a full six-digit passkey can be submitted.
    #[test]
    fn pairing_and_code_from_mac() {
        let mut w = Setup::new(Step::Pair);
        assert_eq!(w.press(Key::Enter), [Command::Pair]);
        assert_eq!(w.click(w.primary()), [open(Step::Keyboard)], "Skip");
        if cfg!(windows) {
            return; // Windows handles its own code confirmation.
        }
        w.running = true;
        w.link = LinkState::Pairing(Pairing::Passkey);
        w.frame(vec![]);
        w.frame(vec![]);
        assert!(w.ctx.text_edit_focused(), "Passkey field gets focus immediately");
        w.frame(vec![Event::Text("12a345".into())]);
        assert!(w.press(Key::Enter).is_empty(), "Five digits are insufficient");
        w.frame(vec![]);
        w.frame(vec![Event::Text("6".into())]);
        assert_eq!(w.press(Key::Enter), [Command::Passkey(123456)]);
        w.frame(vec![]);
        w.frame(vec![Event::Text("0042".into())]);
        assert!(w.press(Key::Enter).is_empty(), "Passkey field clears after submit");
        // Enter must not restart pending pairing.
        w.link = LinkState::Pairing(Pairing::Waiting);
        w.frame(vec![]);
        assert!(w.press(Key::Enter).is_empty());
    }

    /// Enter advances when already paired.
    #[test]
    fn paired_mac_passes_step() {
        let mut w = Setup::new(Step::Pair);
        (w.paired, w.link) = (true, LinkState::Connected { since: Instant::now() });
        w.result = Some(Ok(()));
        w.frame(vec![]);
        assert_eq!(w.press(Key::Enter), [open(Step::Keyboard)]);
        let state_passed = |w: &Setup, step| {
            let video = VideoState::Starting;
            let state = State {
                step: w.step,
                first_run: false,
                video: &video,
                card: None,
                thumbnail: None,
                audio: AudioState::Off,
                link: &w.link,
                paired: w.paired,
                mac: "Mac",
                node: "laptop",
                pair: Pair {
                    can: true,
                    disabled: false,
                    no_new_privs: false,
                    running: w.running,
                    since: None,
                    with_code: false,
                    result: None,
                },
                options: &w.options,
                beside_shift: None,
                control: false,
                tried: false,
                release_name: "Right Ctrl",
                folder: "",
                copied: false,
            };
            state.passed(step)
        };
        assert!(state_passed(&w, Step::Pair));
        w.link = LinkState::Unpaired(crate::link::Unpaired::ByMac);
        assert!(!state_passed(&w, Step::Pair), "Removing the pairing resets the step");
        w.step = Step::Done;
        assert!(state_passed(&w, Step::Keyboard) && !state_passed(&w, Step::Pair));
    }

    /// Exercise keyboard choices and final toggles.
    #[test]
    fn keyboard_and_done_rows() {
        let mut w = Setup::new(Step::Keyboard);
        // Locate the keyboard type selector next to the diagram.
        let d = w.dialog();
        let left = d.left() + RAIL + PAGE.left as f32;
        let segments_y = d.top() + PAGE.top as f32 + 70.0 + 18.0 + 60.0 + 64.0;
        let picture = 88.0 + 4.0 * 45.0 + 20.0;
        let jis = pos2(left + picture + 22.0 + 140.0, segments_y);
        let clicked = w.click(jis);
        assert_eq!(clicked, [Command::Set { key: "keyboard_type", choice: 2 }], "JIS selected manually");
        w.step = Step::Done;
        w.frame(vec![]);
        // Tab moves focus and Space toggles the active row.
        let mut seen = Vec::new();
        for _ in 0..24 {
            w.press(Key::Tab);
            let commands = w.press(Key::Space);
            seen.extend(commands.into_iter().filter(|c| !matches!(c, Command::Open(_) | Command::Close)));
        }
        for wanted in [
            Command::StayAwake(true),
            Command::Set { key: "lock_with_laptop", choice: 0 },
            Command::Set { key: "fullscreen", choice: 1 },
        ] {
            assert!(seen.contains(&wanted), "{wanted:?} in {seen:?}");
        }
    }

    /// Verify font coverage for all wizard symbols.
    #[test]
    fn texts_in_font() {
        let ctx = egui::Context::default();
        theme::install(&ctx);
        let _ = ctx.run_ui(RawInput::default(), |_| {});
        ctx.fonts_mut(|fonts| {
            for step in Step::ALL {
                let (title, hint) = step.label();
                let (heading, about) = step.heading();
                for text in [title, hint.as_str(), heading, about] {
                    assert!(fonts.has_glyphs(&theme::body(14.0), text), "{text}");
                }
            }
            let signs = format!("Skip → ← {}{}Q · 1920 × 1080 {}", icons::CHEVRON_UP, icons::COMMAND, icons::INFO);
            assert!(fonts.has_glyphs(&theme::bold(13.5), &signs) && fonts.has_glyphs(&theme::body(12.5), &signs));
            assert!(fonts.has_glyphs(&theme::mono(22.0), "000000 123 456"));
        });
    }
}
