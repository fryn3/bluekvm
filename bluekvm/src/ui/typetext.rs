//! Preview text before sending it as keystrokes to the Mac. Show typing time, input source changes and
//! unsupported characters.
//!
//! The form emits TypeText commands. App runs the typing plan and reports progress.

use crate::i18n::{message, tr};
use std::hash::{DefaultHasher, Hash, Hasher};
use std::time::Duration;

use egui::{
    Align, Align2, Color32, CornerRadius, Event, Frame, Id, Key, Label, Layout, Margin, Rect, Response, RichText,
    Sense, Stroke, StrokeKind, TextEdit, Ui, UiBuilder, Vec2, pos2, vec2,
};

use super::widgets::{self, Button, Segment, Segments, Switch};
use super::{Command, dialog, icons, theme};
use crate::typer::{self, Layout as MacLayout, Plan, Speed};

/// Preferred dialog width and editor height in rows.
const WIDTH: f32 = 620.0;
const TEXT_ROWS: usize = 5;
/// Vertical padding and minimum label width before stacking controls.
const ROW_PAD: f32 = 12.0;
const MIN_TEXT: f32 = 220.0;
/// Cap clipboard input to bound the duration of a typing session.
pub const MAX_TEXT: usize = 20_000;
/// Maximum number of skipped characters to display.
const SHOWN_SKIPPED: usize = 6;
const SYMBOLS: [&str; 2] = ["character", "characters"];
const INTRO: &str = "bluekvm sends your text as keystrokes. It does not save or log the text. Make sure the correct window is active on the Mac.";
const CAPS_LOCK: &str = "Turn off Caps Lock on the Mac. bluekvm cannot detect it.";

/// Keep typing preferences across openings and reload clipboard text each time.
#[derive(Clone, Debug)]
pub struct Form {
    pub text: String,
    /// Original clipboard length when truncated.
    pub clipped: Option<usize>,
    /// Index of the active input source on the Mac.
    pub current: usize,
    /// Use Control+Space to switch layouts and restore the initial one.
    pub switch: bool,
    /// Append Return.
    pub enter: bool,
    pub speed: Speed,
    /// App-reported typing progress.
    pub progress: Progress,
    /// Focus the field on opening with an empty clipboard.
    focus_text: bool,
}

impl Default for Form {
    fn default() -> Form {
        Form {
            text: String::new(),
            clipped: None,
            current: 0,
            switch: true,
            enter: false,
            speed: Speed::Normal,
            progress: Progress::Editing,
            focus_text: false,
        }
    }
}

impl Form {
    /// Reset the editor with clipboard contents.
    pub fn load(&mut self, text: String) {
        let count = text.chars().count();
        self.clipped = (count > MAX_TEXT).then_some(count);
        self.text = if count > MAX_TEXT { text.chars().take(MAX_TEXT).collect() } else { text };
        self.focus_text = self.text.is_empty();
        self.progress = Progress::Editing;
    }

    /// Build a plan with an optional trailing Return. Return None if there is nothing to type.
    pub fn plan(&self, layouts: &[&'static MacLayout], keyboard_type: &str) -> Option<Plan> {
        let mut plan = self.text_plan(layouts, keyboard_type, self.switch);
        if plan.steps.is_empty() {
            return None;
        }
        if self.enter {
            plan.press_return();
        }
        Some(plan)
    }

    /// Plan just the text, optionally switching layouts.
    fn text_plan(&self, layouts: &[&'static MacLayout], keyboard_type: &str, switch: bool) -> Plan {
        let (current, other) = self.layouts(layouts);
        typer::plan(&self.text, current, other.filter(|_| switch), keyboard_type)
    }

    /// Current layout and the alternative available with Control+Space.
    pub fn layouts(&self, layouts: &[&'static MacLayout]) -> (&'static MacLayout, Option<&'static MacLayout>) {
        let n = self.current.min(layouts.len().saturating_sub(1));
        let other = layouts.iter().enumerate().find(|(i, _)| *i != n).map(|(_, l)| *l);
        (layouts.get(n).copied().unwrap_or(&typer::ABC), other)
    }
}

/// Typing lifecycle.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Progress {
    /// Text and settings are editable.
    Editing,
    /// Number typed and total characters.
    Typing { done: usize, total: usize },
    /// Final state and whether Return was sent.
    Finished { done: usize, total: usize, enter: bool, end: End },
}

/// Reason typing ended.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum End {
    /// All text sent.
    Done,
    /// Canceled by button, shortcut or dismissal.
    Stopped,
    /// Lost the connection.
    Lost,
}

/// Window context outside the form.
pub struct State<'a> {
    /// One or two configured input sources.
    pub layouts: &'a [&'static MacLayout],
    pub keyboard_type: &'a str,
    /// The switch key can also stop typing.
    pub release_name: &'a str,
    /// Require a connection before enabling Type.
    pub online: bool,
    /// Wait for the previous plan to release keys and restore the input source.
    pub busy: bool,
}

