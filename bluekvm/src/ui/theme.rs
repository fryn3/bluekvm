//! Shared dark palette, typography and sizing for the desktop UI.

use std::sync::Arc;

use egui::{Color32, CornerRadius, FontData, FontDefinitions, FontFamily, FontId, Margin, Shadow, Stroke, Vec2};

use super::icons;

/// White overlay for hover states and subtle borders.
const fn white(alpha: u8) -> Color32 {
    Color32::from_rgba_premultiplied(alpha, alpha, alpha, alpha)
}

// Palette.

/// Title bar and bottom edge.
pub const HEADER: Color32 = Color32::from_rgb(0x2b, 0x2c, 0x31);
pub const HEADER_EDGE: Color32 = Color32::from_rgb(0x1c, 0x1d, 0x21);
/// Dialog surface.
pub const SURFACE: Color32 = Color32::from_rgb(0x15, 0x17, 0x1c);
/// Card background, outline and row divider.
pub const CARD: Color32 = Color32::from_rgb(0x18, 0x1a, 0x20);
pub const CARD_EDGE: Color32 = Color32::from_rgb(0x22, 0x25, 0x2c);
pub const SEPARATOR: Color32 = Color32::from_rgb(0x1f, 0x22, 0x29);
/// Menus and drop-downs.
pub const POPOVER: Color32 = Color32::from_rgb(0x2f, 0x30, 0x35);
/// Segment group or input background, border and selection.
pub const TROUGH: Color32 = Color32::from_rgb(0x1b, 0x1e, 0x24);
pub const TROUGH_EDGE: Color32 = Color32::from_rgb(0x26, 0x2a, 0x33);
pub const SEGMENT: Color32 = Color32::from_rgb(0x2a, 0x2f, 0x3a);
/// Keycap and lower edge.
pub const KEYCAP: Color32 = Color32::from_rgb(0x26, 0x2a, 0x33);
pub const KEYCAP_EDGE: Color32 = Color32::from_rgb(0x3a, 0x3f, 0x4b);
/// Thin popup border.
pub const EDGE: Color32 = white(20);
/// Flat button hover, press and normal fill.
pub const HOVER: Color32 = white(24);
pub const PRESSED: Color32 = white(40);
pub const BUTTON: Color32 = white(18);
/// Inactive switch and hover.
pub const TRACK: Color32 = white(46);
pub const TRACK_HOVER: Color32 = white(60);

pub const TEXT: Color32 = Color32::from_rgb(0xec, 0xee, 0xf2);
/// Descriptions and status text.
pub const TEXT_DIM: Color32 = Color32::from_rgb(0xa9, 0xaf, 0xba);
/// Secondary text and key hints.
pub const TEXT_FAINT: Color32 = Color32::from_rgb(0x8b, 0x91, 0x9c);

/// Accent for selections, enabled switches and primary actions.
pub const ACCENT: Color32 = Color32::from_rgb(0x3d, 0x84, 0xf0);
/// Links and accent labels on dark surfaces.
pub const ACCENT_TEXT: Color32 = Color32::from_rgb(0x9c, 0xc2, 0xff);
/// Success, warning and error indicators.
pub const SUCCESS: Color32 = Color32::from_rgb(0x46, 0xc3, 0x7b);
pub const WARNING: Color32 = Color32::from_rgb(0xf0, 0xb4, 0x4c);
pub const ERROR: Color32 = Color32::from_rgb(0xf0, 0x6a, 0x5d);
/// Brighter variants for readable status text.
pub const SUCCESS_TEXT: Color32 = Color32::from_rgb(0x8f, 0xd9, 0xad);
pub const WARNING_TEXT: Color32 = Color32::from_rgb(0xf0, 0xc5, 0x74);
pub const ERROR_TEXT: Color32 = Color32::from_rgb(0xf3, 0xa3, 0x9b);

