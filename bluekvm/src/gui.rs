//! Translate SDL3 events into egui input and cache paint primitives for GPU rendering.
//!
//! The application decides when pointer and keyboard events belong to egui or to the Mac.

use std::time::{Duration, Instant};

use egui::{Event, Modifiers, Order, PointerButton, Pos2, RawInput, Rect, Vec2};
use sdl3::keyboard::{Keycode, Mod, TextInputUtil};
use sdl3::mouse::MouseButton;

pub struct Gui {
    pub ctx: egui::Context,
    events: Vec<Event>,
    modifiers: Modifiers,
    start: Instant,
    /// Next repaint requested by egui.
    pub repaint_at: Option<Instant>,
    /// Reuse paint primitives when only video changes.
    pub primitives: Vec<egui::ClippedPrimitive>,
    pub cursor: egui::CursorIcon,
    /// Last-frame interactive regions outside egui popups.
    pub areas: Vec<Rect>,
    /// Clipboard operations in local text fields.
    pub clipboard: Option<sdl3::clipboard::ClipboardUtil>,
    /// Anchor the IME candidate window beside the caret.
    ime: Option<Rect>,
    /// SDL text input state.
    text_input: bool,
}

impl Gui {
    pub fn new() -> Gui {
        let ctx = egui::Context::default();
        Gui {
            ctx,
            events: Vec::new(),
            modifiers: Modifiers::default(),
            start: Instant::now(),
            repaint_at: Some(Instant::now()),
            primitives: Vec::new(),
            cursor: egui::CursorIcon::Default,
            areas: Vec::new(),
            clipboard: None,
            ime: None,
            text_input: false,
        }
    }

    /// Check for events still pending delivery to egui.
    pub fn has_input(&self) -> bool {
        !self.events.is_empty()
    }

    pub fn pointer_moved(&mut self, pos: Pos2) {
        self.events.push(Event::PointerMoved(pos));
    }

    pub fn pointer_gone(&mut self) {
        self.events.push(Event::PointerGone);
    }

    pub fn button(&mut self, pos: Pos2, button: MouseButton, pressed: bool) {
        let button = match button {
            MouseButton::Left => PointerButton::Primary,
            MouseButton::Right => PointerButton::Secondary,
            MouseButton::Middle => PointerButton::Middle,
            MouseButton::X1 => PointerButton::Extra1,
            MouseButton::X2 => PointerButton::Extra2,
            MouseButton::Unknown => return,
        };
        self.events.push(Event::PointerButton { pos, button, pressed, modifiers: self.modifiers });
    }

    pub fn wheel(&mut self, x: f32, y: f32) {
        self.events.push(Event::MouseWheel {
            unit: egui::MouseWheelUnit::Line,
            delta: Vec2::new(x, y),
            phase: egui::TouchPhase::Move,
            source: egui::MouseWheelSource::Unknown,
            modifiers: self.modifiers,
        });
    }

    pub fn key(&mut self, keycode: Option<Keycode>, keymod: Mod, pressed: bool, repeat: bool) {
        self.modifiers = Modifiers {
            alt: keymod.intersects(Mod::LALTMOD | Mod::RALTMOD),
            ctrl: keymod.intersects(Mod::LCTRLMOD | Mod::RCTRLMOD),
            shift: keymod.intersects(Mod::LSHIFTMOD | Mod::RSHIFTMOD),
            mac_cmd: false,
            command: keymod.intersects(Mod::LCTRLMOD | Mod::RCTRLMOD),
        };
        let Some(key) = keycode.and_then(egui_key) else { return };
        if pressed && self.modifiers.command {
            match key {
                egui::Key::C => self.events.push(Event::Copy),
                egui::Key::X => self.events.push(Event::Cut),
                egui::Key::V => {
                    if let Some(text) = self.clipboard.as_ref().and_then(|c| c.clipboard_text().ok()) {
                        self.events.push(Event::Paste(text));
                    }
                }
                _ => {}
            }
        }
        self.events.push(Event::Key { key, physical_key: None, pressed, repeat, modifiers: self.modifiers });
    }

    /// Ignore text generated as a side effect of a Control shortcut.
    pub fn text(&mut self, text: &str) {
        if !text.is_empty() && !(self.modifiers.ctrl && !self.modifiers.alt) {
            self.events.push(Event::Text(text.to_owned()));
        }
    }

    pub fn focus(&mut self, focused: bool) {
        self.events.push(Event::WindowFocused(focused));
    }

    /// Whether a text field expects input.
    pub fn wants_text(&self) -> bool {
        self.ctx.text_edit_focused()
    }

    /// Test registered UI regions and egui popups in points.
    pub fn contains(&self, pos: Pos2) -> bool {
        self.areas.iter().any(|r| r.contains(pos))
            || egui::Popup::is_any_open(&self.ctx)
            || self.ctx.layer_id_at(pos).is_some_and(|l| matches!(l.order, Order::Middle | Order::Foreground))
    }

    /// Enable SDL text entry only for a focused local editor and update the IME position.
    pub fn sync_text_input(&mut self, util: &TextInputUtil, window: &sdl3::video::Window, allowed: bool, scale: f32) {
        let wanted = allowed && self.wants_text();
        if wanted != self.text_input {
            if wanted {
                util.start(window);
            } else {
                util.stop(window);
            }
            self.text_input = wanted;
            log::debug!("SDL text input {}", if wanted { "enabled" } else { "Off" });
        }
        if let Some(r) = self.ime.filter(|_| wanted) {
            let at = |v: f32| (v * scale).round() as i32;
            let size = |v: f32| ((v * scale).round() as u32).max(1);
            util.set_rect(
                window,
                sdl3::rect::Rect::new(at(r.left()), at(r.top()), size(r.width()), size(r.height())),
                0,
            );
        }
    }