/// Return requested actions and dismissal state. During typing, a dismissal request first stops the current
/// plan.
pub fn show(ctx: &egui::Context, form: &mut Form, state: &State) -> dialog::Shown<Vec<Command>> {
    let typing = matches!(form.progress, Progress::Typing { .. });
    let shown = dialog::show(ctx, "typetext", tr("Type on Mac"), WIDTH, |ui| content(ui, form, state));
    let (mut commands, done) = shown.inner;
    let close = shown.close || done;
    if typing && close {
        commands.push(Command::TypeText(false));
    }
    dialog::Shown { inner: commands, close: close && !typing }
}

/// Cache the summary until the text or choices change. Large inputs can contain thousands of characters.
#[derive(Clone, Default)]
struct Summary {
    /// Cache key.
    key: u64,
    /// Character count.
    chars: usize,
    /// Whether the plan can send anything.
    any: bool,
    switches: usize,
    /// Another layout is needed but automatic switching is off.
    needs_switch: bool,
    /// Characters missing from both layouts.
    skipped: Vec<char>,
    duration: Duration,
}

fn summary(ui: &Ui, form: &Form, state: &State) -> Summary {
    let mut hasher = DefaultHasher::new();
    (&form.text, form.current, form.switch, form.enter, form.speed, state.keyboard_type).hash(&mut hasher);
    for layout in state.layouts {
        layout.id.hash(&mut hasher);
    }
    let key = hasher.finish();
    let id = Id::unique("typetext-summary");
    if let Some(summary) = ui.data(|d| d.get_temp::<Summary>(id)).filter(|s| s.key == key) {
        return summary;
    }
    let plan = form.plan(state.layouts, state.keyboard_type);
    // Check whether switching would help and identify unsupported characters.
    let both = form.text_plan(state.layouts, state.keyboard_type, true);
    let summary = Summary {
        key,
        chars: both.total,
        any: plan.is_some(),
        switches: both.switches,
        needs_switch: !form.switch && both.switches > 0,
        skipped: both.skipped,
        duration: plan.map_or(Duration::ZERO, |p| p.duration(form.speed)),
    };
    ui.data_mut(|d| d.insert_temp(id, summary.clone()));
    summary
}

/// Actions and dismissal for this frame.
#[derive(Default)]
struct Out {
    commands: Vec<Command>,
    close: bool,
}

/// Render the dialog body and footer.
fn content(ui: &mut Ui, form: &mut Form, state: &State) -> (Vec<Command>, bool) {
    let mut out = Out::default();
    let focus = Focus::read(ui);
    let summary = summary(ui, form, state);
    let editing = !matches!(form.progress, Progress::Typing { .. });
    let before = (form.current, form.switch, form.enter);
    ui.spacing_mut().item_spacing.y = 0.0;
    paragraph(ui, tr(INTRO), theme::BODY, theme::TEXT_DIM);
    ui.add_space(14.0);
    let edited = text_field(ui, form, editing);
    ui.add_space(10.0);
    pills(ui, form, &summary, state);
    ui.add_space(14.0);
    ui.add_enabled_ui(editing, |ui| {
        layout_row(ui, form, state, focus);
        if state.layouts.len() > 1 {
            let title = tr("Switch input sources automatically");
            let note = message(
                "For bilingual text, use {0} Space to change layouts and restore the original layout at the end.",
                &[&icons::CHEVRON_UP],
            );
            switch_row(ui, title, &note, &mut form.switch, focus);
        }
        let note = tr("Return may submit a form or run a command on the Mac.");
        switch_row(ui, tr("Press Return at the end"), note, &mut form.enter, focus);
    });
    ui.add_space(6.0);
    ui.horizontal_top(|ui| {
        ui.spacing_mut().item_spacing.x = 8.0;
        widgets::icon(ui, icons::INFO, 15.0, theme::TEXT_FAINT);
        paragraph(ui, tr(CAPS_LOCK), theme::SMALL, theme::TEXT_FAINT);
    });
    // Editing a completed plan returns to the initial state.
    let changed = edited || (form.current, form.switch, form.enter) != before;
    if changed && matches!(form.progress, Progress::Finished { .. }) {
        form.progress = Progress::Editing;
    }
    ui.add_space(14.0);
    let y = ui.cursor().top();
    ui.painter().hline(ui.max_rect().x_range(), y, Stroke::new(1.0, theme::SEPARATOR));
    ui.add_space(16.0);
    match form.progress {
        Progress::Editing => editing_footer(ui, form, state, &summary, focus, &mut out),
        Progress::Typing { done, total } => typing_footer(ui, state, (done, total), focus, &mut out),
        Progress::Finished { done, total, enter, end } => {
            finished_footer(ui, form, (done, total, enter, end), focus, &mut out)
        }
    }
    (out.commands, out.close)
}

// Settings rows.

/// Wrapping paragraph.
fn paragraph(ui: &mut Ui, text: &str, size: f32, color: Color32) {
    let text = RichText::new(text).font(theme::body(size)).color(color);
    ui.add(Label::new(text).wrap().selectable(false));
}

/// Single-line label.
fn caption(ui: &mut Ui, text: &str, size: f32, color: Color32) -> Response {
    ui.add(Label::new(RichText::new(text).font(theme::body(size)).color(color)).selectable(false))
}

