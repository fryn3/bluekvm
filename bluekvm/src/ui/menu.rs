//! Toolbar popup for clipboard typing, screenshots, mini window, audio, wake behavior and Mac shortcuts.
//!
//! F10 focuses the first item. Use arrows to navigate, Enter to activate and Esc to dismiss. Switch key + K
//! jumps to Mac shortcuts.

use crate::i18n::{message, tr};
use egui::{
    Align2, Color32, Context, CornerRadius, FocusDirection, Frame, Id, Key, Margin, PopupCloseBehavior, Rect,
    RectAlign, Response, Sense, Shadow, Stroke, Ui, Vec2, pos2, vec2,
};

use super::setup::Step;
use super::widgets::{self, Switch};
use super::{Command, Dialog, icons, theme};
use crate::hid::MacKey;

/// Menu width, row height and submenu indentation.
const WIDTH: f32 = 306.0;
const ITEM_HEIGHT: f32 = 36.0;
const INDENT: f32 = 28.0;
/// Dim shortcut labels slightly.
const SUB_TEXT: Color32 = Color32::from_rgb(0xd3, 0xd4, 0xda);
/// Shortcut delivery failed.
pub const OFFLINE: &str = "Cannot send shortcut while disconnected";
/// No video to capture.
pub const NO_PICTURE: &str = "No Mac video to capture";

/// State supplied by the window.
#[derive(Clone, Copy, Debug, Default)]
pub struct State {
    /// Keep awake has a key or pointer action.
    pub awake: bool,
    /// Mac audio is playing locally.
    pub sound: bool,
    /// Only send shortcuts to a connected Mac.
    pub online: bool,
    /// Screenshots require live video.
    pub picture: bool,
    /// Display the current switch key.
    pub key: &'static str,
}

/// Popup identity.
pub fn id() -> Id {
    Id::unique("header-menu")
}

/// Remember the expanded section between visits.
fn expanded_id() -> Id {
    id().with("mac-keys")
}

/// Focus the first row on keyboard activation.
fn keyboard_id() -> Id {
    id().with("keyboard")
}

/// Focus the first Mac shortcut on direct activation.
fn mac_keys_id() -> Id {
    id().with("mac-keys-focus")
}

/// Open with F10 and select the first row.
pub fn open(ctx: &Context) {
    egui::Popup::open_id(ctx, id());
    ctx.data_mut(|d| d.insert_temp(keyboard_id(), true));
}

/// Expand Mac shortcuts. Focus the parent if the Mac is offline.
pub fn open_mac_keys(ctx: &Context) {
    egui::Popup::open_id(ctx, id());
    ctx.data_mut(|d| {
        d.insert_temp(expanded_id(), true);
        d.insert_temp(mac_keys_id(), true);
    });
}

/// Return commands from the open popup.
pub fn show(button: &Response, state: &State) -> Vec<Command> {
    let mut commands = Vec::new();
    let frame = Frame::new()
        .fill(theme::POPOVER)
        .stroke(Stroke::new(1.0, theme::EDGE))
        .corner_radius(theme::RADIUS_POPOVER)
        .shadow(Shadow { offset: [0, 18], blur: 48, spread: 0, color: Color32::from_black_alpha(128) })
        .inner_margin(Margin::same(6));
    egui::Popup::menu(button)
        .id(id())
        .frame(frame)
        .align(RectAlign::BOTTOM_END)
        .gap(6.0)
        .width(WIDTH)
        // Let individual rows decide whether to dismiss the menu.
        .close_behavior(PopupCloseBehavior::CloseOnClickOutside)
        .show(|ui| {
            ui.set_min_width(WIDTH);
            ui.spacing_mut().item_spacing.y = 0.0;
            rows(ui, state, &mut commands);
            // Reserve Left for Mac shortcuts so egui cannot move focus to the menu button.
            if ui.input(|i| i.key_pressed(Key::ArrowLeft)) {
                ui.memory_mut(|m| m.move_focus(FocusDirection::None));
            }
        });
    commands
}

