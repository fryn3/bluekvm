//! Desktop settings and storage in config.json.
//!
//! Apply and save UI changes immediately. Command-line overrides last one run except for the physical keyboard
//! type. Preserve unknown legacy keys.

use serde_json::{Value, json};

use crate::config;
use crate::typer::{self, Layout};

/// Switch key names, HID usages matching SDL scancodes and display labels.
pub const RELEASE_KEYS: [(&str, u8, &str); 7] = [
    ("rctrl", 0xE4, "Right Ctrl"),
    ("ralt", 0xE6, "Right Alt"),
    ("rsuper", 0xE7, "Right Super"),
    ("menu", 0x65, "Menu"),
    ("pause", 0x48, "Pause"),
    ("scrolllock", 0x47, "Scroll Lock"),
    ("insert", 0x49, "Insert"),
];

/// Idle keys with no common standalone action. Avoid F14 and F15, which macOS maps to brightness.
pub const STAY_AWAKE_KEYS: [(&str, Option<u8>, &str); 9] = [
    ("none", None, "None"),
    ("shift", Some(0xE1), "Shift"),
    ("control", Some(0xE0), "Control"),
    ("option", Some(0xE2), "Option"),
    ("f13", Some(0x68), "F13"),
    ("f16", Some(0x6B), "F16"),
    ("f17", Some(0x6C), "F17"),
    ("f18", Some(0x6D), "F18"),
    ("f19", Some(0x6E), "F19"),
];

/// Input source combinations for clipboard typing. Control + Space switches between the two most recent
/// layouts. ABC is always first.
pub const MAC_LAYOUTS: [(&str, &[&str]); 3] =
    [("abc+russian_pc", &["abc", "russian_pc"]), ("abc+russian", &["abc", "russian"]), ("abc", &["abc"])];

pub const WHEEL_SCALES: [f64; 8] = [0.25, 0.5, 0.75, 1.0, 1.5, 2.0, 3.0, 4.0];
pub const FPS: [u32; 2] = [30, 60];
pub const SIZES: [(u32, u32); 2] = [(1280, 720), (1920, 1080)];
/// Present capture quality as one choice while retaining separate size and frame rate keys.
pub const QUALITIES: [((u32, u32), u32); 4] =
    [((1920, 1080), 60), ((1280, 720), 60), ((1920, 1080), 30), ((1280, 720), 30)];
/// Limit decode and presentation work independently of the card's own rate. Zero accepts all frames.
pub const MAX_FPS: [u32; 3] = [0, 30, 15];
/// Select bicubic sharpness or lower-cost hardware bilinear enlargement.
pub const SCALES: [(&str, &str); 2] = [("sharp", "Sharp"), ("economy", "Efficient")];

/// Idle period before tapping a key or moving the Mac pointer.
pub const STAY_AWAKE_SECONDS: f64 = 30.0;
/// Interval between diagnostic frames.
pub const SNAPSHOT_SECONDS: f64 = 2.0;
/// Time to dim paused video in an unfocused window.
pub const DIM_SECONDS: f64 = 3.0;

#[derive(Clone, Debug, PartialEq)]
pub struct Options {
    pub language: &'static str,
    pub size: (u32, u32),
    /// The card buffers a few frames. At 60 fps they represent half the delay of 30 fps.
    pub fps: u32,
    pub release_key: &'static str,
    pub swap_alt_cmd: bool,
    pub keyboard_type: &'static str,
    /// Key into the Mac input source table.
    pub mac_layouts: &'static str,
    pub wheel_scale: f64,
    /// Master switch separate from the chosen key and motion settings.
    pub stay_awake: bool,
    pub stay_awake_key: &'static str,
    pub stay_awake_mouse: bool,
    /// Lock the Mac on laptop lock or suspend.
    pub lock_with_laptop: bool,
    /// Send the Mac lock chord before shutting down the link.
    pub lock_on_close: bool,
    pub fullscreen: bool,
    /// Keep the full-screen toolbar pinned above the picture.
    pub pin_header: bool,
    pub freeze_unfocused: bool,
    /// Decode cap from MAX_FPS.
    pub max_fps: u32,
    /// Scaling mode identifier.
    pub scale: &'static str,
    pub mute: bool,
    pub metrics: bool,
    pub verbose: bool,
}

