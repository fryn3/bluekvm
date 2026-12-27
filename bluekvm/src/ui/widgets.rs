//! Shared controls using the desktop theme and Lucide icon font.

use std::sync::Arc;

use egui::{
    Align2, Color32, CornerRadius, Frame, Galley, InnerResponse, Margin, Pos2, Rect, Response, RichText, Sense, Stroke,
    Ui, Vec2, Widget, pos2, vec2,
};

use super::{icons, theme};

/// Center a glyph.
pub fn paint_icon(ui: &Ui, center: Pos2, icon: &str, size: f32, color: Color32) {
    ui.painter().text(center, Align2::CENTER_CENTER, icon, icons::font(size), color);
}

/// Paint an accent border with a variable-strength inner glow.
pub fn paint_glow(ui: &Ui, rect: Rect, strength: f32) {
    if strength <= 0.0 {
        return;
    }
    // Fade from the outer edge to the inner rectangle.
    let depth = 48.0f32.min(rect.width() / 2.0).min(rect.height() / 2.0);
    let inner = rect.shrink(depth);
    let glow = theme::ACCENT.gamma_multiply(0.22 * strength);
    let mut mesh = egui::Mesh::default();
    for p in [rect.left_top(), rect.right_top(), rect.right_bottom(), rect.left_bottom()] {
        mesh.colored_vertex(p, glow);
    }
    for p in [inner.left_top(), inner.right_top(), inner.right_bottom(), inner.left_bottom()] {
        mesh.colored_vertex(p, Color32::TRANSPARENT);
    }
    for k in 0..4 {
        let next = (k + 1) % 4;
        mesh.add_triangle(k, next, 4 + next);
        mesh.add_triangle(k, 4 + next, 4 + k);
    }
    let painter = ui.painter();
    painter.add(mesh);
    let edge = Stroke::new(3.0, theme::ACCENT.gamma_multiply(strength));
    painter.rect_stroke(rect, 0.0, edge, egui::StrokeKind::Inside);
}

/// Square inline icon.
pub fn icon(ui: &mut Ui, icon: &str, size: f32, color: Color32) -> Response {
    let (rect, response) = ui.allocate_exact_size(Vec2::splat(size), Sense::hover());
    paint_icon(ui, rect.center(), icon, size, color);
    response
}

/// Single-line label.
fn galley(ui: &Ui, text: &str, font: egui::FontId, color: Color32) -> Arc<Galley> {
    ui.painter().layout_no_wrap(text.to_owned(), font, color)
}

/// Center an optional icon and label together.
fn paint_label(ui: &Ui, rect: Rect, icon: Option<&str>, text: &Arc<Galley>, color: Color32) {
    const ICON: f32 = 16.0;
    let icon_w = if icon.is_some() { ICON + 6.0 } else { 0.0 };
    let left = rect.center().x - (icon_w + text.size().x) / 2.0;
    if let Some(i) = icon {
        paint_icon(ui, pos2(left + ICON / 2.0, rect.center().y), i, ICON, color);
    }
    let pos = pos2(left + icon_w, rect.center().y - text.size().y / 2.0);
    ui.painter().galley(pos, text.clone(), color);
}

/// Accent the enabled switch.
pub struct Switch<'a>(pub &'a mut bool);

impl Switch<'_> {
    pub const SIZE: Vec2 = vec2(40.0, 23.0);

    /// Interpolate the thumb from off to on.
    pub fn paint(ui: &Ui, rect: Rect, t: f32, hovered: bool) {
        let off = if hovered { theme::TRACK_HOVER } else { theme::TRACK };
        let painter = ui.painter();
        painter.rect_filled(rect, CornerRadius::same(12), off.lerp_to_gamma(theme::ACCENT, t));
        let r = 8.5;
        let x = egui::lerp(rect.left() + 3.0 + r..=rect.right() - 3.0 - r, t);
        painter.circle_filled(pos2(x, rect.center().y), r, Color32::WHITE);
    }
}

impl Widget for Switch<'_> {
    fn ui(self, ui: &mut Ui) -> Response {
        let (rect, mut response) = ui.allocate_exact_size(Self::SIZE, Sense::click());
        if response.clicked() {
            *self.0 = !*self.0;
            response.mark_changed();
        }
        let t = ui.ctx().animate_bool_responsive(response.id, *self.0);
        Self::paint(ui, rect, t, response.hovered());
        response
    }
}

/// A segment has an optional leading icon and can highlight Control in blue.
#[derive(Clone, Copy)]
pub struct Segment<'a> {
    pub label: &'a str,
    pub icon: Option<&'a str>,
    pub accent: bool,
}

