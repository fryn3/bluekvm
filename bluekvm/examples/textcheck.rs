//! Check that SDL text reaches a focused egui text field.
//!
//!     cargo run --release --example textcheck
//!
//! For Xvfb set `DISPLAY=:77 SDL_VIDEO_DRIVER=x11` and unset WAYLAND_DISPLAY.

use std::ffi::CStr;
use std::time::{Duration, Instant};

use bluekvm::gui::Gui;
use bluekvm::render::Renderer;
use bluekvm::ui::{self, theme};
use sdl3::event::Event;
use sdl3::keyboard::{Keycode, Mod, Scancode, TextInputUtil};

struct Check {
    gui: Gui,
    renderer: Renderer,
    window: sdl3::video::Window,
    text_input: TextInputUtil,
    pump: sdl3::EventPump,
    field: String,
}

impl Check {
    /// Dispatch queued events as the application does, optionally focus the text field and render a frame.
    fn frame(&mut self, focus: bool) -> Result<bool, String> {
        for event in self.pump.poll_iter() {
            match event {
                Event::TextInput { text, .. } => {
                    println!("SDL TextInput: «{text}»");
                    self.gui.text(&text);
                }
                Event::KeyDown { keycode, keymod, repeat, .. } => self.gui.key(keycode, keymod, true, repeat),
                Event::KeyUp { keycode, keymod, repeat, .. } => self.gui.key(keycode, keymod, false, repeat),
                _ => {}
            }
        }
        let (w, h) = self.renderer.size();
        let field = &mut self.field;
        let textures = self.gui.run(egui::vec2(w as f32, h as f32), 1.0, |ui| {
            ui.painter().rect_filled(ui.max_rect(), 0.0, theme::SURFACE);
            ui::dialog::show(ui.ctx(), "textcheck", "Mac pairing code", 420.0, |ui| {
                ui.label(egui::RichText::new("SDL text events:").color(theme::TEXT_DIM));
                let response = ui.add(egui::TextEdit::singleline(field).desired_width(f32::INFINITY));
                if focus {
                    response.request_focus();
                }
            });
        });
        self.renderer.egui_textures(&textures);
        self.renderer.render(None, 1.0, &self.gui.primitives, true, 1.0)?;
        self.gui.sync_text_input(&self.text_input, &self.window, true, 1.0);
        Ok(self.text_input.is_active(&self.window))
    }
}

/// Enqueue TextInput directly through SDL.
fn push_text(window: &sdl3::video::Window, text: &'static CStr) -> Result<(), String> {
    use sdl3::sys::events::{SDL_EVENT_TEXT_INPUT, SDL_Event, SDL_PushEvent, SDL_TextInputEvent};
    let event = SDL_TextInputEvent {
        r#type: SDL_EVENT_TEXT_INPUT,
        windowID: sdl3::sys::video::SDL_WindowID(window.id()),
        text: text.as_ptr(), // SDL borrows this string for the process lifetime.
        ..Default::default()
    };
    let mut event = SDL_Event { text: event };
    if unsafe { SDL_PushEvent(&mut event) } { Ok(()) } else { Err(sdl3::get_error().to_string()) }
}

fn main() -> Result<(), String> {
    let sdl = sdl3::init().map_err(|e| e.to_string())?;
    let video = sdl.video().map_err(|e| e.to_string())?;
    let window = video.window("bluekvm textcheck", 640, 360).build().map_err(|e| e.to_string())?;
    let renderer = Renderer::new(&window)?;
    let mut gui = Gui::new();
    gui.clipboard = Some(video.clipboard());
    ui::theme::install(&gui.ctx);
    let pump = sdl.event_pump().map_err(|e| e.to_string())?;
    let mut check = Check { gui, renderer, window, text_input: video.text_input(), pump, field: String::new() };
    let mut ok = true;
    let mut expect = |what: &str, good: bool| {
        println!("{} {what}", if good { "ok  " } else { "FAIL" });
        ok &= good;
    };

    expect("SDL text input disabled outside the field", !check.frame(false)?);
    expect("SDL text input enabled in the focused field", check.frame(true)? && check.frame(false)?);
    push_text(&check.window, c"Привет, ")?;
    push_text(&check.window, c"Mac!")?;
    let sender = sdl.event().map_err(|e| e.to_string())?.event_sender();
    let window_id = check.window.id();
    // Both codes are required to enqueue the key event.
    let key = move |(keycode, scancode): (Keycode, Scancode), down| {
        let (timestamp, which, raw, repeat) = (0, 0, 0, false);
        let (keycode, scancode, keymod) = (Some(keycode), Some(scancode), Mod::NOMOD);
        if down {
            Event::KeyDown { timestamp, window_id, keycode, scancode, keymod, repeat, which, raw }
        } else {
            Event::KeyUp { timestamp, window_id, keycode, scancode, keymod, repeat, which, raw }
        }
    };
    let (backspace, escape) = ((Keycode::Backspace, Scancode::Backspace), (Keycode::Escape, Scancode::Escape));
    for event in [key(backspace, true), key(backspace, false)] {
        sender.push_event(event).map_err(|e| e.to_string())?;
    }
    check.frame(false)?;
    println!("field contains “{}”", check.field);
    expect("Cyrillic letters reached the field. Backspace removed the exclamation mark.", check.field == "Привет, Mac");

    // Leave time to capture the result.
    let shown = Instant::now();
    while shown.elapsed() < Duration::from_secs(2) {
        check.frame(false)?;
        std::thread::sleep(Duration::from_millis(50));
    }
    sender.push_event(key(escape, true)).map_err(|e| e.to_string())?;
    check.frame(false)?;
    expect("Esc blurred the field and disabled SDL text input", !check.frame(false)?);
    if ok { Ok(()) } else { Err("Text did not reach the field".into()) }
}
