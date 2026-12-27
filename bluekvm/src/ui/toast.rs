//! Brief notifications at the bottom of the video. Replace related messages rather than delaying important
//! feedback.

use std::collections::VecDeque;
use std::time::{Duration, Instant};

use egui::{Color32, CornerRadius, Rect, Shadow, Ui, pos2, vec2};

use super::theme;

/// Display, rise and fade durations.
const SHOWN: f32 = 2.5;
const FADE: f32 = 0.2;
/// Height and offset from the bottom edge.
const BOTTOM: f32 = 22.0;
const HEIGHT: f32 = 42.0;
const FILL: Color32 = Color32::from_rgba_unmultiplied_const(48, 49, 54, 247);
/// Bound the queue to avoid showing stale messages.
const WAITING: usize = 3;

#[derive(Clone, Debug)]
pub struct Toast {
    /// Replacement key.
    key: &'static str,
    text: String,
    since: Instant,
}

impl Toast {
    fn new(key: &'static str, text: String) -> Toast {
        Toast { key, text, since: Instant::now() }
    }

    pub fn text(&self) -> &str {
        &self.text
    }

    fn age(&self) -> f32 {
        self.since.elapsed().as_secs_f32()
    }

    /// Draw at the bottom center of the video. Request a repaint for motion or expiry.
    pub fn paint(&self, ui: &Ui, area: Rect) {
        let age = self.age();
        if age >= SHOWN {
            ui.ctx().request_repaint(); // Advance to the next message.
            return;
        }
        // Slide up, fade in and fade out.
        let rise = (age / FADE).min(1.0);
        let alpha = rise.min(((SHOWN - age) / FADE).min(1.0));
        let painter = ui.painter();
        let text = painter.layout_no_wrap(self.text.clone(), theme::body(13.5), theme::TEXT);
        let size = vec2(text.size().x + 40.0, HEIGHT);
        let center = pos2(area.center().x, area.bottom() - BOTTOM - HEIGHT / 2.0 + (1.0 - rise) * 8.0);
        let rect = Rect::from_center_size(center, size);
        let dark = Color32::from_black_alpha((115.0 * alpha) as u8);
        let shadow = Shadow { offset: [0, 10], blur: 30, spread: 0, color: dark };
        painter.add(shadow.as_shape(rect, CornerRadius::same(21)));
        painter.rect_filled(rect, CornerRadius::same(21), FILL.gamma_multiply(alpha));
        painter.galley(rect.center() - text.size() / 2.0, text, theme::TEXT.gamma_multiply(alpha));
        if alpha < 1.0 {
            ui.ctx().request_repaint();
        } else {
            ui.ctx().request_repaint_after(Duration::from_secs_f32(SHOWN - FADE - age));
        }
    }
}

/// One visible item followed by pending messages.
#[derive(Default)]
pub struct Toasts {
    queue: VecDeque<Toast>,
}

impl Toasts {
    /// Replace matching notifications in place. Restart the timer for a visible replacement.
    pub fn push(&mut self, key: &'static str, text: impl Into<String>) {
        let toast = Toast::new(key, text.into());
        match self.queue.iter().position(|t| t.key == key) {
            Some(i) => self.queue[i] = toast,
            None => {
                if self.queue.len() > WAITING {
                    self.queue.remove(1); // Oldest pending item.
                }
                self.queue.push_back(toast);
            }
        }
    }

    pub fn clear(&mut self) {
        self.queue.clear();
    }

    /// Start the next timer when the current notification disappears.
    pub fn current(&mut self) -> Option<&Toast> {
        while self.queue.front().is_some_and(|t| t.age() >= SHOWN) {
            self.queue.pop_front();
            if let Some(next) = self.queue.front_mut() {
                next.since = Instant::now();
            }
        }
        self.queue.front()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn texts(toasts: &Toasts) -> Vec<&str> {
        toasts.queue.iter().map(Toast::text).collect()
    }

    #[test]
    fn queue_and_replace() {
        let mut toasts = Toasts::default();
        toasts.push("mode", "Controlling Mac");
        toasts.push("sound", "Mac audio muted");
        toasts.push("sound", "Mac audio on");
        assert_eq!(texts(&toasts), ["Controlling Mac", "Mac audio on"], "Identical toast replaces the current one");
        assert_eq!(toasts.current().map(Toast::text), Some("Controlling Mac"));
        // Each notification gets its full lifetime.
        toasts.queue[0].since -= Duration::from_secs_f32(SHOWN + 0.1);
        toasts.queue[1].since -= Duration::from_secs(10);
        assert_eq!(toasts.current().map(Toast::text), Some("Mac audio on"));
        assert!(toasts.queue[0].age() < 0.5);
        for n in 0..10 {
            toasts.push(["a", "b", "c", "d", "e", "f", "g", "h", "i", "j"][n], format!("{n}"));
        }
        assert_eq!(toasts.queue.len(), WAITING + 1, "Show one toast and queue up to three");
        assert_eq!(toasts.queue[0].text(), "Mac audio on", "Keep the visible toast");
    }
}
