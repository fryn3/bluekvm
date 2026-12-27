//! Virtual keyboard and mouse descriptors, key state and macOS commands.
//!
//! Preserve the original descriptor and SDP bytes because macOS caches them when pairing.

pub const KEYBOARD_ID: u8 = 1;
pub const MOUSE_ID: u8 = 2;
/// Absolute coordinate range on each pointer axis.
pub const ABS_MAX: u16 = 32767;

pub const HID_UUID: &str = "00001124-0000-1000-8000-00805f9b34fb";

/// Map physical keyboard types to US 101, ISO 102 and JIS 106.
pub const KEYBOARD_TYPES: [(&str, u8); 3] = [("ansi", 1), ("iso", 3), ("jis", 5)];

/// Report 1 carries a standard keyboard and report 2 carries the absolute mouse.
#[rustfmt::skip]
pub const REPORT_DESCRIPTOR: &[u8] = &[
    0x05, 0x01,        // Usage Page (Generic Desktop)
    0x09, 0x06,        // Usage (Keyboard)
    0xA1, 0x01,        // Collection (Application)
    0x85, KEYBOARD_ID, //   Report ID (1)
    0x05, 0x07,        //   Usage Page (Keyboard/Keypad)
    0x19, 0xE0,        //   Usage Minimum (Left Control)
    0x29, 0xE7,        //   Usage Maximum (Right GUI)
    0x15, 0x00,        //   Logical Minimum (0)
    0x25, 0x01,        //   Logical Maximum (1)
    0x75, 0x01,        //   Report Size (1)
    0x95, 0x08,        //   Report Count (8)
    0x81, 0x02,        // Input (Data, Variable, Absolute) — modifiers
    0x75, 0x08,        //   Report Size (8)
    0x95, 0x01,        //   Report Count (1)
    0x81, 0x01,        // Input (Constant) — reserved byte
    0x05, 0x08,        //   Usage Page (LEDs)
    0x19, 0x01,        //   Usage Minimum (Num Lock)
    0x29, 0x05,        //   Usage Maximum (Kana)
    0x75, 0x01,        //   Report Size (1)
    0x95, 0x05,        //   Report Count (5)
    0x91, 0x02,        // Output (Data, Variable, Absolute) — keyboard LEDs
    0x75, 0x03,        //   Report Size (3)
    0x95, 0x01,        //   Report Count (1)
    0x91, 0x01,        //   Output (Constant)
    0x05, 0x07,        //   Usage Page (Keyboard/Keypad)
    0x19, 0x00,        //   Usage Minimum (0)
    0x2A, 0xFF, 0x00,  //   Usage Maximum (255)
    0x15, 0x00,        //   Logical Minimum (0)
    0x26, 0xFF, 0x00,  //   Logical Maximum (255)
    0x75, 0x08,        //   Report Size (8)
    0x95, 0x06,        //   Report Count (6)
    0x81, 0x00,        // Input (Data, Array) — up to six keys
    0x05, 0x0C,        //   Usage Page (Consumer)
    0x0A, 0xC0, 0x02,  //   Usage (Extended Keyboard Attributes Collection)
    0xA1, 0x02,        //   Collection (Logical)
    0x0A, 0xC3, 0x02,  //     Usage (Keyboard Physical Layout)
    0x15, 0x00,        //     Logical Minimum (0)
    0x25, 0x06,        //     Logical Maximum (6)
    0x75, 0x08,        //     Report Size (8)
    0x95, 0x01,        //     Report Count (1)
    0xB1, 0x03,        // Feature (Constant, Variable, Absolute) — physical keyboard type
    0xC0,              //   End Collection
    0xC0,              // End Collection

    0x05, 0x01,        // Usage Page (Generic Desktop)
    0x09, 0x02,        // Usage (Mouse)
    0xA1, 0x01,        // Collection (Application)
    0x85, MOUSE_ID,    //   Report ID (2)
    0x09, 0x01,        //   Usage (Pointer)
    0xA1, 0x00,        //   Collection (Physical)
    0x05, 0x09,        //     Usage Page (Button)
    0x19, 0x01,        //     Usage Minimum (1)
    0x29, 0x05,        //     Usage Maximum (5)
    0x15, 0x00,        //     Logical Minimum (0)
    0x25, 0x01,        //     Logical Maximum (1)
    0x75, 0x01,        //     Report Size (1)
    0x95, 0x05,        //     Report Count (5)
    0x81, 0x02,        // Input (Data, Variable, Absolute) — buttons
    0x75, 0x03,        //     Report Size (3)
    0x95, 0x01,        //     Report Count (1)
    0x81, 0x01,        //     Input (Constant)
    0x05, 0x01,        //     Usage Page (Generic Desktop)
    0x09, 0x30,        //     Usage (X)
    0x09, 0x31,        //     Usage (Y)
    0x15, 0x00,        //     Logical Minimum (0)
    0x26, 0xFF, 0x7F,  //     Logical Maximum (32767)
    0x35, 0x00,        //     Physical Minimum (0)
    0x46, 0xFF, 0x7F,  //     Physical Maximum (32767)
    0x75, 0x10,        //     Report Size (16)
    0x95, 0x02,        //     Report Count (2)
    0x81, 0x02,        //     Input (Data, Variable, Absolute) — X, Y
    0x09, 0x38,        //     Usage (Wheel)
    0x15, 0x81,        //     Logical Minimum (-127)
    0x25, 0x7F,        //     Logical Maximum (127)
    0x35, 0x00,        //     Physical Minimum (0)
    0x45, 0x00,        //     Physical Maximum (0)
    0x75, 0x08,        //     Report Size (8)
    0x95, 0x01,        //     Report Count (1)
    0x81, 0x06,        // Input (Data, Variable, Relative) — wheel
    0x05, 0x0C,        //     Usage Page (Consumer)
    0x0A, 0x38, 0x02,  //     Usage (AC Pan)
    0x95, 0x01,        //     Report Count (1)
    0x81, 0x06,        // Input (Data, Variable, Relative) — horizontal pan
    0xC0,              //   End Collection
    0xC0,              // End Collection
];

