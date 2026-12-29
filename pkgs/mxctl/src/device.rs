//! The device thread: the only thing that talks to the hardware.
//!
//! Everything reaches it through one channel -- reports from the node reader
//! threads and commands from D-Bus alike -- so there is no locking around the
//! nodes and requests are naturally serialized. While a request waits for its
//! reply, whatever else arrives is set aside and handled afterwards.
//!
//! The daemon looks after one device: the first HID++ 2.0 device found that
//! has the haptic feature. It applies the configuration when it finds it and
//! again whenever the device comes back -- from sleep, from another host,
//! from a power cycle -- because the settings do not survive those.

use crate::config::Config;
use crate::hidpp::{self, feature, Answer, Notification};
use crate::node::{self, Candidate, Input, Node};
use std::collections::{HashMap, HashSet, VecDeque};
use std::path::PathBuf;
use std::sync::mpsc::{Receiver, RecvTimeoutError, Sender};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

/// How often sysfs is checked for new nodes.
const SCAN_INTERVAL: Duration = Duration::from_secs(2);
/// How often a direct node with no answering device is asked again.
const RETRY_INTERVAL: Duration = Duration::from_secs(30);
/// A device asleep in the receiver can take a while to answer.
const TIMEOUT: Duration = Duration::from_secs(2);

/// Wireless device status event 0, "status" 1: the device reconnected.
const RECONNECTED: u8 = 0x01;

pub enum Msg {
    Input(Input),
    Play {
        waveform: u8,
        reply: async_channel::Sender<Result<(), PlayError>>,
    },
}

impl From<Input> for Msg {
    fn from(input: Input) -> Self {
        Msg::Input(input)
    }
}

#[derive(Debug)]
pub enum PlayError {
    NotConnected,
    Unsupported(&'static str),
    Device(String),
}

/// What the D-Bus side shows. Replaced whole on every change.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Snapshot {
    pub connected: bool,
    pub name: String,
    /// `receiver`, `bluetooth` or `usb`.
    pub transport: String,
    /// 0-100, 0 when haptics are off.
    pub haptic_level: u8,
    pub haptic_waveforms: Vec<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Kind {
    /// Not yet asked, or nothing answered.
    Unknown,
    Receiver,
    /// A device on its own node.
    Direct,
}

struct Open {
    node: Node,
    kind: Kind,
    last_probe: Instant,
}

#[derive(Debug, Clone)]
struct Device {
    node: u64,
    index: u8,
    name: String,
    haptic: u8,
    status: Option<u8>,
    waveforms: u32,
}

#[derive(Debug)]
enum RequestError {
    Timeout,
    Gone,
    Io(std::io::Error),
    Hidpp(u8),
    Legacy(u8),
}

impl std::fmt::Display for RequestError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            RequestError::Timeout => write!(f, "no reply"),
            RequestError::Gone => write!(f, "the device node went away"),
            RequestError::Io(e) => write!(f, "{e}"),
            RequestError::Hidpp(code) => write!(f, "HID++ error {code:#04x}"),
            RequestError::Legacy(code) => write!(f, "HID++ 1.0 error {code:#04x}"),
        }
    }
}

pub struct Manager {
    config: Config,
    sys: PathBuf,
    rx: Receiver<Msg>,
    tx: Sender<Msg>,
    backlog: VecDeque<Msg>,
    nodes: HashMap<u64, Open>,
    next_id: u64,
    /// Names of the nodes open now.
    seen: HashSet<String>,
    /// Nodes that failed to open, so each failure is logged once. They are
    /// still retried every scan: a new node shows up in sysfs before udev has
    /// given the seat its ACL, so the first attempt can be denied.
    failed: HashSet<String>,
    current: Option<Device>,
    shared: Arc<Mutex<Snapshot>>,
    changed: async_channel::Sender<()>,
}