impl Default for Options {
    fn default() -> Self {
        Options {
            language: "en",
            size: (1920, 1080),
            fps: 60,
            release_key: "rctrl",
            swap_alt_cmd: false,
            keyboard_type: "ansi",
            mac_layouts: MAC_LAYOUTS[0].0,
            wheel_scale: 1.0,
            // Older configurations relied on key and pointer settings alone.
            stay_awake: true,
            stay_awake_key: "none",
            stay_awake_mouse: false,
            // Coordinate locking with the laptop if idle prevention keeps the Mac awake.
            lock_with_laptop: true,
            lock_on_close: false,
            fullscreen: false,
            pin_header: false,
            freeze_unfocused: false,
            max_fps: 0,
            scale: SCALES[0].0,
            mute: false,
            metrics: true,
            verbose: false,
        }
    }
}

/// Resolve a saved key to the matching static string.
fn key_of<T>(table: &[T], name: Option<&str>, key: impl Fn(&T) -> &'static str) -> Option<&'static str> {
    let name = name?;
    table.iter().map(key).find(|k| *k == name)
}

pub fn release_key(key: &str) -> (u8, &'static str) {
    let k = RELEASE_KEYS.iter().find(|k| k.0 == key).unwrap_or(&RELEASE_KEYS[0]);
    (k.1, k.2)
}

pub fn stay_awake_key(key: &str) -> (Option<u8>, &'static str) {
    let k = STAY_AWAKE_KEYS.iter().find(|k| k.0 == key).unwrap_or(&STAY_AWAKE_KEYS[0]);
    (k.1, k.2)
}

/// Return one or two layouts, starting with ABC.
pub fn mac_layouts(key: &str) -> Vec<&'static Layout> {
    let k = MAC_LAYOUTS.iter().find(|k| k.0 == key).unwrap_or(&MAC_LAYOUTS[0]);
    k.1.iter().filter_map(|id| typer::layout(id)).collect()
}

impl Options {
    /// Use defaults for missing or invalid entries.
    pub fn load() -> Options {
        let saved = config::load();
        let mut o = Options::default();
        let s = |k: &str| saved.get(k).and_then(Value::as_str);
        let b = |k: &str| saved.get(k).and_then(Value::as_bool);
        if let Some(code) = s("language") {
            o.language = crate::i18n::LANGUAGES[crate::i18n::index(code)].code;
        }
        if let Some(size) = saved.get("size").and_then(Value::as_array) {
            let wh: Vec<u64> = size.iter().filter_map(Value::as_u64).collect();
            if let [w, h] = wh[..]
                && SIZES.contains(&(w as u32, h as u32))
            {
                o.size = (w as u32, h as u32);
            }
        }
        if let Some(fps) = saved.get("fps").and_then(Value::as_u64)
            && FPS.contains(&(fps as u32))
        {
            o.fps = fps as u32;
        }
        if let Some(n) = saved.get("max_fps").and_then(Value::as_u64)
            && MAX_FPS.contains(&(n as u32))
        {
            o.max_fps = n as u32;
        }
        if let Some(k) = key_of(&RELEASE_KEYS, s("release_key"), |k| k.0) {
            o.release_key = k;
        }
        if let Some(k) = key_of(&crate::hid::KEYBOARD_TYPES, s("keyboard_type"), |k| k.0) {
            o.keyboard_type = k;
        }
        if let Some(k) = key_of(&MAC_LAYOUTS, s("mac_layouts"), |k| k.0) {
            o.mac_layouts = k;
        }
        if let Some(k) = key_of(&STAY_AWAKE_KEYS, s("stay_awake_key"), |k| k.0) {
            o.stay_awake_key = k;
        }
        if let Some(k) = key_of(&SCALES, s("scale"), |k| k.0) {
            o.scale = k;
        }
        // Preserve floating-point scroll factors from older configurations.
        if let Some(scale) = saved.get("wheel_scale").filter(|v| v.is_f64()).and_then(Value::as_f64)
            && WHEEL_SCALES.contains(&scale)
        {
            o.wheel_scale = scale;
        }
        for (key, field) in [
            ("swap_alt_cmd", &mut o.swap_alt_cmd),
            ("stay_awake", &mut o.stay_awake),
            ("stay_awake_mouse", &mut o.stay_awake_mouse),
            ("lock_with_laptop", &mut o.lock_with_laptop),
            ("lock_on_close", &mut o.lock_on_close),
            ("fullscreen", &mut o.fullscreen),
            ("pin_header", &mut o.pin_header),
            ("freeze_unfocused", &mut o.freeze_unfocused),
            ("mute", &mut o.mute),
            ("metrics", &mut o.metrics),
            ("verbose", &mut o.verbose),
        ] {
            if let Some(v) = b(key) {
                *field = v;
            }
        }
        o
    }