/// Left Control through Right GUI (Command on the Mac).
pub const MOD_FIRST: u8 = 0xE0;
pub const MOD_LAST: u8 = 0xE7;
/// Mac commands use left Control, Alt for Option and GUI for Command.
pub const CONTROL: u8 = 0xE0;
pub const OPTION: u8 = 0xE2;
pub const COMMAND: u8 = 0xE3;

/// macOS commands sent by the Mac shortcuts menu.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MacKey {
    /// Mission Control: ⌃↑
    MissionControl,
    /// Spotlight: ⌘ Space
    Spotlight,
    /// Previous input source via Control + Space.
    InputSource,
    /// Force Quit via Option + Command + Escape.
    ForceQuit,
    /// Lock via Control + Command + Q.
    Lock,
}

impl MacKey {
    pub const ALL: [MacKey; 5] =
        [MacKey::MissionControl, MacKey::Spotlight, MacKey::InputSource, MacKey::ForceQuit, MacKey::Lock];

    /// Return HID usages in Mac order, independent of the physical keyboard remapping.
    pub fn chord(self) -> (&'static [u8], u8) {
        match self {
            MacKey::MissionControl => (&[CONTROL], 0x52), // ↑
            MacKey::Spotlight => (&[COMMAND], 0x2C),      // Space
            MacKey::InputSource => (&[CONTROL], 0x2C),
            MacKey::ForceQuit => (&[OPTION, COMMAND], 0x29), // Esc
            MacKey::Lock => (&[CONTROL, COMMAND], 0x14),     // Q
        }
    }

    /// Press modifiers, press and release the main key, then release modifiers.
    pub fn reports(self) -> [Report; 4] {
        let (modifiers, key) = self.chord();
        let mut keys = KeyboardState::default();
        for m in modifiers {
            keys.press(*m);
        }
        let held = keys.report();
        keys.press(key);
        [held, keys.report(), held, KeyboardState::default().report()]
    }
}

/// Report ID and payload in up to nine bytes.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Report {
    len: u8,
    bytes: [u8; 9],
}

impl Report {
    fn new(data: &[u8]) -> Report {
        let mut bytes = [0; 9];
        bytes[..data.len()].copy_from_slice(data);
        Report { len: data.len() as u8, bytes }
    }

    pub fn as_bytes(&self) -> &[u8] {
        &self.bytes[..self.len as usize]
    }

    pub fn id(&self) -> u8 {
        self.bytes[0]
    }
}

/// Each keyboard report describes all held keys.
#[derive(Default, Clone, Debug)]
pub struct KeyboardState {
    pub modifiers: u8,
    pub keys: Vec<u8>,
}

