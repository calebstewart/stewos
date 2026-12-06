//! hidraw nodes: finding the ones that speak HID++ and reading from them.
//!
//! Discovery is plain sysfs -- no libudev -- and the sysfs root is a parameter
//! so the tests can build a fake tree.

use crate::hidpp::{self, Reports};
use std::fs::{self, File, OpenOptions};
use std::io::{self, Read, Write};
use std::path::{Path, PathBuf};
use std::sync::mpsc::Sender;

pub const LOGITECH: u16 = 0x046D;

pub const BUS_USB: u16 = 0x0003;
pub const BUS_BLUETOOTH: u16 = 0x0005;

/// A hidraw node that declares HID++ reports.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Candidate {
    /// `hidraw3`
    pub name: String,
    /// `/dev/hidraw3`
    pub dev: PathBuf,
    pub bus: u16,
    pub product: u16,
    pub reports: Reports,
}

/// Every Logitech HID++ node under `sys/class/hidraw`, in name order.
///
/// Skipped: other vendors; the keyboard and mouse interfaces of a receiver,
/// whose descriptors declare no HID++ reports; and the per-device nodes the
/// kernel's `hid-logitech-dj` driver creates *under* a receiver, which forward
/// to a device mxctl already reaches through the receiver's own node.
pub fn scan(sys: &Path) -> Vec<Candidate> {
    let Ok(entries) = fs::read_dir(sys.join("class/hidraw")) else {
        return Vec::new();
    };
    let mut found: Vec<Candidate> = entries
        .flatten()
        .filter_map(|entry| candidate(&entry.path()))
        .collect();
    found.sort_by(|a, b| a.name.cmp(&b.name));
    found
}

fn candidate(class_entry: &Path) -> Option<Candidate> {
    let name = class_entry.file_name()?.to_str()?.to_owned();
    let device = fs::canonicalize(class_entry.join("device")).ok()?;

    let uevent = fs::read_to_string(device.join("uevent")).ok()?;
    let (bus, vendor, product) = hid_id(&uevent)?;
    if vendor != LOGITECH {
        return None;
    }
    if device
        .parent()
        .and_then(Path::file_name)
        .and_then(|n| n.to_str())
        .is_some_and(is_hid_device_name)
    {
        return None;
    }

    let reports = hidpp::reports(&fs::read(device.join("report_descriptor")).ok()?);
    if !reports.any() {
        return None;
    }
    Some(Candidate {
        dev: PathBuf::from("/dev").join(&name),
        name,
        bus,
        product,
        reports,
    })
}

/// `HID_ID=0003:0000046D:0000C548` -> (bus, vendor, product).
fn hid_id(uevent: &str) -> Option<(u16, u16, u16)> {
    let value = uevent.lines().find_map(|l| l.strip_prefix("HID_ID="))?;
    let mut parts = value.split(':').map(|p| u32::from_str_radix(p, 16).ok());
    let (bus, vendor, product) = (parts.next()??, parts.next()??, parts.next()??);
    Some((bus as u16, vendor as u16, product as u16))
}

/// A HID device's sysfs directory name: `0003:046D:C548.0004`.
fn is_hid_device_name(name: &str) -> bool {
    let bytes = name.as_bytes();
    bytes.len() == 19
        && [4, 9].iter().all(|&i| bytes[i] == b':')
        && bytes[14] == b'.'
        && bytes
            .iter()
            .enumerate()
            .all(|(i, b)| matches!(i, 4 | 9 | 14) || b.is_ascii_hexdigit())
}

/// What a reader thread hands the device thread.
pub enum Input {
    Report(u64, Vec<u8>),
    /// The node went away (unplugged, Bluetooth disconnect). Its thread ends.
    Gone(u64),
}

/// An open node: the write half, plus a thread feeding every HID++ report it
/// reads into the device thread's channel, tagged with `id`.
pub struct Node {
    pub candidate: Candidate,
    writer: File,
}

