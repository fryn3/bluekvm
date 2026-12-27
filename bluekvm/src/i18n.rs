//! Application language belongs to the UI thread. Device protocols, text sent to
//! the Mac and logs from worker threads always retain their original values.
use std::cell::Cell;
use std::collections::HashMap;
use std::fmt::{Display, Write};
use std::sync::OnceLock;

pub struct Language {
    pub code: &'static str,
    pub name: &'static str,
    pub flag: &'static [u8],
    source: &'static str,
    messages: OnceLock<HashMap<String, String>>,
}

macro_rules! language {
    ($code:literal, $name:literal, $flag:literal) => {
        Language {
            code: $code,
            name: $name,
            flag: include_bytes!(concat!("../../locales/flags/", $flag, ".png")),
            source: include_str!(concat!("../../locales/", $code, ".json")),
            messages: OnceLock::new(),
        }
    };
}

pub static LANGUAGES: [Language; 11] = [
    language!("en", "English", "us"),
    language!("de", "Deutsch", "de"),
    language!("es", "Español", "es"),
    language!("fr", "Français", "fr"),
    language!("it", "Italiano", "it"),
    language!("pt", "Português", "br"),
    language!("ru", "Русский", "ru"),
    language!("tr", "Türkçe", "tr"),
    language!("zh", "简体中文", "cn"),
    language!("ja", "日本語", "jp"),
    language!("ko", "한국어", "kr"),
];

thread_local! {static CURRENT: Cell<usize> = const { Cell::new(0) };}

pub fn index(code: &str) -> usize {
    LANGUAGES.iter().position(|language| language.code == code).unwrap_or_default()
}

pub fn select(code: &str) {
    CURRENT.set(index(code));
}

pub fn current() -> &'static Language {
    &LANGUAGES[CURRENT.get()]
}

pub fn tr(text: &str) -> &str {
    let language = current();
    if language.code == "en" {
        return text;
    }
    let messages =
        language.messages.get_or_init(|| serde_json::from_str(language.source).expect("embedded translations"));
    messages.get(text).map_or(text, String::as_str)
}

/// Numbered fields can move in translation. Do not interpret braces inside user input.
pub fn message(key: &str, values: &[&dyn Display]) -> String {
    let mut text = tr(key);
    let mut out = String::with_capacity(text.len());
    while let Some((before, rest)) = text.split_once('{') {
        out.push_str(before);
        if let Some((index, tail)) = rest.split_once('}')
            && let Some(value) = index.parse::<usize>().ok().and_then(|i| values.get(i))
        {
            let _ = write!(&mut out, "{value}");
            text = tail;
        } else {
            out.push('{');
            text = rest;
        }
    }
    out.push_str(text);
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::BTreeMap;

    #[test]
    fn translations_cover_the_same_messages_and_arguments() {
        let load = |l: &Language| serde_json::from_str::<BTreeMap<String, String>>(l.source).unwrap();
        let fields = |s: &str| {
            let mut f: Vec<_> =
                s.split('{').skip(1).map(|x| x.split_once('}').unwrap().0.parse::<usize>().unwrap()).collect();
            f.sort_unstable();
            f
        };
        let english = load(&LANGUAGES[0]);
        assert!(english.len() > 500);
        for language in &LANGUAGES {
            let entries = load(language);
            assert!(entries.keys().eq(english.keys()), "{}", language.code);
            for (key, translated) in entries {
                assert!(!translated.trim().is_empty(), "{key}");
                assert_eq!(fields(&key), fields(&translated), "{} {key}", language.code);
            }
        }
    }

    #[test]
    fn translations_preserve_device_names_commands_and_shortcuts() {
        // The device name may be localized by macOS. Match the name shown
        // in our pairing dialog or the original English device name.
        for language in &LANGUAGES {
            let catalog: BTreeMap<String, String> = serde_json::from_str(language.source).unwrap();
            for (key, translated) in &catalog {
                if key.contains("Bluetooth Device") {
                    assert!(
                        translated.contains(&catalog["Bluetooth Device"]) || translated.contains("Bluetooth Device"),
                        "{} {key}",
                        language.code
                    );
                }
                let normalize = |s: &str| s.replace([' ', '\u{a0}'], "");
                let source = normalize(key);
                let target = normalize(translated);
                for literal in [
                    "ANSI",
                    "ISO",
                    "JIS",
                    "MJPEG",
                    "HDMI",
                    "USB-C",
                    "OTG",
                    "HID",
                    "F11",
                    "F14",
                    "F15",
                    "Alt+Tab",
                    "Shift+7",
                    "Shift+6",
                    "Ctrl+V",
                    "⌃Space",
                    "{0}Space",
                    "{1}Space",
                    "--no-bt",
                    "no_new_privs",
                ] {
                    if source.contains(literal) {
                        assert!(target.contains(literal), "{} lost {literal} in {key}", language.code);
                    }
                }
                if key.contains("bluekvm pair") {
                    assert!(
                        translated
                            .split_once("bluekvm pair")
                            .is_some_and(|(_, rest)| rest.is_empty() || rest.starts_with(' ')),
                        "{} {key}",
                        language.code
                    );
                }
            }
        }
    }

    #[test]
    fn switching_is_immediate_and_does_not_format_input_twice() {
        select("ru");
        assert_eq!(tr("Settings"), "Настройки");
        assert_eq!(tr("Unknown label"), "Unknown label");
        select("unknown");
        assert_eq!(tr("Settings"), "Settings");
        assert_eq!(message("{1} {0}", &[&"mac", &"a{0}"]), "a{0} mac");
    }
}
