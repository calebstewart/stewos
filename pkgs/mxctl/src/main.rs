//! mxctl: a device daemon for Logitech HID++ mice with haptic feedback (the
//! MX Master 4), and a CLI for it.
//!
//! `mxctl daemon` finds the mouse -- behind a Bolt or Unifying receiver, on
//! Bluetooth, or on a cable -- keeps its configuration applied across
//! reconnects, and serves `io.github.calebstewart.mxctl` on the session bus
//! (see `dbus`). It never plays a haptic by itself. Everything else is a thin
//! client of that bus API, so the shell, the compositor and a script all reach
//! the mouse the same way.

mod config;
mod dbus;
mod device;
mod hidpp;
mod node;

use anyhow::{anyhow, bail, Context, Result};
use clap::{Parser, Subcommand};
use std::path::PathBuf;
use std::process::ExitCode;
use std::sync::{mpsc, Arc, Mutex};
use zbus::fdo::{RequestNameFlags, RequestNameReply};

#[derive(Parser)]
#[command(version, about)]
struct Cli {
    #[command(subcommand)]
    command: Command,
}

#[derive(Subcommand)]
enum Command {
    /// Run the device daemon on the session bus.
    Daemon {
        /// Configuration file [default: $XDG_CONFIG_HOME/mxctl/config.json]
        #[arg(long)]
        config: Option<PathBuf>,
    },
    /// Show the connected device.
    Status,
    /// Haptic feedback.
    Haptic {
        #[command(subcommand)]
        command: Haptic,
    },
}

#[derive(Subcommand)]
enum Haptic {
    /// Play a waveform, e.g. `happy-alert`.
    Play { waveform: String },
    /// List the waveforms the connected device plays.
    List {
        /// List every waveform mxctl knows, whatever is connected.
        #[arg(long)]
        all: bool,
    },
}

fn main() -> ExitCode {
    match run(Cli::parse()) {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("mxctl: {e:#}");
            ExitCode::FAILURE
        }
    }
}

fn run(cli: Cli) -> Result<()> {
    match cli.command {
        Command::Daemon { config } => daemon(config),
        Command::Status => {
            let mouse = client()?;
            if !mouse.connected().map_err(explain)? {
                println!("no device connected");
                return Ok(());
            }
            println!("device:    {}", mouse.name().map_err(explain)?);
            println!("transport: {}", mouse.transport().map_err(explain)?);
            println!(
                "haptics:   level {}",
                mouse.haptic_level().map_err(explain)?
            );
            println!(
                "waveforms: {}",
                mouse.haptic_waveforms().map_err(explain)?.join(" ")
            );
            Ok(())
        }
        Command::Haptic {
            command: Haptic::Play { waveform },
        } => client()?.play_haptic(&waveform).map_err(explain),
        Command::Haptic {
            command: Haptic::List { all: true },
        } => {
            for (_, name) in hidpp::WAVEFORMS {
                println!("{name}");
            }
            Ok(())
        }
        Command::Haptic {
            command: Haptic::List { all: false },
        } => {
            for name in client()?.haptic_waveforms().map_err(explain)? {
                println!("{name}");
            }
            Ok(())
        }
    }
}

fn daemon(config: Option<PathBuf>) -> Result<()> {
    let path = match config {
        Some(path) => path,
        None => std::env::var_os("XDG_CONFIG_HOME")
            .map(PathBuf::from)
            .or_else(|| std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".config")))
            .context("neither XDG_CONFIG_HOME nor HOME is set")?
            .join("mxctl/config.json"),
    };
    let config = config::Config::load(&path)?;

    let (commands, inbox) = mpsc::channel();
    let shared = Arc::new(Mutex::new(device::Snapshot::default()));
    // One pending notification is enough: the D-Bus side re-reads everything.
    let (changed, on_change) = async_channel::bounded(1);

    async_io::block_on(async {
        let mouse = dbus::Mouse {
            shared: shared.clone(),
            commands: commands.clone(),
        };
        let conn = zbus::connection::Builder::session()?
            .serve_at(dbus::PATH, mouse)?
            .build()
            .await
            .context("connecting to the session bus")?;

        // Owning the name first means a second daemon fails here, before it
        // touches the device. Not `Builder::name`: despite its documentation,
        // zbus 5 requests without DoNotQueue there, so a second daemon would
        // sit in the queue and drive the mouse alongside the first.
        let reply = conn
            .request_name_with_flags(dbus::SERVICE, RequestNameFlags::DoNotQueue.into())
            .await;
        match reply {
            Ok(RequestNameReply::PrimaryOwner | RequestNameReply::AlreadyOwner) => {}
            Ok(_) | Err(zbus::Error::NameTaken) => {
                bail!(
                    "{} is already owned; is mxctl already running?",
                    dbus::SERVICE
                )
            }
            Err(e) => return Err(e).context(format!("claiming {}", dbus::SERVICE)),
        }

        let manager = device::Manager::new(config, inbox, commands, shared, changed);
        std::thread::Builder::new()
            .name("device".into())
            .spawn(move || manager.run())?;

        let iface = conn
            .object_server()
            .interface::<_, dbus::Mouse>(dbus::PATH)
            .await?;
        while on_change.recv().await.is_ok() {
            let mouse = iface.get().await;
            let emitter = iface.signal_emitter();
            mouse.connected_changed(emitter).await?;
            mouse.name_changed(emitter).await?;
            mouse.transport_changed(emitter).await?;
            mouse.haptic_level_changed(emitter).await?;
            mouse.haptic_waveforms_changed(emitter).await?;
        }
        bail!("the device thread stopped")
    })
}

fn client() -> Result<dbus::ClientProxyBlocking<'static>> {
    let conn = zbus::blocking::Connection::session().context("connecting to the session bus")?;
    dbus::ClientProxyBlocking::builder(&conn)
        .cache_properties(zbus::proxy::CacheProperties::No)
        .build()
        .map_err(explain)
}

/// Turn a bus error into what the user should do about it.
fn explain(e: zbus::Error) -> anyhow::Error {
    let service_unknown = match &e {
        zbus::Error::MethodError(name, _, _) => {
            name.as_str() == "org.freedesktop.DBus.Error.ServiceUnknown"
        }
        zbus::Error::FDO(e) => matches!(**e, zbus::fdo::Error::ServiceUnknown(_)),
        _ => false,
    };
    if service_unknown {
        return anyhow!("the mxctl daemon is not running (systemctl --user status mxctl)");
    }
    match e {
        // The daemon's own errors carry a sentence meant for people.
        zbus::Error::MethodError(_, Some(message), _) => anyhow!(message),
        e => anyhow!(e),
    }
}
