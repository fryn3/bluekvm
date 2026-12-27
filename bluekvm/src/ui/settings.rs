//! Settings dialog with a section rail and responsive rows.
//!
//! Up and Down move between sections or rows. Right enters the page. Tab cycles through the rail, page and
//! close button. Left and Right change values.

use crate::i18n::{message, tr};
use std::sync::Arc;
use std::time::Duration;

use egui::{
    Align, Align2, Color32, CornerRadius, FocusDirection, FontId, Frame, Galley, Id, Key, Label, Layout, Margin, Pos2,
    Rect, Response, RichText, Sense, Shape, Stroke, StrokeKind, Ui, UiBuilder, Vec2, pos2, vec2,
};

use super::setup::Step;
use super::widgets::{IconButton, Segment, Segments, Switch};
use super::{Command, Dialog, dialog, icons, menu, status, theme, widgets};
use crate::audio::AudioState;
use crate::hid::MacKey;
use crate::link::LinkState;
use crate::settings::{
    self, MAC_LAYOUTS, Options, QUALITIES, RELEASE_KEYS, STAY_AWAKE_KEYS, STAY_AWAKE_SECONDS, WHEEL_SCALES,
};

/// Preferred dialog size and navigation geometry.
const SIZE: Vec2 = vec2(980.0, 640.0);
const SIDEBAR: f32 = 240.0;
const NAV_HEIGHT: f32 = 40.0;
/// Page padding and row spacing.
const PAGE: Margin = Margin { left: 32, right: 32, top: 26, bottom: 28 };
const NARROW: i8 = 20;
const ROW_PAD: f32 = 14.0;
/// Stack the value below labels narrower than this threshold.
const MIN_TEXT: f32 = 220.0;
/// Indent dependent options.
const INDENT: i8 = 18;
const SUPER: &str = if cfg!(windows) { "Win" } else { "Super" };

/// Sections in display order.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum Section {
    #[default]
    Mac,
    Keyboard,
    Mouse,
    Video,
    Sound,
    Sleep,
    Developer,
}

impl Section {
    pub const ALL: [Section; 7] = [
        Section::Mac,
        Section::Keyboard,
        Section::Mouse,
        Section::Video,
        Section::Sound,
        Section::Sleep,
        Section::Developer,
    ];

    pub fn title(self) -> &'static str {
        match self {
            Section::Mac => tr("Mac connection"),
            Section::Keyboard => tr("Keyboard"),
            Section::Mouse => tr("Mouse and scrolling"),
            Section::Video => tr("Video"),
            Section::Sound => tr("Audio"),
            Section::Sleep => tr("Sleep and lock"),
            Section::Developer => tr("Developer"),
        }
    }

    fn icon(self) -> &'static str {
        match self {
            Section::Mac => icons::BLUETOOTH,
            Section::Keyboard => icons::KEYBOARD,
            Section::Mouse => icons::MOUSE,
            Section::Video => icons::MONITOR,
            Section::Sound => icons::VOLUME_2,
            Section::Sleep => icons::MOON,
            Section::Developer => icons::TERMINAL,
        }
    }

    fn index(self) -> usize {
        Section::ALL.iter().position(|s| *s == self).unwrap_or(0)
    }
}

/// Additional state supplied by the app.
pub struct State<'a> {
    /// Fall back to Mac when the device name is unknown.
    pub mac: &'a str,
    pub link: &'a LinkState,
    /// Laptop name shown on the Mac.
    pub node: &'a str,
    pub audio: AudioState,
    /// Performance samples, or a placeholder during startup.
    pub metrics: &'a [String],
    /// Short diagnostic directory path.
    pub folder: &'a str,
    /// Show temporary clipboard confirmation.
    pub copied: bool,
}

/// Return settings commands and the dismissal flag.
pub fn show(ctx: &egui::Context, o: &Options, state: &State) -> dialog::Shown<Vec<Command>> {
    dialog::bare(ctx, "settings", SIZE, |ui| {
        let whole = ui.max_rect();
        let memory_id = Id::unique("settings-memory");
        let mut memory: Memory = ui.data(|d| d.get_temp(memory_id)).unwrap_or_default();
        let last: Stops = ui.data(|d| d.get_temp(memory_id.with("stops"))).unwrap_or_default();
        let keys = Keys::read(ui);
        if keys.any() {
            memory.keyboard = true;
        }
        if ui.input(|i| i.pointer.any_pressed()) {
            memory.keyboard = false;
        }
        // A navigation key must not change the newly focused value.
        let keys = if navigate(ui.ctx(), &mut memory, &last, &keys) { Keys::default() } else { keys };

        let sidebar_width = SIDEBAR.min(whole.width() * 0.3).max(200.0);
        let side = Rect::from_min_max(whole.min, pos2(whole.left() + sidebar_width, whole.bottom()));
        let page_rect = Rect::from_min_max(pos2(side.right(), whole.top()), whole.max);
        let mut stops = Stops { nav: sidebar(ui, side, &mut memory), ..Default::default() };

        let mut page = Page { keys, keyboard: memory.keyboard, stops: Vec::new(), rows: 0, commands: Vec::new() };
        let builder =
            UiBuilder::new().id_salt("settings-page").max_rect(page_rect).layout(Layout::top_down(Align::Min));
        let mut page_ui = ui.new_child(builder);
        egui::ScrollArea::vertical()
            .id_salt(("settings-scroll", memory.section))
            .auto_shrink([false, false])
            .max_height(page_rect.height())
            .show(&mut page_ui, |ui| {
                let side = if page_rect.width() < 520.0 { NARROW } else { PAGE.left };
                Frame::new().inner_margin(Margin { left: side, right: side, ..PAGE }).show(ui, |ui| {
                    ui.set_width(ui.available_width());
                    let title = RichText::new(memory.section.title()).font(theme::bold(20.0)).color(theme::TEXT);
                    ui.add(Label::new(title).selectable(false));
                    ui.add_space(8.0);
                    match memory.section {
                        Section::Mac => {
                            super::language::picker(ui, &mut page.commands);
                            ui.add_space(8.0);
                            mac(ui, &mut page, state);
                        }
                        Section::Keyboard => keyboard(ui, &mut page, o),
                        Section::Mouse => mouse(ui, &mut page, o),
                        Section::Video => video(ui, &mut page, o),
                        Section::Sound => sound(ui, &mut page, o, state),
                        Section::Sleep => sleep(ui, &mut page, o),
                        Section::Developer => developer(ui, &mut page, o, state),
                    }
                });
            });

        // Close button above the content pane.
        let at = pos2(page_rect.right() - 14.0 - theme::BUTTON_HEIGHT, page_rect.top() + 14.0);
        let mut close_ui = ui.new_child(
            UiBuilder::new()
                .id_salt("settings-close")
                .max_rect(Rect::from_min_size(at, Vec2::splat(theme::BUTTON_HEIGHT))),
        );
        let close = close_ui.add(IconButton::new(icons::X)).on_hover_text(tr("Close — Esc"));
        focus_ring(ui, &close, memory.keyboard, CornerRadius::same(theme::RADIUS_BUTTON));
        stops.close = Some(close.id);
        stops.page = page.stops;
        if state.copied {
            ui.ctx().request_repaint_after(Duration::from_millis(250)); // Expire clipboard confirmation.
        }
        ui.data_mut(|d| {
            d.insert_temp(memory_id, memory);
            d.insert_temp(memory_id.with("stops"), stops);
        });
        (page.commands, close.clicked())
    })
}

// Keyboard navigation.

/// Remember the current section and input modality between frames.
#[derive(Clone, Copy, Default)]
struct Memory {
    section: Section,
    /// Show a focus ring after keyboard input.
    keyboard: bool,
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Kind {
    /// Use arrows to choose a value.
    Value,
    /// Use arrows to move between buttons in one row.
    Button,
}

/// One focus target with its row index.
#[derive(Clone, Copy, Debug)]
struct Stop {
    id: Id,
    row: usize,
    kind: Kind,
}

/// Focus targets for the rail, page and close button.
#[derive(Clone, Debug, Default)]
struct Stops {
    nav: Vec<Id>,
    page: Vec<Stop>,
    close: Option<Id>,
}

/// Navigation keys pressed in this frame.
#[derive(Clone, Copy, Default)]
struct Keys {
    up: bool,
    down: bool,
    left: bool,
    right: bool,
    tab: bool,
    back_tab: bool,
    activate: bool,
}

impl Keys {
    /// Read modifiers from each event, as egui does.
    fn read(ui: &Ui) -> Keys {
        let mut keys = Keys::default();
        ui.input(|i| {
            for event in &i.events {
                let egui::Event::Key { key, pressed: true, modifiers, .. } = event else { continue };
                let plain = !modifiers.any();
                match key {
                    Key::ArrowUp if plain => keys.up = true,
                    Key::ArrowDown if plain => keys.down = true,
                    Key::ArrowLeft if plain => keys.left = true,
                    Key::ArrowRight if plain => keys.right = true,
                    Key::Tab if plain => keys.tab = true,
                    Key::Tab if modifiers.shift_only() => keys.back_tab = true,
                    Key::Enter | Key::Space => keys.activate = true,
                    _ => {}
                }
            }
        });
        keys
    }