/// Settings navigation rail.
pub const SIDEBAR: Color32 = Color32::from_rgb(0x11, 0x13, 0x17);
/// Selection fills and outlines for sections, chips and cards.
pub const SELECTED: Color32 = Color32::from_rgba_unmultiplied_const(0x5b, 0x9b, 0xff, 31);
pub const SELECTED_CARD: Color32 = Color32::from_rgba_unmultiplied_const(0x5b, 0x9b, 0xff, 18);
pub const SELECTED_EDGE: Color32 = Color32::from_rgb(0x5b, 0x9b, 0xff);
/// Control borders, slider track and unselected radio buttons.
pub const OUTLINE: Color32 = Color32::from_rgb(0x2e, 0x32, 0x3b);
pub const CARD_OUTLINE: Color32 = Color32::from_rgb(0x2a, 0x2e, 0x37);
pub const RADIO: Color32 = Color32::from_rgb(0x4a, 0x50, 0x60);
/// Information box colors.
pub const NOTE: Color32 = Color32::from_rgb(0x16, 0x1a, 0x22);
pub const NOTE_TEXT: Color32 = Color32::from_rgb(0xa9, 0xb4, 0xc8);
/// Warning panel with banner text and border.
pub const WARNING_NOTE: Color32 = Color32::from_rgb(0x26, 0x1d, 0x0f);
/// Performance overlay.
pub const METRICS: Color32 = Color32::from_rgba_unmultiplied_const(13, 15, 18, 214);
/// Wizard icon, completion marks and numbered steps.
pub const ON_ACCENT: Color32 = Color32::from_rgb(0x08, 0x10, 0x1f);
pub const ON_SUCCESS: Color32 = Color32::from_rgb(0x06, 0x14, 0x0c);
pub const STEP_NUMBER: Color32 = Color32::from_rgb(0x1f, 0x26, 0x33);
pub const STEP_TEXT: Color32 = Color32::from_rgb(0xdf, 0xe2, 0xe8);
pub const PAIR_BOX: Color32 = Color32::from_rgb(0x15, 0x1b, 0x26);
pub const PAIR_EDGE: Color32 = Color32::from_rgb(0x25, 0x33, 0x50);
pub const PAIRED_BOX: Color32 = Color32::from_rgb(0x13, 0x20, 0x1a);
pub const PAIRED_EDGE: Color32 = Color32::from_rgb(0x24, 0x50, 0x3a);
pub const PAIRED_TEXT: Color32 = Color32::from_rgb(0xa9, 0xc7, 0xb6);
pub const UNPAIRED_BOX: Color32 = Color32::from_rgb(0x26, 0x16, 0x14);
/// Bluetooth preview and selected row.
pub const MAC_PANEL: Color32 = Color32::from_rgb(0x1e, 0x1f, 0x24);
pub const MAC_ROW: Color32 = Color32::from_rgba_unmultiplied_const(0x5b, 0x9b, 0xff, 20);
pub const MAC_BUTTON: Color32 = Color32::from_rgb(0x3a, 0x3c, 0x44);
/// Recessed clipboard editor.
pub const FIELD: Color32 = Color32::from_rgb(0x0f, 0x11, 0x15);

/// Dialog and shortcut backdrops.
pub const BACKDROP: Color32 = Color32::from_rgba_unmultiplied_const(4, 5, 8, 158);
pub const DIM: Color32 = Color32::from_rgba_unmultiplied_const(5, 6, 9, 128);
/// Status pill and shortcut panel.
pub const OVERLAY: Color32 = Color32::from_rgba_unmultiplied_const(16, 18, 23, 235);
pub const HINT: Color32 = Color32::from_rgba_unmultiplied_const(18, 20, 25, 246);
/// No-video background and icon circle.
pub const NO_PICTURE: Color32 = Color32::from_rgb(0x08, 0x09, 0x0b);
pub const BADGE: Color32 = Color32::from_rgb(0x14, 0x16, 0x1b);
pub const BADGE_EDGE: Color32 = Color32::from_rgb(0x26, 0x2a, 0x33);
pub const BADGE_ICON: Color32 = Color32::from_rgb(0xc9, 0xcd, 0xd6);