/// Scroll long input and make the editor read-only while typing. Report edits.
fn text_field(ui: &mut Ui, form: &mut Form, editable: bool) -> bool {
    let font = theme::mono(13.5);
    let row = ui.ctx().fonts_mut(|f| f.row_height(&font));
    let frame = Frame::new()
        .fill(theme::FIELD)
        .stroke(Stroke::new(1.0, theme::CARD_OUTLINE))
        .corner_radius(CornerRadius::same(12))
        .inner_margin(Margin::symmetric(14, 10));
    let shown = frame.show(ui, |ui| {
        ui.set_width(ui.available_width());
        let area = egui::ScrollArea::vertical().id_salt("typetext-text").max_height(row * TEXT_ROWS as f32);
        area.show(ui, |ui| {
            let hint = RichText::new(tr("Paste with Ctrl+V or type here")).color(theme::TEXT_FAINT);
            let edit = TextEdit::multiline(&mut form.text)
                .id(field_id())
                .font(font)
                .frame(Frame::NONE)
                .margin(Margin::ZERO)
                .desired_width(f32::INFINITY)
                .desired_rows(TEXT_ROWS)
                .char_limit(MAX_TEXT)
                .interactive(editable)
                .hint_text(hint);
            let response = ui.add(edit);
            remember(ui, "text", response.rect);
            if std::mem::take(&mut form.focus_text) {
                response.request_focus();
            }
            response.changed()
        })
        .inner
    });
    shown.inner
}

fn field_id() -> Id {
    Id::unique("typetext-field")
}

/// Display character count, time and layout switches. Highlight skipped input.
fn pills(ui: &mut Ui, form: &Form, s: &Summary, state: &State) {
    ui.horizontal_wrapped(|ui| {
        ui.spacing_mut().item_spacing = vec2(8.0, 8.0);
        pill(ui, &count(s.chars, SYMBOLS), false);
        if s.any {
            pill(ui, &format!("≈ {}", seconds(s.duration)), false);
        }
        if state.layouts.len() > 1 && s.chars > 0 {
            if s.needs_switch {
                pill(ui, tr("Mixed languages. Enable automatic switching."), true);
            } else if s.switches > 0 {
                let what = count(s.switches, [tr("layout switch"), tr("layout switches")]);
                pill(ui, &message("{0} — {1} Space", &[&what, &icons::CHEVRON_UP]), false);
            } else {
                pill(ui, tr("one input source"), false);
            }
        }
        if !s.skipped.is_empty() {
            pill(ui, &skipped(ui, &s.skipped), true);
        }
        if let Some(n) = form.clipped {
            pill(
                ui,
                &message("Clipboard contains {0}. Showing the first {1}.", &[&count(n, SYMBOLS), &number(MAX_TEXT)]),
                true,
            );
        }
        if !state.online {
            pill(ui, tr("Mac disconnected"), true);
        }
    });
}

fn pill(ui: &mut Ui, text: &str, warning: bool) {
    let (fill, color) = if warning {
        (theme::WARNING.gamma_multiply(0.12), theme::WARNING_TEXT)
    } else {
        (theme::TROUGH, theme::TEXT_DIM)
    };
    let galley = ui.painter().layout_no_wrap(text.to_owned(), theme::body(theme::SMALL), color);
    let (rect, _) = ui.allocate_exact_size(vec2(galley.size().x + 20.0, 26.0), Sense::hover());
    ui.painter().rect_filled(rect, CornerRadius::same(13), fill);
    ui.painter().galley(rect.center() - galley.size() / 2.0, galley, color);
    remember(ui, text, rect);
}

/// Show examples of skipped characters only when the font supports them.
fn skipped(ui: &Ui, skipped: &[char]) -> String {
    let font = theme::body(theme::SMALL);
    let shown: Vec<String> = ui.ctx().fonts_mut(|f| {
        skipped.iter().filter(|c| f.has_glyph(&font, **c)).take(SHOWN_SKIPPED).map(char::to_string).collect()
    });
    let what = count(skipped.len(), SYMBOLS);
    if shown.is_empty() {
        message("Skipping {0}", &[&what])
    } else {
        let more = if shown.len() < skipped.len() { " …" } else { "" };
        message("Skipping {0}: {1}{2}", &[&what, &shown.join(" "), &more])
    }
}

/// Select the current Mac input source. A single source is selected implicitly.
fn layout_row(ui: &mut Ui, form: &mut Form, state: &State, focus: Focus) {
    let segments: Vec<Segment> = state.layouts.iter().map(|l| Segment::new(l.name)).collect();
    let mut selected = form.current.min(segments.len().saturating_sub(1));
    let size = vec2(Segments::new(&mut 0, &segments).natural_width(ui), theme::SMALL_BUTTON_HEIGHT + 6.0);
    let note =
        tr("Check the active input source in the Mac menu bar. The Mac uses that layout to interpret keystrokes.");
    row(ui, tr("Current Mac layout"), note, size, Sense::hover(), focus, |ui, rect, _| {
        let builder = UiBuilder::new().id_salt("typetext-layout").max_rect(rect);
        let response = ui.new_child(builder).add(Segments::new(&mut selected, &segments));
        let focused = ui.memory(|m| m.focused());
        ring(ui, response.rect, focus, focused.is_some_and(|f| segment_focused(&response, segments.len(), f)));
        remember(ui, "layouts", response.rect);
    });
    form.current = selected;
}

