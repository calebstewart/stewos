//! HID++ 2.0, as much of it as mxctl speaks. Everything here is pure: bytes in,
//! bytes out, so the framing is tested without a mouse.
//!
//! A request is `[report id, device index, feature index, function | software
//! id, params...]`. The *feature index* is the position of a feature in this
//! particular device's table and has to be looked up through the root feature
//! (index 0) -- it moves between firmwares, so it is never hard-coded. The
//! *device index* is the receiver slot (1-6) behind a Bolt or Unifying
//! receiver, or `DIRECT` for a device on its own node (Bluetooth, cable).

/// Short report: 7 bytes, 3 parameter bytes.
pub const SHORT: u8 = 0x10;
/// Long report: 20 bytes, 16 parameter bytes.
pub const LONG: u8 = 0x11;
const SHORT_LEN: usize = 7;
const LONG_LEN: usize = 20;

/// The device index of a device that is not behind a receiver.
pub const DIRECT: u8 = 0xFF;

/// The low nibble of every request's function byte, echoed in the reply. Zero
/// is reserved for notifications. Other HID++ tools on the same node pick their
/// own: Solaar 0x0B, OpenRGB 0x07, LGSTrayEx 0x0A, G HUB 0x0D, and the
/// firmware itself 0x0F. 0x0C collides with none of them.
pub const SOFTWARE_ID: u8 = 0x0C;

/// Feature IDs (not indices).
pub mod feature {
    pub const DEVICE_NAME: u16 = 0x0005;
    pub const HAPTIC: u16 = 0x19B0;
    pub const WIRELESS_DEVICE_STATUS: u16 = 0x1D4B;
}

/// Build a request. Long reports are used whenever the node has them: a device
/// on Bluetooth accepts nothing else, and receivers take both.
pub fn encode(long: bool, device: u8, feature: u8, function: u8, params: &[u8]) -> Vec<u8> {
    let (id, len) = if long {
        (LONG, LONG_LEN)
    } else {
        (SHORT, SHORT_LEN)
    };
    assert!(
        params.len() <= len - 4,
        "too many parameters for the report"
    );
    let mut report = vec![0u8; len];
    report[0] = id;
    report[1] = device;
    report[2] = feature;
    report[3] = (function << 4) | SOFTWARE_ID;
    report[4..4 + params.len()].copy_from_slice(params);
    report
}

/// What a received report says about an outstanding request.
#[derive(Debug, PartialEq, Eq)]
pub enum Answer<'a> {
    /// The reply, from the first parameter byte on.
    Reply(&'a [u8]),
    /// A HID++ 2.0 error (feature index 0xFF), with its error code.
    Error(u8),
    /// A HID++ 1.0 error (sub-id 0x8F), which is how a *receiver* answers a
    /// HID++ 2.0 request addressed to itself, and how it reports an empty slot.
    LegacyError(u8),
}

/// Whether `report` answers the request `(device, feature, function)`, and how.
pub fn answer(report: &[u8], device: u8, feature: u8, function: u8) -> Option<Answer<'_>> {
    if report.len() < 6 || !matches!(report[0], SHORT | LONG) {
        return None;
    }
    // A device on Bluetooth may answer DIRECT with index 0.
    if report[1] != device && report[1] != device ^ 0xFF {
        return None;
    }
    let call = (function << 4) | SOFTWARE_ID;
    match report[2] {
        0xFF if report[3] == feature && report[4] == call => Some(Answer::Error(report[5])),
        0x8F if report[3] == feature && report[4] == call => Some(Answer::LegacyError(report[5])),
        f if f == feature && report[3] == call => Some(Answer::Reply(&report[4..])),
        _ => None,
    }
}

/// Something a device or receiver said without being asked.
#[derive(Debug, PartialEq, Eq)]
pub enum Notification<'a> {
    /// A receiver's HID++ 1.0 "device connection" (sub-id 0x41): a paired
    /// device in `slot` came up or went away (asleep, switched host, off).
    Link { slot: u8, connected: bool },
    /// A HID++ 2.0 feature event: software id 0, `event` in the high nibble.
    Feature {
        device: u8,
        feature: u8,
        event: u8,
        params: &'a [u8],
    },
}