/// Warning banner colors.
pub const WARNING_BANNER: Color32 = Color32::from_rgba_unmultiplied_const(62, 46, 18, 247);
pub const WARNING_BANNER_EDGE: Color32 = Color32::from_rgba_unmultiplied_const(240, 180, 76, 89);
pub const WARNING_BANNER_TEXT: Color32 = Color32::from_rgb(0xf3, 0xe3, 0xc6);
pub const WARNING_ON: Color32 = Color32::from_rgb(0x1f, 0x16, 0x06);
/// Error banner colors.
pub const ERROR_BANNER: Color32 = Color32::from_rgba_unmultiplied_const(70, 28, 24, 247);
pub const ERROR_BANNER_EDGE: Color32 = Color32::from_rgba_unmultiplied_const(240, 106, 93, 89);
pub const ERROR_BANNER_TEXT: Color32 = Color32::from_rgb(0xf3, 0xd0, 0xcb);
pub const ERROR_ON: Color32 = Color32::from_rgb(0x21, 0x08, 0x06);

// Dimensions in egui points.

/// Title bar height.
pub const HEADER_HEIGHT: f32 = 46.0;
/// Standard and compact buttons.
pub const BUTTON_HEIGHT: f32 = 34.0;
pub const SMALL_BUTTON_HEIGHT: f32 = 30.0;
/// Button icon.
pub const ICON_SIZE: f32 = 18.0;
/// Settings row height.
pub const ROW_HEIGHT: f32 = 44.0;
/// Corner radii for keys, buttons, cards, menus and dialogs.
pub const RADIUS_KEY: u8 = 6;
pub const RADIUS_BUTTON: u8 = 8;
pub const RADIUS_CARD: u8 = 12;
pub const RADIUS_POPOVER: u8 = 14;
pub const RADIUS_DIALOG: u8 = 18;
/// Gaps, card padding and window margins.
pub const GAP: f32 = 8.0;
pub const PAD: f32 = 12.0;
pub const MARGIN: f32 = 16.0;

// Typography.

/// Dialog title.
pub const TITLE: f32 = 18.0;
/// Body, controls and settings rows.
pub const BODY: f32 = 14.0;
/// Details, status and metrics.
pub const SMALL: f32 = 12.5;
/// Captions and key hints.
pub const CAPTION: f32 = 11.5;

/// Noto Sans SemiBold family.
const BOLD: &str = "bold";

pub fn body(size: f32) -> FontId {
    FontId::proportional(size)
}

pub fn bold(size: f32) -> FontId {
    FontId::new(size, FontFamily::Name(BOLD.into()))
}

pub fn mono(size: f32) -> FontId {
    FontId::monospace(size)
}

/// Include Cyrillic for clipboard previews and Lucide for icons.
fn fonts() -> FontDefinitions {
    let mut fonts = FontDefinitions::default();
    let font = |bytes: &'static [u8]| Arc::new(FontData::from_static(bytes));
    fonts.font_data.insert("noto".into(), font(include_bytes!("../../assets/NotoSans-Regular.ttf")));
    fonts.font_data.insert("noto-semibold".into(), font(include_bytes!("../../assets/NotoSans-SemiBold.ttf")));
    // Use Hack as the fallback for directional arrows.
    if let Some(hack) = fonts.font_data.get("Hack") {
        let tweak = egui::FontTweak { scale: 1.3, y_offset_factor: 0.12, ..Default::default() };
        fonts.font_data.insert("arrows".into(), Arc::new((**hack).clone().tweak(tweak)));
    }
    // Register Lucide before Hack because their private codepoints overlap.
    let mut text = vec!["noto".to_string(), icons::INLINE.to_string(), "arrows".to_string()];
    // The compact subsets cover the interface and the endonyms in the language list.
    for (name, data) in [
        ("zh", &include_bytes!("../../assets/ui-zh.ttf")[..]),
        ("ja", &include_bytes!("../../assets/ui-ja.ttf")[..]),
        ("ko", &include_bytes!("../../assets/ui-ko.ttf")[..]),
    ] {
        fonts.font_data.insert(name.into(), font(data));
        text.push(name.to_string());
    }
    if let Some(family) = fonts.families.get_mut(&FontFamily::Proportional) {
        family.splice(0..0, text.clone());
    }
    fonts.families.insert(FontFamily::Name(BOLD.into()), [&["noto-semibold".to_string()][..], &text].concat());
    icons::add_to_fonts(&mut fonts);
    fonts
}