impl Manager {
    pub fn new(
        config: Config,
        rx: Receiver<Msg>,
        tx: Sender<Msg>,
        shared: Arc<Mutex<Snapshot>>,
        changed: async_channel::Sender<()>,
    ) -> Self {
        Manager {
            config,
            sys: PathBuf::from("/sys"),
            rx,
            tx,
            backlog: VecDeque::new(),
            nodes: HashMap::new(),
            next_id: 0,
            seen: HashSet::new(),
            failed: HashSet::new(),
            current: None,
            shared,
            changed,
        }
    }

    /// Runs until the D-Bus side goes away.
    pub fn run(mut self) {
        self.scan();
        let mut last_scan = Instant::now();
        loop {
            let wait = SCAN_INTERVAL.saturating_sub(last_scan.elapsed());
            let msg = match self.backlog.pop_front() {
                Some(msg) => Some(msg),
                None => match self.rx.recv_timeout(wait) {
                    Ok(msg) => Some(msg),
                    Err(RecvTimeoutError::Timeout) => None,
                    Err(RecvTimeoutError::Disconnected) => return,
                },
            };
            if let Some(msg) = msg {
                self.handle(msg);
            }
            if last_scan.elapsed() >= SCAN_INTERVAL {
                self.scan();
                last_scan = Instant::now();
            }
            if self.changed.is_closed() {
                return;
            }
        }
    }

    fn handle(&mut self, msg: Msg) {
        match msg {
            Msg::Play { waveform, reply } => {
                let _ = reply.try_send(self.play(waveform));
            }
            Msg::Input(Input::Gone(id)) => {
                if let Some(open) = self.nodes.remove(&id) {
                    self.seen.remove(&open.node.candidate.name);
                    eprintln!("{} went away", open.node.candidate.name);
                }
                if self.current.as_ref().is_some_and(|d| d.node == id) {
                    self.disconnect();
                }
            }
            Msg::Input(Input::Report(id, report)) => self.notified(id, &report),
        }
    }

    fn notified(&mut self, id: u64, report: &[u8]) {
        let Some(kind) = self.nodes.get(&id).map(|o| o.kind) else {
            return;
        };
        match hidpp::notification(report) {
            Some(Notification::Link { slot, connected }) if kind == Kind::Receiver => {
                let ours = self
                    .current
                    .as_ref()
                    .is_some_and(|d| d.node == id && d.index == slot);
                match (connected, ours) {
                    (true, true) => self.apply(),
                    (true, false) if self.current.is_none() => self.probe(id, slot),
                    (false, true) => self.disconnect(),
                    _ => {}
                }
            }
            Some(Notification::Feature {
                device,
                feature,
                event: 0,
                params,
            }) => {
                let reconnected = self.current.as_ref().is_some_and(|d| {
                    d.node == id
                        && (d.index == device || d.index == device ^ 0xFF)
                        && d.status == Some(feature)
                }) && params.first() == Some(&RECONNECTED);
                if reconnected {
                    self.apply();
                }
            }
            _ => {}
        }
    }

    /// Open any new HID++ nodes and, while there is no device, ask every node
    /// again now and then: a device can announce itself before it answers.
    fn scan(&mut self) {
        for candidate in node::scan(&self.sys) {
            if !self.seen.contains(&candidate.name) {
                self.open(candidate);
            }
        }

        if self.current.is_none() {
            let stale: Vec<u64> = self
                .nodes
                .iter()
                .filter(|(_, o)| o.last_probe.elapsed() >= RETRY_INTERVAL)
                .map(|(id, _)| *id)
                .collect();
            for id in stale {
                self.classify(id);
            }
        }
    }

    fn open(&mut self, candidate: Candidate) {
        let id = self.next_id;
        self.next_id += 1;
        let name = candidate.name.clone();
        match Node::open(id, candidate, self.tx.clone()) {
            Ok(node) => {
                self.failed.remove(&name);
                self.seen.insert(name);
                self.nodes.insert(
                    id,
                    Open {
                        node,
                        kind: Kind::Unknown,
                        last_probe: Instant::now(),
                    },
                );
                if self.current.is_none() {
                    self.classify(id);
                }
            }
            Err(_) if !self.failed.insert(name.clone()) => {}
            Err(e) if e.kind() == std::io::ErrorKind::PermissionDenied => eprintln!(
                "/dev/{name}: permission denied; the udev rule from the NixOS \
                 option stewos.mxctl.enable grants the seat's user access"
            ),
            Err(e) => eprintln!("/dev/{name}: {e}"),
        }
    }

