//! Show connection or capture problems below the toolbar. Each banner offers a recovery action and consumes
//! pointer events locally, even in Control mode. Dismissal lasts until recovery or escalation.

use crate::i18n::{message, tr};
use std::sync::Arc;

use egui::text::{LayoutJob, TextFormat, TextWrapping};
use egui::{Color32, CornerRadius, Galley, Rect, Sense, Stroke, Ui, Vec2, pos2, vec2};

use super::setup::Step;
use super::status::SYSTEM_BLUETOOTH;
use super::{Command, Dialog, icons, theme, widgets};
use crate::capture::VideoState;
use crate::link::{LinkState, Radio, Unpaired, Why};

/// Single-line height. Long messages wrap onto a second line.
pub const HEIGHT: f32 = 48.0;
/// Horizontal padding and spacing between elements.
const PAD: f32 = 16.0;
const GAP: f32 = 14.0;
const ICON: f32 = 19.0;
const BUTTON_HEIGHT: f32 = 32.0;
const FONT: f32 = 13.5;
/// Close button size and right inset.
const CLOSE: f32 = 28.0;
const CLOSE_RIGHT: f32 = 10.0;

/// Ordered by severity so a new error can override a dismissed warning.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Tone {
    /// Recoverable connection issue.
    Warning,
    /// Requires pairing or a working adapter.
    Error,
}

impl Tone {
    /// Background, bottom border, text, action and action text.
    fn colors(self) -> (Color32, Color32, Color32, Color32, Color32) {
        match self {
            Tone::Warning => (
                theme::WARNING_BANNER,
                theme::WARNING_BANNER_EDGE,
                theme::WARNING_BANNER_TEXT,
                theme::WARNING,
                theme::WARNING_ON,
            ),
            Tone::Error => {
                (theme::ERROR_BANNER, theme::ERROR_BANNER_EDGE, theme::ERROR_BANNER_TEXT, theme::ERROR, theme::ERROR_ON)
            }
        }
    }
}

/// Group warnings by the device that needs attention.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Topic {
    /// Mac connection and Bluetooth.
    Link,
    /// Capture card.
    Card,
}