/// Each segment has an independent focus ID.
fn segment_focused(segments: &Response, count: usize, focused: Id) -> bool {
    (0..count).any(|i| segments.id.with(i) == focused)
}

/// Toggle by clicking the row or pressing Enter or Space.
fn switch_row(ui: &mut Ui, title: &str, note: &str, on: &mut bool, focus: Focus) {
    let value = *on;
    let ((), response) = row(ui, title, note, Switch::SIZE, Sense::click(), focus, |ui, rect, row| {
        let t = ui.ctx().animate_bool_responsive(row.id.with("switch"), value);
        Switch::paint(ui, rect, t, row.hovered());
    });
    remember(ui, title, response.rect);
    if response.clicked() {
        *on = !*on;
    }
}

/// Put controls beside the label when space permits and below it otherwise.
#[allow(clippy::too_many_arguments)]
fn row<R>(
    ui: &mut Ui,
    title: &str,
    note: &str,
    size: Vec2,
    sense: Sense,
    focus: Focus,
    side: impl FnOnce(&mut Ui, Rect, &Response) -> R,
) -> (R, Response) {
    let width = ui.available_width();
    let fits = width - size.x - 20.0 >= MIN_TEXT.min(width / 2.0);
    let text_width = if fits { width - size.x - 20.0 } else { width };
    let painter = ui.painter();
    let title = painter.layout(title.to_owned(), theme::body(theme::BODY), theme::TEXT, text_width);
    let note = painter.layout(note.to_owned(), theme::body(theme::SMALL), theme::TEXT_FAINT, text_width);
    let text = title.size().y + 3.0 + note.size().y;
    let inner = if fits { text.max(size.y) } else { text + 10.0 + size.y };
    let (rect, response) = ui.allocate_exact_size(vec2(width, inner + 2.0 * ROW_PAD), sense);
    let painter = ui.painter();
    painter.hline(rect.x_range(), rect.top(), Stroke::new(1.0, theme::SEPARATOR));
    let back = rect.expand2(vec2(10.0, -3.0));
    if sense.senses_click() && response.hovered() {
        painter.rect_filled(back, CornerRadius::same(10), theme::BUTTON);
    }
    if focus.keyboard && response.has_focus() {
        let stroke = Stroke::new(2.0, theme::SELECTED_EDGE.gamma_multiply(0.85));
        painter.rect_stroke(back, CornerRadius::same(10), stroke, StrokeKind::Inside);
        if focus.moved {
            ui.scroll_to_rect(rect, None);
        }
    }
    let body = rect.shrink2(vec2(0.0, ROW_PAD));
    let top = if fits { body.center().y - text / 2.0 } else { body.top() };
    let title_height = title.size().y;
    painter.galley(pos2(body.left(), top), title, theme::TEXT);
    painter.galley(pos2(body.left(), top + title_height + 3.0), note, theme::TEXT_FAINT);
    let place = if fits {
        Rect::from_min_size(pos2(body.right() - size.x, body.center().y - size.y / 2.0), size)
    } else {
        Rect::from_min_size(pos2(body.left(), body.bottom() - size.y), size)
    };
    (side(ui, place, &response), response)
}

// Footer.

/// Choose typing speed, cancel or start. Ctrl+Enter works in the editor. Plain Enter works when no field has
/// focus.
fn editing_footer(ui: &mut Ui, form: &mut Form, state: &State, s: &Summary, focus: Focus, out: &mut Out) {
    let why = if !state.online {
        Some(tr("Mac disconnected"))
    } else if state.busy {
        Some(tr("Releasing keys from the previous session"))
    } else if !s.any {
        Some(tr("Nothing to type"))
    } else {
        None
    };
    let (enter, ctrl_enter) = enter_pressed(ui);
    let nothing_focused = ui.memory(|m| m.focused()).is_none();
    ui.horizontal(|ui| {
        ui.set_min_height(theme::BUTTON_HEIGHT);
        caption(ui, tr("Typing speed"), theme::SMALL, theme::TEXT_FAINT);
        let mut speed = (form.speed == Speed::Slow) as usize;
        let speeds = [Segment::new(tr("Normal")), Segment::new(tr("Slow"))];
        let response = ui.add(Segments::new(&mut speed, &speeds));
        let focused = ui.memory(|m| m.focused());
        ring(ui, response.rect, focus, focused.is_some_and(|f| segment_focused(&response, 2, f)));
        remember(ui, "speed", response.rect);
        form.speed = if speed == 1 { Speed::Slow } else { Speed::Normal };
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            ui.spacing_mut().item_spacing.x = 8.0;
            let start = ui.add_enabled(why.is_none(), Button::new(tr("Type")).icon(icons::KEYBOARD).suggested());
            ring(ui, start.rect, focus, start.has_focus());
            remember(ui, tr("Type"), start.rect);
            let start = match why {
                Some(why) => start.on_disabled_hover_text(why),
                None => start.on_hover_text(tr("Type on Mac — Enter")),
            };
            let cancel = ui.add(Button::new(tr("Cancel")));
            ring(ui, cancel.rect, focus, cancel.has_focus());
            remember(ui, tr("Cancel"), cancel.rect);
            if cancel.clicked() {
                out.close = true;
            }
            if why.is_none() && (start.clicked() || ctrl_enter || (enter && nothing_focused)) {
                out.commands.push(Command::TypeText(true));
            }
        });
    });
}