impl KeyboardState {
    pub fn press(&mut self, usage: u8) -> bool {
        if (MOD_FIRST..=MOD_LAST).contains(&usage) {
            let bit = 1 << (usage - MOD_FIRST);
            let changed = self.modifiers & bit == 0;
            self.modifiers |= bit;
            return changed;
        }
        if self.keys.contains(&usage) {
            return false;
        }
        self.keys.push(usage);
        true
    }

    pub fn release(&mut self, usage: u8) -> bool {
        if (MOD_FIRST..=MOD_LAST).contains(&usage) {
            let bit = 1 << (usage - MOD_FIRST);
            let changed = self.modifiers & bit != 0;
            self.modifiers &= !bit;
            return changed;
        }
        match self.keys.iter().position(|&k| k == usage) {
            Some(i) => {
                self.keys.remove(i);
                true
            }
            None => false,
        }
    }

    pub fn clear(&mut self) -> bool {
        let changed = self.modifiers != 0 || !self.keys.is_empty();
        self.modifiers = 0;
        self.keys.clear();
        changed
    }

    pub fn report(&self) -> Report {
        let mut data = [0u8; 9];
        data[0] = KEYBOARD_ID;
        data[1] = self.modifiers;
        if self.keys.len() <= 6 {
            data[3..3 + self.keys.len()].copy_from_slice(&self.keys);
        } else {
            data[3..9].fill(0x01); // ErrorRollOver
        }
        Report::new(&data)
    }
}

pub fn mouse_report(buttons: u8, x: u16, y: u16, wheel: i8, pan: i8) -> Report {
    let [x0, x1] = x.to_le_bytes();
    let [y0, y1] = y.to_le_bytes();
    Report::new(&[MOUSE_ID, buttons & 0x1F, x0, x1, y0, y1, wheel as u8, pan as u8])
}

/// Coalesce successive pointer moves with unchanged button state.
///
/// Absolute coordinates supersede intermediate positions. Preserve button transitions and wheel deltas.
pub fn drop_stale_motion(reports: &mut Vec<Report>) {
    let mouse: Vec<usize> = (0..reports.len()).filter(|&i| reports[i].id() == MOUSE_ID).collect();
    let mut stale = vec![false; reports.len()];
    for w in mouse.windows(3) {
        let (prev, cur, next) = (&reports[w[0]], &reports[w[1]], &reports[w[2]]);
        let (wheel, pan) = (cur.bytes[6], cur.bytes[7]);
        if wheel == 0 && pan == 0 && prev.bytes[1] == cur.bytes[1] && cur.bytes[1] == next.bytes[1] {
            stale[w[1]] = true;
        }
    }
    let mut i = 0;
    reports.retain(|_| {
        i += 1;
        !stale[i - 1]
    });
}

/// Reply to GET_REPORT before the first input with all controls released.
pub fn idle_report(id: u8) -> Option<Report> {
    match id {
        KEYBOARD_ID => Some(KeyboardState::default().report()),
        MOUSE_ID => Some(mouse_report(0, ABS_MAX / 2, ABS_MAX / 2, 0, 0)),
        _ => None,
    }
}

/// macOS reads the physical keyboard layout on each connection.
pub fn feature_report(id: u8, keyboard_type: &str) -> Option<Vec<u8>> {
    let layout = KEYBOARD_TYPES.iter().find(|t| t.0 == keyboard_type)?.1;
    (id == KEYBOARD_ID).then(|| vec![KEYBOARD_ID, layout])
}