/// Trailing control.
#[derive(Clone, Debug, PartialEq)]
pub enum Action {
    /// Button label and window command.
    Button(&'static str, Command),
    /// Spinner and progress message.
    Busy(&'static str),
    None,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Banner {
    pub topic: Topic,
    pub tone: Tone,
    pub icon: &'static str,
    /// Bold summary ending with a period.
    pub title: String,
    /// Explanation or next action.
    pub text: String,
    pub action: Action,
}

/// Context beyond the transport and capture states.
pub struct Context {
    /// The laptop initiates connections on Linux. Windows waits for the Mac.
    pub can_reconnect: bool,
    /// Keep an existing connection warning visible during a retry.
    pub reconnecting: bool,
    /// A centered overlay already explains the connection loss.
    pub mac_silent: bool,
    /// Live Mac video is available.
    pub picture: bool,
}

/// Return connection warnings above capture warnings.
pub fn list(link: &LinkState, video: &VideoState, cx: &Context) -> Vec<Banner> {
    let mut banners: Vec<Banner> = link_banner(link, cx).into_iter().collect();
    if *video == VideoState::Busy {
        banners.push(Banner {
            topic: Topic::Card,
            tone: Tone::Warning,
            icon: icons::VIDEO_OFF,
            title: tr("Capture card in use.").into(),
            text: tr("Close the other app using the card").into(),
            action: Action::None,
        });
    }
    banners
}

fn link_banner(link: &LinkState, cx: &Context) -> Option<Banner> {
    let banner = |tone, icon, title: &str, text: String, action| Banner {
        topic: Topic::Link,
        tone,
        icon,
        title: title.into(),
        text,
        action,
    };
    let repair = || Action::Button(tr("Pair again…"), Command::Open(Dialog::Setup(Step::Pair)));
    let reconnect = || {
        if cx.can_reconnect { Action::Button(tr("Reconnect"), Command::Reconnect) } else { Action::None }
    };
    let lost = tr("Connection to Mac lost.");
    let (warning, error) = (Tone::Warning, Tone::Error);
    Some(match link {
        LinkState::Lost(_) | LinkState::Retrying { .. } | LinkState::Connecting if cx.mac_silent => return None,
        // Windows waits for the Mac, so there is no manual retry button.
        LinkState::Lost(Why::Dropped) if cfg!(windows) => banner(
            warning,
            icons::BLUETOOTH_OFF,
            lost,
            tr("The Mac will reconnect when it wakes up").into(),
            Action::None,
        ),
        LinkState::Lost(_) if cfg!(windows) => banner(
            warning,
            icons::BLUETOOTH_OFF,
            tr("Mac not connected."),
            tr("The Mac will reconnect when it is on and awake").into(),
            Action::None,
        ),
        LinkState::Lost(why @ Why::Denied) | LinkState::Retrying { why: why @ Why::Denied, .. } => {
            banner(warning, icons::BLUETOOTH_OFF, lost, why.to_string(), repair())
        }
        LinkState::Lost(why) => banner(warning, icons::BLUETOOTH_OFF, lost, why.to_string(), reconnect()),
        LinkState::Retrying { why, retry } => banner(
            warning,
            icons::BLUETOOTH_OFF,
            lost,
            message("{0} · retrying in {1} s", &[&why, &retry]),
            reconnect(),
        ),
        LinkState::Connecting if cx.reconnecting => {
            banner(warning, icons::BLUETOOTH_OFF, lost, Why::Dropped.to_string(), Action::Busy(tr("Connecting…")))
        }
        LinkState::BluetoothOff(radio) => {
            let input =
                if cx.picture { tr("Video is available, but input is offline") } else { tr("Input is offline") };
            let (text, action) = match radio {
                Radio::Off | Radio::Blocked => {
                    (input.to_string(), Action::Button(tr("Turn on Bluetooth"), Command::BluetoothOn))
                }
                Radio::TurningOn => (input.to_string(), Action::Busy(tr("Turning on…"))),
                Radio::Switch => (tr("Use the Bluetooth switch or key on your laptop").into(), Action::None),
                Radio::Denied => (message("Turn it on {0}", &[&tr(SYSTEM_BLUETOOTH)]), Action::None),
            };
            banner(warning, icons::BLUETOOTH_OFF, tr("Bluetooth is off."), text, action)
        }
        LinkState::NotPaired => banner(
            warning,
            icons::BLUETOOTH,
            tr("Mac not paired."),
            tr("Pair your Mac to control it from this laptop").into(),
            Action::Button(tr("Pair…"), Command::Open(Dialog::Setup(Step::Pair))),
        ),
        LinkState::Unpaired(why) => {
            let (title, text) = match why {
                Unpaired::ByMac => (tr("This Mac forgot the laptop."), tr("Pair again to restore control")),
                Unpaired::ByLaptop if cfg!(windows) => {
                    (tr("This laptop forgot the Mac."), tr("Windows no longer remembers this Mac"))
                }
                Unpaired::ByLaptop => (tr("This laptop forgot the Mac."), tr("The pairing has been removed")),
                Unpaired::AsComputer => (tr("Paired as a computer."), tr("Pair as a keyboard to enable control")),
                Unpaired::Unrecognized => {
                    (tr("Mac does not recognize this laptop."), tr("The connection drops immediately"))
                }
            };
            banner(error, icons::TRIANGLE_ALERT, title, text.into(), repair())
        }
        LinkState::Error(text) => banner(
            error,
            icons::TRIANGLE_ALERT,
            tr("Bluetooth error."),
            message("{0} — retrying", &[&text]),
            Action::None,
        ),
        LinkState::NoAdapter => banner(
            error,
            icons::BLUETOOTH_OFF,
            tr("Bluetooth unavailable."),
            tr("You can view the Mac but cannot control it").into(),
            Action::None,
        ),
        LinkState::Unsupported => banner(
            error,
            icons::BLUETOOTH_OFF,
            tr("Incompatible Bluetooth adapter."),
            tr("BLE keyboard mode requires peripheral support").into(),
            Action::None,
        ),
        LinkState::Connected { .. } | LinkState::Connecting | LinkState::Pairing(_) | LinkState::Disabled => {
            return None;
        }
    })
}

/// Dismiss the current severity and lower levels for each topic. Clear that choice after recovery so a
/// recurring failure is visible.
#[derive(Debug, Default)]
pub struct Hidden(Vec<(Topic, Tone)>);

impl Hidden {
    /// Suppress this severity and lower levels for the given topic.
    pub fn hide(&mut self, topic: Topic, tone: Tone) {
        self.0.retain(|(t, _)| *t != topic);
        self.0.push((topic, tone));
    }

    /// Filter dismissed banners and clear recovered topics.
    pub fn filter(&mut self, banners: Vec<Banner>) -> Vec<Banner> {
        self.0.retain(|(topic, _)| banners.iter().any(|b| b.topic == *topic));
        banners
            .into_iter()
            .filter(|b| !self.0.iter().any(|&(topic, tone)| b.topic == topic && b.tone <= tone))
            .collect()
    }
}

/// Geometry and actions from the current frame.
pub struct Shown {
    /// Keep pointer events in this region local.
    pub rect: Rect,
    /// Prevent the full-screen toolbar from sliding in and displacing the button.
    pub button: Option<Rect>,
    /// Apply the same rule to the close button.
    pub close: Rect,
    pub command: Option<Command>,
}

/// Compute the action label and width.
fn button_label(ui: &Ui, label: &str, color: Color32) -> (Arc<Galley>, f32) {
    let text = ui.painter().layout_no_wrap(label.to_owned(), theme::bold(13.0), color);
    let width = text.size().x + 28.0;
    (text, width)
}

/// Reserve room for the action button or progress indicator.
fn action_width(ui: &Ui, action: &Action) -> f32 {
    match action {
        Action::Button(label, _) => button_label(ui, label, Color32::WHITE).1,
        Action::Busy(label) => 22.0 + button_label(ui, label, Color32::WHITE).0.size().x,
        Action::None => 0.0,
    }
}

/// Combine a bold summary and regular explanation, wrapping to two lines if needed.
fn text(ui: &Ui, banner: &Banner, width: f32) -> Arc<Galley> {
    let (_, _, color, _, _) = banner.tone.colors();
    let mut job = LayoutJob::default();
    job.append(&banner.title, 0.0, TextFormat::simple(theme::bold(FONT), Color32::WHITE));
    job.append(&banner.text, 6.0, TextFormat::simple(theme::body(FONT), color));
    let action = action_width(ui, &banner.action);
    let room = width - PAD - (GAP + CLOSE + CLOSE_RIGHT) - ICON - GAP - if action > 0.0 { GAP + action } else { 0.0 };
    job.wrap = TextWrapping { max_width: room.max(120.0), max_rows: 2, ..Default::default() };
    ui.painter().layout_job(job)
}

/// Height at the given width.
pub fn height(ui: &Ui, banner: &Banner, width: f32) -> f32 {
    HEIGHT.max(text(ui, banner, width).size().y + 20.0)
}

/// Draw across the available width.
pub fn show(ui: &mut Ui, left_top: egui::Pos2, width: f32, banner: &Banner) -> Shown {
    let (fill, edge, color, accent, on_accent) = banner.tone.colors();
    let galley = text(ui, banner, width);
    let rect = Rect::from_min_size(left_top, vec2(width, HEIGHT.max(galley.size().y + 20.0)));
    let painter = ui.painter();
    painter.rect_filled(rect, 0.0, fill);
    painter.hline(rect.x_range(), rect.bottom() - 0.5, Stroke::new(1.0, edge));
    // Center the group without overlapping the close button.
    let action = action_width(ui, &banner.action);
    let total = ICON + GAP + galley.size().x + if action > 0.0 { GAP + action } else { 0.0 };
    let right = rect.right() - CLOSE_RIGHT - CLOSE - GAP;
    let mut x = (rect.center().x - total / 2.0).min(right - total).max(rect.left() + PAD);
    let y = rect.center().y;
    widgets::paint_icon(ui, pos2(x + ICON / 2.0, y), banner.icon, ICON, accent);
    x += ICON + GAP;
    let text_rect = Rect::from_min_size(pos2(x, y - galley.size().y / 2.0), galley.size());
    ui.painter().galley(text_rect.min, galley.clone(), color);
    if galley.elided {
        let full = format!("{} {}", banner.title, banner.text);
        ui.interact(text_rect, ui.scope_id().with(("banner-text", &banner.title)), Sense::hover()).on_hover_text(full);
    }
    x += galley.size().x + GAP;
    let close = Rect::from_center_size(pos2(rect.right() - CLOSE_RIGHT - CLOSE / 2.0, y), Vec2::splat(CLOSE));
    let mut shown = Shown { rect, button: None, close, command: None };
    match &banner.action {
        Action::Button(label, command) => {
            let button = Rect::from_min_size(pos2(x, y - BUTTON_HEIGHT / 2.0), vec2(action, BUTTON_HEIGHT));
            let response = ui.interact(button, ui.scope_id().with(("banner-button", *label)), Sense::click());
            let fill = if response.is_pointer_button_down_on() {
                accent.gamma_multiply(0.85)
            } else if response.hovered() {
                accent.lerp_to_gamma(Color32::WHITE, 0.15)
            } else {
                accent
            };
            ui.painter().rect_filled(button, CornerRadius::same(theme::RADIUS_BUTTON), fill);
            let (label, _) = button_label(ui, label, on_accent);
            ui.painter().galley(button.center() - label.size() / 2.0, label, on_accent);
            if response.clicked() {
                shown.command = Some(*command);
            }
            shown.button = Some(button);
        }
        Action::Busy(label) => {
            let spinner = Rect::from_center_size(pos2(x + 7.0, y), vec2(14.0, 14.0));
            egui::Spinner::new().size(14.0).color(accent).paint_at(ui, spinner);
            let (label, _) = button_label(ui, label, color);
            ui.painter().galley(pos2(x + 22.0, y - label.size().y / 2.0), label, color);
        }
        Action::None => {}
    }
    let response = ui
        .interact(close, ui.scope_id().with(("banner-close", banner.topic)), Sense::click())
        .on_hover_text(tr("Dismiss until next time"));
    let fill = if response.is_pointer_button_down_on() {
        theme::PRESSED
    } else if response.hovered() {
        theme::HOVER
    } else {
        Color32::TRANSPARENT
    };
    ui.painter().rect_filled(close, CornerRadius::same(theme::RADIUS_BUTTON), fill);
    widgets::paint_icon(ui, close.center(), icons::X, 16.0, color);
    if response.clicked() {
        shown.command = Some(Command::HideBanner(banner.topic, banner.tone));
    }
    shown
}

#[cfg(test)]
mod tests {
    use super::*;

    fn context() -> Context {
        Context { can_reconnect: true, reconnecting: false, mac_silent: false, picture: true }
    }

    fn action(link: LinkState, cx: &Context) -> Option<Action> {
        list(&link, &VideoState::Starting, cx).into_iter().next().map(|b| b.action)
    }

    #[test]
    fn link_banners() {
        let cx = context();
        assert_eq!(action(LinkState::Connected { since: std::time::Instant::now() }, &cx), None);
        assert_eq!(action(LinkState::Connecting, &cx), None, "No banner during initial connection");
        assert_eq!(action(LinkState::Disabled, &cx), None);
        let reconnect = Some(Action::Button("Reconnect", Command::Reconnect));
        let repair = Some(Action::Button("Pair again…", Command::Open(Dialog::Setup(Step::Pair))));
        if cfg!(windows) {
            assert_eq!(
                action(LinkState::Lost(Why::Dropped), &Context { can_reconnect: false, ..cx }),
                Some(Action::None)
            );
        } else {
            assert_eq!(action(LinkState::Lost(Why::Dropped), &cx), reconnect);
            assert_eq!(action(LinkState::Retrying { why: Why::NoAnswer, retry: 2 }, &cx), reconnect);
            // A denied connection requires pairing again.
            assert_eq!(action(LinkState::Lost(Why::Denied), &cx), repair);
        }
        let reconnecting = Context { reconnecting: true, ..context() };
        assert_eq!(action(LinkState::Connecting, &reconnecting), Some(Action::Busy("Connecting…")));
        // The central overlay already explains the failure.
        assert_eq!(action(LinkState::Lost(Why::Dropped), &Context { mac_silent: true, ..context() }), None);
        let on = Some(Action::Button("Turn on Bluetooth", Command::BluetoothOn));
        assert_eq!(action(LinkState::BluetoothOff(Radio::Off), &cx), on);
        assert_eq!(action(LinkState::BluetoothOff(Radio::Blocked), &cx), on);
        assert_eq!(action(LinkState::BluetoothOff(Radio::TurningOn), &cx), Some(Action::Busy("Turning on…")));
        assert_eq!(action(LinkState::BluetoothOff(Radio::Switch), &cx), Some(Action::None));
        assert_eq!(action(LinkState::Unpaired(Unpaired::ByMac), &cx), repair);
        let banner = &list(&LinkState::Unpaired(Unpaired::ByMac), &VideoState::Busy, &cx);
        assert_eq!(banner.len(), 2, "Connection and capture banners");
        assert_eq!((banner[0].tone, banner[1].tone), (Tone::Error, Tone::Warning));
    }

    /// Render a banner, click the selected target and return the resulting action.
    fn click(banner: &Banner, target: fn(&Shown) -> Option<Rect>) -> Option<Command> {
        let ctx = egui::Context::default();
        theme::install(&ctx);
        let mut at = None;
        let mut command = None;
        for (n, events) in [vec![], vec![], vec![true], vec![false]].into_iter().enumerate() {
            let mut input = egui::RawInput {
                screen_rect: Some(Rect::from_min_size(egui::Pos2::ZERO, vec2(1280.0, 720.0))),
                time: Some(n as f64 * 0.1),
                ..Default::default()
            };
            if let Some(rect) = at {
                let pos = Rect::center(&rect);
                input.events.push(egui::Event::PointerMoved(pos));
                for pressed in events {
                    let primary = egui::PointerButton::Primary;
                    input.events.push(egui::Event::PointerButton {
                        pos,
                        button: primary,
                        pressed,
                        modifiers: Default::default(),
                    });
                }
            }
            let _ = ctx.run_ui(input, |ui| {
                let shown = show(ui, pos2(0.0, 46.0), 1280.0, banner);
                assert_eq!(shown.rect.height(), HEIGHT, "Fits on one line");
                at = target(&shown);
                command = command.take().or(shown.command);
            });
        }
        command
    }

    #[test]
    fn buttons_send_commands() {
        let banner = list(&LinkState::BluetoothOff(Radio::Off), &VideoState::Starting, &context()).remove(0);
        assert_eq!(click(&banner, |s| s.button), Some(Command::BluetoothOn));
        assert_eq!(click(&banner, |s| Some(s.close)), Some(Command::HideBanner(Topic::Link, Tone::Warning)));
    }

    #[test]
    fn hidden_until_over_or_worse() {
        let cx = context();
        let titles = |hidden: &mut Hidden, link: LinkState, video: VideoState| {
            hidden.filter(list(&link, &video, &cx)).into_iter().map(|b| b.title).collect::<Vec<_>>()
        };
        let lost = || LinkState::Lost(Why::Dropped);
        let mut hidden = Hidden::default();
        hidden.hide(Topic::Link, Tone::Warning);
        assert!(
            titles(&mut hidden, lost(), VideoState::Busy) == ["Capture card in use."],
            "Separate banner for the capture card"
        );
        assert!(titles(&mut hidden, LinkState::Retrying { why: Why::NoAnswer, retry: 2 }, VideoState::Busy).len() == 1);
        // A more severe error overrides dismissal.
        let unpaired = titles(&mut hidden, LinkState::Unpaired(Unpaired::ByMac), VideoState::Starting);
        assert_eq!(unpaired, ["This Mac forgot the laptop."]);
        assert!(titles(&mut hidden, lost(), VideoState::Starting).is_empty(), "Dismissed warning stays hidden");
        // Recovery clears dismissal.
        let connected = LinkState::Connected { since: std::time::Instant::now() };
        assert!(titles(&mut hidden, connected, VideoState::Starting).is_empty());
        assert_eq!(titles(&mut hidden, lost(), VideoState::Starting), ["Connection to Mac lost."]);
        // Dismissing an error suppresses related warnings too.
        hidden.hide(Topic::Link, Tone::Error);
        assert!(titles(&mut hidden, lost(), VideoState::Starting).is_empty());
        assert!(titles(&mut hidden, LinkState::NoAdapter, VideoState::Starting).is_empty());
    }
}