    /// Require both an enabled toggle and at least one idle action.
    pub fn stays_awake(&self) -> bool {
        self.stay_awake && (stay_awake_key(self.stay_awake_key).0.is_some() || self.stay_awake_mouse)
    }

    /// Warn if idle prevention could leave the Mac unlocked when the laptop locks.
    pub fn stays_open(&self) -> bool {
        self.stays_awake() && !self.lock_with_laptop
    }

    /// Enable or disable idle prevention and fall back to Shift if no action is configured.
    pub fn set_stay_awake(&mut self, on: bool) {
        self.stay_awake = on;
        if on && !self.stays_awake() {
            self.stay_awake_key = "shift";
        }
    }
}

/// Convert the selected value to an index or a boolean toggle position.
pub fn choice(o: &Options, key: &str) -> usize {
    let pos = |found: Option<usize>| found.unwrap_or(0);
    match key {
        "language" => crate::i18n::index(o.language),
        "release_key" => pos(RELEASE_KEYS.iter().position(|k| k.0 == o.release_key)),
        "swap_alt_cmd" => o.swap_alt_cmd as usize,
        "keyboard_type" => pos(crate::hid::KEYBOARD_TYPES.iter().position(|k| k.0 == o.keyboard_type)),
        "mac_layouts" => pos(MAC_LAYOUTS.iter().position(|k| k.0 == o.mac_layouts)),
        "wheel_scale" => pos(WHEEL_SCALES.iter().position(|v| *v == o.wheel_scale)),
        "stay_awake" => o.stays_awake() as usize,
        "stay_awake_key" => pos(STAY_AWAKE_KEYS.iter().position(|k| k.0 == o.stay_awake_key)),
        "stay_awake_mouse" => o.stay_awake_mouse as usize,
        "lock_with_laptop" => o.lock_with_laptop as usize,
        "lock_on_close" => o.lock_on_close as usize,
        "quality" => pos(QUALITIES.iter().position(|q| *q == (o.size, o.fps))),
        "fullscreen" => o.fullscreen as usize,
        "pin_header" => o.pin_header as usize,
        "freeze_unfocused" => o.freeze_unfocused as usize,
        "max_fps" => pos(MAX_FPS.iter().position(|n| *n == o.max_fps)),
        "scale" => pos(SCALES.iter().position(|k| k.0 == o.scale)),
        "mute" => o.mute as usize,
        "metrics" => o.metrics as usize,
        "verbose" => o.verbose as usize,
        _ => 0,
    }
}