    fn moves(&self) -> bool {
        self.up || self.down || self.left || self.right || self.tab || self.back_tab
    }

    fn any(&self) -> bool {
        self.moves() || self.activate
    }

    /// Signed step for changing the selected value.
    fn step(&self) -> i32 {
        self.right as i32 - self.left as i32
    }
}

/// Navigate using last frame’s targets and select a section when it receives focus. Report whether focus moved.
fn navigate(ctx: &egui::Context, memory: &mut Memory, stops: &Stops, keys: &Keys) -> bool {
    if !keys.moves() {
        return false;
    }
    let focused = ctx.memory(|m| m.focused());
    let current = stops.nav.get(memory.section.index()).copied();
    let first = stops.page.first().map(|s| s.id);
    let mut target = None;
    if let Some(k) = focused.and_then(|f| stops.nav.iter().position(|id| *id == f)) {
        let to = if keys.up {
            k.checked_sub(1)
        } else if keys.down {
            Some(k + 1).filter(|n| *n < stops.nav.len())
        } else {
            None
        };
        if let Some(to) = to {
            memory.section = Section::ALL[to];
            target = stops.nav.get(to).copied();
        } else if keys.right || keys.tab {
            target = first.or(stops.close);
        } else if keys.back_tab {
            target = stops.close;
        }
    } else if let Some(j) = focused.and_then(|f| stops.page.iter().position(|s| s.id == f)) {
        let stop = stops.page[j];
        let in_row = |n: Option<usize>| n.and_then(|n| stops.page.get(n)).filter(|s| s.row == stop.row).map(|s| s.id);
        if keys.up {
            // First target in the preceding row.
            let above = stops.page[..j].iter().rev().find(|s| s.row < stop.row).map(|s| s.row);
            target = above.and_then(|row| stops.page.iter().find(|s| s.row == row)).map(|s| s.id);
        } else if keys.down {
            target = stops.page[j..].iter().find(|s| s.row > stop.row).map(|s| s.id);
        } else if stop.kind == Kind::Button && keys.left {
            target = in_row(j.checked_sub(1));
        } else if stop.kind == Kind::Button && keys.right {
            target = in_row(Some(j + 1));
        } else if keys.tab {
            target = stops.page.get(j + 1).map(|s| s.id).or(stops.close);
        } else if keys.back_tab {
            target = j.checked_sub(1).and_then(|n| stops.page.get(n)).map(|s| s.id).or(current);
        }
    } else if focused.is_some() && focused == stops.close {
        if keys.tab {
            target = current;
        } else if keys.back_tab {
            target = stops.page.last().map(|s| s.id).or(current);
        } else if keys.down {
            target = first;
        }
    } else {
        // Start on the section rail when no control has focus.
        target = current;
    }
    ctx.memory_mut(|m| {
        m.move_focus(FocusDirection::None);
        if let Some(id) = target {
            m.request_focus(id);
        }
    });
    target.is_some()
}

/// Draw a ring only for keyboard navigation.
fn focus_ring(ui: &Ui, response: &Response, keyboard: bool, radius: CornerRadius) {
    if keyboard && response.has_focus() {
        let stroke = Stroke::new(2.0, theme::SELECTED_EDGE.gamma_multiply(0.85));
        ui.painter().rect_stroke(response.rect.expand(2.0), radius, stroke, StrokeKind::Outside);
    }
}

// Section rail.

/// Show the title, sections and version if space permits. Collect focus targets.
fn sidebar(ui: &mut Ui, rect: Rect, memory: &mut Memory) -> Vec<Id> {
    let r = theme::RADIUS_DIALOG - 1;
    let painter = ui.painter();
    painter.rect_filled(rect, CornerRadius { nw: r, sw: r, ne: 0, se: 0 }, theme::SIDEBAR);
    painter.vline(rect.right(), rect.y_range(), Stroke::new(1.0, theme::CARD_EDGE));
    let title = painter.layout_no_wrap(tr("Settings").into(), theme::bold(theme::TITLE), theme::TEXT);
    let mut y = rect.top() + 22.0 + title.size().y + 16.0;
    painter.galley(pos2(rect.left() + 24.0, rect.top() + 22.0), title, theme::TEXT);
    let mut nav = Vec::new();
    for (i, section) in Section::ALL.into_iter().enumerate() {
        let item = Rect::from_min_size(pos2(rect.left() + 12.0, y), vec2(rect.width() - 24.0, NAV_HEIGHT));
        y += NAV_HEIGHT + 2.0;
        let id = Id::unique(("settings-nav", i));
        let response = ui.interact(item, id, Sense::click());
        nav.push(id);
        if response.clicked() {
            memory.section = section;
            response.request_focus();
        }
        let selected = memory.section == section;
        let fill = if selected {
            theme::SELECTED
        } else if response.hovered() {
            theme::BUTTON
        } else {
            Color32::TRANSPARENT
        };
        let radius = CornerRadius::same(9);
        ui.painter().rect_filled(item, radius, fill);
        focus_ring(ui, &response, memory.keyboard, radius);
        let (icon, text) =
            if selected { (theme::ACCENT_TEXT, Color32::WHITE) } else { (theme::TEXT_FAINT, theme::BADGE_ICON) };
        widgets::paint_icon(ui, pos2(item.left() + 21.0, item.center().y), section.icon(), 18.0, icon);
        let at = pos2(item.left() + 41.0, item.center().y);
        ui.painter().text(at, Align2::LEFT_CENTER, section.title(), theme::body(theme::BODY), text);
    }
    let os = if cfg!(windows) { "Windows" } else { "Linux" };
    let footer =
        [format!("bluekvm {} · {os}", env!("CARGO_PKG_VERSION")), tr("Changes are saved automatically").into()];
    let font = theme::body(12.0);
    let line = ui.ctx().fonts_mut(|f| f.row_height(&font)) + 2.0;
    if y + 12.0 + 2.0 * line + 18.0 <= rect.bottom() {
        for (n, text) in footer.into_iter().enumerate() {
            let at = pos2(rect.left() + 24.0, rect.bottom() - 18.0 - line * (2 - n) as f32);
            ui.painter().text(at, Align2::LEFT_TOP, text, font.clone(), theme::TEXT_FAINT);
        }
    }
    nav
}

// Settings rows.

/// Title and description laid out to fit.
struct Text {
    title: Arc<Galley>,
    note: Option<Arc<Galley>>,
}

impl Text {
    fn new(ui: &Ui, title: &str, note: &str, note_font: FontId, width: f32) -> Text {
        let painter = ui.painter();
        let title = painter.layout(title.to_owned(), theme::body(theme::BODY), theme::TEXT, width);
        let note = (!note.is_empty()).then(|| painter.layout(note.to_owned(), note_font, theme::TEXT_FAINT, width));
        Text { title, note }
    }

    fn height(&self) -> f32 {
        self.title.size().y + self.note.as_ref().map_or(0.0, |n| 4.0 + n.size().y)
    }

    fn paint(&self, ui: &Ui, at: Pos2) {
        ui.painter().galley(at, self.title.clone(), theme::TEXT);
        if let Some(note) = &self.note {
            ui.painter().galley(at + vec2(0.0, self.title.size().y + 4.0), note.clone(), theme::TEXT_FAINT);
        }
    }
}

/// Regular-weight description.
fn note_font() -> FontId {
    theme::body(theme::SMALL)
}

/// Align the value beside the text. Move it below when space is limited.
fn beside<R>(ui: &mut Ui, text: (&str, &str, FontId), size: Vec2, side: impl FnOnce(&mut Ui, Rect) -> R) -> R {
    let width = ui.available_width();
    let fits = width - size.x - 20.0 >= MIN_TEXT.min(width / 2.0);
    let text = Text::new(ui, text.0, text.1, text.2, if fits { width - size.x - 20.0 } else { width });
    if fits {
        let (rect, _) = ui.allocate_exact_size(vec2(width, text.height().max(size.y)), Sense::hover());
        text.paint(ui, pos2(rect.left(), rect.center().y - text.height() / 2.0));
        side(ui, Rect::from_min_size(pos2(rect.right() - size.x, rect.center().y - size.y / 2.0), size))
    } else {
        let (rect, _) = ui.allocate_exact_size(vec2(width, text.height()), Sense::hover());
        text.paint(ui, rect.min);
        ui.add_space(10.0);
        let (rect, _) = ui.allocate_exact_size(vec2(width, size.y), Sense::hover());
        side(ui, Rect::from_min_size(rect.min, size))
    }
}

/// Leave the entire width for text. The caller draws the value below.
fn above(ui: &mut Ui, title: &str, note: &str) {
    let width = ui.available_width();
    let text = Text::new(ui, title, note, note_font(), width);
    let (rect, _) = ui.allocate_exact_size(vec2(width, text.height()), Sense::hover());
    text.paint(ui, rect.min);
    ui.add_space(12.0);
}

/// Return a valid adjacent index or None if unchanged.
fn stepped(selected: usize, step: i32, count: usize) -> Option<usize> {
    let to = (selected as i32 + step).clamp(0, count as i32 - 1) as usize;
    (step != 0 && to != selected).then_some(to)
}

/// Page input, focus targets and pending commands.
struct Page {
    keys: Keys,
    keyboard: bool,
    stops: Vec<Stop>,
    rows: usize,
    commands: Vec<Command>,
}

impl Page {
    /// Full-width divider.
    fn separate(&mut self, ui: &mut Ui) -> usize {
        if self.rows > 0 {
            let y = ui.cursor().top();
            ui.painter().hline(ui.max_rect().x_range(), y, Stroke::new(1.0, theme::SEPARATOR));
            ui.add_space(1.0);
        }
        self.rows += 1;
        self.rows - 1
    }