/// Style egui’s built-in lists, tooltips and scrollbars to match custom widgets.
fn visuals() -> egui::Visuals {
    let mut v = egui::Visuals::dark();
    v.override_text_color = None;
    v.panel_fill = SURFACE;
    v.window_fill = POPOVER;
    v.window_stroke = Stroke::new(1.0, EDGE);
    v.window_corner_radius = CornerRadius::same(RADIUS_POPOVER);
    v.menu_corner_radius = CornerRadius::same(RADIUS_CARD);
    v.window_shadow = Shadow { offset: [0, 18], blur: 48, spread: 0, color: Color32::from_black_alpha(128) };
    v.popup_shadow = Shadow { offset: [0, 10], blur: 30, spread: 0, color: Color32::from_black_alpha(115) };
    v.extreme_bg_color = TROUGH;
    v.faint_bg_color = CARD;
    v.code_bg_color = TROUGH;
    v.hyperlink_color = ACCENT_TEXT;
    v.warn_fg_color = WARNING_TEXT;
    v.error_fg_color = ERROR_TEXT;
    v.selection.bg_fill = Color32::from_rgba_unmultiplied_const(0x3d, 0x84, 0xf0, 110);
    v.selection.stroke = Stroke::new(1.0, TEXT);
    v.text_cursor.stroke = Stroke::new(2.0, ACCENT_TEXT);
    let w = &mut v.widgets;
    let radius = CornerRadius::same(RADIUS_BUTTON);
    w.noninteractive.bg_fill = CARD;
    w.noninteractive.weak_bg_fill = CARD;
    w.noninteractive.bg_stroke = Stroke::new(1.0, SEPARATOR);
    w.noninteractive.fg_stroke = Stroke::new(1.0, TEXT);
    w.noninteractive.corner_radius = radius;
    for (state, fill) in
        [(&mut w.inactive, BUTTON), (&mut w.hovered, HOVER), (&mut w.active, PRESSED), (&mut w.open, HOVER)]
    {
        state.weak_bg_fill = fill;
        state.bg_fill = TROUGH;
        state.bg_stroke = Stroke::NONE;
        state.fg_stroke = Stroke::new(1.0, TEXT);
        state.corner_radius = radius;
        state.expansion = 0.0;
    }
    v
}

/// Install fonts, palette, spacing and text styles.
pub fn install(ctx: &egui::Context) {
    ctx.set_fonts(fonts());
    ctx.set_theme(egui::Theme::Dark);
    ctx.style_mut_of(egui::Theme::Dark, |style| {
        style.visuals = visuals();
        let s = &mut style.spacing;
        s.item_spacing = Vec2::new(GAP, 6.0);
        s.button_padding = Vec2::new(PAD, 6.0);
        s.interact_size.y = SMALL_BUTTON_HEIGHT;
        s.menu_margin = Margin::same(6);
        s.window_margin = Margin::same(PAD as i8);
        s.combo_height = 320.0;
        use egui::TextStyle;
        style.text_styles = [
            (TextStyle::Small, body(CAPTION)),
            (TextStyle::Body, body(BODY)),
            (TextStyle::Button, body(BODY)),
            (TextStyle::Heading, bold(TITLE)),
            (TextStyle::Monospace, mono(13.0)),
        ]
        .into();
    });
}