impl<'a> Segment<'a> {
    pub fn new(label: &'a str) -> Segment<'a> {
        Segment { label, icon: None, accent: false }
    }

    pub fn icon(self, icon: &'a str) -> Segment<'a> {
        Segment { icon: Some(icon), ..self }
    }

    pub fn accent(self) -> Segment<'a> {
        Segment { accent: true, ..self }
    }
}

/// Single-selection group. Report changes through the egui response.
pub struct Segments<'a> {
    selected: &'a mut usize,
    items: &'a [Segment<'a>],
    width: Option<f32>,
    flat: bool,
    focusable: bool,
}

impl<'a> Segments<'a> {
    /// Padding and spacing.
    const INSET: f32 = 3.0;
    const SPACING: f32 = 2.0;

    pub fn new(selected: &'a mut usize, items: &'a [Segment<'a>]) -> Segments<'a> {
        Segments { selected, items, width: None, flat: false, focusable: true }
    }

    /// Use equal widths when constrained or fit individual labels.
    pub fn width(self, width: f32) -> Segments<'a> {
        Segments { width: Some(width), ..self }
    }

    /// Use a borderless dark track in the toolbar.
    pub fn flat(self) -> Segments<'a> {
        Segments { flat: true, ..self }
    }

    /// Delegate keyboard navigation to the enclosing settings row.
    pub fn without_focus(self) -> Segments<'a> {
        Segments { focusable: false, ..self }
    }

    fn font() -> egui::FontId {
        theme::body(13.0)
    }

    fn item_width(ui: &Ui, item: &Segment) -> f32 {
        let icon = if item.icon.is_some() { 22.0 } else { 0.0 };
        galley(ui, item.label, Self::font(), theme::TEXT).size().x + icon + 2.0 * theme::PAD
    }

    /// Measure natural width before choosing the row layout.
    pub fn natural_width(&self, ui: &Ui) -> f32 {
        let n = self.items.len() as f32;
        let items: f32 = self.items.iter().map(|i| Self::item_width(ui, i)).sum();
        items + 2.0 * Self::INSET + Self::SPACING * (n - 1.0).max(0.0)
    }
}

impl Widget for Segments<'_> {
    fn ui(self, ui: &mut Ui) -> Response {
        let n = self.items.len().max(1) as f32;
        let width = self.width.unwrap_or_else(|| self.natural_width(ui));
        let height = theme::SMALL_BUTTON_HEIGHT + 2.0 * Self::INSET;
        let (rect, mut response) = ui.allocate_exact_size(vec2(width, height), Sense::hover());
        let painter = ui.painter();
        let (trough, edge, chosen) = if self.flat {
            (Color32::from_black_alpha(71), Stroke::NONE, theme::PRESSED)
        } else {
            (theme::TROUGH, Stroke::new(1.0, theme::TROUGH_EDGE), theme::SEGMENT)
        };
        painter.rect(rect, CornerRadius::same(10), trough, edge, egui::StrokeKind::Inside);
        let inner = rect.shrink(Self::INSET);
        let even = (inner.width() - Self::SPACING * (n - 1.0)) / n;
        let mut x = inner.left();
        for (i, item) in self.items.iter().enumerate() {
            let w = if self.width.is_some() { even } else { Self::item_width(ui, item) };
            let cell = Rect::from_min_size(pos2(x, inner.top()), vec2(w, inner.height()));
            x += w + Self::SPACING;
            let sense = if self.focusable { Sense::click() } else { Sense::CLICK };
            let cell_response = ui.interact(cell, response.id.with(i), sense);
            if cell_response.clicked() && *self.selected != i {
                *self.selected = i;
                response.mark_changed();
            }
            let selected = *self.selected == i;
            let fill = match (selected, item.accent) {
                (true, true) => theme::ACCENT,
                (true, false) => chosen,
                _ if cell_response.hovered() => theme::BUTTON,
                _ => Color32::TRANSPARENT,
            };
            ui.painter().rect_filled(cell, CornerRadius::same(7), fill);
            let color = if selected || cell_response.hovered() { Color32::WHITE } else { theme::TEXT_DIM };
            let text = galley(ui, item.label, Self::font(), color);
            paint_label(ui, cell, item.icon, &text, color);
        }
        response
    }
}

/// Frame-free icon button with hover feedback.
pub struct IconButton<'a> {
    icon: &'a str,
    selected: bool,
    circle: bool,
    small: bool,
    icon_size: Option<f32>,
}