    /// Focus a whole row as a single target. Activatable rows also toggle on click.
    fn row<R>(
        &mut self,
        ui: &mut Ui,
        salt: &str,
        activatable: bool,
        content: impl FnOnce(&mut Ui) -> R,
    ) -> (R, Response) {
        let row = self.separate(ui);
        let background = ui.painter().add(Shape::Noop);
        let builder = UiBuilder::new().id_salt(("settings-row", salt)).sense(Sense::click());
        let shown = ui.scope_builder(builder, |ui| {
            ui.add_space(ROW_PAD);
            let inner = content(ui);
            ui.add_space(ROW_PAD);
            inner
        });
        let response = shown.response;
        self.stops.push(Stop { id: response.id, row, kind: Kind::Value });
        let rect = response.rect.expand2(vec2(10.0, -3.0));
        let radius = CornerRadius::same(10);
        if self.keyboard && response.has_focus() {
            let stroke = Stroke::new(2.0, theme::SELECTED_EDGE.gamma_multiply(0.85));
            ui.painter().set(background, Shape::rect_stroke(rect, radius, stroke, StrokeKind::Inside));
            if response.gained_focus() {
                response.scroll_to_me(None);
            }
        } else if activatable && response.hovered() {
            ui.painter().set(background, Shape::rect_filled(rect, radius, theme::BUTTON));
        }
        if response.clicked() {
            response.request_focus();
        }
        (shown.inner, response)
    }

    /// Toggle with click, Enter or Space. Left disables, Right enables.
    fn switch(&mut self, ui: &mut Ui, salt: &str, title: &str, note: &str, on: bool) -> Option<bool> {
        let keys = self.keys;
        let (_, response) = self.row(ui, salt, true, |ui| {
            let row = ui.response();
            beside(ui, (title, note, note_font()), Switch::SIZE, |ui, rect| {
                let t = ui.ctx().animate_bool_responsive(row.id.with("switch"), on);
                Switch::paint(ui, rect, t, row.hovered());
            })
        });
        let focused = response.has_focus();
        let wanted = if response.clicked() {
            !on
        } else if focused && keys.left {
            false
        } else if focused && keys.right {
            true
        } else {
            on
        };
        (wanted != on).then_some(wanted)
    }

    /// Segmented choice to the right of the label.
    fn segments(
        &mut self,
        ui: &mut Ui,
        salt: &str,
        title: &str,
        note: &str,
        items: &[&str],
        selected: usize,
    ) -> Option<usize> {
        let keys = self.keys;
        let segments: Vec<Segment> = items.iter().map(|i| Segment::new(i)).collect();
        let size = vec2(Segments::new(&mut 0, &segments).natural_width(ui), theme::SMALL_BUTTON_HEIGHT + 6.0);
        let (clicked, response) = self.row(ui, salt, false, |ui| {
            beside(ui, (title, note, note_font()), size, |ui, rect| {
                let mut chosen = selected;
                let builder = UiBuilder::new().id_salt(("segments", salt)).max_rect(rect);
                let changed =
                    ui.new_child(builder).add(Segments::new(&mut chosen, &segments).without_focus()).changed();
                changed.then_some(chosen)
            })
        });
        self.picked(&response, clicked, selected, items.len(), keys)
    }

    /// Wrapping choice chips below the description.
    fn chips(
        &mut self,
        ui: &mut Ui,
        salt: &str,
        title: &str,
        note: &str,
        items: &[&str],
        selected: usize,
    ) -> Option<usize> {
        let keys = self.keys;
        let (clicked, response) = self.row(ui, salt, false, |ui| {
            above(ui, title, note);
            chips(ui, items, selected)
        });
        self.picked(&response, clicked, selected, items.len(), keys)
    }

    /// Stepped slider with the current value beside the title.
    fn steps(
        &mut self,
        ui: &mut Ui,
        salt: &str,
        title: &str,
        note: &str,
        labels: &[String],
        selected: usize,
    ) -> Option<usize> {
        let keys = self.keys;
        let (clicked, response) = self.row(ui, salt, false, |ui| {
            let value = labels.get(selected).cloned().unwrap_or_default();
            let galley = ui.painter().layout_no_wrap(value, theme::mono(15.0), theme::ACCENT_TEXT);
            beside(ui, (title, note, note_font()), galley.size(), |ui, rect| {
                ui.painter().galley(rect.min, galley, theme::ACCENT_TEXT);
            });
            ui.add_space(12.0);
            steps(ui, labels, selected)
        });
        self.picked(&response, clicked, selected, labels.len(), keys)
    }

    /// Grid of selectable cards. Start with the first when moving from an empty selection.
    #[allow(clippy::too_many_arguments)]
    fn cards(
        &mut self,
        ui: &mut Ui,
        salt: &str,
        title: &str,
        note: &str,
        titles: &[String],
        selected: Option<usize>,
        columns: usize,
        body: impl FnMut(&mut Ui, usize),
    ) -> Option<usize> {
        let keys = self.keys;
        let (clicked, response) = self.row(ui, salt, false, |ui| {
            above(ui, title, note);
            cards(ui, salt, titles, selected, columns, body)
        });
        match selected {
            Some(selected) => self.picked(&response, clicked, selected, titles.len(), keys),
            None if response.has_focus() && keys.step() != 0 => Some(0),
            None => clicked,
        }
    }

    /// Clicking focuses the row. Arrow keys change its value while focused.
    fn picked(
        &self,
        row: &Response,
        clicked: Option<usize>,
        selected: usize,
        count: usize,
        keys: Keys,
    ) -> Option<usize> {
        if clicked.is_some() {
            row.request_focus();
        }
        let step = if row.has_focus() { keys.step() } else { 0 };
        clicked.filter(|c| *c != selected).or_else(|| stepped(selected, step, count))
    }

    /// Read-only descriptions are skipped during navigation.
    fn info(&mut self, ui: &mut Ui, title: &str, note: &str) {
        self.separate(ui);
        ui.add_space(ROW_PAD);
        above(ui, title, note);
        ui.add_space(ROW_PAD - 12.0);
    }

    /// Each action has its own focus stop. Use arrows to move between them.
    fn buttons(
        &mut self,
        ui: &mut Ui,
        salt: &str,
        title: &str,
        note: (&str, FontId),
        buttons: &[Ghost],
    ) -> Option<usize> {
        let row = self.separate(ui);
        ui.add_space(ROW_PAD);
        let widths: Vec<f32> = buttons.iter().map(|b| b.width(ui)).collect();
        let size = vec2(widths.iter().sum::<f32>() + 8.0 * (buttons.len() - 1) as f32, theme::BUTTON_HEIGHT);
        let responses = beside(ui, (title, note.0, note.1), size, |ui, rect| {
            let mut x = rect.left();
            let mut responses = Vec::new();
            for (n, (button, width)) in buttons.iter().zip(&widths).enumerate() {
                let at = Rect::from_min_size(pos2(x, rect.top()), vec2(*width, rect.height()));
                responses.push(button.show(ui, at, Id::unique(("settings-button", salt, n))));
                x += width + 8.0;
            }
            responses
        });
        ui.add_space(ROW_PAD);
        let mut pressed = None;
        for (n, response) in responses.iter().enumerate() {
            self.button(ui, response, row);
            if response.clicked() {
                pressed = Some(n);
            }
        }
        pressed
    }