/// Build rows in display order.
fn rows(ui: &mut Ui, state: &State, commands: &mut Vec<Command>) {
    let keyboard = ui.ctx().data_mut(|d| d.remove_temp::<bool>(keyboard_id())).unwrap_or(false);
    // Start with actions and focus the first one on keyboard activation.
    let type_text = item(ui, tr("Type clipboard text…"), "");
    if type_text.clicked() {
        commands.push(Command::Open(Dialog::TypeText));
        ui.close();
    }
    if keyboard {
        type_text.request_focus();
    }
    let snapshot = snapshot_item(ui, state.picture);
    if snapshot.clicked() {
        commands.push(Command::Snapshot);
        ui.close();
    }
    let mini = item(ui, tr("Mini window"), "");
    if mini.clicked() {
        commands.push(Command::Mini(true));
        ui.close();
    }
    separator(ui);
    let awake = switch_item(ui, tr("Keep Mac awake"), state.awake);
    if awake.clicked() {
        commands.push(Command::StayAwake(!state.awake));
    }
    if switch_item(ui, tr("Mac audio"), state.sound).clicked() {
        commands.push(Command::Sound(!state.sound));
    }
    separator(ui);
    mac_keys(ui, state.online, commands);
    separator(ui);
    let hold = message("hold {0}", &[&state.key]);
    let items = [
        (tr("Pair again…"), "", Command::Open(Dialog::Setup(Step::Pair))),
        (tr("Settings…"), "", Command::Open(Dialog::Settings)),
        (tr("Keyboard shortcuts"), hold.as_str(), Command::Open(Dialog::Shortcuts)),
        (tr("About bluekvm"), "", Command::Open(Dialog::About)),
    ];
    for (label, shortcut, command) in items {
        if item(ui, label, shortcut).clicked() {
            commands.push(command);
            ui.close();
        }
    }
}

/// Keep disconnected shortcuts visible but exclude them from input.
fn mac_keys(ui: &mut Ui, online: bool, commands: &mut Vec<Command>) {
    let mut expanded = ui.data(|d| d.get_temp::<bool>(expanded_id())).unwrap_or(false);
    let focus = ui.ctx().data_mut(|d| d.remove_temp::<bool>(mac_keys_id())).unwrap_or(false);
    let (left, right) = ui.input(|i| (i.key_pressed(Key::ArrowLeft), i.key_pressed(Key::ArrowRight)));
    let header = item(ui, tr("Mac shortcuts"), "");
    if focus && !online {
        header.request_focus();
    }
    let rect = header.rect;
    let chevron = if expanded { icons::CHEVRON_DOWN } else { icons::CHEVRON_RIGHT };
    widgets::paint_icon(ui, pos2(rect.right() - theme::PAD - 8.0, rect.center().y), chevron, 16.0, theme::TEXT_FAINT);
    if !online {
        paint_shortcut(ui, rect.right() - theme::PAD - 24.0, rect, tr("Mac disconnected"));
    }
    if header.clicked() || (header.has_focus() && (right && !expanded || left && expanded)) {
        expanded = !expanded;
        ui.data_mut(|d| d.insert_temp(expanded_id(), expanded));
    }
    if !expanded {
        return;
    }
    for (n, key) in MacKey::ALL.into_iter().enumerate() {
        let response = row(ui, online);
        if focus && online && n == 0 {
            response.request_focus();
        }
        let rect = response.rect;
        let color = if online { SUB_TEXT } else { theme::TEXT_FAINT };
        paint_label(ui, rect, INDENT, label(key), color);
        paint_shortcut(ui, rect.right() - theme::PAD, rect, &sign(key));
        if response.clicked() {
            commands.push(Command::MacKey(key));
            ui.close();
        }
        // Collapse and restore focus to the parent.
        if left && response.has_focus() {
            ui.data_mut(|d| d.insert_temp(expanded_id(), false));
            header.request_focus();
        }
        if !online {
            response.on_hover_text(tr("Connect the Mac to send shortcuts"));
        }
    }
}