/// Show progress and cancellation controls.
fn typing_footer(ui: &mut Ui, state: &State, (done, total): (usize, usize), focus: Focus, out: &mut Out) {
    const STOP: f32 = 80.0;
    let width = ui.available_width();
    let top = ui.cursor().top();
    let column = Rect::from_min_size(pos2(ui.cursor().left(), top), vec2(width - STOP - 18.0, 200.0));
    let mut col = ui.new_child(UiBuilder::new().id_salt("typetext-progress").max_rect(column));
    col.spacing_mut().item_spacing.y = 0.0;
    let (line, _) = col.allocate_exact_size(vec2(column.width(), 18.0), Sense::hover());
    let painter = col.painter();
    painter.text(line.left_center(), Align2::LEFT_CENTER, tr("Typing on Mac…"), theme::body(13.5), theme::TEXT);
    let progress = format!("{} / {}", number(done), number(total));
    painter.text(line.right_center(), Align2::RIGHT_CENTER, progress, theme::mono(12.5), theme::TEXT_DIM);
    col.add_space(8.0);
    let (bar, _) = col.allocate_exact_size(vec2(column.width(), 6.0), Sense::hover());
    col.painter().rect_filled(bar, CornerRadius::same(3), theme::CARD_OUTLINE);
    let part = if total == 0 { 1.0 } else { (done as f32 / total as f32).clamp(0.0, 1.0) };
    let filled = Rect::from_min_size(bar.min, vec2(bar.width() * part, bar.height()));
    col.painter().rect_filled(filled, CornerRadius::same(3), theme::SELECTED_EDGE);
    col.add_space(8.0);
    col.horizontal_wrapped(|ui| {
        ui.spacing_mut().item_spacing = vec2(4.0, 4.0);
        caption(ui, tr("Leave the Mac idle. To stop, press"), 12.0, theme::TEXT_FAINT);
        ui.add(widgets::Key("Esc"));
        caption(ui, "or", 12.0, theme::TEXT_FAINT);
        ui.add(widgets::Key(state.release_name));
    });
    let height = col.min_rect().height().max(theme::BUTTON_HEIGHT);
    let (rect, _) = ui.allocate_exact_size(vec2(width, height), Sense::hover());
    let button = Rect::from_min_size(
        pos2(rect.right() - STOP, rect.center().y - theme::BUTTON_HEIGHT / 2.0),
        vec2(STOP, theme::BUTTON_HEIGHT),
    );
    let stop = ui.put(button, Button::new(tr("Stop")).width(STOP));
    ring(ui, stop.rect, focus, stop.has_focus());
    remember(ui, tr("Stop"), stop.rect);
    if stop.clicked() {
        out.commands.push(Command::TypeText(false));
    }
}

/// Show the outcome, retry and completion actions.
fn finished_footer(ui: &mut Ui, form: &mut Form, finished: (usize, usize, bool, End), focus: Focus, out: &mut Out) {
    let (done, total, enter, end) = finished;
    let (fill, icon, text) = match end {
        End::Done => {
            let enter = if enter { tr(" and Return") } else { "" };
            (theme::SUCCESS, icons::CHECK, message("Done — typed {0}{1}", &[&count(total, SYMBOLS), &enter]))
        }
        End::Stopped => {
            (theme::WARNING, icons::PAUSE, message("Stopped — typed {0} {1}", &[&number(done), &of(total)]))
        }
        End::Lost => {
            (theme::ERROR, icons::BLUETOOTH_OFF, message("Disconnected — typed {0} {1}", &[&number(done), &of(total)]))
        }
    };
    let (enter, ctrl_enter) = enter_pressed(ui);
    let nothing_focused = ui.memory(|m| m.focused()).is_none();
    ui.horizontal(|ui| {
        ui.set_min_height(theme::BUTTON_HEIGHT);
        ui.spacing_mut().item_spacing.x = 12.0;
        let (badge, _) = ui.allocate_exact_size(Vec2::splat(24.0), Sense::hover());
        ui.painter().circle_filled(badge.center(), 12.0, fill);
        widgets::paint_icon(ui, badge.center(), icon, 15.0, theme::HEADER_EDGE);
        caption(ui, &text, theme::BODY, theme::TEXT);
        remember(ui, "result", badge);
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            ui.spacing_mut().item_spacing.x = 8.0;
            let close = ui.add(Button::new(tr("Done")).suggested());
            ring(ui, close.rect, focus, close.has_focus());
            remember(ui, tr("Done"), close.rect);
            let again = ui.add(Button::new(tr("Try again")));
            ring(ui, again.rect, focus, again.has_focus());
            remember(ui, tr("Try again"), again.rect);
            if close.clicked() || ctrl_enter || (enter && nothing_focused) {
                out.close = true;
            }
            if again.clicked() {
                form.progress = Progress::Editing;
            }
        });
    });
}