    /// Scroll newly focused buttons into view and draw the focus ring.
    fn button(&mut self, ui: &Ui, response: &Response, row: usize) {
        self.stops.push(Stop { id: response.id, row, kind: Kind::Button });
        focus_ring(ui, response, self.keyboard, CornerRadius::same(9));
        if self.keyboard && response.gained_focus() {
            response.scroll_to_me(None);
        }
        if response.clicked() {
            response.request_focus();
        }
    }
}

/// Size outlined buttons for the widest label so confirmations do not shift the row.
struct Ghost<'a> {
    icon: &'a str,
    label: &'a str,
    widest: &'a [&'a str],
    tip: &'a str,
}

impl Ghost<'_> {
    fn width(&self, ui: &Ui) -> f32 {
        let text = |t: &str| ui.painter().layout_no_wrap(t.to_owned(), theme::body(13.0), theme::TEXT).size().x;
        let widest = self.widest.iter().map(|t| text(t)).fold(text(self.label), f32::max);
        widest + 22.0 + 26.0
    }

    fn show(&self, ui: &mut Ui, rect: Rect, id: Id) -> Response {
        let response = ui.interact(rect, id, Sense::click());
        let fill = if response.is_pointer_button_down_on() {
            theme::PRESSED
        } else if response.hovered() {
            theme::BUTTON
        } else {
            Color32::TRANSPARENT
        };
        let painter = ui.painter();
        painter.rect(rect, CornerRadius::same(9), fill, Stroke::new(1.0, theme::OUTLINE), StrokeKind::Inside);
        let text = painter.layout_no_wrap(self.label.to_owned(), theme::body(13.0), theme::TEXT);
        let left = rect.center().x - (22.0 + text.size().x) / 2.0;
        widgets::paint_icon(ui, pos2(left + 8.0, rect.center().y), self.icon, 15.0, theme::TEXT);
        ui.painter().galley(pos2(left + 22.0, rect.center().y - text.size().y / 2.0), text, theme::TEXT);
        if self.tip.is_empty() { response } else { response.on_hover_text(self.tip) }
    }
}

/// Wrap monospaced chips and highlight the current choice.
pub(super) fn chips(ui: &mut Ui, items: &[&str], selected: usize) -> Option<usize> {
    let mut clicked = None;
    ui.horizontal_wrapped(|ui| {
        ui.spacing_mut().item_spacing = vec2(8.0, 8.0);
        for (i, label) in items.iter().enumerate() {
            let on = i == selected;
            let color = if on { Color32::WHITE } else { theme::BADGE_ICON };
            let text = ui.painter().layout_no_wrap(label.to_string(), theme::mono(12.5), color);
            let (rect, response) =
                ui.allocate_exact_size(vec2(text.size().x + 26.0, theme::BUTTON_HEIGHT), Sense::CLICK);
            let fill = if on {
                theme::SELECTED
            } else if response.hovered() {
                theme::BUTTON
            } else {
                Color32::TRANSPARENT
            };
            let edge = if on { theme::SELECTED_EDGE } else { theme::OUTLINE };
            ui.painter().rect(rect, CornerRadius::same(9), fill, Stroke::new(1.0, edge), StrokeKind::Inside);
            ui.painter().galley(rect.center() - text.size() / 2.0, text, color);
            if response.clicked() {
                clicked = Some(i);
            }
        }
    });
    clicked
}

/// Snap clicks and drags to the nearest labeled step.
fn steps(ui: &mut Ui, labels: &[String], selected: usize) -> Option<usize> {
    let (rect, response) = ui.allocate_exact_size(vec2(ui.available_width(), 54.0), Sense::CLICK | Sense::DRAG);
    let track = rect.shrink2(vec2(10.0, 0.0));
    let last = labels.len().saturating_sub(1).max(1) as f32;
    let x = |i: usize| egui::lerp(track.left()..=track.right(), i as f32 / last);
    let y = rect.top() + 17.0;
    let painter = ui.painter();
    let line = |to: f32, color| {
        let bar = Rect::from_min_max(pos2(track.left(), y - 2.0), pos2(to, y + 2.0));
        painter.rect_filled(bar, CornerRadius::same(2), color);
    };
    line(track.right(), theme::CARD_OUTLINE);
    line(x(selected), theme::SELECTED_EDGE);
    for (i, label) in labels.iter().enumerate() {
        let done = i <= selected;
        let (fill, edge) =
            if done { (theme::SELECTED_EDGE, theme::SELECTED_EDGE) } else { (theme::SURFACE, theme::KEYCAP_EDGE) };
        painter.circle(pos2(x(i), y), 9.0, fill, Stroke::new(2.0, edge));
        let color = if i == selected { Color32::WHITE } else { theme::TEXT_FAINT };
        painter.text(pos2(x(i), y + 19.0), Align2::CENTER_TOP, label, theme::mono(11.5), color);
    }
    let pointer = (response.clicked() || response.dragged()).then(|| response.interact_pointer_pos()).flatten();
    pointer.map(|p| (((p.x - track.left()) / track.width().max(1.0)) * last).round().clamp(0.0, last) as usize)
}

/// Equal-height cards, one selection per group.
pub(super) fn cards(
    ui: &mut Ui,
    salt: &str,
    titles: &[String],
    selected: Option<usize>,
    columns: usize,
    mut body: impl FnMut(&mut Ui, usize),
) -> Option<usize> {
    const GAP: f32 = 12.0;
    let width = ui.available_width();
    let columns = if width < 2.0 * 200.0 { 1 } else { columns.clamp(1, titles.len().max(1)) };
    let card = (width - GAP * (columns - 1) as f32) / columns as f32;
    let left = ui.cursor().left();
    let mut clicked = None;
    let all: Vec<usize> = (0..titles.len()).collect();
    for (n, chunk) in all.chunks(columns).enumerate() {
        if n > 0 {
            ui.add_space(GAP);
        }
        let top = ui.cursor().top();
        let mut height: f32 = 0.0;
        let mut placed = Vec::new();
        for (c, &i) in chunk.iter().enumerate() {
            let x = left + c as f32 * (card + GAP);
            let background = ui.painter().add(Shape::Noop);
            let inner = Rect::from_min_size(pos2(x + 14.0, top + 13.0), vec2(card - 28.0, 1000.0));
            let builder =
                UiBuilder::new().id_salt(("card", salt, i)).max_rect(inner).layout(Layout::top_down(Align::Min));
            let mut content = ui.new_child(builder);
            let on = selected == Some(i);
            let (radio, _) = content.allocate_exact_size(vec2(0.0, 18.0), Sense::hover());
            let center = pos2(radio.left() + 7.0, radio.center().y);
            if on {
                content.painter().circle_stroke(center, 4.75, Stroke::new(4.5, theme::SELECTED_EDGE));
            } else {
                content.painter().circle_stroke(center, 6.25, Stroke::new(1.5, theme::RADIO));
            }
            let at = pos2(radio.left() + 22.0, radio.center().y);
            content.painter().text(at, Align2::LEFT_CENTER, &titles[i], theme::bold(theme::BODY), theme::TEXT);
            content.add_space(8.0);
            body(&mut content, i);
            height = height.max(content.min_rect().height() + 26.0);
            placed.push((background, x, i));
        }
        for (background, x, i) in placed {
            let rect = Rect::from_min_size(pos2(x, top), vec2(card, height));
            let response = ui.interact(rect, Id::unique(("settings-card", salt, i)), Sense::CLICK);
            if response.clicked() {
                clicked = Some(i);
            }
            let on = selected == Some(i);
            let fill = if on {
                theme::SELECTED_CARD
            } else if response.hovered() {
                theme::CARD
            } else {
                theme::SURFACE
            };
            let edge = if on { theme::SELECTED_EDGE } else { theme::CARD_OUTLINE };
            let shape = Shape::Rect(egui::epaint::RectShape::new(
                rect,
                CornerRadius::same(12),
                fill,
                Stroke::new(1.5, edge),
                StrokeKind::Inside,
            ));
            ui.painter().set(background, shape);
        }
        ui.allocate_rect(Rect::from_min_size(pos2(left, top), vec2(width, height)), Sense::hover());
    }
    clicked
}

/// Use blue for information and amber for warnings.
pub(super) fn notice(ui: &mut Ui, warning: bool, text: &str) {
    let (icon, fill, edge, icon_color, text_color) = if warning {
        (
            icons::TRIANGLE_ALERT,
            theme::WARNING_NOTE,
            theme::WARNING_BANNER_EDGE,
            theme::WARNING,
            theme::WARNING_BANNER_TEXT,
        )
    } else {
        (icons::INFO, theme::NOTE, Color32::TRANSPARENT, theme::ACCENT_TEXT, theme::NOTE_TEXT)
    };
    ui.add_space(14.0);
    Frame::new()
        .fill(fill)
        .stroke(Stroke::new(1.0, edge))
        .corner_radius(CornerRadius::same(12))
        .inner_margin(Margin::symmetric(14, 12))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.horizontal_top(|ui| {
                ui.spacing_mut().item_spacing.x = 10.0;
                widgets::icon(ui, icon, 16.0, icon_color);
                let text = RichText::new(text).font(theme::body(theme::SMALL)).color(text_color);
                ui.add(Label::new(text).wrap().selectable(false));
            });
        });
}