/// Apply a valid choice and ignore out-of-range indices.
pub fn set_choice(o: &mut Options, key: &str, i: usize) {
    let on = match i {
        0 => Some(false),
        1 => Some(true),
        _ => None,
    };
    match (key, on) {
        ("language", _) => o.language = crate::i18n::LANGUAGES.get(i).map_or(o.language, |l| l.code),
        ("release_key", _) => o.release_key = RELEASE_KEYS.get(i).map_or(o.release_key, |k| k.0),
        ("keyboard_type", _) => o.keyboard_type = crate::hid::KEYBOARD_TYPES.get(i).map_or(o.keyboard_type, |k| k.0),
        ("mac_layouts", _) => o.mac_layouts = MAC_LAYOUTS.get(i).map_or(o.mac_layouts, |k| k.0),
        ("wheel_scale", _) => o.wheel_scale = WHEEL_SCALES.get(i).copied().unwrap_or(o.wheel_scale),
        ("stay_awake_key", _) => o.stay_awake_key = STAY_AWAKE_KEYS.get(i).map_or(o.stay_awake_key, |k| k.0),
        ("max_fps", _) => o.max_fps = MAX_FPS.get(i).copied().unwrap_or(o.max_fps),
        ("scale", _) => o.scale = SCALES.get(i).map_or(o.scale, |k| k.0),
        ("quality", _) => (o.size, o.fps) = QUALITIES.get(i).copied().unwrap_or((o.size, o.fps)),
        ("swap_alt_cmd", Some(on)) => o.swap_alt_cmd = on,
        ("stay_awake", Some(on)) => o.set_stay_awake(on),
        ("stay_awake_mouse", Some(on)) => o.stay_awake_mouse = on,
        ("lock_with_laptop", Some(on)) => o.lock_with_laptop = on,
        ("lock_on_close", Some(on)) => o.lock_on_close = on,
        ("fullscreen", Some(on)) => o.fullscreen = on,
        ("pin_header", Some(on)) => o.pin_header = on,
        ("freeze_unfocused", Some(on)) => o.freeze_unfocused = on,
        ("mute", Some(on)) => o.mute = on,
        ("metrics", Some(on)) => o.metrics = on,
        ("verbose", Some(on)) => o.verbose = on,
        _ => {}
    }
}

/// Serialize a preference as its configuration value.
pub fn value_of(opts: &Options, key: &str) -> Option<Value> {
    Some(match key {
        "language" => json!(opts.language),
        "size" => json!([opts.size.0, opts.size.1]),
        "fps" => json!(opts.fps),
        "release_key" => json!(opts.release_key),
        "swap_alt_cmd" => json!(opts.swap_alt_cmd),
        "keyboard_type" => json!(opts.keyboard_type),
        "mac_layouts" => json!(opts.mac_layouts),
        "wheel_scale" => json!(opts.wheel_scale),
        "stay_awake" => json!(opts.stay_awake),
        "stay_awake_key" => json!(opts.stay_awake_key),
        "stay_awake_mouse" => json!(opts.stay_awake_mouse),
        "lock_with_laptop" => json!(opts.lock_with_laptop),
        "lock_on_close" => json!(opts.lock_on_close),
        "fullscreen" => json!(opts.fullscreen),
        "pin_header" => json!(opts.pin_header),
        "freeze_unfocused" => json!(opts.freeze_unfocused),
        "max_fps" => json!(opts.max_fps),
        "scale" => json!(opts.scale),
        "mute" => json!(opts.mute),
        "metrics" => json!(opts.metrics),
        "verbose" => json!(opts.verbose),
        _ => return None,
    })
}

