//! Optional read-only overlay at the lower left of the video. Refresh once a second and leave pointer events
//! directed at the Mac.

use egui::text::{LayoutJob, TextFormat};
use egui::{CornerRadius, Rect, Stroke, Ui, pos2, vec2};

use super::theme;

/// Margin, padding and font.
const INSET: f32 = 12.0;
const PAD: (f32, f32) = (12.0, 9.0);
const FONT: f32 = 11.5;
/// Cap width and break at separators.
const WIDEST: f32 = 520.0;
const SHARE: f32 = 0.5;

/// Dim labels, highlight values and wrap lines. Settings reuses the same renderer.
pub(super) fn job(line: &str, width: f32) -> LayoutJob {
    let mut job = LayoutJob::default();
    let format = |color| TextFormat { font_id: theme::mono(FONT), color, ..Default::default() };
    match line.split_once(": ") {
        Some((what, value)) => {
            job.append(&format!("{what}: "), 0.0, format(theme::TEXT_FAINT));
            job.append(value, 0.0, format(theme::TEXT_DIM));
        }
        None => job.append(line, 0.0, format(theme::TEXT_DIM)),
    }
    job.wrap.max_width = width;
    job
}

/// Anchor the metrics block to the video corner.
pub fn show(ui: &Ui, picture: Rect, lines: &[String]) {
    if lines.is_empty() {
        return;
    }
    let width = (picture.width() * SHARE).min(WIDEST) - 2.0 * PAD.0;
    let galleys: Vec<_> = lines.iter().map(|l| ui.painter().layout_job(job(l, width))).collect();
    let text = vec2(
        galleys.iter().map(|g| g.size().x).fold(0.0, f32::max),
        galleys.iter().map(|g| g.size().y).sum::<f32>() + 2.0 * (galleys.len() - 1) as f32,
    );
    let size = text + vec2(2.0 * PAD.0, 2.0 * PAD.1);
    let rect = Rect::from_min_size(pos2(picture.left() + INSET, picture.bottom() - INSET - size.y), size);
    let painter = ui.painter();
    painter.rect(
        rect,
        CornerRadius::same(10),
        theme::METRICS,
        Stroke::new(1.0, theme::CARD_EDGE),
        egui::StrokeKind::Inside,
    );
    let mut y = rect.top() + PAD.1;
    for galley in galleys {
        let height = galley.size().y;
        painter.galley(pos2(rect.left() + PAD.0, y), galley, theme::TEXT_DIM);
        y += height + 2.0;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Check monospaced font coverage.
    #[test]
    fn lines_in_font() {
        let ctx = egui::Context::default();
        theme::install(&ctx);
        let _ = ctx.run_ui(egui::RawInput::default(), |_| {});
        ctx.fonts_mut(|fonts| {
            let line = "Per frame: decode 1.0 ms · prepare 0.4 ms · CPU: 0.25 of 16 cores";
            assert!(fonts.has_glyphs(&theme::mono(FONT), line));
        });
    }

    /// Keep the overlay within the video bounds.
    #[test]
    fn block_in_corner() {
        let ctx = egui::Context::default();
        theme::install(&ctx);
        let picture = Rect::from_min_size(pos2(0.0, 46.0), vec2(1280.0, 720.0));
        let lines = ["fps: capture 60 · new 60 · displayed 60".to_string(), "CPU: 0.25 of 16 cores".to_string()];
        let mut shapes = 0;
        let output = ctx.run_ui(egui::RawInput::default(), |ui| show(ui, picture, &lines));
        for clipped in &output.shapes {
            if let egui::Shape::Rect(r) = &clipped.shape {
                assert!(
                    (r.rect.left() - INSET).abs() < 0.5 && (r.rect.bottom() - (picture.bottom() - INSET)).abs() < 0.5
                );
                assert!(r.rect.width() < picture.width() * SHARE + 1.0);
                shapes += 1;
            }
        }
        assert_eq!(shapes, 1, "Panel background");
    }
}