pub fn notification(report: &[u8]) -> Option<Notification<'_>> {
    if report.len() < 5 || !matches!(report[0], SHORT | LONG) {
        return None;
    }
    let (device, sub_id) = (report[1], report[2]);
    match sub_id {
        // Flags in the high nibble of the first parameter, bit 6 "link not
        // established". Protocol 0 is not a connection notification at all.
        0x41 if report[3] != 0 => Some(Notification::Link {
            slot: device,
            connected: report[4] & 0x40 == 0,
        }),
        // Other HID++ 1.0 notifications (0x40-0x7F) and register replies or
        // errors (0x80 up) are nothing mxctl acts on.
        0x40.. => None,
        // Index 0 is the root feature, which has no events.
        0x00 => None,
        feature if report[3] & 0x0F == 0 => Some(Notification::Feature {
            device,
            feature,
            event: report[3] >> 4,
            params: &report[4..],
        }),
        _ => None,
    }
}

/// Which HID++ reports a node's report descriptor declares as input. A node
/// without either is some other interface of the same receiver (the keyboard,
/// the mouse) and does not speak HID++ at all.
#[derive(Debug, Default, PartialEq, Eq, Clone, Copy)]
pub struct Reports {
    pub short: bool,
    pub long: bool,
}

impl Reports {
    pub fn any(self) -> bool {
        self.short || self.long
    }
}

/// Walk a HID report descriptor and total the input bits of reports 0x10 and
/// 0x11, which must be exactly 6 and 19 bytes -- the test Solaar uses.
pub fn reports(descriptor: &[u8]) -> Reports {
    #[derive(Clone, Copy, Default)]
    struct Globals {
        size: u32,
        count: u32,
        id: u8,
    }
    let mut globals = Globals::default();
    let mut stack = Vec::new();
    let (mut short_bits, mut long_bits) = (0u32, 0u32);

    let mut i = 0;
    while i < descriptor.len() {
        let prefix = descriptor[i];
        if prefix == 0xFE {
            // Long item: its own size byte, then a tag byte.
            let size = *descriptor.get(i + 1).unwrap_or(&0) as usize;
            i += 3 + size;
            continue;
        }
        let size = match prefix & 0x03 {
            3 => 4,
            n => n as usize,
        };
        let Some(data) = descriptor.get(i + 1..i + 1 + size) else {
            break;
        };
        let value = data
            .iter()
            .rev()
            .fold(0u32, |acc, b| (acc << 8) | u32::from(*b));
        match prefix & 0xFC {
            0x74 => globals.size = value,
            0x94 => globals.count = value,
            0x84 => globals.id = value as u8,
            0xA4 => stack.push(globals),
            0xB4 => globals = stack.pop().unwrap_or_default(),
            // Input main item.
            0x80 => match globals.id {
                SHORT => short_bits += globals.size * globals.count,
                LONG => long_bits += globals.size * globals.count,
                _ => {}
            },
            _ => {}
        }
        i += 1 + size;
    }

    Reports {
        short: short_bits == 6 * 8,
        long: long_bits == 19 * 8,
    }
}

/// The haptic feature's waveforms, by the ID `PlayHaptic` sends. Logitech's own
/// names, kebab-cased; Solaar and the other Linux tools agree on the IDs.
pub const WAVEFORMS: &[(u8, &str)] = &[
    (0x00, "sharp-state-change"),
    (0x01, "damp-state-change"),
    (0x02, "sharp-collision"),
    (0x03, "damp-collision"),
    (0x04, "subtle-collision"),
    (0x05, "happy-alert"),
    (0x06, "angry-alert"),
    (0x07, "completed"),
    (0x08, "square"),
    (0x09, "wave"),
    (0x0A, "firework"),
    (0x0B, "mad"),
    (0x0C, "knock"),
    (0x0D, "jingle"),
    (0x0E, "ringing"),
    (0x1B, "whisper-collision"),
];