impl<'a> IconButton<'a> {
    pub fn new(icon: &'a str) -> IconButton<'a> {
        IconButton { icon, selected: false, circle: false, small: false, icon_size: None }
    }

    /// Keep the highlight while the popup is open.
    pub fn selected(self, selected: bool) -> IconButton<'a> {
        IconButton { selected, ..self }
    }

    /// Small circular window control.
    pub fn circle(self) -> IconButton<'a> {
        IconButton { circle: true, ..self }
    }

    /// Compact button for the mini window.
    pub fn small(self) -> IconButton<'a> {
        IconButton { small: true, ..self }
    }

    /// Compensate for differences in optical icon size.
    pub fn icon_size(self, size: f32) -> IconButton<'a> {
        IconButton { icon_size: Some(size), ..self }
    }
}

impl Widget for IconButton<'_> {
    fn ui(self, ui: &mut Ui) -> Response {
        let (size, icon, radius) = if self.circle {
            (24.0, 13.0, CornerRadius::same(12))
        } else if self.small {
            (theme::SMALL_BUTTON_HEIGHT, 16.0, CornerRadius::same(theme::RADIUS_BUTTON))
        } else {
            (theme::BUTTON_HEIGHT, theme::ICON_SIZE, CornerRadius::same(theme::RADIUS_BUTTON))
        };
        let icon = self.icon_size.unwrap_or(icon);
        let (rect, response) = ui.allocate_exact_size(Vec2::splat(size), Sense::click());
        let fill = if response.is_pointer_button_down_on() {
            theme::PRESSED
        } else if response.hovered() || self.selected {
            theme::HOVER
        } else if self.circle {
            theme::BUTTON
        } else {
            Color32::TRANSPARENT
        };
        ui.painter().rect_filled(rect, radius, fill);
        paint_icon(ui, rect.center(), self.icon, icon, theme::TEXT);
        response
    }
}

/// Labeled action with an optional icon and primary styling.
pub struct Button<'a> {
    text: &'a str,
    icon: Option<&'a str>,
    suggested: bool,
    width: Option<f32>,
}

impl<'a> Button<'a> {
    pub fn new(text: &'a str) -> Button<'a> {
        Button { text, icon: None, suggested: false, width: None }
    }

    pub fn icon(self, icon: &'a str) -> Button<'a> {
        Button { icon: Some(icon), ..self }
    }

    pub fn suggested(self) -> Button<'a> {
        Button { suggested: true, ..self }
    }

    /// Reserve a minimum width.
    pub fn width(self, width: f32) -> Button<'a> {
        Button { width: Some(width), ..self }
    }
}

impl Widget for Button<'_> {
    fn ui(self, ui: &mut Ui) -> Response {
        let color = if self.suggested { Color32::WHITE } else { theme::TEXT };
        let text = galley(ui, self.text, theme::bold(13.5), color);
        let icon = if self.icon.is_some() { 22.0 } else { 0.0 };
        let natural = text.size().x + icon + 2.0 * theme::PAD + 2.0;
        let size = vec2(natural.max(self.width.unwrap_or(0.0)), theme::BUTTON_HEIGHT);
        let (rect, response) = ui.allocate_exact_size(size, Sense::click());
        let pressed = response.is_pointer_button_down_on();
        let fill = match (self.suggested, pressed, response.hovered()) {
            (true, true, _) => theme::ACCENT.gamma_multiply(0.85),
            (true, false, true) => theme::ACCENT.lerp_to_gamma(Color32::WHITE, 0.1),
            (true, false, false) => theme::ACCENT,
            (false, true, _) => theme::PRESSED,
            (false, false, true) => theme::HOVER,
            (false, false, false) => theme::BUTTON,
        };
        ui.painter().rect_filled(rect, CornerRadius::same(9), fill);
        paint_label(ui, rect, self.icon, &text, color);
        response
    }
}

/// Draw a keycap with a visible lower edge.
pub struct Key<'a>(pub &'a str);

impl Widget for Key<'_> {
    fn ui(self, ui: &mut Ui) -> Response {
        let text = galley(ui, self.0, theme::mono(12.0), theme::TEXT);
        let size = vec2((text.size().x + 14.0).max(24.0), 24.0);
        let (rect, response) = ui.allocate_exact_size(size, Sense::hover());
        paint_key(ui, rect, self.0, theme::TEXT);
        response
    }
}

/// Paint a keycap into existing bounds without changing layout.
pub fn paint_key(ui: &Ui, rect: Rect, label: &str, color: Color32) {
    let text = galley(ui, label, theme::mono(12.0), color);
    let painter = ui.painter();
    let radius = CornerRadius::same(theme::RADIUS_KEY);
    painter.rect_filled(rect, radius, theme::KEYCAP_EDGE);
    let top = Rect::from_min_max(rect.min + vec2(1.0, 1.0), rect.max - vec2(1.0, 2.0));
    painter.rect_filled(top, CornerRadius::same(theme::RADIUS_KEY - 1), theme::KEYCAP);
    painter.galley(top.center() - text.size() / 2.0, text, color);
}