// Section content.

/// Show pairing controls, laptop identity and reconnect behavior.
fn mac(ui: &mut Ui, page: &mut Page, state: &State) {
    let row = page.separate(ui);
    ui.add_space(6.0);
    let pair = Ghost { icon: icons::BLUETOOTH, label: tr("Pair again…"), widest: &[], tip: "" };
    let width = ui.available_width();
    let button = vec2(pair.width(ui), theme::BUTTON_HEIGHT);
    // Stack the button when the text would be too narrow.
    let side = width - 32.0 - 52.0 - 16.0 - 16.0 - button.x >= 200.0;
    let text_width = width - 32.0 - 52.0 - 16.0 - if side { 16.0 + button.x } else { 0.0 };
    let (dot, color) = status_colors(state.link);
    let transport =
        if cfg!(windows) { tr("Bluetooth LE keyboard and mouse") } else { tr("Bluetooth keyboard and mouse") };
    let painter = ui.painter();
    let name = painter.layout(state.mac.to_owned(), theme::bold(16.0), theme::TEXT, text_width);
    let how = painter.layout(transport.to_owned(), theme::body(12.0), theme::TEXT_FAINT, text_width);
    let link = painter.layout(state.link.to_string(), theme::body(theme::SMALL), color, text_width - 14.0);
    let text = name.size().y + 5.0 + how.size().y + 5.0 + link.size().y;
    let height = 32.0 + text.max(52.0) + if side { 0.0 } else { 12.0 + button.y };
    let (card, _) = ui.allocate_exact_size(vec2(width, height), Sense::hover());
    let painter = ui.painter();
    painter.rect(card, CornerRadius::same(14), theme::CARD, Stroke::new(1.0, theme::CARD_EDGE), StrokeKind::Inside);
    let badge = Rect::from_min_size(card.min + vec2(16.0, 16.0), Vec2::splat(52.0));
    painter.rect_filled(badge, CornerRadius::same(12), theme::KEYCAP);
    widgets::paint_icon(ui, badge.center(), icons::HARD_DRIVE, 26.0, theme::BADGE_ICON);
    let mut at = pos2(badge.right() + 16.0, card.top() + 16.0 + (52.0 - text).max(0.0) / 2.0);
    let painter = ui.painter();
    let (name_height, how_height) = (name.size().y, how.size().y);
    painter.galley(at, name, theme::TEXT);
    at.y += name_height + 5.0;
    painter.galley(at, how, theme::TEXT_FAINT);
    at.y += how_height + 5.0;
    painter.circle_filled(pos2(at.x + 3.5, at.y + 9.0), 3.5, dot);
    painter.galley(at + vec2(14.0, 0.0), link, color);
    let place = if side {
        Rect::from_min_size(pos2(card.right() - 16.0 - button.x, card.center().y - button.y / 2.0), button)
    } else {
        Rect::from_min_size(pos2(badge.right() + 16.0, card.bottom() - 16.0 - button.y), button)
    };
    let response = pair.show(ui, place, Id::unique("settings-pair"));
    page.button(ui, &response, row);
    if response.clicked() {
        page.commands.push(Command::Open(Dialog::Setup(Step::Pair)));
    }
    ui.add_space(6.0);
    let node = message("Look for “{0}” in Bluetooth settings on the Mac.", &[&state.node]);
    page.info(ui, tr("Laptop name"), &node);
    let lost = if cfg!(windows) {
        tr("The Mac reconnects when it wakes up. Leave bluekvm open to accept the connection.")
    } else {
        tr(
            "To avoid waking a sleeping Mac, bluekvm waits for you to click Reconnect, click the video or press a key in Control mode.",
        )
    };
    page.info(ui, tr("When disconnected"), lost);
}

/// Connection indicator and label color.
fn status_colors(link: &LinkState) -> (Color32, Color32) {
    let dot = status::link_color(link);
    let text = match dot {
        theme::SUCCESS => theme::SUCCESS_TEXT,
        theme::WARNING => theme::WARNING_TEXT,
        theme::ERROR => theme::ERROR_TEXT,
        _ => theme::TEXT_DIM,
    };
    (dot, text)
}

/// Switch key, modifier mapping, physical keyboard and clipboard input sources.
fn keyboard(ui: &mut Ui, page: &mut Page, o: &Options) {
    let names: Vec<&str> = RELEASE_KEYS.iter().map(|k| tr(k.2)).collect();
    let note = tr("Switch between View and Control. In Control mode all other keys go to the Mac.");
    let current = settings::choice(o, "release_key");
    if let Some(choice) = page.chips(ui, "release_key", tr("Switch key"), note, &names, current) {
        page.commands.push(Command::Set { key: "release_key", choice });
    }
    // The Mac layout maps Alt to Command. The labeled layout maps Super.
    let titles = [tr("Mac layout").to_string(), tr("As labeled").to_string()];
    let note = message("Choose which laptop keys act as {0} and {1}.", &[&icons::COMMAND, &icons::OPTION]);
    let selected = Some(if o.swap_alt_cmd { 0 } else { 1 });
    let picked = page.cards(ui, "swap_alt_cmd", tr("Command and Option"), &note, &titles, selected, 2, |ui, i| {
        modifier_card(ui, i == 0);
    });
    if let Some(card) = picked {
        page.commands.push(Command::Set { key: "swap_alt_cmd", choice: (card == 0) as usize });
    }
    let note =
        tr("Choose ISO for an extra key between Left Shift and Z, or JIS for a Japanese keyboard. Reconnect to apply.");
    let current = settings::choice(o, "keyboard_type");
    if let Some(choice) =
        page.segments(ui, "keyboard_type", tr("Keyboard type"), note, &["ANSI", "ISO", "JIS"], current)
    {
        page.commands.push(Command::Set { key: "keyboard_type", choice });
    }
    let titles: Vec<String> = MAC_LAYOUTS.iter().map(|(key, _)| layouts_title(key)).collect();
    let note = message(
        "For clipboard typing, select the same input sources as on the Mac. {0} Space switches between the two. Check System Settings → Keyboard → Input Sources.",
        &[&icons::CHEVRON_UP],
    );
    let selected = Some(settings::choice(o, "mac_layouts"));
    let picked = page.cards(ui, "mac_layouts", tr("Mac input sources"), &note, &titles, selected, 3, |ui, i| {
        // Punctuation distinguishes the two Russian layouts.
        let what = [
            tr("PC layout. Period and comma share the key to the right of the last letter."),
            tr("Apple layout. Use Shift+7 for a period and Shift+6 for a comma."),
            tr("English only. Clipboard typing will skip Russian letters."),
        ];
        let text = RichText::new(what[i]).font(theme::body(theme::SMALL)).color(theme::TEXT_DIM);
        ui.add(Label::new(text).wrap().selectable(false));
    });
    if let Some(choice) = picked {
        page.commands.push(Command::Set { key: "mac_layouts", choice });
    }
    notice(
        ui,
        false,
        tr(
            "When you use the keyboard, the Mac interprets physical keys according to its current input source. These settings apply only to clipboard typing.",
        ),
    );
}

/// Display the selected Mac input sources.
fn layouts_title(key: &str) -> String {
    let names: Vec<&str> = settings::mac_layouts(key).iter().map(|l| l.name).collect();
    match names[..] {
        [one] => message("{0} only", &[&one]),
        _ => names.join(tr(" and ")),
    }
}

/// Illustrate the bottom key row. On the Mac layout, Command sits under the thumb.
pub(super) fn modifier_card(ui: &mut Ui, swapped: bool) {
    let (super_key, alt) = if swapped { (icons::OPTION, icons::COMMAND) } else { (icons::COMMAND, icons::OPTION) };
    let keys: [(&str, &str, f32, bool); 5] = [
        ("Ctrl", icons::CHEVRON_UP, 36.0, false),
        ("Fn", "", 30.0, false),
        (SUPER, super_key, 42.0, !swapped),
        ("Alt", alt, 42.0, swapped),
        ("", "space", 70.0, false),
    ];
    keycaps(ui, &keys);
    ui.add_space(10.0);
    let note = if swapped {
        message("Place {0} under your thumb, as on a Mac", &[&icons::COMMAND])
    } else {
        format!("{SUPER} = {}, Alt = {}", icons::COMMAND, icons::OPTION)
    };
    let text = RichText::new(note).font(theme::body(theme::SMALL)).color(theme::TEXT_DIM);
    ui.add(Label::new(text).wrap().selectable(false));
}