/// Skip the screenshot action when there is no video.
fn snapshot_item(ui: &mut Ui, picture: bool) -> Response {
    let response = row(ui, picture);
    let rect = response.rect;
    let color = if picture { theme::TEXT } else { theme::TEXT_FAINT };
    paint_label(ui, rect, theme::PAD, tr("Take screenshot"), color);
    if !picture {
        paint_shortcut(ui, rect.right() - theme::PAD, rect, tr("no video"));
    }
    response
}

/// Report file and clipboard outcomes separately. Log failure details.
pub fn snapshot_toast(file: Option<&std::path::Path>, copied: bool) -> String {
    match (file.map(super::header::short_path), copied) {
        (Some(path), true) => message("Screenshot copied and saved to {0}", &[&path]),
        (Some(path), false) => message("Saved to {0}. Clipboard copy failed. See log.", &[&path]),
        (None, true) => tr("Screenshot copied. Could not save the file. See log.").into(),
        (None, false) => tr("Screenshot failed. See log.").into(),
    }
}

/// Shortcut title.
fn label(key: MacKey) -> &'static str {
    match key {
        MacKey::MissionControl => "Mission Control",
        MacKey::Spotlight => "Spotlight",
        MacKey::InputSource => tr("Switch input source"),
        MacKey::ForceQuit => tr("Force Quit…"),
        MacKey::Lock => tr("Lock Mac"),
    }
}

/// Render macOS modifiers and arrows with Lucide to cover missing glyphs.
pub fn sign(key: MacKey) -> String {
    let (control, option, command) = (icons::CHEVRON_UP, icons::OPTION, icons::COMMAND);
    match key {
        MacKey::MissionControl => format!("{control}{}", icons::ARROW_UP),
        MacKey::Spotlight => format!("{command} Space"),
        MacKey::InputSource => format!("{control} Space"),
        MacKey::ForceQuit => format!("{option}{command} Esc"),
        MacKey::Lock => format!("{control}{command} Q"),
    }
}

/// Confirm the shortcut sent.
pub fn sent(key: MacKey) -> String {
    let what = match key {
        MacKey::MissionControl => "Mission Control",
        MacKey::Spotlight => "Spotlight",
        MacKey::InputSource => tr("switch input source"),
        MacKey::ForceQuit => tr("force quit"),
        MacKey::Lock => tr("lock screen"),
    };
    format!("Mac shortcut for {what} — {}", sign(key))
}

/// Confirm the new wake behavior.
pub fn awake_toast(awake: bool) -> &'static str {
    if awake { tr("Mac will stay awake while bluekvm is open") } else { tr("Mac can sleep normally") }
}

/// Hover moves focus to the row so subsequent arrow navigation starts there.
fn row(ui: &mut Ui, enabled: bool) -> Response {
    let sense = if enabled { Sense::click() } else { Sense::hover() };
    let (rect, response) = ui.allocate_exact_size(vec2(ui.available_width(), ITEM_HEIGHT), sense);
    if enabled && response.hovered() && ui.input(|i| i.pointer.delta() != Vec2::ZERO) {
        response.request_focus();
    }
    if enabled && (response.hovered() || response.has_focus()) {
        ui.painter().rect_filled(rect, CornerRadius::same(theme::RADIUS_BUTTON), theme::HOVER);
    }
    response
}

/// Label on the left and optional shortcut on the right.
fn item(ui: &mut Ui, label: &str, shortcut: &str) -> Response {
    let response = row(ui, true);
    paint_label(ui, response.rect, theme::PAD, label, theme::TEXT);
    if !shortcut.is_empty() {
        paint_shortcut(ui, response.rect.right() - theme::PAD, response.rect, shortcut);
    }
    response
}

