//! Movable egui dialogs over a dimmed video surface. While open they keep all input local. Escape, a backdrop
//! click or the close button dismisses them. Settings supplies its own title bar.
//!
//! Drag empty space to see the video underneath. Remember each dialog position for this session.

use crate::i18n::tr;
use egui::{
    Align, Align2, Color32, Frame, Id, Label, Layout, Margin, Rect, RichText, Sense, Shadow, Stroke, Ui, UiBuilder,
    Vec2, pos2, vec2,
};

use super::{icons, theme, widgets};

const SHADOW: Shadow = Shadow { offset: [0, 30], blur: 80, spread: 0, color: Color32::from_black_alpha(140) };
/// Keep the top reachable and at least this much visible along the other edges.
const KEEP: Vec2 = vec2(160.0, 64.0);

/// Content result and close request.
pub struct Shown<R> {
    pub inner: R,
    pub close: bool,
}

/// Fit the requested width to the window and scroll tall content.
pub fn show<R>(ctx: &egui::Context, id: &str, title: &str, width: f32, content: impl FnOnce(&mut Ui) -> R) -> Shown<R> {
    let margin = Margin { left: 24, right: 14, top: 14, bottom: 22 };
    let frame = Frame::new()
        .fill(theme::SURFACE)
        .stroke(Stroke::new(1.0, theme::EDGE))
        .corner_radius(theme::RADIUS_DIALOG)
        .shadow(SHADOW)
        .inner_margin(margin);
    let screen = ctx.content_rect();
    let width = width.min(screen.width() - 2.0 * theme::MARGIN - margin.sum().x);
    // Subtract the title and both sets of margins.
    let height = screen.height() - 2.0 * theme::MARGIN - margin.sum().y - theme::BUTTON_HEIGHT - 4.0;
    let modal = modal(ctx, id, frame, |ui| {
        ui.set_width(width);
        let close = ui
            .horizontal(|ui| {
                // The title is a drag handle.
                let title = RichText::new(title).font(theme::bold(theme::TITLE)).color(theme::TEXT);
                ui.add(Label::new(title).selectable(false));
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    ui.add(widgets::IconButton::new(icons::X)).on_hover_text(tr("Close — Esc")).clicked()
                })
                .inner
            })
            .inner;
        ui.add_space(4.0);
        // Allocate the full height independently of egui’s previous-frame size so the scroll area can grow.
        // Reserve a separate scrollbar inset.
        let room = Rect::from_min_size(ui.cursor().min, vec2(width, height.max(120.0)));
        let inner = ui
            .scope_builder(UiBuilder::new().max_rect(room), |ui| {
                egui::ScrollArea::vertical()
                    .max_height(room.height())
                    .show(ui, |ui| {
                        ui.set_width(width - 10.0);
                        content(ui)
                    })
                    .inner
            })
            .inner;
        (inner, close)
    });
    let close = modal.should_close();
    let (inner, button) = modal.inner;
    Shown { inner, close: close || button }
}

/// Let the caller supply a complete layout and close control within the available space.
pub fn bare<R>(ctx: &egui::Context, id: &str, size: Vec2, content: impl FnOnce(&mut Ui) -> (R, bool)) -> Shown<R> {
    let frame = Frame::new()
        .fill(theme::SURFACE)
        .stroke(Stroke::new(1.0, theme::EDGE))
        .corner_radius(theme::RADIUS_DIALOG)
        .shadow(SHADOW);
    let room = ctx.content_rect().size() - Vec2::splat(2.0 * theme::MARGIN + 2.0);
    let size = size.min(room).max(Vec2::splat(120.0));
    let modal = modal(ctx, id, frame, |ui| {
        ui.set_min_size(size);
        ui.set_max_size(size);
        content(ui)
    });
    let close = modal.should_close();
    let (inner, button) = modal.inner;
    Shown { inner, close: close || button }
}

/// Offset from the window center and optional drag origin.
#[derive(Clone, Copy, Default)]
struct Place {
    offset: Vec2,
    /// Only record the origin when the drag starts on the backdrop of the dialog.
    grab: Option<Vec2>,
}

/// Center the modal until the user moves it.
fn modal<R>(ctx: &egui::Context, id: &str, frame: Frame, content: impl FnOnce(&mut Ui) -> R) -> egui::ModalResponse<R> {
    let id = Id::unique(id);
    let (place_id, grip) = (id.with("place"), id.with("grip"));
    let mut place: Place = ctx.data(|d| d.get_temp(place_id)).unwrap_or_default();
    let screen = ctx.content_rect();
    let size = ctx.memory(|m| m.area_rect(id)).map_or(Vec2::ZERO, |r| r.size());
    // Update position before drawing to avoid a frame of lag.
    if let Some(start) = place.grab
        && ctx.is_being_dragged(grip)
    {
        let moved = ctx.input(|i| i.pointer.total_drag_delta()).unwrap_or_default();
        place.offset = keep(start + moved, size, screen);
    }
    let offset = keep(place.offset, size, screen);
    let margin = frame.total_margin();
    let area = egui::Modal::default_area(id).anchor(Align2::CENTER_CENTER, offset).constrain(false);
    let modal = egui::Modal::new(id).area(area).backdrop_color(theme::BACKDROP).frame(frame).show(ctx, |ui| {
        // Controls handle their own input above the drag surface.
        let response = ui.interact(ui.max_rect() + margin, grip, Sense::CLICK | Sense::DRAG);
        if response.is_pointer_button_down_on() && ui.input(|i| i.pointer.any_pressed()) {
            place.grab = on_itself(ui.ctx(), grip).then_some(offset);
        }
        content(ui)
    });
    if !ctx.input(|i| i.pointer.any_down()) {
        place.grab = None;
    }
    ctx.data_mut(|d| d.insert_temp(place_id, place));
    modal
}