    /// Run a UI pass with window size expressed in points.
    pub fn run(&mut self, size: Vec2, pixels_per_point: f32, ui: impl FnMut(&mut egui::Ui)) -> egui::TexturesDelta {
        let mut input = RawInput {
            screen_rect: Some(Rect::from_min_size(Pos2::ZERO, size)),
            time: Some(self.start.elapsed().as_secs_f64()),
            events: std::mem::take(&mut self.events),
            focused: true,
            ..Default::default()
        };
        input.viewports.entry(egui::ViewportId::ROOT).or_default().native_pixels_per_point = Some(pixels_per_point);
        let output = self.ctx.run_ui(input, ui);
        let platform = output.platform_output;
        self.cursor = platform.cursor_icon;
        self.ime = platform.ime.map(|ime| ime.cursor_rect);
        for command in platform.commands {
            if let egui::OutputCommand::CopyText(text) = command
                && let Some(Err(e)) = self.clipboard.as_ref().map(|c| c.set_clipboard_text(&text))
            {
                log::warn!("clipboard copy failed: {e}");
            }
        }
        let delay = output.viewport_output.get(&egui::ViewportId::ROOT).map_or(Duration::MAX, |v| v.repaint_delay);
        self.repaint_at = (delay < Duration::from_secs(3600)).then(|| Instant::now() + delay);
        self.primitives = self.ctx.tessellate(output.shapes, output.pixels_per_point);
        output.textures_delta
    }
}

impl Default for Gui {
    fn default() -> Self {
        Gui::new()
    }
}

fn egui_key(k: Keycode) -> Option<egui::Key> {
    use egui::Key;
    Some(match k {
        Keycode::Up => Key::ArrowUp,
        Keycode::Down => Key::ArrowDown,
        Keycode::Left => Key::ArrowLeft,
        Keycode::Right => Key::ArrowRight,
        Keycode::Return | Keycode::KpEnter => Key::Enter,
        Keycode::Escape => Key::Escape,
        Keycode::Space => Key::Space,
        Keycode::Tab => Key::Tab,
        Keycode::Backspace => Key::Backspace,
        Keycode::Delete => Key::Delete,
        Keycode::Insert => Key::Insert,
        Keycode::Home => Key::Home,
        Keycode::End => Key::End,
        Keycode::PageUp => Key::PageUp,
        Keycode::PageDown => Key::PageDown,
        // Editing commands for selection, clipboard, undo and redo.
        Keycode::A => Key::A,
        Keycode::C => Key::C,
        Keycode::V => Key::V,
        Keycode::X => Key::X,
        Keycode::Y => Key::Y,
        Keycode::Z => Key::Z,
        _ => return None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use sdl3::event::Event as SdlEvent;

    /// Dispatch keys and committed text through the same paths as the window.
    fn feed(gui: &mut Gui, event: SdlEvent) {
        match event {
            SdlEvent::TextInput { text, .. } => gui.text(&text),
            SdlEvent::KeyDown { keycode, keymod, repeat, .. } => gui.key(keycode, keymod, true, repeat),
            SdlEvent::KeyUp { keycode, keymod, repeat, .. } => gui.key(keycode, keymod, false, repeat),
            _ => {}
        }
    }

    fn text_input(text: &str) -> SdlEvent {
        SdlEvent::TextInput { timestamp: 0, window_id: 1, text: text.into() }
    }

    fn key(keycode: Keycode, keymod: Mod, down: bool) -> SdlEvent {
        let (timestamp, window_id, which, scancode, raw) = (0, 1, 0, None, 0);
        let (keycode, repeat) = (Some(keycode), false);
        if down {
            SdlEvent::KeyDown { timestamp, window_id, keycode, scancode, keymod, repeat, which, raw }
        } else {
            SdlEvent::KeyUp { timestamp, window_id, keycode, scancode, keymod, repeat, which, raw }
        }
    }

    /// Render one test frame and return whether the editor expects text.
    fn frame(gui: &mut Gui, field: &mut String, focus: bool) -> bool {
        let _ = gui.run(Vec2::new(400.0, 300.0), 1.0, |ui| {
            let response = ui.add(egui::TextEdit::singleline(field));
            if focus {
                response.request_focus();
            }
        });
        gui.wants_text()
    }

    #[test]
    fn russian_text_reaches_field() {
        let mut gui = Gui::new();
        crate::ui::theme::install(&gui.ctx);
        let mut field = String::new();
        assert!(!frame(&mut gui, &mut field, false), "egui does not request text without focus");
        assert!(frame(&mut gui, &mut field, true), "egui requests text in a focused field");
        for event in [text_input("Привет, "), text_input("Mac!"), key(Keycode::Backspace, Mod::NOMOD, true)] {
            feed(&mut gui, event);
        }
        frame(&mut gui, &mut field, false);
        assert_eq!(field, "Привет, Mac");
        // A Control shortcut must not insert a character.
        feed(&mut gui, key(Keycode::LCtrl, Mod::LCTRLMOD, true));
        feed(&mut gui, text_input("ы"));
        feed(&mut gui, key(Keycode::LCtrl, Mod::NOMOD, false));
        feed(&mut gui, text_input("ё"));
        frame(&mut gui, &mut field, false);
        assert_eq!(field, "Привет, Macё");
        // Escape should end text input.
        feed(&mut gui, key(Keycode::Escape, Mod::NOMOD, true));
        assert!(!frame(&mut gui, &mut field, false));
    }
}