    /// Work out what is on a node: a receiver answers a request to itself with
    /// a HID++ 1.0 error, a device with its protocol version.
    fn classify(&mut self, id: u64) {
        let Some(open) = self.nodes.get_mut(&id) else {
            return;
        };
        open.last_probe = Instant::now();
        let bus = open.node.candidate.bus;

        match self.protocol(id, hidpp::DIRECT) {
            Err(RequestError::Legacy(_)) if bus == node::BUS_USB => {
                self.set_kind(id, Kind::Receiver);
                for slot in 1..=6 {
                    if self.current.is_some() {
                        break;
                    }
                    self.probe(id, slot);
                }
            }
            Ok(major) if major >= 2 => {
                self.set_kind(id, Kind::Direct);
                self.probe(id, hidpp::DIRECT);
            }
            _ => {}
        }
    }

    fn set_kind(&mut self, id: u64, kind: Kind) {
        if let Some(open) = self.nodes.get_mut(&id) {
            open.kind = kind;
        }
    }

    /// Root feature, function 1: the HID++ protocol major version.
    fn protocol(&mut self, id: u64, index: u8) -> Result<u8, RequestError> {
        let reply = self.request(id, index, 0x00, 1, &[0, 0, 0x5A])?;
        Ok(reply[0])
    }

    /// Root feature, function 0: a feature's index, or `None` if the device
    /// does not have it.
    fn feature(&mut self, id: u64, index: u8, feature: u16) -> Result<Option<u8>, RequestError> {
        let reply = self.request(id, index, 0x00, 0, &feature.to_be_bytes())?;
        Ok(Some(reply[0]).filter(|&i| i != 0))
    }

    /// Look for a haptic device in one slot, and make it the current device.
    fn probe(&mut self, id: u64, index: u8) {
        match self.identify(id, index) {
            Ok(Some(device)) => {
                eprintln!(
                    "{} on {} (index {:#04x})",
                    device.name, self.nodes[&id].node.candidate.name, index
                );
                self.current = Some(device);
                self.apply();
            }
            Ok(None) => {}
            // An empty slot or a device asleep; it will announce itself.
            Err(RequestError::Timeout | RequestError::Legacy(_)) => {}
            Err(e) => eprintln!("probing index {index:#04x}: {e}"),
        }
    }

    fn identify(&mut self, id: u64, index: u8) -> Result<Option<Device>, RequestError> {
        if self.protocol(id, index)? < 2 {
            return Ok(None);
        }
        let Some(haptic) = self.feature(id, index, feature::HAPTIC)? else {
            return Ok(None);
        };
        let status = self.feature(id, index, feature::WIRELESS_DEVICE_STATUS)?;
        let name = self
            .name(id, index)
            .unwrap_or_else(|_| "Logitech device".to_owned());
        let waveforms = hidpp::waveform_mask(&self.request(id, index, haptic, 0, &[])?);
        Ok(Some(Device {
            node: id,
            index,
            name,
            haptic,
            status,
            waveforms,
        }))
    }

    /// Device name feature: function 0 is the length, function 1 a chunk from
    /// an offset.
    fn name(&mut self, id: u64, index: u8) -> Result<String, RequestError> {
        let Some(f) = self.feature(id, index, feature::DEVICE_NAME)? else {
            return Err(RequestError::Hidpp(0));
        };
        let len = usize::from(self.request(id, index, f, 0, &[])?[0]);
        let mut name = Vec::with_capacity(len);
        while name.len() < len {
            let chunk = self.request(id, index, f, 1, &[name.len() as u8])?;
            let take = (len - name.len()).min(chunk.len());
            if take == 0 {
                break;
            }
            name.extend_from_slice(&chunk[..take]);
        }
        Ok(String::from_utf8_lossy(&name)
            .trim_end_matches('\0')
            .to_owned())
    }

