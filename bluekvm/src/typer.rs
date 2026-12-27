//! Convert text to keyboard reports for macOS.
//!
//! Type text by replaying physical keystrokes for the active input source and switching layouts as needed.
//!
//! Key mappings follow Unicode CLDR macOS keyboard data for ABC, Russian and Russian PC.
//!
//! Assume Caps Lock is off and honor the delay following each report.

use std::time::Duration;

use crate::hid::{KeyboardState, Report};

/// Left Control, Shift and Alt modifier bits. Alt acts as Option on macOS.
const CTRL: u8 = 0x01;
const SHIFT: u8 = 0x02;
const OPTION: u8 = 0x04;

const RETURN: u8 = 0x28;
const TAB: u8 = 0x2B;
const SPACE: u8 = 0x2C;
/// macOS swaps the grave accent and extra ISO key usages on ISO hardware.
const GRAVE: u8 = 0x35;
const ISO_KEY: u8 = 0x64;

/// Reference key positions in ABC row order.
const LABELS: &str = concat!("`1234567890-=", "qwertyuiop[]\\", "asdfghjkl;'", "§zxcvbnm,./");

/// ANSI HID usages for reference positions.
#[rustfmt::skip]
const USAGES: [u8; 48] = [
    0x35, 0x1E, 0x1F, 0x20, 0x21, 0x22, 0x23, 0x24, 0x25, 0x26, 0x27, 0x2D, 0x2E,
    0x14, 0x1A, 0x08, 0x15, 0x17, 0x1C, 0x18, 0x0C, 0x12, 0x13, 0x2F, 0x30, 0x31,
    0x04, 0x16, 0x07, 0x09, 0x0A, 0x0B, 0x0D, 0x0E, 0x0F, 0x33, 0x34,
    0x64, 0x1D, 0x1B, 0x06, 0x19, 0x05, 0x11, 0x10, 0x36, 0x37, 0x38,
];

/// macOS input source.
pub struct Layout {
    /// Persisted layout identifier.
    pub id: &'static str,
    /// Name displayed on macOS.
    pub name: &'static str,
    /// Unmodified and shifted characters indexed by physical key.
    plain: &'static str,
    shift: &'static str,
    /// Option and Option + Shift mappings by reference key.
    option: (&'static str, &'static str),
    option_shift: (&'static str, &'static str),
    /// Dead key combinations, following letters and composed output.
    dead: &'static [(char, &'static str, &'static str)],
}

/// ABC, also known as U.S.
pub static ABC: Layout = Layout {
    id: "abc",
    name: "ABC",
    plain: concat!("`1234567890-=", "qwertyuiop[]\\", "asdfghjkl;'", "§zxcvbnm,./"),
    shift: concat!("~!@#$%^&*()_+", "QWERTYUIOP{}|", "ASDFGHJKL:\"", "±ZXCVBNM<>?"),
    option: (
        concat!("¡™£¢∞§¶•ªº–≠", "œ∑®†¥øπ“‘«", "åß∂ƒ©˙∆˚¬…æ", "Ω≈ç√∫µ≤≥÷"),
        concat!("1234567890-=", "qwrtyop[]\\", "asdfghjkl;'", "zxcvbm,./"),
    ),
    option_shift: (
        concat!("⁄€‹›ﬁﬂ‡°·‚—", "Œ„´‰ˇÁ¨ˆØ∏”’»", "ÅÍÎÏ˝ÓÔÒÚÆ", "¸˛Ç◊ı˜Â¯˘¿"),
        concat!("1234567890-", "qwertyuiop[]\\", "asdfghjl;'", "zxcvbnm,./"),
    ),
    dead: &[
        ('`', "aAeEiIoOuU", "àÀèÈìÌòÒùÙ"),
        ('e', "aAeEiIoOuU", "áÁéÉíÍóÓúÚ"),
        ('u', "aAeEiIoOuUyY", "äÄëËïÏöÖüÜÿŸ"),
        ('i', "aAeEiIoOuU", "âÂêÊîÎôÔûÛ"),
        ('n', "aAnNoO", "ãÃñÑõÕ"),
    ],
};