/// Show laptop and Mac labels together. Highlight Command and shrink keys evenly if needed.
fn keycaps(ui: &mut Ui, keys: &[(&str, &str, f32, bool)]) {
    const GAP: f32 = 4.0;
    let natural = keys.iter().map(|k| k.2).sum::<f32>() + GAP * (keys.len() - 1) as f32;
    let scale = (ui.available_width() / natural).min(1.0);
    let (rect, _) = ui.allocate_exact_size(vec2(natural * scale, 42.0), Sense::hover());
    let mut x = rect.left();
    for (top, mac, width, accent) in keys {
        let key = Rect::from_min_size(pos2(x, rect.top()), vec2(width * scale, rect.height()));
        x += (width + GAP) * scale;
        let painter = ui.painter();
        painter.rect_filled(
            key,
            CornerRadius::same(7),
            if *accent { theme::SELECTED_EDGE } else { theme::KEYCAP_EDGE },
        );
        let face = Rect::from_min_max(key.min + vec2(1.0, 1.0), key.max - vec2(1.0, 2.0));
        painter.rect_filled(face, CornerRadius::same(6), theme::TROUGH);
        let color = if *accent { Color32::WHITE } else { theme::BADGE_ICON };
        if !top.is_empty() {
            painter.text(
                pos2(key.center().x, key.top() + 12.0),
                Align2::CENTER_CENTER,
                *top,
                theme::body(9.5),
                theme::TEXT_FAINT,
            );
        }
        let (y, font) = if top.is_empty() {
            (key.center().y - 1.0, theme::body(11.0))
        } else {
            (key.top() + 28.0, theme::bold(13.0))
        };
        painter.text(pos2(key.center().x, y), Align2::CENTER_CENTER, *mac, font, color);
    }
}

/// Format the scroll multiplier.
fn scale_text(scale: f64) -> String {
    format!("{scale}×")
}

/// Control speed here and direction on the Mac.
fn mouse(ui: &mut Ui, page: &mut Page, o: &Options) {
    let labels: Vec<String> = WHEEL_SCALES.iter().map(|v| scale_text(*v)).collect();
    let note = tr("Adjust how far the Mac scrolls for each wheel step or trackpad gesture.");
    let current = settings::choice(o, "wheel_scale");
    if let Some(choice) = page.steps(ui, "wheel_scale", tr("Scroll speed"), note, &labels, current) {
        page.commands.push(Command::Set { key: "wheel_scale", choice });
    }
    page.info(ui, tr("Scroll direction"), tr("On the Mac, open System Settings → Mouse → Natural scrolling."));
}

/// Capture quality, background behavior and startup display mode.
fn video(ui: &mut Ui, page: &mut Page, o: &Options) {
    let titles: Vec<String> = QUALITIES.iter().map(|((_, h), fps)| format!("{h}p · {fps} fps")).collect();
    // Do not show latency estimates measured on other hardware.
    let cards: [&str; 4] = [
        tr("Sharp. Recommended"),
        tr("Softer, uses less bandwidth"),
        tr("For 30 Hz output or limited USB bandwidth"),
        tr("Lowest USB bandwidth"),
    ];
    let selected = QUALITIES.iter().position(|q| *q == (o.size, o.fps));
    let note = tr("The capture card supports up to 1920 × 1080.");
    let picked = page.cards(ui, "quality", tr("Video quality"), note, &titles, selected, 2, |ui, i| {
        let text = RichText::new(cards[i]).font(theme::body(theme::SMALL)).color(theme::TEXT_DIM);
        ui.add(Label::new(text).wrap().selectable(false));
    });
    if let Some(choice) = picked {
        page.commands.push(Command::Set { key: "quality", choice });
    }
    let note = tr(
        "Limit how many frames bluekvm draws per second. Lower rates reduce CPU and GPU load without changing the capture rate.",
    );
    let labels: Vec<String> = settings::MAX_FPS
        .iter()
        .map(|n| if *n == 0 { tr("All frames").to_string() } else { format!("{n} fps") })
        .collect();
    let labels: Vec<&str> = labels.iter().map(String::as_str).collect();
    let current = settings::choice(o, "max_fps");
    if let Some(choice) = page.segments(ui, "max_fps", tr("Frame rate"), note, &labels, current) {
        page.commands.push(Command::Set { key: "max_fps", choice });
    }
    let note = tr(
        "Choose how to enlarge video beyond its native size. Efficient uses less GPU power and softens text slightly.",
    );
    let labels: Vec<&str> = settings::SCALES.iter().map(|k| tr(k.1)).collect();
    let current = settings::choice(o, "scale");
    if let Some(choice) = page.segments(ui, "scale", tr("Scaling"), note, &labels, current) {
        page.commands.push(Command::Set { key: "scale", choice });
    }
    let note = message(
        "Pause freezes the video and dims it after {0} s. Decoding stops to save power.",
        &[&settings::DIM_SECONDS],
    );
    // The first segment enables freeze_unfocused.
    let pause = if o.freeze_unfocused { 0 } else { 1 };
    if let Some(i) = page.segments(
        ui,
        "freeze_unfocused",
        tr("When out of focus"),
        &note,
        &[tr("Paused"), tr("Keep playing")],
        pause,
    ) {
        page.commands.push(Command::Set { key: "freeze_unfocused", choice: (i == 0) as usize });
    }
    let note = tr("Press F or F11 in View mode, or use the toolbar button.");
    let current = settings::choice(o, "fullscreen");
    if let Some(choice) =
        page.segments(ui, "fullscreen", tr("On startup"), note, &[tr("Windowed"), tr("Full screen")], current)
    {
        page.commands.push(Command::Set { key: "fullscreen", choice });
    }
    let note = tr("Keep the toolbar above the video or move the pointer to the top edge to reveal it.");
    let current = settings::choice(o, "pin_header");
    if let Some(choice) =
        page.segments(ui, "pin_header", tr("Full-screen toolbar"), note, &[tr("Auto-hide"), tr("Pinned")], current)
    {
        page.commands.push(Command::Set { key: "pin_header", choice });
    }
}

/// Playback with a warning if audio failed to start.
fn sound(ui: &mut Ui, page: &mut Page, o: &Options, state: &State) {
    let note = tr(
        "Play audio from the capture card through your laptop speakers or headphones. You can also use the toolbar button.",
    );
    if let Some(on) = page.switch(ui, "sound", tr("Play Mac audio"), note, !o.mute) {
        page.commands.push(Command::Sound(on));
    }
    if state.audio == AudioState::Failed {
        notice(ui, true, tr("Audio failed to start. See log."));
    }
}

/// Power and session lock settings.
fn sleep(ui: &mut Ui, page: &mut Page, o: &Options) {
    stay_awake(ui, page, o);
    lock(ui, page, o);
}

/// Reveal the key and pointer options when Keep awake is enabled.
fn stay_awake(ui: &mut Ui, page: &mut Page, o: &Options) {
    let note = if o.stays_awake() {
        message(
            "After {0} s of inactivity, bluekvm uses the key or pointer movement selected below to keep the Mac awake and unlocked.",
            &[&STAY_AWAKE_SECONDS],
        )
    } else if o.stay_awake {
        tr("No key or pointer movement selected. Turn this on to use Shift.").into()
    } else {
        tr("The Mac can sleep or turn off its display as usual.").into()
    };
    if let Some(on) = page.switch(ui, "stay_awake", tr("Keep Mac awake"), &note, o.stays_awake()) {
        page.commands.push(Command::StayAwake(on));
    }
    if !o.stay_awake {
        return;
    }
    Frame::new().inner_margin(Margin { left: INDENT, ..Margin::ZERO }).show(ui, |ui| {
        let names: Vec<&str> = STAY_AWAKE_KEYS.iter().map(|k| tr(k.2)).collect();
        let current = settings::choice(o, "stay_awake_key");
        let note = stay_awake_key_hint(o.stay_awake_key);
        if let Some(choice) = page.chips(ui, "stay_awake_key", tr("Keep-awake key"), &note, &names, current) {
            page.commands.push(Command::Set { key: "stay_awake_key", choice });
        }
        let note = stay_awake_mouse_hint(o.stay_awake_mouse);
        if let Some(on) = page.switch(ui, "stay_awake_mouse", tr("Move Mac pointer"), &note, o.stay_awake_mouse) {
            page.commands.push(Command::Set { key: "stay_awake_mouse", choice: on as usize });
        }
    });
}