/// A waveform by name. Case, `_` and spaces are forgiven, so Solaar's
/// `HAPPY_ALERT` works as well as `happy-alert`.
pub fn waveform_id(name: &str) -> Option<u8> {
    let name = name.trim().to_ascii_lowercase().replace(['_', ' '], "-");
    WAVEFORMS
        .iter()
        .find(|(_, n)| *n == name)
        .map(|(id, _)| *id)
}

pub fn waveform_name(id: u8) -> Option<&'static str> {
    WAVEFORMS.iter().find(|(i, _)| *i == id).map(|(_, n)| *n)
}

/// The haptic feature's capability bitmask (function 0, parameter bytes 4-7,
/// big-endian): bit `n` set means waveform `n` plays on this firmware.
pub fn waveform_mask(capabilities: &[u8]) -> u32 {
    capabilities
        .get(4..8)
        .map(|b| u32::from_be_bytes([b[0], b[1], b[2], b[3]]))
        .unwrap_or(0)
}

/// Whether waveform `id` is in a capability mask.
pub fn supports(mask: u32, id: u8) -> bool {
    id < 32 && mask & (1 << id) != 0
}

/// The names of every known waveform a mask allows. Bits with no known name
/// (one unit has reported bit 16) are left out rather than invented.
pub fn waveform_names(mask: u32) -> Vec<String> {
    WAVEFORMS
        .iter()
        .filter(|(id, _)| supports(mask, *id))
        .map(|(_, n)| n.to_string())
        .collect()
}

/// The haptic level parameters (function 2): enabled flag then 0-100. Zero
/// turns haptics off, as Options+ and Solaar both do, leaving 50% behind for
/// whatever turns them back on.
pub fn level_params(level: u8) -> [u8; 2] {
    match level.min(100) {
        0 => [0x00, 0x32],
        n => [0x01, n],
    }
}

