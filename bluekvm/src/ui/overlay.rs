//! Center connection and capture messages over missing video. Show pause status near the top of a frozen image.

use crate::i18n::{message, tr};
use egui::text::{LayoutJob, TextFormat};
use egui::{Align, Color32, CornerRadius, Layout, Rect, Stroke, Ui, UiBuilder, pos2, vec2};

use super::widgets::{self, Button};
use super::{Command, icons, theme};
use crate::capture::VideoState;
use crate::link::LinkState;

/// Maximum text width and icon circle.
const WIDTH: f32 = 360.0;
const BADGE: f32 = 50.0;
const GAP: f32 = 9.0;

/// Content replacing the live image.
#[derive(Clone, Debug, PartialEq)]
pub enum Center {
    /// Display asleep. Offer a wake button when connected.
    ScreenOff { wake: bool },
    /// Neither input nor video is available.
    Silent(Wake),
    /// No capture card. Input may still work.
    NoCard { mac: bool },
    /// Reason for missing video.
    Pill(String),
}

/// Wake action for an unresponsive Mac.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Wake {
    Button,
    /// A connection attempt is in progress.
    Busy,
    /// The Mac initiates connections on Windows.
    None,
}

/// Choose the overlay from both device states. Keep the previous frame visible while capture reopens.
pub fn center(video: &VideoState, link: &LinkState, has_frame: bool, can_reconnect: bool) -> Option<Center> {
    let wake = |busy| match (can_reconnect, busy) {
        (false, _) => Wake::None,
        (true, true) => Wake::Busy,
        (true, false) => Wake::Button,
    };
    Some(match video {
        VideoState::Running(_) => return None,
        VideoState::Starting if has_frame => return None,
        VideoState::Starting => Center::Pill(tr("Starting video…").into()),
        VideoState::ScreenOff => match link {
            LinkState::Connected { .. } => Center::ScreenOff { wake: true },
            LinkState::Connecting => Center::Silent(wake(true)),
            LinkState::Lost(_) | LinkState::Retrying { .. } => Center::Silent(wake(false)),
            // Pairing and adapter failures have separate banners.
            _ => Center::ScreenOff { wake: false },
        },
        VideoState::Unplugged => Center::NoCard { mac: link.connected() },
        VideoState::NoSignal => Center::Pill(tr("No signal").into()),
        VideoState::Stalled => Center::Pill(tr("No frames received. Reopening capture card…").into()),
        // The banner gives the reason.
        VideoState::Busy => Center::Pill(tr("No video").into()),
        other => Center::Pill(message("No video: {0}", &[&other])),
    })
}

/// Requested action and corresponding hit box.
#[derive(Default)]
pub struct Shown {
    pub command: Option<Command>,
    pub button: Option<Rect>,
}