/// Warn when a Mac that stays awake will remain accessible after locking the laptop.
fn lock(ui: &mut Ui, page: &mut Page, o: &Options) {
    let system = if cfg!(windows) { "Windows" } else { "Linux" };
    let note =
        message("Send {0} to the Mac when you lock {1} or close the lid.", &[&menu::sign(MacKey::Lock), &system]);
    let title = tr("Lock Mac with laptop");
    if let Some(on) = page.switch(ui, "lock_with_laptop", title, &note, o.lock_with_laptop) {
        page.commands.push(Command::Set { key: "lock_with_laptop", choice: on as usize });
    }
    let note = tr("Lock your Mac when you close the window.");
    let title = tr("Lock Mac on exit");
    if let Some(on) = page.switch(ui, "lock_on_close", title, note, o.lock_on_close) {
        page.commands.push(Command::Set { key: "lock_on_close", choice: on as usize });
    }
    if o.stays_open() {
        notice(
            ui,
            true,
            tr("Your Mac will stay awake and unlocked if you step away. Consider enabling Lock Mac with laptop."),
        );
    }
}

/// Explain the selected wake key.
fn stay_awake_key_hint(key: &str) -> String {
    let (usage, name) = settings::stay_awake_key(key);
    let Some(usage) = usage else {
        return tr("No key. Without pointer movement, the Mac can sleep as usual.").into();
    };
    let alone = if usage >= crate::hid::MOD_FIRST {
        message("Pressing {0} alone has no effect.", &[&name])
    } else {
        message("macOS has no default action for {0}. F14 and F15 control brightness and are omitted.", &[&name])
    };
    message(
        "After {0} s of inactivity, bluekvm taps {1} to keep the Mac awake or wake the display. {2}",
        &[&STAY_AWAKE_SECONDS, &name, &alone],
    )
}

/// Explain pointer movement.
fn stay_awake_mouse_hint(on: bool) -> String {
    if on {
        message(
            "After {0} s of inactivity, bluekvm nudges the pointer from its last known position. This may interfere with a physical mouse and may not wake the display. Try using a key instead.",
            &[&STAY_AWAKE_SECONDS],
        )
    } else {
        tr("Leave the pointer alone. Without a key, the Mac can sleep as usual.").into()
    }
}

/// Metrics, diagnostics and report tools.
fn developer(ui: &mut Ui, page: &mut Page, o: &Options, state: &State) {
    let note = tr(
        "Show frame rate, timing, CPU and GPU usage in the lower left. Updates once a second. Monitoring stops when both the overlay and diagnostics are off.",
    );
    if let Some(on) = page.switch(ui, "metrics", tr("Performance overlay"), note, o.metrics) {
        page.commands.push(Command::Set { key: "metrics", choice: on as usize });
    }
    if o.metrics {
        let frame = Frame::new()
            .fill(theme::METRICS)
            .stroke(Stroke::new(1.0, theme::CARD_EDGE))
            .corner_radius(CornerRadius::same(10))
            .inner_margin(Margin::symmetric(14, 10));
        frame.show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.spacing_mut().item_spacing.y = 2.0;
            let width = ui.available_width();
            for line in state.metrics {
                ui.add(Label::new(super::metrics::job(line, width)).selectable(false));
            }
        });
        ui.add_space(4.0);
    }
    let note = message(
        "Save a Mac frame every {0} s and keep the last five minutes. Keystrokes are excluded from the log. Equivalent to -v.",
        &[&settings::SNAPSHOT_SECONDS],
    );
    if let Some(on) = page.switch(ui, "verbose", tr("Detailed log and Mac screenshots"), &note, o.verbose) {
        page.commands.push(Command::Set { key: "verbose", choice: on as usize });
    }
    let copy = if state.copied {
        Ghost { icon: icons::CHECK, label: tr("Copied"), widest: &[tr("Copy report")], tip: "" }
    } else {
        Ghost {
            icon: icons::CLIPBOARD_COPY,
            label: tr("Copy report"),
            widest: &[tr("Copied")],
            tip: tr("Check device names and addresses in the report before sharing"),
        }
    };
    let folder = Ghost { icon: icons::FOLDER_OPEN, label: tr("Open folder"), widest: &[], tip: "" };
    let pressed =
        page.buttons(ui, "log", tr("Logs and screenshots"), (state.folder, theme::mono(12.0)), &[folder, copy]);
    match pressed {
        Some(0) => page.commands.push(Command::OpenLogFolder),
        Some(_) => page.commands.push(Command::CopyReport),
        None => {}
    }
}

// Diagnostic report.

/// Clipboard report data, excluding the version.
pub struct Report<'a> {
    /// Device and input mode status.
    pub status: &'a [(String, Option<Color32>)],
    /// Optional performance lines.
    pub metrics: &'a [String],
    /// Current options without pairing fields.
    pub config: &'a str,
    /// Latest log entries.
    pub log: &'a str,
}

/// Format a plain-text report with version, status, metrics, options and recent logs.
pub fn report(r: &Report) -> String {
    let ((h, m, _, _), date) = crate::logger::local_time();
    let os = if cfg!(windows) { "Windows" } else { "Linux" };
    let mut text = format!("bluekvm {}, {os} — report {date} {h:02}:{m:02}\n\n", env!("CARGO_PKG_VERSION"));
    for (line, _) in r.status {
        text.push_str(line);
        text.push('\n');
    }
    text.push_str("\nMetrics:\n");
    if r.metrics.is_empty() {
        text.push_str("  disabled — enable the performance overlay or detailed log\n");
    }
    for line in r.metrics {
        text.push_str(&format!("  {}\n", line.replace(crate::metrics::NBSP, " ")));
    }
    text.push_str(&format!("\nSettings: {}\n\nRecent log entries:\n{}", r.config, r.log));
    if !text.ends_with('\n') {
        text.push('\n');
    }
    text
}

#[cfg(test)]
mod tests {
    use super::*;
    use egui::{Event, Modifiers, PointerButton, RawInput};
    use std::time::Instant;

    const SCREEN: Vec2 = vec2(1440.0, 856.0);

    struct Window {
        ctx: egui::Context,
        time: f64,
        opts: Options,
        open: bool,
    }

    impl Window {
        fn new() -> Window {
            let ctx = egui::Context::default();
            theme::install(&ctx);
            Window { ctx, time: 0.0, opts: Options::default(), open: true }
        }

        /// Let the dialog measure itself and center.
        fn settle(&mut self) {
            for _ in 0..3 {
                self.frame(vec![]);
            }
        }

        /// Apply commands as the app would and return them for assertions.
        fn frame(&mut self, events: Vec<Event>) -> Vec<Command> {
            self.time += 0.1;
            let input = RawInput {
                screen_rect: Some(Rect::from_min_size(Pos2::ZERO, SCREEN)),
                time: Some(self.time),
                events,
                ..Default::default()
            };
            let link = LinkState::Connected { since: Instant::now() };
            let state = State {
                mac: "Mac mini",
                link: &link,
                node: "laptop",
                audio: AudioState::On,
                metrics: &[],
                folder: "~/.local/state/bluekvm",
                copied: false,
            };
            let mut commands = Vec::new();
            let mut close = false;
            let opts = self.opts.clone();
            let _ = self.ctx.run_ui(input, |ui| {
                let shown = show(ui.ctx(), &opts, &state);
                (commands, close) = (shown.inner, shown.close);
            });
            for command in &commands {
                match *command {
                    Command::Set { key, choice } => settings::set_choice(&mut self.opts, key, choice),
                    Command::Sound(on) => self.opts.mute = !on,
                    Command::StayAwake(on) => self.opts.set_stay_awake(on),
                    _ => {}
                }
            }
            self.open &= !close;
            commands
        }

        /// Allow a frame for focus changes after the press.
        fn key(&mut self, key: Key, modifiers: Modifiers) -> Vec<Command> {
            let event = |pressed| Event::Key { key, physical_key: None, pressed, repeat: false, modifiers };
            let commands = self.frame(vec![event(true), event(false)]);
            self.frame(vec![]);
            commands
        }

        fn press(&mut self, key: Key) -> Vec<Command> {
            self.key(key, Modifiers::NONE)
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
            let commands = self.frame(vec![press(false)]);
            self.frame(vec![]);
            commands
        }

        fn section(&self) -> Section {
            self.ctx.data(|d| d.get_temp::<Memory>(Id::unique("settings-memory"))).unwrap_or_default().section
        }

        fn stops(&self) -> Stops {
            self.ctx.data(|d| d.get_temp(Id::unique("settings-memory").with("stops"))).unwrap_or_default()
        }

        fn focused(&self) -> Option<Id> {
            self.ctx.memory(|m| m.focused())
        }

        /// Look up a focus target in the previous frame.
        fn rect(&self, id: Id) -> Rect {
            self.ctx.read_response(id).expect("stop at the screen edge").rect
        }
    }

    fn set(key: &'static str, choice: usize) -> Command {
        Command::Set { key, choice }
    }