/// Click anywhere on the row to toggle it.
fn switch_item(ui: &mut Ui, label: &str, on: bool) -> Response {
    let response = item(ui, label, "");
    let size = Switch::SIZE;
    let rect = response.rect;
    let at = pos2(rect.right() - theme::PAD - size.x, rect.center().y - size.y / 2.0);
    let t = ui.ctx().animate_bool_responsive(response.id, on);
    Switch::paint(ui, Rect::from_min_size(at, size), t, response.hovered() || response.has_focus());
    response
}

fn paint_label(ui: &Ui, rect: Rect, indent: f32, text: &str, color: Color32) {
    let at = pos2(rect.left() + indent, rect.center().y);
    ui.painter().text(at, Align2::LEFT_CENTER, text, theme::body(13.5), color);
}

/// Align muted shortcut text to the right.
fn paint_shortcut(ui: &Ui, right: f32, rect: Rect, text: &str) {
    let at = pos2(right, rect.center().y);
    ui.painter().text(at, Align2::RIGHT_CENTER, text, theme::body(12.0), theme::TEXT_FAINT);
}

fn separator(ui: &mut Ui) {
    let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), 13.0), Sense::hover());
    ui.painter().hline(rect.left() + 10.0..=rect.right() - 10.0, rect.center().y, Stroke::new(1.0, theme::EDGE));
}

#[cfg(test)]
mod tests {
    use super::*;
    use egui::{Event, Modifiers, PointerButton, Pos2, RawInput};

    /// Reference button position at 1280 × 720.
    const BUTTON: Rect = Rect { min: pos2(1100.0, 6.0), max: pos2(1134.0, 40.0) };
    /// Row heights, including 13-point separators.
    const ROWS: [f32; 14] = [36.0, 36.0, 36.0, 13.0, 36.0, 36.0, 13.0, 36.0, 13.0, 36.0, 36.0, 36.0, 36.0, 0.0];
    /// Indexes of the rows exercised by tests.
    const TYPE_TEXT: usize = 0;
    const SNAPSHOT: usize = 1;
    const MINI: usize = 2;
    const AWAKE: usize = 4;
    const MAC_KEYS: usize = 7;
    const PAIR: usize = 9;
    const ABOUT: usize = 12;

    struct Menu {
        ctx: Context,
        time: f64,
    }

    impl Menu {
        fn new() -> Menu {
            let ctx = Context::default();
            theme::install(&ctx);
            Menu { ctx, time: 0.0 }
        }