/// Capture quality uses two persisted keys.
pub fn keys(key: &'static str) -> Vec<&'static str> {
    match key {
        "quality" => vec!["size", "fps"],
        key => vec![key],
    }
}

/// Persist only the requested preference.
pub fn save(opts: &Options, key: &'static str) -> std::io::Result<()> {
    for key in keys(key) {
        if let Some(value) = value_of(opts, key) {
            config::set(key, value)?;
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn values_like_python() {
        let o = Options::default();
        assert_eq!(value_of(&o, "size"), Some(json!([1920, 1080])));
        assert_eq!(value_of(&o, "wheel_scale").unwrap().to_string(), "1.0");
        assert_eq!(stay_awake_key("f13"), (Some(0x68), "F13"));
    }

    /// Verify round trips for every available choice.
    #[test]
    fn choices_by_number() {
        let lists = [
            ("release_key", RELEASE_KEYS.len()),
            ("swap_alt_cmd", 2),
            ("keyboard_type", crate::hid::KEYBOARD_TYPES.len()),
            ("mac_layouts", MAC_LAYOUTS.len()),
            ("wheel_scale", WHEEL_SCALES.len()),
            ("stay_awake", 2),
            ("stay_awake_key", STAY_AWAKE_KEYS.len()),
            ("stay_awake_mouse", 2),
            ("lock_with_laptop", 2),
            ("lock_on_close", 2),
            ("quality", QUALITIES.len()),
            ("fullscreen", 2),
            ("pin_header", 2),
            ("freeze_unfocused", 2),
            ("max_fps", MAX_FPS.len()),
            ("scale", SCALES.len()),
            ("mute", 2),
            ("metrics", 2),
            ("verbose", 2),
        ];
        let mut o = Options::default();
        for (key, n) in lists {
            for i in 0..n {
                set_choice(&mut o, key, i);
                assert_eq!(choice(&o, key), i, "{key} = {i}");
            }
            let before = o.clone();
            set_choice(&mut o, key, n);
            assert_eq!(o, before, "{key}: index out of range");
        }
    }

    /// Save capture quality as size and fps without introducing a quality key.
    #[test]
    fn quality_is_size_and_fps() {
        let mut o = Options::default();
        assert_eq!(choice(&o, "quality"), 0, "Default is 1080p60");
        set_choice(&mut o, "quality", 1);
        assert_eq!((o.size, o.fps), ((1280, 720), 60));
        assert_eq!(keys("quality"), ["size", "fps"]);
        assert_eq!(value_of(&o, "quality"), None);
        assert_eq!(value_of(&o, "size"), Some(json!([1280, 720])));
    }

    /// Validate all input sources and the default ABC and Russian PC combination.
    #[test]
    fn mac_layouts_known() {
        let o = Options::default();
        assert_eq!(value_of(&o, "mac_layouts"), Some(json!("abc+russian_pc")));
        let names = |key| mac_layouts(key).iter().map(|l| l.name).collect::<Vec<_>>();
        assert_eq!(names(o.mac_layouts), ["ABC", "Russian – PC"]);
        assert_eq!(names("abc"), ["ABC"]);
        assert_eq!(names("dvorak"), ["ABC", "Russian – PC"]);
        for (key, ids) in MAC_LAYOUTS {
            assert_eq!(mac_layouts(key).len(), ids.len(), "{key}");
            assert!(mac_layouts(key)[0].id == "abc" && (1..=2).contains(&ids.len()), "{key}");
        }
    }

    /// The master switch preserves the selected key and pointer action.
    #[test]
    fn stay_awake_switch() {
        let mut o = Options::default();
        assert!(!o.stays_awake(), "No key or mouse action by default");
        o.set_stay_awake(true);
        assert!(
            o.stays_awake() && o.stay_awake_key == "shift" && !o.stay_awake_mouse,
            "Enabling without an action selects Shift"
        );
        (o.stay_awake_key, o.stay_awake_mouse) = ("f13", false);
        o.set_stay_awake(false);
        assert!(!o.stays_awake());
        assert_eq!(value_of(&o, "stay_awake"), Some(json!(false)));
        o.set_stay_awake(true);
        assert_eq!((o.stay_awake_key, o.stay_awake_mouse), ("f13", false), "Selected key");
        assert!(o.stays_awake());
    }

    /// Check when the Mac could remain awake and unlocked.
    #[test]
    fn mac_stays_open() {
        let mut o = Options::default();
        assert!(o.lock_with_laptop && !o.lock_on_close);
        o.set_stay_awake(true);
        assert!(!o.stays_open());
        set_choice(&mut o, "lock_with_laptop", 0);
        assert!(o.stays_open());
        assert_eq!(value_of(&o, "lock_with_laptop"), Some(json!(false)));
        o.set_stay_awake(false);
        assert!(!o.stays_open(), "Mac sleeps and locks automatically");
    }
}
