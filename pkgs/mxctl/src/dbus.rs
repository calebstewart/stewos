//! The session-bus API: the daemon's only interface, and what the CLI uses.
//!
//! ```text
//! service    io.github.calebstewart.mxctl
//! object     /io/github/calebstewart/mxctl
//! interface  io.github.calebstewart.mxctl.Mouse1
//!   PlayHaptic(s waveform)
//!   Connected        b   read  (PropertiesChanged)
//!   Name             s   read  (PropertiesChanged)
//!   Transport        s   read  (PropertiesChanged)  "receiver" | "bluetooth" | "usb" | ""
//!   HapticLevel      y   read  (PropertiesChanged)  0-100, 0 = off
//!   HapticWaveforms  as  read  (PropertiesChanged)  what PlayHaptic accepts
//! ```
//!
//! The daemon never plays a haptic on its own; when one plays is up to the
//! caller (the shell, the compositor, a script).

use crate::device::{Msg, PlayError, Snapshot};
use crate::hidpp;
use std::sync::mpsc::Sender;
use std::sync::{Arc, Mutex};

pub const SERVICE: &str = "io.github.calebstewart.mxctl";
pub const PATH: &str = "/io/github/calebstewart/mxctl";

#[derive(Debug, zbus::DBusError)]
#[zbus(prefix = "io.github.calebstewart.mxctl.Error")]
pub enum Error {
    #[zbus(error)]
    ZBus(zbus::Error),
    /// No haptic device is connected.
    NotConnected(String),
    /// Not a waveform name mxctl knows.
    UnknownWaveform(String),
    /// A known waveform this device's firmware does not play.
    Unsupported(String),
    /// The device refused or did not answer.
    Device(String),
}

pub struct Mouse {
    pub shared: Arc<Mutex<Snapshot>>,
    pub commands: Sender<Msg>,
}

impl Mouse {
    fn snapshot(&self) -> Snapshot {
        self.shared.lock().unwrap().clone()
    }
}

#[zbus::interface(name = "io.github.calebstewart.mxctl.Mouse1")]
impl Mouse {
    /// Play one haptic waveform, by name (`happy-alert`, `subtle-collision`,
    /// ...). Returns once the device has acknowledged it.
    async fn play_haptic(&self, waveform: String) -> Result<(), Error> {
        let id = hidpp::waveform_id(&waveform)
            .ok_or_else(|| Error::UnknownWaveform(format!("no waveform is called {waveform:?}")))?;
        let (reply, answer) = async_channel::bounded(1);
        self.commands
            .send(Msg::Play {
                waveform: id,
                reply,
            })
            .map_err(|_| Error::Device("the device thread has stopped".into()))?;
        match answer.recv().await {
            Ok(Ok(())) => Ok(()),
            Ok(Err(PlayError::NotConnected)) => {
                Err(Error::NotConnected("no haptic device is connected".into()))
            }
            Ok(Err(PlayError::Unsupported(name))) => Err(Error::Unsupported(format!(
                "this device's firmware does not play {name}"
            ))),
            Ok(Err(PlayError::Device(e))) => Err(Error::Device(e)),
            Err(_) => Err(Error::Device("the device thread has stopped".into())),
        }
    }

    #[zbus(property)]
    async fn connected(&self) -> bool {
        self.snapshot().connected
    }

    #[zbus(property)]
    async fn name(&self) -> String {
        self.snapshot().name
    }

    #[zbus(property)]
    async fn transport(&self) -> String {
        self.snapshot().transport
    }

    #[zbus(property)]
    async fn haptic_level(&self) -> u8 {
        self.snapshot().haptic_level
    }

    #[zbus(property)]
    async fn haptic_waveforms(&self) -> Vec<String> {
        self.snapshot().haptic_waveforms
    }
}

/// The client half, for the CLI.
#[zbus::proxy(
    interface = "io.github.calebstewart.mxctl.Mouse1",
    default_service = "io.github.calebstewart.mxctl",
    default_path = "/io/github/calebstewart/mxctl"
)]
pub trait Client {
    fn play_haptic(&self, waveform: &str) -> zbus::Result<()>;

    #[zbus(property)]
    fn connected(&self) -> zbus::Result<bool>;
    #[zbus(property)]
    fn name(&self) -> zbus::Result<String>;
    #[zbus(property)]
    fn transport(&self) -> zbus::Result<String>;
    #[zbus(property)]
    fn haptic_level(&self) -> zbus::Result<u8>;
    #[zbus(property)]
    fn haptic_waveforms(&self) -> zbus::Result<Vec<String>>;
}