/// Start a drag only when the grip owns the press. Dragging off a button cancels the click without moving the
/// dialog.
fn on_itself(ctx: &egui::Context, grip: Id) -> bool {
    let hovered = ctx.interaction_snapshot(|s| s.hovered.clone());
    hovered.contains(&grip)
        && hovered.iter().all(|&id| id == grip || ctx.read_response(id).is_none_or(|r| !r.sense.interactive()))
}

/// Clamp the offset so the top stays accessible and KEEP remains visible.
fn keep(offset: Vec2, size: Vec2, screen: Rect) -> Vec2 {
    // Top left when centered.
    let centered = screen.center() - size / 2.0;
    let min = pos2(screen.left() - size.x + KEEP.x, screen.top()) - centered;
    let max = pos2(screen.right() - KEEP.x, screen.bottom() - KEEP.y) - centered;
    vec2(offset.x.clamp(min.x, max.x.max(min.x)), offset.y.clamp(min.y, max.y.max(min.y)))
}

#[cfg(test)]
mod tests {
    use super::*;
    use egui::{Event, PointerButton, Pos2, RawInput};

    const SCREEN: Vec2 = vec2(1280.0, 800.0);

    /// Render the About dialog one frame at a time.
    struct Test {
        ctx: egui::Context,
        time: f64,
        /// Last button bounds and click count.
        button: Rect,
        clicks: usize,
    }

    impl Test {
        fn new() -> Test {
            let ctx = egui::Context::default();
            theme::install(&ctx);
            let mut test = Test { ctx, time: 0.0, button: Rect::NOTHING, clicks: 0 };
            for _ in 0..3 {
                test.frame(vec![]);
            }
            test
        }

        /// Return dialog bounds after processing a frame.
        fn frame(&mut self, events: Vec<Event>) -> Rect {
            self.time += 0.1;
            let input = RawInput {
                screen_rect: Some(Rect::from_min_size(Pos2::ZERO, SCREEN)),
                time: Some(self.time),
                events,
                ..Default::default()
            };
            let mut button = (Rect::NOTHING, false);
            let _ = self.ctx.run_ui(input, |ui| {
                let shown = show(ui.ctx(), "test", "About bluekvm", 460.0, |ui| {
                    ui.add_space(200.0);
                    let response = ui.add(widgets::Button::new("Button"));
                    (response.rect, response.clicked())
                });
                button = shown.inner;
            });
            self.button = button.0;
            self.clicks += usize::from(button.1);
            self.ctx.memory(|m| m.area_rect(Id::unique("test"))).unwrap()
        }

        /// Simulate a complete pointer drag and return final bounds.
        fn drag(&mut self, from: Pos2, to: Pos2) -> Rect {
            self.frame(vec![Event::PointerMoved(from)]);
            self.frame(vec![press(from, true)]);
            for k in 1..=4 {
                self.frame(vec![Event::PointerMoved(from + (to - from) * k as f32 / 4.0)]);
            }
            self.frame(vec![press(to, false)]);
            self.frame(vec![])
        }
    }

    fn press(pos: Pos2, pressed: bool) -> Event {
        Event::PointerButton { pos, button: PointerButton::Primary, pressed, modifiers: Default::default() }
    }

    #[test]
    fn dragged_by_empty_place() {
        let mut test = Test::new();
        let rect = test.frame(vec![]);
        let middle = Rect::from_min_size(Pos2::ZERO, SCREEN).center();
        assert!((rect.center() - middle).length() < 1.0, "Centered at {rect:?}");
        // Dragging the title moves the dialog.
        let title = rect.left_top() + vec2(60.0, 30.0);
        let moved = test.drag(title, title + vec2(-200.0, 120.0));
        assert!((moved.min - rect.min - vec2(-200.0, 120.0)).length() < 1.0, "{rect:?} → {moved:?}");
        // Dragging off a button cancels its action without moving the dialog.
        let button = test.button.center();
        assert!(moved.contains(button), "{button:?}");
        test.frame(vec![Event::PointerMoved(button)]);
        test.frame(vec![press(button, true)]);
        test.frame(vec![press(button, false)]);
        assert_eq!(test.clicks, 1, "Button did not activate");
        let still = test.drag(button, button + vec2(150.0, 0.0));
        assert_eq!(still.min, moved.min, "Drag from the button");
        assert_eq!(test.clicks, 1, "Dragging off the button cancels the click");
        // Keep a handle reachable even after a long drag.
        let title = still.left_top() + vec2(60.0, 30.0);
        let far = test.drag(title, title + vec2(3000.0, -3000.0));
        assert!(far.top().abs() < 1.0, "{far:?}");
        assert!((far.left() - (SCREEN.x - KEEP.x)).abs() < 1.0, "{far:?}");
    }

    #[test]
    fn stays_reachable() {
        let screen = Rect::from_min_size(Pos2::ZERO, vec2(1000.0, 700.0));
        let size = vec2(600.0, 500.0);
        assert_eq!(keep(Vec2::ZERO, size, screen), Vec2::ZERO);
        let place = |offset| Rect::from_center_size(screen.center() + keep(offset, size, screen), size);
        let left = place(vec2(-5000.0, 0.0));
        assert_eq!(left.right(), KEEP.x);
        let down = place(vec2(0.0, 5000.0));
        assert_eq!(down.top(), screen.bottom() - KEEP.y);
        assert_eq!(place(vec2(0.0, -5000.0)).top(), 0.0);
    }
}