/// Read back the haptic level (function 1): 0 when disabled.
pub fn parse_level(reply: &[u8]) -> Option<u8> {
    match reply {
        [flags, _, ..] if flags & 0x01 == 0 => Some(0),
        [_, level, ..] => Some(*level),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn encodes_long_and_short() {
        assert_eq!(
            encode(true, 2, 0x0B, 4, &[0x05]),
            [0x11, 2, 0x0B, 0x4C, 0x05, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0]
        );
        assert_eq!(
            encode(false, 2, 0x0B, 4, &[0x05]),
            [0x10, 2, 0x0B, 0x4C, 0x05, 0, 0]
        );
    }

    #[test]
    fn matches_replies_and_errors() {
        let mut reply = encode(true, 2, 0x0B, 4, &[]);
        reply[4] = 0xAA;
        assert_eq!(answer(&reply, 2, 0x0B, 4), Some(Answer::Reply(&reply[4..])));
        assert_eq!(answer(&reply, 3, 0x0B, 4), None, "other slot");
        assert_eq!(answer(&reply, 2, 0x0B, 1), None, "other function");

        let err = [0x11, 2, 0xFF, 0x0B, 0x4C, 0x02, 0, 0];
        assert_eq!(answer(&err, 2, 0x0B, 4), Some(Answer::Error(0x02)));

        let legacy = [0x10, 0xFF, 0x8F, 0x00, 0x1C, 0x01, 0];
        assert_eq!(
            answer(&legacy, DIRECT, 0x00, 1),
            Some(Answer::LegacyError(0x01))
        );
    }

    #[test]
    fn bluetooth_may_answer_on_index_zero() {
        let reply = [0x11, 0x00, 0x00, 0x1C, 4, 5, 0xAA];
        assert_eq!(
            answer(&reply, DIRECT, 0x00, 1),
            Some(Answer::Reply(&reply[4..]))
        );
    }

    #[test]
    fn foreign_software_id_is_not_ours() {
        // Solaar's request for the same function.
        let reply = [0x11, 2, 0x0B, 0x4B, 0, 0, 0];
        assert_eq!(answer(&reply, 2, 0x0B, 4), None);
        assert_eq!(notification(&reply), None);
    }

    #[test]
    fn link_notifications() {
        // Bolt (protocol 0x10), link up then down.
        assert_eq!(
            notification(&[0x10, 2, 0x41, 0x10, 0x20, 0x42, 0xB0]),
            Some(Notification::Link {
                slot: 2,
                connected: true
            })
        );
        assert_eq!(
            notification(&[0x10, 2, 0x41, 0x10, 0x60, 0x42, 0xB0]),
            Some(Notification::Link {
                slot: 2,
                connected: false
            })
        );
        assert_eq!(notification(&[0x10, 2, 0x41, 0x00, 0x00, 0, 0]), None);
    }

    #[test]
    fn feature_events() {
        let report = [0x11, 2, 0x07, 0x00, 0x01, 0x01, 0x00];
        assert_eq!(
            notification(&report),
            Some(Notification::Feature {
                device: 2,
                feature: 7,
                event: 0,
                params: &report[4..]
            })
        );
    }

    /// A vendor collection declaring both HID++ reports, as a receiver does.
    const BOLT_HIDPP: &[u8] = &[
        0x06, 0x00, 0xFF, 0x09, 0x01, 0xA1, 0x01, 0x85, 0x10, 0x75, 0x08, 0x95, 0x06, 0x15, 0x00,
        0x26, 0xFF, 0x00, 0x09, 0x01, 0x81, 0x00, 0x09, 0x01, 0x91, 0x00, 0xC0, 0x06, 0x00, 0xFF,
        0x09, 0x02, 0xA1, 0x01, 0x85, 0x11, 0x75, 0x08, 0x95, 0x13, 0x15, 0x00, 0x26, 0xFF, 0x00,
        0x09, 0x02, 0x81, 0x00, 0x09, 0x02, 0x91, 0x00, 0xC0,
    ];

    #[test]
    fn finds_hidpp_reports() {
        assert_eq!(
            reports(BOLT_HIDPP),
            Reports {
                short: true,
                long: true
            }
        );
    }

    #[test]
    fn ignores_other_interfaces() {
        // A boot mouse: report 2, buttons and axes, no HID++.
        let mouse = [
            0x05, 0x01, 0x09, 0x02, 0xA1, 0x01, 0x85, 0x02, 0x09, 0x01, 0xA1, 0x00, 0x05, 0x09,
            0x19, 0x01, 0x29, 0x10, 0x15, 0x00, 0x25, 0x01, 0x95, 0x10, 0x75, 0x01, 0x81, 0x02,
            0xC0, 0xC0,
        ];
        assert!(!reports(&mouse).any());
    }

    #[test]
    fn waveform_names_round_trip() {
        assert_eq!(waveform_id("happy-alert"), Some(0x05));
        assert_eq!(waveform_id("HAPPY_ALERT"), Some(0x05));
        assert_eq!(waveform_id("Whisper collision"), Some(0x1B));
        assert_eq!(waveform_id("buzz"), None);
        for (id, name) in WAVEFORMS {
            assert_eq!(waveform_id(name), Some(*id));
            assert_eq!(waveform_name(*id), Some(*name));
        }
    }

    #[test]
    fn capability_mask() {
        // The mask one MX Master 4 reported: bits 2-5 and 16.
        let caps = [0, 0, 0, 0, 0x00, 0x01, 0x00, 0x3C];
        let mask = waveform_mask(&caps);
        assert_eq!(mask, 0x0001_003C);
        assert_eq!(
            waveform_names(mask),
            [
                "sharp-collision",
                "damp-collision",
                "subtle-collision",
                "happy-alert"
            ]
        );
        assert!(!supports(mask, 0x1B));
    }

    #[test]
    fn levels() {
        assert_eq!(level_params(0), [0x00, 0x32]);
        assert_eq!(level_params(60), [0x01, 60]);
        assert_eq!(level_params(200), [0x01, 100]);
        assert_eq!(parse_level(&[0x01, 60]), Some(60));
        assert_eq!(parse_level(&[0x00, 50]), Some(0));
    }
}