    /// Push the configuration to the current device and publish what it ends
    /// up with.
    fn apply(&mut self) {
        let Some(device) = self.current.clone() else {
            return;
        };
        if let Some(level) = self.config.haptics.level {
            let params = hidpp::level_params(level);
            if let Err(e) = self.request(device.node, device.index, device.haptic, 2, &params) {
                eprintln!("setting the haptic level: {e}");
            }
        }
        let level = self
            .request(device.node, device.index, device.haptic, 1, &[])
            .ok()
            .and_then(|r| hidpp::parse_level(&r))
            .unwrap_or(0);

        let transport = match self.nodes.get(&device.node) {
            Some(o) if o.kind == Kind::Receiver => "receiver",
            Some(o) if o.node.candidate.bus == node::BUS_BLUETOOTH => "bluetooth",
            _ => "usb",
        };
        self.publish(Snapshot {
            connected: true,
            name: device.name.clone(),
            transport: transport.to_owned(),
            haptic_level: level,
            haptic_waveforms: hidpp::waveform_names(device.waveforms),
        });
    }

    fn disconnect(&mut self) {
        if let Some(device) = self.current.take() {
            eprintln!("{} disconnected", device.name);
        }
        self.publish(Snapshot::default());
    }

    fn publish(&self, snapshot: Snapshot) {
        let mut shared = self.shared.lock().unwrap();
        if *shared != snapshot {
            *shared = snapshot;
            let _ = self.changed.try_send(());
        }
    }

    fn play(&mut self, waveform: u8) -> Result<(), PlayError> {
        let device = self.current.clone().ok_or(PlayError::NotConnected)?;
        if !hidpp::supports(device.waveforms, waveform) {
            return Err(PlayError::Unsupported(
                hidpp::waveform_name(waveform).unwrap_or("?"),
            ));
        }
        self.request(device.node, device.index, device.haptic, 4, &[waveform])
            .map(|_| ())
            .map_err(|e| PlayError::Device(e.to_string()))
    }

    /// Send a request and wait for its answer, setting aside everything else
    /// that arrives meanwhile.
    fn request(
        &mut self,
        id: u64,
        index: u8,
        feature: u8,
        function: u8,
        params: &[u8],
    ) -> Result<Vec<u8>, RequestError> {
        let open = self.nodes.get_mut(&id).ok_or(RequestError::Gone)?;
        // Short when it fits, as Solaar does; a Bluetooth node takes only long.
        let c = &open.node.candidate;
        let long = !c.reports.short || c.bus == node::BUS_BLUETOOTH || params.len() > 3;
        let report = hidpp::encode(long, index, feature, function, params);
        open.node.write(&report).map_err(RequestError::Io)?;

        let deadline = Instant::now() + TIMEOUT;
        loop {
            let wait = deadline.saturating_duration_since(Instant::now());
            let msg = match self.rx.recv_timeout(wait) {
                Ok(msg) => msg,
                Err(_) => return Err(RequestError::Timeout),
            };
            match &msg {
                Msg::Input(Input::Report(from, data)) if *from == id => {
                    match hidpp::answer(data, index, feature, function) {
                        Some(Answer::Reply(params)) => {
                            // Pad to a long reply so callers may index freely.
                            let mut out = params.to_vec();
                            out.resize(16, 0);
                            return Ok(out);
                        }
                        Some(Answer::Error(code)) => return Err(RequestError::Hidpp(code)),
                        Some(Answer::LegacyError(code)) => return Err(RequestError::Legacy(code)),
                        None => {}
                    }
                }
                Msg::Input(Input::Gone(from)) if *from == id => {
                    self.backlog.push_back(msg);
                    return Err(RequestError::Gone);
                }
                _ => {}
            }
            self.backlog.push_back(msg);
        }
    }
}