/// Show a key sequence alongside its action.
pub fn key_hints(ui: &mut Ui, hints: &[(&[&str], &str)]) {
    ui.horizontal_wrapped(|ui| {
        ui.spacing_mut().item_spacing.x = 4.0;
        for (n, (keys, what)) in hints.iter().enumerate() {
            if n > 0 {
                ui.add_space(8.0);
            }
            for key in *keys {
                ui.add(Key(key));
            }
            ui.label(RichText::new(*what).font(theme::body(theme::SMALL)).color(theme::TEXT_FAINT));
        }
    });
}

/// Compact status indicator with an optional dot or icon.
pub struct Pill<'a> {
    text: &'a str,
    dot: Option<Color32>,
    icon: Option<&'a str>,
}

impl<'a> Pill<'a> {
    pub fn new(text: &'a str) -> Pill<'a> {
        Pill { text, dot: None, icon: None }
    }

    pub fn dot(self, color: Color32) -> Pill<'a> {
        Pill { dot: Some(color), ..self }
    }

    pub fn icon(self, icon: &'a str) -> Pill<'a> {
        Pill { icon: Some(icon), ..self }
    }

    fn lead(&self) -> f32 {
        if self.dot.is_some() || self.icon.is_some() { 24.0 } else { 0.0 }
    }

    fn text(&self, ui: &Ui) -> Arc<Galley> {
        galley(ui, self.text, theme::body(theme::SMALL), theme::TEXT)
    }

    /// Center the indicator on a point.
    pub fn show_at(self, ui: &mut Ui, center: Pos2) -> Response {
        let size = vec2(self.text(ui).size().x + self.lead() + 28.0, theme::BUTTON_HEIGHT);
        ui.put(Rect::from_center_size(center, size), self)
    }
}

impl Widget for Pill<'_> {
    fn ui(self, ui: &mut Ui) -> Response {
        let text = self.text(ui);
        let lead = self.lead();
        let size = vec2(text.size().x + lead + 28.0, theme::BUTTON_HEIGHT);
        let (rect, response) = ui.allocate_exact_size(size, Sense::hover());
        let painter = ui.painter();
        painter.rect(
            rect,
            CornerRadius::same(17),
            theme::OVERLAY,
            Stroke::new(1.0, theme::EDGE),
            egui::StrokeKind::Inside,
        );
        let mut x = rect.left() + 14.0;
        let y = rect.center().y;
        if let Some(c) = self.dot {
            painter.circle_filled(pos2(x + 4.0, y), 4.0, c);
        } else if let Some(i) = self.icon {
            paint_icon(ui, pos2(x + 7.0, y), i, 15.0, theme::TEXT_DIM);
        }
        x += lead;
        painter.galley(pos2(x, y - text.size().y / 2.0), text, theme::TEXT);
        response
    }
}

/// Rounded surface with an outline.
pub fn card_frame() -> Frame {
    Frame::new()
        .fill(theme::CARD)
        .stroke(Stroke::new(1.0, theme::CARD_EDGE))
        .corner_radius(theme::RADIUS_CARD)
        .inner_margin(Margin::symmetric(theme::PAD as i8, 4))
}

pub fn card<R>(ui: &mut Ui, content: impl FnOnce(&mut Ui) -> R) -> InnerResponse<R> {
    card_frame().show(ui, |ui| {
        ui.set_width(ui.available_width());
        content(ui)
    })
}

/// Divider spanning a complete card.
pub fn separator(ui: &mut Ui) {
    let r = ui.max_rect();
    let y = ui.cursor().top();
    ui.painter().hline(r.left() - theme::PAD..=r.right() + theme::PAD, y, Stroke::new(1.0, theme::SEPARATOR));
    ui.add_space(1.0);
}

/// Group title above a card.
pub fn group_title(ui: &mut Ui, title: &str) {
    ui.add_space(6.0);
    ui.label(RichText::new(title).font(theme::bold(theme::BODY)).color(theme::TEXT));
    ui.add_space(2.0);
}

/// Use a Lucide chevron in place of egui’s default triangle.
pub fn combo_icon(ui: &Ui, rect: Rect, visuals: &egui::style::WidgetVisuals, _open: bool) {
    paint_icon(ui, rect.center(), icons::CHEVRON_DOWN, 15.0, visuals.fg_stroke.color);
}