/// BlueZ XML record for Bluetooth HID Profile 1.1.
pub fn sdp_record(name: &str) -> String {
    let descriptor: String = REPORT_DESCRIPTOR.iter().map(|b| format!("{b:02x}")).collect();
    format!(
        r#"<?xml version="1.0" encoding="UTF-8" ?>
<record>
  <attribute id="0x0001"><sequence><uuid value="0x1124" /></sequence></attribute>
  <attribute id="0x0004"><sequence>
    <sequence><uuid value="0x0100" /><uint16 value="0x0011" /></sequence>
    <sequence><uuid value="0x0011" /></sequence>
  </sequence></attribute>
  <attribute id="0x0005"><sequence><uuid value="0x1002" /></sequence></attribute>
  <attribute id="0x0006"><sequence>
    <uint16 value="0x656e" /><uint16 value="0x006a" /><uint16 value="0x0100" />
  </sequence></attribute>
  <attribute id="0x0009"><sequence>
    <sequence><uuid value="0x1124" /><uint16 value="0x0101" /></sequence>
  </sequence></attribute>
  <attribute id="0x000d"><sequence><sequence>
    <sequence><uuid value="0x0100" /><uint16 value="0x0013" /></sequence>
    <sequence><uuid value="0x0011" /></sequence>
  </sequence></sequence></attribute>
  <attribute id="0x0100"><text value="{name}" /></attribute>
  <attribute id="0x0101"><text value="Keyboard and mouse" /></attribute>
  <attribute id="0x0102"><text value="bluekvm" /></attribute>
  <attribute id="0x0201"><uint16 value="0x0111" /></attribute>
  <attribute id="0x0202"><uint8 value="0xc0" /></attribute>
  <attribute id="0x0203"><uint8 value="0x00" /></attribute>
  <attribute id="0x0204"><boolean value="true" /></attribute>
  <attribute id="0x0205"><boolean value="true" /></attribute>
  <attribute id="0x0206"><sequence><sequence>
    <uint8 value="0x22" /><text encoding="hex" value="{descriptor}" />
  </sequence></sequence></attribute>
  <attribute id="0x0207"><sequence><sequence>
    <uint16 value="0x0409" /><uint16 value="0x0100" />
  </sequence></sequence></attribute>
  <attribute id="0x020a"><boolean value="true" /></attribute>
  <attribute id="0x020b"><uint16 value="0x0100" /></attribute>
  <attribute id="0x020c"><uint16 value="0x0c80" /></attribute>
  <attribute id="0x020d"><boolean value="false" /></attribute>
  <attribute id="0x020e"><boolean value="false" /></attribute>
</record>
"#
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn hex(bytes: &[u8]) -> String {
        bytes.iter().map(|b| format!("{b:02x}")).collect()
    }

    /// Reference values come from the earlier Python implementation.
    #[test]
    fn same_as_python() {
        assert_eq!(
            hex(REPORT_DESCRIPTOR),
            "05010906a1018501050719e029e715002501750195088102750895018101050819012905750195059102\
             750395019101050719002aff00150026ff00750895068100050c0ac002a1020ac3021500250675089501\
             b103c0c005010902a10185020901a10005091901290515002501750195058102750395018101050109300\
             931150026ff7f350046ff7f75109502810209381581257f35004500750895018106050c0a380295018106\
             c0c0"
        );
        assert_eq!(hex(mouse_report(5, 16383, 32767, -3, 2).as_bytes()), "0205ff3fff7ffd02");
        let mut k = KeyboardState::default();
        k.press(0xE1);
        k.press(4);
        k.press(5);
        assert_eq!(hex(k.report().as_bytes()), "010200040500000000");
        assert_eq!(feature_report(KEYBOARD_ID, "iso"), Some(vec![1, 3]));
        // SHA-256 of the original laptop SDP record.
        let digest = sha256(sdp_record("laptop").as_bytes());
        assert_eq!(hex(&digest), "591baa22bd30d1e432b3f41019d4d22bba79014eb62f253ae6e783d2497d229b");
    }

    #[test]
    fn mac_keys() {
        let reports = |key: MacKey| key.reports().map(|r| hex(r.as_bytes()));
        // Command, Command + Space, Command, release.
        assert_eq!(
            reports(MacKey::Spotlight),
            ["010800000000000000", "0108002c0000000000", "010800000000000000", "010000000000000000"]
        );
        assert_eq!(reports(MacKey::MissionControl)[1], "010100520000000000", "⌃ (bit 0) + ↑");
        assert_eq!(reports(MacKey::InputSource)[1], "0101002c0000000000", "⌃ + Space");
        assert_eq!(reports(MacKey::ForceQuit)[1], "010c00290000000000", "⌥ (bit 2) and ⌘ + Esc");
        assert_eq!(reports(MacKey::Lock)[1], "010900140000000000", "⌃ and ⌘ + Q");
        for key in MacKey::ALL {
            let [held, down, up, released] = key.reports();
            assert_eq!(held, up, "{key:?}: release key before modifiers");
            assert_ne!(held, down);
            assert_eq!(released, idle_report(KEYBOARD_ID).unwrap(), "{key:?}: release all keys at the end");
        }
    }

    #[test]
    fn stale_motion() {
        let m = |b, x| mouse_report(b, x, 0, 0, 0);
        let mut reports = vec![m(0, 1), m(0, 2), m(0, 3), m(1, 4), m(1, 5)];
        drop_stale_motion(&mut reports);
        assert_eq!(reports, vec![m(0, 1), m(0, 3), m(1, 4), m(1, 5)]);
    }

    /// Self-contained SHA-256 for the SDP compatibility test.
    fn sha256(data: &[u8]) -> [u8; 32] {
        const K: [u32; 64] = [
            0x428a2f98, 0x71374491, 0xb5c0fbcf, 0xe9b5dba5, 0x3956c25b, 0x59f111f1, 0x923f82a4, 0xab1c5ed5, 0xd807aa98,
            0x12835b01, 0x243185be, 0x550c7dc3, 0x72be5d74, 0x80deb1fe, 0x9bdc06a7, 0xc19bf174, 0xe49b69c1, 0xefbe4786,
            0x0fc19dc6, 0x240ca1cc, 0x2de92c6f, 0x4a7484aa, 0x5cb0a9dc, 0x76f988da, 0x983e5152, 0xa831c66d, 0xb00327c8,
            0xbf597fc7, 0xc6e00bf3, 0xd5a79147, 0x06ca6351, 0x14292967, 0x27b70a85, 0x2e1b2138, 0x4d2c6dfc, 0x53380d13,
            0x650a7354, 0x766a0abb, 0x81c2c92e, 0x92722c85, 0xa2bfe8a1, 0xa81a664b, 0xc24b8b70, 0xc76c51a3, 0xd192e819,
            0xd6990624, 0xf40e3585, 0x106aa070, 0x19a4c116, 0x1e376c08, 0x2748774c, 0x34b0bcb5, 0x391c0cb3, 0x4ed8aa4a,
            0x5b9cca4f, 0x682e6ff3, 0x748f82ee, 0x78a5636f, 0x84c87814, 0x8cc70208, 0x90befffa, 0xa4506ceb, 0xbef9a3f7,
            0xc67178f2,
        ];
        let mut h: [u32; 8] =
            [0x6a09e667, 0xbb67ae85, 0x3c6ef372, 0xa54ff53a, 0x510e527f, 0x9b05688c, 0x1f83d9ab, 0x5be0cd19];
        let mut msg = data.to_vec();
        msg.push(0x80);
        while msg.len() % 64 != 56 {
            msg.push(0);
        }
        msg.extend_from_slice(&((data.len() as u64) * 8).to_be_bytes());
        for chunk in msg.chunks(64) {
            let mut w = [0u32; 64];
            for i in 0..16 {
                w[i] = u32::from_be_bytes(chunk[4 * i..4 * i + 4].try_into().unwrap());
            }
            for i in 16..64 {
                let s0 = w[i - 15].rotate_right(7) ^ w[i - 15].rotate_right(18) ^ (w[i - 15] >> 3);
                let s1 = w[i - 2].rotate_right(17) ^ w[i - 2].rotate_right(19) ^ (w[i - 2] >> 10);
                w[i] = w[i - 16].wrapping_add(s0).wrapping_add(w[i - 7]).wrapping_add(s1);
            }
            let mut v = h;
            for i in 0..64 {
                let s1 = v[4].rotate_right(6) ^ v[4].rotate_right(11) ^ v[4].rotate_right(25);
                let ch = (v[4] & v[5]) ^ (!v[4] & v[6]);
                let t1 = v[7].wrapping_add(s1).wrapping_add(ch).wrapping_add(K[i]).wrapping_add(w[i]);
                let s0 = v[0].rotate_right(2) ^ v[0].rotate_right(13) ^ v[0].rotate_right(22);
                let maj = (v[0] & v[1]) ^ (v[0] & v[2]) ^ (v[1] & v[2]);
                let t2 = s0.wrapping_add(maj);
                v = [t1.wrapping_add(t2), v[0], v[1], v[2], v[3].wrapping_add(t1), v[4], v[5], v[6]];
            }
            for i in 0..8 {
                h[i] = h[i].wrapping_add(v[i]);
            }
        }
        let mut out = [0u8; 32];
        for i in 0..8 {
            out[4 * i..4 * i + 4].copy_from_slice(&h[i].to_be_bytes());
        }
        out
    }
}