/// Russian PC follows the familiar Windows punctuation layout.
pub static RUSSIAN_PC: Layout = Layout {
    id: "russian_pc",
    name: "Russian – PC",
    plain: concat!("ё1234567890-=", "йцукенгшщзхъ\\", "фывапролджэ", "ёячсмитьбю."),
    shift: concat!("Ё!\"№;%:?*()_+", "ЙЦУКЕНГШЩЗХЪ/", "ФЫВАПРОЛДЖЭ", "ЁЯЧСМИТЬБЮ,"),
    option: ("–«…“‘", "-]g[p"),
    option_shift: ("—»”’„", "-][po"),
    dead: &[],
};

/// Apple Russian uses Shift + 7 and Shift + 6 for period and comma.
pub static RUSSIAN: Layout = Layout {
    id: "russian",
    name: "Russian",
    plain: concat!("]1234567890-=", "йцукенгшщзхъё", "фывапролджэ", ">ячсмитьбю/"),
    shift: concat!("[!\"№%:,.;()_+", "ЙЦУКЕНГШЩЗХЪЁ", "ФЫВАПРОЛДЖЭ", "<ЯЧСМИТЬБЮ?"),
    option: ("–»…“‘", "-=;[p"),
    option_shift: ("—«”’„", "-=[p/"),
    dead: &[],
};

/// Supported input sources.
pub static LAYOUTS: [&Layout; 3] = [&ABC, &RUSSIAN_PC, &RUSSIAN];

/// Resolve a saved layout identifier.
pub fn layout(id: &str) -> Option<&'static Layout> {
    LAYOUTS.into_iter().find(|l| l.id == id)
}

/// One physical keystroke with ANSI usage and modifiers.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
struct Stroke {
    key: u8,
    modifiers: u8,
}

impl Layout {
    /// A character can require a second stroke after a dead key.
    fn find(&self, c: char) -> Option<(Stroke, Option<Stroke>)> {
        let layers = [
            (self.plain, LABELS, 0),
            (self.shift, LABELS, SHIFT),
            (self.option.0, self.option.1, OPTION),
            (self.option_shift.0, self.option_shift.1, OPTION | SHIFT),
        ];
        let single = layers.into_iter().find_map(|(chars, keys, modifiers)| {
            let i = chars.chars().position(|x| x == c)?;
            Some(Stroke { key: key_of(keys.chars().nth(i)?)?, modifiers })
        });
        if let Some(stroke) = single {
            return Some((stroke, None));
        }
        self.dead.iter().find_map(|&(key, letters, results)| {
            let i = results.chars().position(|x| x == c)?;
            let (letter, _) = self.find(letters.chars().nth(i)?)?;
            Some((Stroke { key: key_of(key)?, modifiers: OPTION }, Some(letter)))
        })
    }
}

/// Find the HID usage for an ABC label.
fn key_of(label: char) -> Option<u8> {
    LABELS.chars().position(|l| l == label).map(|i| USAGES[i])
}

/// Keys shared by every supported layout.
fn same_everywhere(c: char) -> Option<u8> {
    match c {
        '\n' | '\r' | '\u{2028}' | '\u{2029}' => Some(RETURN),
        '\t' => Some(TAB),
        // Normalize special spaces to plain space to avoid invoking Option + Space launchers.
        ' ' | '\u{A0}' | '\u{2000}'..='\u{200A}' | '\u{202F}' | '\u{205F}' | '\u{3000}' => Some(SPACE),
        _ => None,
    }
}

/// Handle invisible controls, soft hyphens and zero-width characters.
fn invisible(c: char) -> bool {
    c.is_control()
        || matches!(c, '\u{AD}' | '\u{200B}'..='\u{200F}' | '\u{2060}'..='\u{2064}' | '\u{FE00}'..='\u{FE0F}' | '\u{FEFF}')
}

/// Compiled typing sequence for the Mac.
#[derive(Debug)]
pub struct Plan {
    /// Ordered reports. Start with no keys held.
    pub steps: Vec<Step>,
    /// List each unsupported character once in encounter order.
    pub skipped: Vec<char>,
    /// Number of Control + Space input source changes.
    pub switches: usize,
    /// Total character count for progress reporting.
    pub total: usize,
}