/// Ignore repeated Enter events from the key that opened the dialog.
fn enter_pressed(ui: &Ui) -> (bool, bool) {
    ui.input(|i| {
        let pressed = |ctrl: bool| {
            i.events.iter().any(|e| match e {
                Event::Key { key: Key::Enter, pressed: true, repeat: false, modifiers, .. } => {
                    if ctrl {
                        modifiers.command_only()
                    } else {
                        modifiers.is_none()
                    }
                }
                _ => false,
            })
        };
        (pressed(false), pressed(true))
    })
}

/// Show keyboard focus and reveal controls as focus changes.
#[derive(Clone, Copy)]
struct Focus {
    keyboard: bool,
    moved: bool,
}

impl Focus {
    /// Track keyboard navigation and the previous focus in egui memory.
    fn read(ui: &Ui) -> Focus {
        let id = Id::unique("typetext-focus");
        let (keyboard, before) = ui.data(|d| d.get_temp::<(bool, Option<Id>)>(id)).unwrap_or_default();
        let keyboard = keyboard_used(ui, keyboard);
        let focused = ui.memory(|m| m.focused());
        ui.data_mut(|d| d.insert_temp(id, (keyboard, focused)));
        Focus { keyboard, moved: focused != before }
    }
}

/// Arrows and Tab enter keyboard navigation. Pointer input leaves it.
fn keyboard_used(ui: &Ui, keyboard: bool) -> bool {
    let (keys, pointer) = ui.input(|i| {
        let moves =
            |key: &Key| matches!(key, Key::Tab | Key::ArrowUp | Key::ArrowDown | Key::ArrowLeft | Key::ArrowRight);
        let keys = i.events.iter().any(|e| matches!(e, Event::Key { key, pressed: true, .. } if moves(key)));
        (keys, i.pointer.any_pressed())
    });
    (keyboard || keys) && !pointer
}

/// Highlight the focused region and scroll newly focused controls into view.
fn ring(ui: &Ui, rect: Rect, focus: Focus, focused: bool) {
    if focus.keyboard && focused {
        let stroke = Stroke::new(2.0, theme::SELECTED_EDGE.gamma_multiply(0.85));
        ui.painter().rect_stroke(rect.expand(2.0), CornerRadius::same(10), stroke, StrokeKind::Outside);
        if focus.moved {
            ui.scroll_to_rect(rect, None);
        }
    }
}

/// Record widget geometry for the next test frame.
fn remember(ui: &Ui, name: &str, rect: Rect) {
    if cfg!(test) {
        ui.data_mut(|d| d.insert_temp(Id::unique(("typetext-rect", name)), rect));
    }
}

// Formatting.

/// Group thousands with nonbreaking spaces.
fn number(n: usize) -> String {
    let digits = n.to_string();
    let mut out = String::new();
    for (i, c) in digits.chars().enumerate() {
        if i > 0 && (digits.len() - i).is_multiple_of(3) {
            out.push(crate::metrics::NBSP);
        }
        out.push(c);
    }
    out
}

/// Use the singular only for one.
fn count(n: usize, forms: [&str; 2]) -> String {
    let form = if n == 1 { forms[0] } else { forms[1] };
    format!("{} {}", number(n), tr(form))
}

/// Format the total in a progress message.
fn of(n: usize) -> String {
    message("of {0}", &[&count(n, SYMBOLS)])
}