/// Optional content below the explanation.
enum Bottom {
    /// Label, emphasis and action.
    Button(&'static str, bool, Command),
    /// Show progress after activation.
    Busy(&'static str),
    /// Positive status indicator.
    Note(&'static str),
    None,
}

/// Draw the selected overlay over the video.
pub fn show(ui: &mut Ui, picture: Rect, center: &Center) -> Shown {
    ui.painter().rect_filled(picture, 0.0, theme::NO_PICTURE);
    match center {
        Center::Pill(text) => {
            widgets::Pill::new(text).icon(icons::MONITOR_OFF).show_at(ui, picture.center());
            Shown::default()
        }
        Center::ScreenOff { wake: true } => card(
            ui,
            picture,
            icons::MOON,
            tr("Mac display asleep"),
            tr("Mac connected, but the display is asleep"),
            Bottom::Button(tr("Wake Mac"), true, Command::Wake),
        ),
        Center::ScreenOff { wake: false } => card(
            ui,
            picture,
            icons::MOON,
            tr("Mac display asleep"),
            tr("Use the Mac’s keyboard, mouse or power button to wake it"),
            Bottom::None,
        ),
        Center::Silent(wake) => card(
            ui,
            picture,
            icons::POWER,
            tr("Mac is not responding"),
            tr("No video or Bluetooth connection. Press the Mac’s power button to reconnect."),
            match wake {
                Wake::Button => Bottom::Button(tr("Try waking Mac"), false, Command::Wake),
                Wake::Busy => Bottom::Busy(tr("Connecting…")),
                Wake::None => Bottom::None,
            },
        ),
        Center::NoCard { mac } => card(
            ui,
            picture,
            icons::PLUG,
            tr("Capture card disconnected"),
            tr("Plug the capture card into USB to start video"),
            if *mac { Bottom::Note(tr("Mac connected. Keyboard and mouse are available.")) } else { Bottom::None },
        ),
    }
}

/// Stack icon, title, explanation and optional action.
fn card(ui: &mut Ui, picture: Rect, icon: &str, title: &str, text: &str, bottom: Bottom) -> Shown {
    let width = WIDTH.min(picture.width() - 2.0 * theme::MARGIN);
    let title = ui.painter().layout_no_wrap(title.to_owned(), theme::bold(16.0), theme::TEXT);
    let mut job = LayoutJob::simple(text.to_owned(), theme::body(theme::SMALL), theme::TEXT_DIM, width);
    job.halign = Align::Center;
    let text = ui.painter().layout_job(job);
    let bottom_height = match bottom {
        Bottom::Button(..) => GAP + 6.0 + theme::BUTTON_HEIGHT,
        Bottom::Busy(_) | Bottom::Note(_) => GAP + 6.0 + theme::SMALL_BUTTON_HEIGHT,
        Bottom::None => 0.0,
    };
    let height = BADGE + 4.0 + GAP + title.size().y + GAP + text.size().y + bottom_height;
    let x = picture.center().x;
    let mut y = picture.center().y - height / 2.0;
    let painter = ui.painter();
    let badge = pos2(x, y + BADGE / 2.0);
    painter.circle(badge, BADGE / 2.0, theme::BADGE, Stroke::new(1.0, theme::BADGE_EDGE));
    widgets::paint_icon(ui, badge, icon, 22.0, theme::BADGE_ICON);
    y += BADGE + 4.0 + GAP;
    ui.painter().galley(pos2(x - title.size().x / 2.0, y), title.clone(), theme::TEXT);
    y += title.size().y + GAP;
    // Let the text layout center each line.
    ui.painter().galley(pos2(x - text.rect.center().x, y), text.clone(), theme::TEXT_DIM);
    y += text.size().y + GAP + 6.0;
    let mut shown = Shown::default();
    match bottom {
        Bottom::Button(label, main, command) => {
            let row = Rect::from_min_size(pos2(picture.left(), y), vec2(picture.width(), theme::BUTTON_HEIGHT));
            let button = Button::new(label);
            let button = if main { button.suggested() } else { button };
            let response = ui
                .scope_builder(UiBuilder::new().max_rect(row).layout(Layout::top_down(Align::Center)), |ui| {
                    ui.add(button)
                });
            let response = response.inner;
            if response.clicked() {
                shown.command = Some(command);
            }
            shown.button = Some(response.rect);
        }
        Bottom::Busy(label) => {
            let text = ui.painter().layout_no_wrap(label.to_owned(), theme::body(13.0), theme::TEXT_DIM);
            let w = 14.0 + 8.0 + text.size().x;
            let mid = y + theme::SMALL_BUTTON_HEIGHT / 2.0;
            let spinner = Rect::from_center_size(pos2(x - w / 2.0 + 7.0, mid), vec2(14.0, 14.0));
            egui::Spinner::new().size(14.0).color(theme::ACCENT_TEXT).paint_at(ui, spinner);
            ui.painter().galley(pos2(x - w / 2.0 + 22.0, mid - text.size().y / 2.0), text, theme::TEXT_DIM);
        }
        Bottom::Note(label) => {
            let text = ui.painter().layout_no_wrap(label.to_owned(), theme::body(12.0), theme::SUCCESS_TEXT);
            let size = vec2(12.0 + 7.0 + 8.0 + text.size().x + 12.0, theme::SMALL_BUTTON_HEIGHT);
            let rect = Rect::from_min_size(pos2(x - size.x / 2.0, y), size);
            let painter = ui.painter();
            painter.rect_filled(rect, CornerRadius::same(15), theme::SUCCESS.gamma_multiply(0.12));
            painter.circle_filled(pos2(rect.left() + 12.0 + 3.5, rect.center().y), 3.5, theme::SUCCESS);
            painter.galley(pos2(rect.left() + 27.0, rect.center().y - text.size().y / 2.0), text, theme::SUCCESS_TEXT);
        }
        Bottom::None => {}
    }
    shown
}

/// Label the frozen frame below banners so it does not look like a stalled Mac.
pub fn paused(ui: &Ui, picture: Rect, top: f32) {
    let mut job = LayoutJob::default();
    job.append(tr("Paused"), 0.0, TextFormat::simple(theme::bold(theme::SMALL), Color32::WHITE));
    job.append(tr("— window out of focus"), 5.0, TextFormat::simple(theme::body(theme::SMALL), theme::TEXT_DIM));
    let text = ui.painter().layout_job(job);
    let size = vec2(11.0 + 15.0 + 8.0 + text.size().x + 14.0, theme::BUTTON_HEIGHT);
    let rect = Rect::from_min_size(pos2(picture.center().x - size.x / 2.0, top + 14.0), size);
    let painter = ui.painter();
    painter.rect(rect, CornerRadius::same(17), theme::OVERLAY, Stroke::new(1.0, theme::EDGE), egui::StrokeKind::Inside);
    widgets::paint_icon(ui, pos2(rect.left() + 11.0 + 7.5, rect.center().y), icons::PAUSE, 15.0, theme::TEXT_DIM);
    ui.painter().galley(pos2(rect.left() + 34.0, rect.center().y - text.size().y / 2.0), text, theme::TEXT);
}

/// Dim the whole window during shutdown. Lock the Mac if requested before releasing input and closing both
/// connections.
pub fn closing(ui: &mut Ui, lock: bool) {
    let screen = ui.ctx().content_rect();
    let text = if lock { tr("Locking the Mac and quitting bluekvm…") } else { tr("Quitting bluekvm…") };
    // Paint on a dedicated top layer. An egui area would spend our only shutdown frame measuring itself.
    let layer = egui::LayerId::new(egui::Order::Tooltip, egui::Id::unique("closing"));
    let mut top = ui.new_child(UiBuilder::new().layer_id(layer).max_rect(screen));
    top.painter().rect_filled(screen, 0.0, theme::BACKDROP);
    widgets::Pill::new(text).icon(icons::POWER).show_at(&mut top, screen.center());
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::capture::Format;
    use crate::link::Why;

    #[test]
    fn what_in_the_middle() {
        let running = VideoState::Running(Format { width: 1920, height: 1080, fps: 60.0 });
        let connected = LinkState::Connected { since: std::time::Instant::now() };
        let lost = LinkState::Lost(Why::Dropped);
        assert_eq!(center(&running, &connected, true, true), None);
        assert_eq!(center(&VideoState::ScreenOff, &connected, true, true), Some(Center::ScreenOff { wake: true }));
        assert_eq!(center(&VideoState::ScreenOff, &lost, true, true), Some(Center::Silent(Wake::Button)));
        assert_eq!(
            center(&VideoState::ScreenOff, &LinkState::Connecting, true, true),
            Some(Center::Silent(Wake::Busy))
        );
        // Windows waits for the Mac to reconnect.
        assert_eq!(center(&VideoState::ScreenOff, &lost, true, false), Some(Center::Silent(Wake::None)));
        assert_eq!(
            center(&VideoState::ScreenOff, &LinkState::Disabled, true, false),
            Some(Center::ScreenOff { wake: false })
        );
        assert_eq!(center(&VideoState::Unplugged, &connected, true, true), Some(Center::NoCard { mac: true }));
        assert_eq!(center(&VideoState::Unplugged, &lost, false, true), Some(Center::NoCard { mac: false }));
        assert_eq!(center(&VideoState::Starting, &connected, true, true), None, "Keep the last frame while reopening");
        assert_eq!(
            center(&VideoState::Starting, &connected, false, true),
            Some(Center::Pill("Starting video…".into()))
        );
        assert_eq!(
            center(&VideoState::NoMjpeg("YUYV".into()), &connected, false, true),
            Some(Center::Pill("No video: capture card only offers YUYV, not MJPEG".into()))
        );
    }
}