/// One report and the state the sender needs after it.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Step {
    pub report: Report,
    /// Delay before the next report.
    pub pause: Pause,
    /// Characters completed through this step.
    pub done: usize,
}

/// Delay category converted to a duration by the selected speed.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Pause {
    /// Normal interval between keys.
    Key,
    /// Keep the source-switch chord pressed long enough for macOS to recognize it.
    Hold,
    /// Allow the target input source to activate before typing the next character.
    Settle,
}

/// Slow mode gives less responsive applications additional time.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug, Default)]
pub enum Speed {
    #[default]
    Normal,
    Slow,
}

impl Speed {
    /// Match layout-switch timing to the Mac shortcuts menu.
    pub fn wait(self, pause: Pause) -> Duration {
        let ms = match (pause, self) {
            (Pause::Key, Speed::Normal) => 8,
            (Pause::Key, Speed::Slow) => 30,
            (Pause::Hold, _) => 100,
            (Pause::Settle, Speed::Normal) => 300,
            (Pause::Settle, Speed::Slow) => 600,
        };
        Duration::from_millis(ms)
    }
}

impl Plan {
    /// Estimate the total typing duration.
    pub fn duration(&self, speed: Speed) -> Duration {
        self.steps.iter().map(|s| speed.wait(s.pause)).sum()
    }

    /// Append a final Return after restoring the initial input source.
    pub fn press_return(&mut self) {
        let mut keys = Keys { kbd: KeyboardState::default(), steps: Vec::new(), iso: false };
        keys.tap(Stroke { key: RETURN, modifiers: 0 }, self.total);
        self.steps.extend(keys.steps);
    }

    /// Keep only the required cleanup after cancellation at the specified report boundary.
    pub fn stop(&mut self, sent: usize) {
        let sent = sent.min(self.steps.len());
        let Some(last) = sent.checked_sub(1).map(|i| self.steps[i]) else {
            self.steps.clear(); // No reports have been sent, so no cleanup is needed.
            return;
        };
        let mut end = sent;
        if last.pause == Pause::Hold {
            let rest = &self.steps[sent..];
            end += rest.iter().position(|s| s.pause == Pause::Settle).map_or(rest.len(), |i| i + 1);
        }
        self.steps.truncate(end);
        let switched = self.steps.iter().filter(|s| s.pause == Pause::Settle).count();
        let done = self.steps.last().map_or(last.done, |s| s.done);
        let mut keys = Keys { kbd: KeyboardState::default(), steps: Vec::new(), iso: false };
        if self.steps.last().is_some_and(|s| s.report != keys.kbd.report()) {
            keys.send(Pause::Key, done);
        }
        if switched % 2 == 1 {
            keys.switch(done);
        }
        self.steps.extend(keys.steps);
    }
}

/// Plan text for the current source and an optional alternate selected with Control + Space.
pub fn plan(text: &str, current: &Layout, other: Option<&Layout>, keyboard_type: &str) -> Plan {
    let layouts = [Some(current), other];
    let chars: Vec<char> = text.chars().collect();
    let mut keys = Keys { kbd: KeyboardState::default(), steps: Vec::new(), iso: keyboard_type == "iso" };
    let (mut skipped, mut switches, mut on) = (Vec::new(), 0, 0);
    let mut i = 0;
    while i < chars.len() {
        let (c, start) = (chars[i], i);
        i += 1;
        if c == '\r' && chars.get(i) == Some(&'\n') {
            i += 1; // Treat CRLF as one Return.
        }
        if let Some(key) = same_everywhere(c) {
            keys.tap(Stroke { key, modifiers: 0 }, i);
            continue;
        }
        if invisible(c) {
            continue;
        }
        // Try the current source first and switch only when needed.
        let found = [on, 1 - on].into_iter().find_map(|l| Some((l, layouts[l]?.find(c)?)));
        let Some((l, (first, second))) = found else {
            if !skipped.contains(&c) {
                skipped.push(c);
            }
            continue;
        };
        if l != on {
            keys.switch(start);
            (on, switches) = (l, switches + 1);
        }
        keys.tap(first, i);
        if let Some(second) = second {
            keys.tap(second, i);
        }
    }
    if on != 0 {
        keys.switch(chars.len()); // Restore the starting input source.
        switches += 1;
    }
    keys.set_modifiers(0, chars.len());
    Plan { steps: keys.steps, skipped, switches, total: chars.len() }
}