    #[test]
    fn keyboard_walks_sections_and_rows() {
        let mut w = Window::new();
        w.settle();
        // Start from the selected section.
        w.press(Key::ArrowDown);
        assert_eq!(w.focused(), Some(w.stops().nav[0]));
        assert_eq!(w.section(), Section::Mac);
        // Down selects the next section immediately.
        w.press(Key::ArrowDown);
        assert_eq!((w.section(), w.focused()), (Section::Keyboard, Some(w.stops().nav[1])));
        // Right enters the page before changing the switch key.
        w.press(Key::ArrowRight);
        assert_eq!(w.focused(), Some(w.stops().page[0].id));
        assert_eq!(w.press(Key::ArrowRight), [set("release_key", 1)], "Right Ctrl → Right Alt");
        assert_eq!(w.opts.release_key, "ralt");
        assert_eq!(w.press(Key::ArrowLeft), [set("release_key", 0)]);
        assert!(w.press(Key::ArrowLeft).is_empty(), "Cannot move above first item");
        // Test modifier choices at the end of the list.
        w.press(Key::ArrowDown);
        assert!(w.press(Key::ArrowRight).is_empty());
        assert_eq!(w.press(Key::ArrowLeft), [set("swap_alt_cmd", 1)]);
        assert!(w.opts.swap_alt_cmd);
        // Move to keyboard type.
        w.press(Key::ArrowDown);
        assert_eq!(w.press(Key::ArrowRight), [set("keyboard_type", 1)]);
        assert_eq!(w.opts.keyboard_type, "iso");
        // Stop after the last input source option.
        w.press(Key::ArrowDown);
        assert_eq!(w.press(Key::ArrowRight), [set("mac_layouts", 1)]);
        assert_eq!(w.press(Key::ArrowRight), [set("mac_layouts", 2)]);
        assert!(w.press(Key::ArrowRight).is_empty());
        assert_eq!(w.opts.mac_layouts, "abc");
        assert!(w.press(Key::ArrowDown).is_empty(), "Focus stays on the last row");
        assert_eq!(w.focused(), Some(w.stops().page[3].id));
        // Shift+Tab returns to the rail. Tab from the last row reaches Close.
        w.press(Key::ArrowUp);
        w.press(Key::ArrowUp);
        w.press(Key::ArrowUp);
        w.key(Key::Tab, Modifiers::SHIFT);
        assert_eq!((w.focused(), w.section()), (Some(w.stops().nav[1]), Section::Keyboard));
        for _ in 0..5 {
            w.press(Key::Tab);
        }
        assert_eq!(w.focused(), w.stops().close);
        w.press(Key::Tab);
        assert_eq!(w.focused(), Some(w.stops().nav[1]), "Tab cycles back to the section");
        // Esc dismisses settings.
        w.press(Key::Escape);
        assert!(!w.open);
    }

    #[test]
    fn switches_and_buttons() {
        let mut w = Window::new();
        w.settle();
        // Toggle metrics by clicking the entire row.
        w.click(w.rect(w.stops().nav[6]).center());
        assert_eq!(w.section(), Section::Developer);
        let metrics = w.rect(w.stops().page[0].id);
        assert_eq!(w.click(metrics.left_center() + vec2(40.0, 0.0)), [set("metrics", 0)]);
        // Enter toggles, Left disables and Right enables.
        assert_eq!(w.focused(), Some(w.stops().page[0].id), "Click focuses the row");
        assert_eq!(w.press(Key::Enter), [set("metrics", 1)]);
        assert_eq!(w.press(Key::ArrowLeft), [set("metrics", 0)]);
        assert!(w.press(Key::ArrowLeft).is_empty());
        // Navigate between log actions before activation.
        w.press(Key::ArrowDown);
        w.press(Key::ArrowDown);
        assert_eq!(w.press(Key::Enter), [Command::OpenLogFolder]);
        w.press(Key::ArrowRight);
        assert_eq!(w.press(Key::Space), [Command::CopyReport]);
        // Pair again from the connection page.
        w.click(w.rect(w.stops().nav[0]).center());
        let pair = w.rect(w.stops().page[0].id);
        assert_eq!(w.click(pair.center()), [Command::Open(Dialog::Setup(Step::Pair))]);
    }

    #[test]
    fn sleep_rows_follow_switch() {
        let mut w = Window::new();
        w.opts.stay_awake = false;
        w.settle();
        w.click(w.rect(w.stops().nav[5]).center());
        assert_eq!(w.stops().page.len(), 3, "Off leaves the toggle and both lock options");
        let switch = w.rect(w.stops().page[0].id);
        assert_eq!(w.click(switch.center()), [Command::StayAwake(true)]);
        assert!(w.opts.stays_awake() && w.opts.stay_awake_key == "shift", "Enabling without an action selects Shift");
        w.frame(vec![]);
        assert_eq!(w.stops().page.len(), 5, "Key and pointer follow the toggle");
        // Change the wake key from Shift to Control.
        w.press(Key::ArrowDown);
        assert_eq!(w.press(Key::ArrowRight), [set("stay_awake_key", 2)]);
        // Select 720p60 in the quality grid.
        w.click(w.rect(w.stops().nav[3]).center());
        w.press(Key::ArrowRight);
        assert_eq!(w.focused(), Some(w.stops().page[0].id), "Right arrow moves from the section to its first row");
        assert_eq!(w.press(Key::ArrowRight), [set("quality", 1)]);
        assert_eq!((w.opts.size, w.opts.fps), ((1280, 720), 60));
    }

    #[test]
    fn lock_switches() {
        let mut w = Window::new();
        w.opts.set_stay_awake(true);
        w.settle();
        w.click(w.rect(w.stops().nav[5]).center());
        // Test wake controls and both lock options.
        assert_eq!(w.stops().page.len(), 5);
        let with_laptop = w.rect(w.stops().page[3].id);
        assert_eq!(w.click(with_laptop.center()), [set("lock_with_laptop", 0)]);
        assert!(w.opts.stays_open(), "Warn if Mac stays awake and unlocked");
        w.press(Key::ArrowDown);
        assert_eq!(w.focused(), Some(w.stops().page[4].id));
        assert_eq!(w.press(Key::ArrowRight), [set("lock_on_close", 1)]);
        assert_eq!(w.press(Key::ArrowUp), []);
        assert_eq!(w.press(Key::Enter), [set("lock_with_laptop", 1)]);
        assert!(w.opts.lock_on_close && !w.opts.stays_open());
    }

    #[test]
    fn all_interface_languages_keep_the_mac_input_source() {
        let mut w = Window::new();
        let layouts = w.opts.mac_layouts;
        for (index, language) in crate::i18n::LANGUAGES.iter().enumerate() {
            settings::set_choice(&mut w.opts, "language", index);
            crate::i18n::select(w.opts.language);
            assert_eq!(settings::choice(&w.opts, "language"), index);
            assert_eq!(settings::value_of(&w.opts, "language").unwrap(), language.code);
            assert_eq!(w.opts.mac_layouts, layouts);
            w.settle();
            w.ctx.fonts_mut(|fonts| {
                assert!(fonts.has_glyphs(&theme::body(theme::BODY), language.name), "{}", language.code);
                for section in Section::ALL {
                    assert!(fonts.has_glyphs(&theme::body(theme::BODY), section.title()), "{}", section.title());
                }
            });
        }
        crate::i18n::select("en");
    }

    #[test]
    fn report_text() {
        let status = [("Mac: connected since 10:00".to_string(), None)];
        let text = report(&Report { status: &status, metrics: &[], config: "{}", log: "log entry" });
        assert!(text.starts_with(&format!("bluekvm {}", env!("CARGO_PKG_VERSION"))));
        assert!(text.contains("Mac: connected since 10:00\n") && text.contains("disabled"));
        assert!(text.ends_with("Recent log entries:\nlog entry\n"));
    }

    #[test]
    fn icons_and_signs_in_font() {
        let ctx = egui::Context::default();
        theme::install(&ctx);
        let _ = ctx.run_ui(RawInput::default(), |_| {});
        ctx.fonts_mut(|fonts| {
            for section in Section::ALL {
                assert!(fonts.has_glyphs(&theme::body(theme::BODY), section.title()));
            }
            let note = format!("Choose which laptop keys act as {} and {}.", icons::COMMAND, icons::OPTION);
            assert!(fonts.has_glyphs(&theme::body(theme::SMALL), &note));
            assert!(fonts.has_glyphs(&theme::body(theme::SMALL), &menu::sign(MacKey::Lock)));
            assert!(fonts.has_glyphs(&theme::mono(12.5), "None Shift F13"));
            assert!(fonts.has_glyphs(&theme::body(theme::SMALL), "≈ 73 ms · Pause — ×"));
            for (key, _) in MAC_LAYOUTS {
                assert!(fonts.has_glyphs(&theme::bold(theme::BODY), &layouts_title(key)));
            }
        });
    }
}