impl Node {
    pub fn open<M: From<Input> + Send + 'static>(
        id: u64,
        candidate: Candidate,
        sink: Sender<M>,
    ) -> io::Result<Self> {
        let writer = OpenOptions::new()
            .read(true)
            .write(true)
            .open(&candidate.dev)?;
        let mut reader = writer.try_clone()?;
        std::thread::Builder::new()
            .name(format!("read {}", candidate.name))
            .spawn(move || {
                let mut buf = [0u8; 64];
                loop {
                    match reader.read(&mut buf) {
                        // Only HID++. A receiver's node also carries the DJ
                        // reports every paired device's input arrives in.
                        Ok(n) if n > 0 && matches!(buf[0], hidpp::SHORT | hidpp::LONG) => {
                            if sink
                                .send(Input::Report(id, buf[..n].to_vec()).into())
                                .is_err()
                            {
                                return;
                            }
                        }
                        Ok(_) => {}
                        Err(e) if e.kind() == io::ErrorKind::Interrupted => {}
                        Err(_) => {
                            let _ = sink.send(Input::Gone(id).into());
                            return;
                        }
                    }
                }
            })?;
        Ok(Node { candidate, writer })
    }

    pub fn write(&mut self, report: &[u8]) -> io::Result<()> {
        self.writer.write_all(report)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::fs::symlink;

    const HIDPP: &[u8] = &[
        0x06, 0x00, 0xFF, 0x09, 0x02, 0xA1, 0x01, 0x85, 0x11, 0x75, 0x08, 0x95, 0x13, 0x09, 0x02,
        0x81, 0x00, 0xC0,
    ];

    /// Make `class/hidraw/<name>` point at a HID device directory.
    fn add(sys: &Path, name: &str, hid_dir: &str, hid_id: &str, descriptor: &[u8]) {
        let device = sys.join("devices").join(hid_dir);
        fs::create_dir_all(&device).unwrap();
        fs::write(
            device.join("uevent"),
            format!("DRIVER=x\nHID_ID={hid_id}\n"),
        )
        .unwrap();
        fs::write(device.join("report_descriptor"), descriptor).unwrap();
        let class = sys.join("class/hidraw").join(name);
        fs::create_dir_all(&class).unwrap();
        symlink(&device, class.join("device")).unwrap();
    }

    #[test]
    fn scans_hidpp_nodes_only() {
        let tmp = std::env::temp_dir().join(format!("mxctl-scan-{}", std::process::id()));
        let _ = fs::remove_dir_all(&tmp);

        let receiver = "usb1/1-1/1-1:1.2/0003:046D:C548.0004";
        add(&tmp, "hidraw2", receiver, "0003:0000046D:0000C548", HIDPP);
        add(
            &tmp,
            "hidraw0",
            "usb1/1-1/1-1:1.0/0003:046D:C548.0002",
            "0003:0000046D:0000C548",
            &[0x05, 0x01],
        );
        add(
            &tmp,
            "hidraw5",
            &format!("{receiver}/0003:046D:B042.0007"),
            "0003:0000046D:0000B042",
            HIDPP,
        );
        add(
            &tmp,
            "hidraw6",
            "uhid/0005:046D:B042.0008",
            "0005:0000046D:0000B042",
            HIDPP,
        );
        add(
            &tmp,
            "hidraw7",
            "usb2/0003:1234:5678.0009",
            "0003:00001234:00005678",
            HIDPP,
        );

        let found: Vec<_> = scan(&tmp)
            .into_iter()
            .map(|c| (c.name, c.bus, c.product))
            .collect();
        assert_eq!(
            found,
            [
                ("hidraw2".to_owned(), BUS_USB, 0xC548),
                ("hidraw6".to_owned(), BUS_BLUETOOTH, 0xB042),
            ]
        );
        fs::remove_dir_all(&tmp).unwrap();
    }

    #[test]
    fn hid_device_names() {
        assert!(is_hid_device_name("0003:046D:C548.0004"));
        assert!(!is_hid_device_name("1-1:1.2"));
        assert!(!is_hid_device_name("hidraw"));
    }
}