/// Emit modifier changes before the main key as on a physical keyboard.
struct Keys {
    kbd: KeyboardState,
    steps: Vec<Step>,
    iso: bool,
}

impl Keys {
    fn send(&mut self, pause: Pause, done: usize) {
        self.steps.push(Step { report: self.kbd.report(), pause, done });
    }

    fn set_modifiers(&mut self, modifiers: u8, done: usize) {
        if self.kbd.modifiers != modifiers {
            self.kbd.modifiers = modifiers;
            self.send(Pause::Key, done);
        }
    }

    /// Press and release one key.
    fn tap(&mut self, stroke: Stroke, done: usize) {
        self.set_modifiers(stroke.modifiers, done);
        let usage = match stroke.key {
            GRAVE if self.iso => ISO_KEY,
            ISO_KEY if self.iso => GRAVE,
            key => key,
        };
        self.kbd.press(usage);
        self.send(Pause::Key, done);
        self.kbd.release(usage);
        self.send(Pause::Key, done);
    }

    /// Send the timed Control + Space sequence and release modifiers.
    fn switch(&mut self, done: usize) {
        self.kbd.modifiers = CTRL;
        self.send(Pause::Hold, done);
        self.kbd.press(SPACE);
        self.send(Pause::Hold, done);
        self.kbd.release(SPACE);
        self.send(Pause::Hold, done);
        self.kbd.modifiers = 0;
        self.send(Pause::Settle, done);
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    /// Look up an ABC label by HID usage.
    fn label(usage: u8) -> char {
        LABELS.chars().nth(USAGES.iter().position(|&u| u == usage).unwrap()).unwrap()
    }

    /// Format report sequences as modifiers and ABC labels for tests.
    fn keys(plan: &Plan) -> String {
        let mut out = Vec::new();
        let mut held = 0;
        for step in &plan.steps {
            let bytes = step.report.as_bytes();
            let (modifiers, key) = (bytes[1], bytes[3]);
            assert!(bytes[4..].iter().all(|&k| k == 0), "Two keys pressed at once");
            if key != 0 && held == 0 {
                let mut s: String = [(CTRL, '⌃'), (OPTION, '⌥'), (SHIFT, '⇧')]
                    .iter()
                    .filter(|m| modifiers & m.0 != 0)
                    .map(|m| m.1)
                    .collect();
                s.push(match key {
                    SPACE => '␣',
                    RETURN => '⏎',
                    TAB => '⇥',
                    _ => label(key),
                });
                out.push(s);
            }
            held = key;
        }
        out.join(" ")
    }

    /// Replay a plan against the configured pair of layouts.
    pub(crate) fn replay(plan: &Plan, layouts: [&Layout; 2], keyboard_type: &str) -> String {
        let mut text = String::new();
        let (mut on, mut held, mut dead) = (0, 0, None);
        for step in &plan.steps {
            let bytes = step.report.as_bytes();
            let (modifiers, key) = (bytes[1], bytes[3]);
            let down = key != 0 && held == 0;
            held = key;
            if !down {
                continue;
            }
            let key = match key {
                GRAVE if keyboard_type == "iso" => ISO_KEY,
                ISO_KEY if keyboard_type == "iso" => GRAVE,
                key => key,
            };
            let layout = layouts[on];
            let on_key = |(chars, keys): (&str, &str)| {
                let i = keys.chars().position(|k| k == label(key)).unwrap();
                chars.chars().nth(i).unwrap()
            };
            let c = match (modifiers, key) {
                (CTRL, SPACE) => {
                    on = 1 - on;
                    continue;
                }
                (0, SPACE) => ' ',
                (0, RETURN) => '\n',
                (0, TAB) => '\t',
                (0, _) => on_key((layout.plain, LABELS)),
                (SHIFT, _) => on_key((layout.shift, LABELS)),
                (OPTION, _) => match layout.dead.iter().find(|d| d.0 == label(key)) {
                    Some(d) => {
                        dead = Some(d);
                        continue;
                    }
                    None => on_key(layout.option),
                },
                _ => on_key(layout.option_shift),
            };
            match dead.take() {
                Some((_, letters, results)) => {
                    text.push(results.chars().nth(letters.chars().position(|l| l == c).unwrap()).unwrap())
                }
                None => text.push(c),
            }
        }
        assert_eq!(on, 0, "Mac input source was not restored");
        text
    }

    #[test]
    fn english() {
        let p = plan("Hi, you!", &ABC, Some(&RUSSIAN_PC), "ansi");
        assert_eq!(keys(&p), "⇧h i , ␣ y o u ⇧1");
        assert_eq!((p.switches, p.skipped.len(), p.total), (0, 0, 8));
    }

    #[test]
    fn russian() {
        let p = plan("Привет, ёжик.", &RUSSIAN_PC, Some(&ABC), "ansi");
        assert_eq!(keys(&p), "⇧g h b d t n ⇧/ ␣ ` ; b r /");
        assert_eq!(p.switches, 0);
        // Use ABC for square brackets unavailable in Russian PC.
        let p = plan("[ок]", &RUSSIAN_PC, Some(&ABC), "ansi");
        assert_eq!(keys(&p), "⌃␣ [ ⌃␣ j r ⌃␣ ] ⌃␣");
        let p = plan("Привет, ёжик.", &RUSSIAN, Some(&ABC), "ansi");
        assert_eq!(keys(&p), "⇧g h b d t n ⇧6 ␣ \\ ; b r ⇧7");
    }

    #[test]
    fn mixed() {
        let p = plan("Hello, мир! ok", &ABC, Some(&RUSSIAN_PC), "ansi");
        assert_eq!(keys(&p), "⇧h e l l o , ␣ ⌃␣ v b h ⇧1 ␣ ⌃␣ o k");
        assert_eq!(p.switches, 2);
        // Start in Russian and restore it at the end.
        let p = plan("Привет, world", &RUSSIAN_PC, Some(&ABC), "ansi");
        assert_eq!(keys(&p), "⇧g h b d t n ⇧/ ␣ ⌃␣ w o r l d ⌃␣");
        assert_eq!(p.switches, 2);
    }

    #[test]
    fn option_symbols() {
        let p = plan("— – … « » “ ” ‘ ’", &ABC, None, "ansi");
        assert_eq!(keys(&p), "⌥⇧- ␣ ⌥- ␣ ⌥; ␣ ⌥\\ ␣ ⌥⇧\\ ␣ ⌥[ ␣ ⌥⇧[ ␣ ⌥] ␣ ⌥⇧]");
        // Use Russian characters directly when the current layout supports them.
        let p = plan("«Ёлки — палки…»", &RUSSIAN_PC, Some(&ABC), "ansi");
        assert_eq!(keys(&p), "⌥] ⇧` k r b ␣ ⌥⇧- ␣ g f k r b ⌥g ⌥⇧]");
        let p = plan("«Ёлки — палки…»", &RUSSIAN, Some(&ABC), "ansi");
        assert_eq!(keys(&p), "⌥⇧= ⇧\\ k r b ␣ ⌥⇧- ␣ g f k r b ⌥; ⌥=");
        assert_eq!(p.switches, 0);
    }

    #[test]
    fn dead_keys() {
        assert_eq!(keys(&plan("café Müller", &ABC, None, "ansi")), "c a f ⌥e e ␣ ⇧m ⌥u u l l e r");
    }

    #[test]
    fn return_tab_and_spaces() {
        assert_eq!(keys(&plan("a\tb\r\nc\rd\n", &ABC, None, "ansi")), "a ⇥ b ⏎ c ⏎ d ⏎");
        let p = plan("a\u{A0}b\u{200B}c\u{AD}d", &ABC, None, "ansi");
        assert_eq!(keys(&p), "a ␣ b c d");
        assert!(p.skipped.is_empty());
    }

    #[test]
    fn skipped() {
        let p = plan("ok ✓ 😀 ₽ ✓", &ABC, Some(&RUSSIAN_PC), "ansi");
        assert_eq!(p.skipped, ['✓', '😀', '₽']);
        assert_eq!(keys(&p), "o k ␣ ␣ ␣ ␣");
        // One source cannot type characters available only in another layout.
        let p = plan("мир ok", &ABC, None, "ansi");
        assert_eq!(p.skipped, ['м', 'и', 'р']);
        assert_eq!((keys(&p).as_str(), p.switches), ("␣ o k", 0));
    }

    #[test]
    fn iso_swaps_grave() {
        let usages = |text, layout, keyboard_type| -> Vec<u8> {
            let p = plan(text, layout, None, keyboard_type);
            p.steps.iter().map(|s| s.report.as_bytes()[3]).filter(|&k| k != 0).collect()
        };
        assert_eq!(usages("ё", &RUSSIAN_PC, "ansi"), [GRAVE]);
        assert_eq!(usages("ё", &RUSSIAN_PC, "jis"), [GRAVE]);
        assert_eq!(usages("ё", &RUSSIAN_PC, "iso"), [ISO_KEY]);
        assert_eq!(usages("Ж", &RUSSIAN_PC, "iso"), [0x33], "ISO leaves other keys unchanged");
        assert_eq!(usages("`", &ABC, "ansi"), [GRAVE]);
        assert_eq!(usages("`", &ABC, "iso"), [ISO_KEY]);
    }

    #[test]
    fn reports() {
        let report = |modifiers, key| {
            let mut k = KeyboardState { modifiers, keys: Vec::new() };
            if key != 0 {
                k.press(key);
            }
            (k.report(), Pause::Key, 1)
        };
        let with = |r: (Report, Pause, usize), pause, done| (r.0, pause, done);
        let p = plan("Aж", &ABC, Some(&RUSSIAN_PC), "ansi");
        let got: Vec<_> = p.steps.iter().map(|s| (s.report, s.pause, s.done)).collect();
        // Use chord delays between Control and Space transitions and a longer delay after release.
        let switch = |done| {
            let held = [report(CTRL, 0), report(CTRL, SPACE), report(CTRL, 0)].map(|r| with(r, Pause::Hold, done));
            [held[0], held[1], held[2], with(report(0, 0), Pause::Settle, done)]
        };
        let mut expected = vec![report(SHIFT, 0), report(SHIFT, 0x04), report(SHIFT, 0)];
        expected.extend(switch(1));
        expected.extend([report(0, 0x33), report(0, 0)].map(|r| with(r, Pause::Key, 2)));
        expected.extend(switch(2));
        assert_eq!(got, expected);
        assert_eq!(p.duration(Speed::Normal), Duration::from_millis(5 * 8 + 6 * 100 + 2 * 300));
        assert_eq!(p.duration(Speed::Slow), Duration::from_millis(5 * 30 + 6 * 100 + 2 * 600));
    }

    /// Return follows restoration of the starting layout.
    #[test]
    fn return_at_the_end() {
        let mut p = plan("мир", &ABC, Some(&RUSSIAN_PC), "ansi");
        p.press_return();
        assert_eq!(keys(&p), "⌃␣ v b h ⌃␣ ⏎");
        assert_eq!(replay(&p, [&ABC, &RUSSIAN_PC], "ansi"), "мир\n");
        let last = p.steps.last().unwrap();
        assert_eq!((last.report, last.done), (KeyboardState::default().report(), 3));
    }

    /// Interrupt at every report boundary and verify released keys and the original layout.
    #[test]
    fn stop_anywhere() {
        let texts = ["Hello, мир! ok", "Привет, world", "café — «ёлки»", "Aж"];
        for (a, b) in [(&ABC, &RUSSIAN_PC), (&RUSSIAN, &ABC)] {
            for text in texts {
                let full = plan(text, a, Some(b), "iso");
                for sent in 0..=full.steps.len() {
                    let mut p = plan(text, a, Some(b), "iso");
                    p.stop(sent);
                    let what = format!("{text:?}, {} → {}, after {sent}", a.id, b.id);
                    assert_eq!(p.steps[..sent.min(p.steps.len())], full.steps[..sent], "{what}: preserve sent prefix");
                    // Replay checks layout restoration too.
                    let typed = replay(&p, [a, b], "iso");
                    assert!(text.starts_with(&typed), "{what}: {typed:?}");
                    if let Some(last) = p.steps.last() {
                        assert_eq!(last.report, KeyboardState::default().report(), "{what}: keys still pressed");
                    }
                    // Complete any pending source change, release keys and restore the layout.
                    assert!(p.steps.len() <= sent + 3 + 1 + 4, "{what}: tail {}", p.steps.len() - sent);
                }
                // Nothing remains after a completed plan.
                let mut p = plan(text, a, Some(b), "iso");
                p.stop(full.steps.len());
                assert_eq!(p.steps, full.steps);
            }
        }
        // Finish an interrupted switch before switching back.
        let mut p = plan("мир", &ABC, Some(&RUSSIAN_PC), "ansi");
        p.stop(2);
        assert_eq!(keys(&p), "⌃␣ ⌃␣");
        assert_eq!(p.steps.iter().map(|s| s.pause).filter(|s| *s == Pause::Settle).count(), 2);
    }

    /// Verify exact round trips from both starting layouts and physical keyboard types.
    #[test]
    fn mac_types_the_same() {
        let texts = [
            "Hello, world!",
            "Привет, мир! Ёлка, ёж.",
            "Сборка готова: https://ci.example.com/b/4182 — проверь, пожалуйста.",
            "«Ёлочки», „лапки“, ‘одиночные’ и “английские” — с тире – и многоточием…",
            "café, naïve, Ångström, Ñandú, Übermäßig",
            "[]{}<>@#$%^&*()_+-=|\\/?.,;:'\"`~№",
            "a\tb\nc",
            "Mixed: тест test тест, 2+2=4.",
        ];
        for keyboard_type in ["ansi", "iso"] {
            for (a, b) in [(&ABC, &RUSSIAN_PC), (&RUSSIAN_PC, &ABC), (&ABC, &RUSSIAN), (&RUSSIAN, &ABC)] {
                for text in texts {
                    let p = plan(text, a, Some(b), keyboard_type);
                    let what = format!("{text:?}: {} → {}, {keyboard_type}", a.id, b.id);
                    assert!(p.skipped.is_empty(), "{what}: {:?}", p.skipped);
                    assert_eq!(replay(&p, [a, b], keyboard_type), text, "{what}");
                    assert!(p.steps.windows(2).all(|w| w[0].done <= w[1].done), "{what}");
                    let last = p.steps.last().unwrap();
                    assert_eq!((last.report, last.done), (KeyboardState::default().report(), p.total), "{what}");
                }
            }
        }
    }

    #[test]
    fn tables() {
        assert_eq!(LABELS.chars().count(), USAGES.len());
        for l in LAYOUTS {
            assert_eq!((l.plain.chars().count(), l.shift.chars().count()), (USAGES.len(), USAGES.len()), "{}", l.id);
            for (chars, keys) in [l.option, l.option_shift] {
                assert_eq!(chars.chars().count(), keys.chars().count(), "{}", l.id);
                for (i, k) in keys.chars().enumerate() {
                    assert!(key_of(k).is_some() && !keys.chars().skip(i + 1).any(|x| x == k), "{}: {k}", l.id);
                }
            }
            for &(key, letters, results) in l.dead {
                assert!(key_of(key).is_some() && !l.option.1.contains(key), "{}: {key}", l.id);
                assert_eq!(letters.chars().count(), results.chars().count(), "{}: {key}", l.id);
                assert!(letters.chars().all(|c| l.find(c).is_some_and(|f| f.1.is_none())), "{}: {key}", l.id);
            }
        }
        assert_eq!(layout("russian_pc").map(|l| l.name), Some("Russian – PC"));
        assert!(layout("dvorak").is_none());
    }
}