/// Estimate typing duration in seconds or minutes.
fn seconds(d: Duration) -> String {
    let s = d.as_secs_f64();
    if s < 10.0 {
        format!("{:.1} s", s.max(0.1))
    } else if s < 60.0 {
        format!("{} s", s.round())
    } else {
        let s = s.round() as u64;
        format!("{} min {} s", s / 60, s % 60)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::settings;
    use crate::typer::tests::replay;
    use egui::{Modifiers, PointerButton, Pos2, RawInput};

    const SCREEN: Vec2 = vec2(1440.0, 856.0);

    /// Run the dialog independently and simulate App responses to typing commands.
    struct Window {
        ctx: egui::Context,
        time: f64,
        form: Form,
        layouts: Vec<&'static MacLayout>,
        online: bool,
        open: bool,
        /// Most recently submitted plan.
        typed: Option<Plan>,
    }

    impl Window {
        fn new(text: &str) -> Window {
            let ctx = egui::Context::default();
            theme::install(&ctx);
            let layouts = settings::mac_layouts(settings::Options::default().mac_layouts);
            let mut w =
                Window { ctx, time: 0.0, form: Form::default(), layouts, online: true, open: true, typed: None };
            w.form.load(text.to_string());
            for _ in 0..3 {
                w.frame(vec![]); // Allow layout to settle.
            }
            w
        }

        /// Simulate a visible dialog or the menu frame before it opened.
        fn run(&mut self, events: Vec<Event>, shown: bool) -> Vec<Command> {
            self.time += 0.1;
            let input = RawInput {
                screen_rect: Some(Rect::from_min_size(Pos2::ZERO, SCREEN)),
                time: Some(self.time),
                events,
                ..Default::default()
            };
            let state = State {
                layouts: &self.layouts,
                keyboard_type: "ansi",
                release_name: "Right Ctrl",
                online: self.online,
                busy: false,
            };
            let (mut commands, mut close) = (Vec::new(), false);
            let form = &mut self.form;
            let _ = self.ctx.run_ui(input, |ui| {
                if shown {
                    let shown = show(ui.ctx(), form, &state);
                    (commands, close) = (shown.inner, shown.close);
                }
            });
            for command in &commands {
                match *command {
                    Command::TypeText(true) => {
                        let plan = self.form.plan(&self.layouts, "ansi").expect("Text is ready");
                        self.form.progress = Progress::Typing { done: 0, total: plan.total };
                        self.typed = Some(plan);
                    }
                    Command::TypeText(false) => {
                        if let Progress::Typing { done, total } = self.form.progress {
                            self.form.progress = Progress::Finished { done, total, enter: false, end: End::Stopped };
                        }
                    }
                    _ => {}
                }
            }
            self.open &= !close;
            commands
        }

        fn frame(&mut self, events: Vec<Event>) -> Vec<Command> {
            self.run(events, true)
        }

        fn key(&mut self, key: Key, modifiers: Modifiers) -> Vec<Command> {
            let event = |pressed| Event::Key { key, physical_key: None, pressed, repeat: false, modifiers };
            let commands = self.frame(vec![event(true), event(false)]);
            self.frame(vec![]);
            commands
        }

        fn press(&mut self, key: Key) -> Vec<Command> {
            self.key(key, Modifiers::NONE)
        }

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

        /// Locate a labeled control in the previous frame.
        fn rect(&self, name: &str) -> Option<Rect> {
            self.ctx.data(|d| d.get_temp::<Rect>(Id::unique(("typetext-rect", name))))
        }

        /// Recenter after height changes before clicking by label.
        fn click_on(&mut self, name: &str) -> Vec<Command> {
            for _ in 0..3 {
                self.frame(vec![]);
            }
            let rect = self.rect(name).unwrap_or_else(|| panic!("“{name}” missing from window"));
            self.click(rect.center())
        }

        /// Replay the latest plan to reconstruct Mac text.
        fn on_mac(&self) -> String {
            let (current, other) = self.form.layouts(&self.layouts);
            replay(self.typed.as_ref().expect("Typing started"), [current, other.unwrap_or(current)], "ansi")
        }

        /// Complete the plan normally.
        fn finish(&mut self) {
            let total = self.typed.as_ref().map_or(0, |p| p.total);
            self.form.progress = Progress::Finished { done: total, total, enter: self.form.enter, end: End::Done };
            self.frame(vec![]);
        }
    }

    /// Verify English, Russian and mixed clipboard input starting in ABC.
    #[test]
    fn english_russian_mixed() {
        let texts = [
            ("Hello, world!", 0),
            ("Привет, мир! Ёлка, ёж.", 2),
            ("Hello, мир! ok", 2),
            ("«Ёлки» — не café…", 2),
            ("git commit -m \"Сборка 4182 готова\"\n", 2),
        ];
        for (text, switches) in texts {
            let mut w = Window::new(text);
            assert_eq!(w.press(Key::Enter), [Command::TypeText(true)], "{text:?}");
            assert_eq!(w.on_mac(), text);
            assert_eq!(w.typed.as_ref().unwrap().switches, switches, "{text:?}");
            assert_eq!(w.form.progress, Progress::Typing { done: 0, total: text.chars().count() });
            w.frame(vec![]);
            assert!(w.rect("Stop").is_some(), "{text:?}: Stop available while typing");
            assert!(w.open);
        }
    }

    /// Start in Russian and switch temporarily for English words.
    #[test]
    fn russian_layout_now() {
        let mut w = Window::new("Привет, world");
        let layouts = w.rect("layouts").unwrap();
        w.click(layouts.right_center() - vec2(30.0, 0.0));
        assert_eq!(w.form.current, 1, "Second tab selects Russian – PC");
        assert_eq!(w.press(Key::Enter), [Command::TypeText(true)]);
        assert_eq!(w.on_mac(), "Привет, world");
        assert_eq!(w.typed.as_ref().unwrap().switches, 2);
    }

    /// Warn when automatic switching is disabled and type only supported characters.
    #[test]
    fn without_switching() {
        let mut w = Window::new("Hello, мир");
        assert!(w.rect("2 layout switches — \u{e070}\u{a0}Space").is_some(), "Switch to Russian and back");
        w.click_on("Switch input sources automatically");
        assert!(!w.form.switch);
        assert!(w.rect("Mixed languages. Enable automatic switching.").is_some());
        assert_eq!(w.press(Key::Enter), [Command::TypeText(true)]);
        assert_eq!(w.on_mac(), "Hello, ");
    }

    /// Check optional Return and Ctrl+Enter from the editor.
    #[test]
    fn return_and_ctrl_enter() {
        let mut w = Window::new("ls -la ~/проект");
        w.click_on("Press Return at the end");
        assert!(w.form.enter);
        w.click_on("text");
        assert!(w.ctx.memory(|m| m.has_focus(field_id())), "Text field focused");
        assert!(w.press(Key::Enter).is_empty(), "Enter inserts a newline in the text field");
        assert_eq!(w.form.text, "ls -la ~/проект\n");
        assert_eq!(w.key(Key::Enter, Modifiers::COMMAND), [Command::TypeText(true)]);
        assert_eq!(w.on_mac(), "ls -la ~/проект\n\n", "Field newline and final Return");
        w.finish();
        assert!(w.rect("result").is_some(), "Done includes Return");
        // Editing re-enables Type.
        w.click_on("text");
        w.frame(vec![Event::Text("я".into())]);
        assert_eq!(w.form.progress, Progress::Editing);
        assert!(w.form.text.contains('я'));
    }

    /// A held Enter from the menu must not trigger typing.
    #[test]
    fn held_enter_does_not_start() {
        let mut w = Window::new("password");
        let enter = |pressed, repeat| Event::Key {
            key: Key::Enter,
            physical_key: None,
            pressed,
            repeat,
            modifiers: Modifiers::NONE,
        };
        w.run(vec![enter(true, false)], false); // The menu consumed the initial press.
        assert!(w.frame(vec![enter(true, true), enter(true, true)]).is_empty(), "Ignore repeated keydown");
        assert!(w.frame(vec![enter(false, false)]).is_empty());
        assert_eq!(w.frame(vec![enter(true, false)]), [Command::TypeText(true)], "New key press");
    }

    /// Dismissal interrupts active typing before closing the dialog. Retry returns to editing.
    #[test]
    fn stop_and_close() {
        let mut w = Window::new("Hello");
        w.press(Key::Enter);
        assert_eq!(w.press(Key::Escape), [Command::TypeText(false)]);
        assert!(w.open, "Esc stops typing and leaves the dialog open");
        assert!(matches!(w.form.progress, Progress::Finished { end: End::Stopped, .. }));
        w.click_on("Try again");
        assert_eq!(w.form.progress, Progress::Editing);
        assert_eq!(w.click_on("Type"), [Command::TypeText(true)]);
        assert_eq!(w.click(pos2(40.0, 40.0)), [Command::TypeText(false)], "Click outside to stop");
        assert!(w.open);
        w.press(Key::Escape);
        assert!(!w.open, "Esc closes the idle dialog");
        // Done closes the dialog after completion.
        let mut w = Window::new("Hello");
        w.press(Key::Enter);
        w.frame(vec![]);
        w.click_on("Stop");
        assert!(matches!(w.form.progress, Progress::Finished { end: End::Stopped, .. }));
        w.click_on("Done");
        assert!(!w.open);
    }

    /// Disable typing without a connection, text or supported characters.
    #[test]
    fn nothing_to_type() {
        let mut w = Window::new("Hello");
        w.online = false;
        w.frame(vec![]);
        assert!(w.press(Key::Enter).is_empty(), "Mac disconnected");
        assert!(w.rect("Mac disconnected").is_some());
        let mut w = Window::new("");
        assert!(w.ctx.memory(|m| m.has_focus(field_id())), "Empty clipboard focuses the field");
        assert!(w.key(Key::Enter, Modifiers::COMMAND).is_empty());
        let mut w = Window::new("₽→");
        assert!(w.press(Key::Enter).is_empty(), "Nothing to type");
        let mut text = String::new();
        let _ = w.ctx.run_ui(RawInput::default(), |ui| text = skipped(ui, &['₽', '→']));
        assert!(text.starts_with("Skipping 2 characters"), "{text}");
        assert!(w.rect(&text).is_some(), "{text}");
        let _ = w.ctx.run_ui(RawInput::default(), |ui| text = skipped(ui, &['→']));
        assert_eq!(text.split(':').next(), Some("Skipping 1 character"));
    }

    #[test]
    fn words() {
        assert_eq!(count(1, SYMBOLS), "1 character");
        assert_eq!(count(3, SYMBOLS), "3 characters");
        assert_eq!(count(11, SYMBOLS), "11 characters");
        assert_eq!(count(21, SYMBOLS), "21 characters");
        assert_eq!(count(20_000, SYMBOLS), "20\u{a0}000 characters");
        assert_eq!(
            (of(21), of(70), of(11)),
            ("of 21 characters".into(), "of 70 characters".into(), "of 11 characters".into())
        );
        assert_eq!(seconds(Duration::from_millis(30)), "0.1 s");
        assert_eq!(seconds(Duration::from_millis(3460)), "3.5 s");
        assert_eq!(seconds(Duration::from_secs(42)), "42 s");
        assert_eq!(seconds(Duration::from_secs(125)), "2 min 5 s");
        let mut form = Form::default();
        form.load("ё".repeat(MAX_TEXT + 5));
        assert_eq!((form.text.chars().count(), form.clipped), (MAX_TEXT, Some(MAX_TEXT + 5)));
    }

    #[test]
    fn text_in_font() {
        let ctx = egui::Context::default();
        theme::install(&ctx);
        let _ = ctx.run_ui(RawInput::default(), |_| {});
        ctx.fonts_mut(|fonts| {
            for text in
                [tr(INTRO), tr(CAPS_LOCK), "≈ 3.5 s · 2 layout switches — \u{e070} Space · Typing on Mac… 12 / 70"]
            {
                assert!(fonts.has_glyphs(&theme::body(theme::SMALL), text), "{text}");
            }
            assert!(fonts.has_glyphs(&theme::mono(13.5), "Привет, ёжик — «ёлки» „лапки“ café… №{}[]|~"));
        });
    }
}