        /// Render a popup frame and return its commands.
        fn frame(&mut self, events: Vec<Event>, state: &State) -> Vec<Command> {
            self.time += 0.1;
            let input = RawInput {
                screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(1280.0, 720.0))),
                time: Some(self.time),
                events,
                ..Default::default()
            };
            let mut commands = Vec::new();
            let _ = self.ctx.run_ui(input, |ui| {
                let button = ui.put(BUTTON, widgets::IconButton::new(icons::MENU));
                commands = show(&button, state);
            });
            commands
        }

        /// Send movement, press and release separately because egui hit tests use the previous frame.
        fn click(&mut self, pos: Pos2, state: &State) -> Vec<Command> {
            let press = |pressed| Event::PointerButton {
                pos,
                button: PointerButton::Primary,
                pressed,
                modifiers: Modifiers::NONE,
            };
            self.frame(vec![Event::PointerMoved(pos)], state);
            self.frame(vec![press(true)], state);
            let commands = self.frame(vec![press(false)], state);
            self.frame(vec![], state); // Allow the popup to appear or close.
            commands
        }

        /// Return commands from the key-down frame.
        fn key(&mut self, key: Key, state: &State) -> Vec<Command> {
            let event =
                |pressed| Event::Key { key, physical_key: None, pressed, repeat: false, modifiers: Modifiers::NONE };
            let commands = self.frame(vec![event(true), event(false)], state);
            self.frame(vec![], state); // Focus changes on the next frame.
            commands
        }

        fn open(&self) -> bool {
            egui::Popup::is_id_open(&self.ctx, id())
        }

        /// Row midpoint accounting for expanded shortcut rows.
        fn row(&self, n: usize, sub: usize) -> Pos2 {
            let menu = self.ctx.memory(|m| m.area_rect(id())).expect("Menu is open");
            let mut heights = ROWS.to_vec();
            heights.splice(MAC_KEYS + 1..MAC_KEYS + 1, std::iter::repeat_n(ITEM_HEIGHT, sub));
            let top = menu.top() + 7.0 + heights[..n].iter().sum::<f32>();
            pos2(menu.center().x, top + heights[n] / 2.0)
        }
    }

    fn online() -> State {
        State { awake: false, sound: true, online: true, picture: true, key: "Right Ctrl" }
    }

    #[test]
    fn rows_send_commands() {
        let mut menu = Menu::new();
        let state = online();
        menu.click(BUTTON.center(), &state);
        assert!(menu.open(), "Clicking ☰ opens the menu");
        assert_eq!(menu.click(menu.row(AWAKE, 0), &state), [Command::StayAwake(true)]);
        assert_eq!(menu.click(menu.row(AWAKE + 1, 0), &state), [Command::Sound(false)]);
        assert!(menu.open(), "Toggles leave the menu open");
        assert_eq!(menu.click(menu.row(PAIR + 1, 0), &state), [Command::Open(Dialog::Settings)]);
        assert!(!menu.open(), "Selecting an item closes the menu");
        menu.click(BUTTON.center(), &state);
        assert_eq!(menu.click(menu.row(ABOUT, 0), &state), [Command::Open(Dialog::About)]);
        menu.click(BUTTON.center(), &state);
        assert_eq!(menu.click(menu.row(SNAPSHOT, 0), &state), [Command::Snapshot]);
        assert!(!menu.open(), "Taking a screenshot closes the menu");
        menu.click(BUTTON.center(), &state);
        assert_eq!(menu.click(menu.row(MINI, 0), &state), [Command::Mini(true)]);
        assert!(!menu.open(), "Mini window closes the menu");
        menu.click(BUTTON.center(), &state);
        assert_eq!(menu.click(menu.row(TYPE_TEXT, 0), &state), [Command::Open(Dialog::TypeText)]);
        assert!(!menu.open(), "Typing closes the menu");
        menu.click(BUTTON.center(), &state);
        assert!(menu.click(pos2(300.0, 400.0), &state).is_empty());
        assert!(!menu.open(), "Clicking outside closes the menu");
    }

    #[test]
    fn mac_keys_only_online() {
        let mut menu = Menu::new();
        let state = online();
        menu.click(BUTTON.center(), &state);
        assert!(menu.click(menu.row(MAC_KEYS, 0), &state).is_empty(), "Mac shortcuts expand");
        assert!(menu.open());
        assert_eq!(menu.click(menu.row(MAC_KEYS + 2, 5), &state), [Command::MacKey(MacKey::Spotlight)]);
        assert!(!menu.open(), "Sending a shortcut closes the menu");
        // Keep offline shortcuts visible and disabled.
        let offline = State { online: false, ..state };
        menu.click(BUTTON.center(), &offline);
        assert!(menu.click(menu.row(MAC_KEYS + 2, 5), &offline).is_empty(), "Mac shortcuts remain expanded");
        assert!(menu.open());
        // Collapse again.
        assert!(menu.click(menu.row(MAC_KEYS, 5), &offline).is_empty());
        assert_eq!(menu.click(menu.row(PAIR, 0), &offline), [Command::Open(Dialog::Setup(Step::Pair))]);
    }

    #[test]
    fn snapshot_only_with_picture() {
        let mut menu = Menu::new();
        let dark = State { picture: false, ..online() };
        menu.click(BUTTON.center(), &dark);
        assert!(menu.click(menu.row(SNAPSHOT, 0), &dark).is_empty(), "Screenshot is disabled without video");
        assert!(menu.open(), "Menu stays open");
        // Without video, Down skips screenshots and selects the mini window.
        menu.key(Key::Escape, &dark);
        open(&menu.ctx);
        menu.frame(vec![], &dark);
        menu.key(Key::ArrowDown, &dark);
        assert_eq!(menu.key(Key::Enter, &dark), [Command::Mini(true)]);
        assert!(!menu.open());
        open(&menu.ctx);
        menu.frame(vec![], &online());
        menu.key(Key::ArrowDown, &online());
        assert_eq!(menu.key(Key::Enter, &online()), [Command::Snapshot]);
        assert!(!menu.open());
    }

    #[test]
    fn keyboard() {
        let mut menu = Menu::new();
        let state = online();
        open(&menu.ctx);
        menu.frame(vec![], &state);
        menu.frame(vec![], &state);
        assert!(menu.open(), "F10 opens the menu");
        // Start on clipboard typing. Down twice selects mini window.
        assert_eq!(menu.key(Key::Enter, &state), [Command::Open(Dialog::TypeText)]);
        assert!(!menu.open(), "Typing closes the menu");
        open(&menu.ctx);
        menu.frame(vec![], &state);
        menu.key(Key::ArrowDown, &state);
        menu.key(Key::ArrowDown, &state);
        assert_eq!(menu.key(Key::Enter, &state), [Command::Mini(true)]);
        assert!(!menu.open(), "Mini window closes the menu");
        open(&menu.ctx);
        menu.frame(vec![], &state);
        menu.key(Key::ArrowDown, &state);
        menu.key(Key::ArrowDown, &state);
        menu.key(Key::ArrowDown, &state);
        assert_eq!(menu.key(Key::Enter, &state), [Command::StayAwake(true)], "Arrow keys skip separators");
        menu.key(Key::ArrowDown, &state);
        menu.key(Key::ArrowDown, &state);
        assert!(menu.key(Key::ArrowRight, &state).is_empty(), "Right arrow expands Mac shortcuts");
        menu.key(Key::ArrowDown, &state);
        menu.key(Key::ArrowDown, &state);
        assert!(menu.key(Key::ArrowLeft, &state).is_empty(), "Left arrow collapses Mac shortcuts");
        assert!(menu.open(), "Left arrow keeps the menu open");
        assert!(menu.key(Key::Enter, &state).is_empty(), "Enter expands focused Mac shortcuts");
        menu.key(Key::ArrowDown, &state);
        menu.key(Key::ArrowDown, &state);
        assert_eq!(menu.key(Key::Enter, &state), [Command::MacKey(MacKey::Spotlight)]);
        assert!(!menu.open());
        // Up wraps to the final item.
        open(&menu.ctx);
        menu.frame(vec![], &state);
        menu.key(Key::ArrowUp, &state);
        assert_eq!(menu.key(Key::Enter, &state), [Command::Open(Dialog::About)]);
        open(&menu.ctx);
        menu.frame(vec![], &state);
        menu.key(Key::Escape, &state);
        assert!(!menu.open(), "Esc closes the menu");
    }

    #[test]
    fn signs_in_font() {
        let ctx = Context::default();
        theme::install(&ctx);
        let _ = ctx.run_ui(RawInput::default(), |_| {});
        ctx.fonts_mut(|fonts| {
            for key in MacKey::ALL {
                assert!(fonts.has_glyphs(&theme::body(12.0), &sign(key)), "{key:?}: {}", sign(key));
                assert!(fonts.has_glyphs(&theme::body(13.5), &sent(key)));
            }
            let file = std::path::Path::new("/home/mac/Pictures/bluekvm/Mac 2026-11-04 04-05-06 (2).jpg");
            assert!(fonts.has_glyphs(&theme::body(13.5), &snapshot_toast(Some(file), true)));
            assert!(fonts.has_glyphs(&theme::body(13.5), NO_PICTURE));
        });
    }
}
