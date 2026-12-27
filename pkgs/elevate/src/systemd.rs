//! The transient unit: starting it as run0 would, watching it, stopping it.

use std::os::fd::{AsFd, OwnedFd};
use std::sync::mpsc::Sender;

use zbus::blocking::{Connection, MessageIterator};
use zbus::message::Type as MessageType;
use zbus::zvariant::{Fd, OwnedObjectPath, OwnedValue, Value};
use zbus::MatchRule;

const DEST: &str = "org.freedesktop.systemd1";
const PATH: &str = "/org/freedesktop/systemd1";
const MANAGER: &str = "org.freedesktop.systemd1.Manager";

pub enum Stdio<'a> {
    /// systemd opens the pty slave by path, makes it the controlling
    /// terminal and hands it the service's user.
    Pty { path: String },
    /// The client's stdin, stdout and stderr, as they are.
    Pipe { fds: [&'a OwnedFd; 3] },
}

pub struct Launch<'a> {
    pub name: String,
    pub description: String,
    pub exec_path: String,
    pub argv: Vec<String>,
    pub user: String,
    pub group: Option<String>,
    pub cwd: String,
    pub env: Vec<String>,
    pub umask: u32,
    pub stdio: Stdio<'a>,
}

/// What happened to the unit's main process.
pub enum Exit {
    Exited(i32),
    Killed(i32),
    /// It never ran (the unit failed before exec); systemd's `Result`.
    NotRun(String),
}

/// The D-Bus object path systemd gives a unit: every byte that is not
/// alphanumeric becomes `_xx`.
pub fn unit_path(name: &str) -> String {
    let mut path = String::from("/org/freedesktop/systemd1/unit/");
    for b in name.bytes() {
        if b.is_ascii_alphanumeric() {
            path.push(b as char);
        } else {
            path.push_str(&format!("_{b:02x}"));
        }
    }
    path
}

/// Asks systemd to send signals at all; without a subscriber it emits
/// none of the ones below.
pub fn subscribe(conn: &Connection) -> zbus::Result<()> {
    conn.call_method(Some(DEST), PATH, Some(MANAGER), "Subscribe", &())?;
    Ok(())
}

/// Forwards the signals that matter for one unit to `tx`, from a thread of
/// their own: `JobRemoved` (with the job's path) and any `PropertiesChanged`
/// on the unit. Installed before the unit is started, so none is missed.
pub fn watch(conn: &Connection, name: &str, tx: Sender<Event>) -> zbus::Result<()> {
    let jobs = MatchRule::builder()
        .msg_type(MessageType::Signal)
        .sender(DEST)?
        .interface(MANAGER)?
        .member("JobRemoved")?
        .path(PATH)?
        .build();
    let props = MatchRule::builder()
        .msg_type(MessageType::Signal)
        .sender(DEST)?
        .interface("org.freedesktop.DBus.Properties")?
        .member("PropertiesChanged")?
        .path(unit_path(name))?
        .build();
    let jobs = MessageIterator::for_match_rule(jobs, conn, Some(64))?;
    let props = MessageIterator::for_match_rule(props, conn, Some(64))?;

    let tx2 = tx.clone();
    std::thread::spawn(move || {
        for msg in jobs {
            let Ok(msg) = msg else { break };
            let Ok((_, job, _, result)) = msg.body().deserialize::<(u32, OwnedObjectPath, String, String)>() else {
                continue;
            };
            if tx2.send(Event::JobRemoved { job: job.to_string(), result }).is_err() {
                break;
            }
        }
    });
    std::thread::spawn(move || {
        for msg in props {
            if msg.is_err() || tx.send(Event::UnitChanged).is_err() {
                break;
            }
        }
    });
    Ok(())
}

pub enum Event {
    JobRemoved { job: String, result: String },
    UnitChanged,
    /// The client sent a signal to forward.
    Signal(i32),
    /// The client hung up, or broke the protocol.
    ClientGone,
}

/// Starts the unit and returns its start job's path. The properties are
/// run0's, so the command runs as it would under run0: a PAM session, no
/// SIGPIPE ignored, killed with its unit, collected when it is done.
pub fn start(conn: &Connection, l: &Launch) -> zbus::Result<String> {
    let mut props: Vec<(&str, Value)> = vec![
        ("Description", Value::from(l.description.as_str())),
        ("Type", Value::from("exec")),
        // ExecStartEx, for no-env-expand: plain ExecStart over D-Bus still
        // has systemd substitute $VAR and $$ in the arguments, which would
        // run something other than the command line the prompt showed.
        (
            "ExecStartEx",
            Value::from(vec![(l.exec_path.clone(), l.argv.clone(), vec!["no-env-expand".to_string()])]),
        ),
        ("User", Value::from(l.user.as_str())),
        ("PAMName", Value::from("systemd-run0")),
        ("WorkingDirectory", Value::from(l.cwd.as_str())),
        ("Environment", Value::from(l.env.clone())),
        ("UMask", Value::U32(l.umask)),
        ("CollectMode", Value::from("inactive-or-failed")),
        ("IgnoreSIGPIPE", Value::Bool(false)),
        ("SendSIGHUP", Value::Bool(true)),
        // Pinned while the helper's bus connection lasts, so the unit is not
        // collected before its exit status is read.
        ("AddRef", Value::Bool(true)),
    ];
    if let Some(g) = &l.group {
        props.push(("Group", Value::from(g.as_str())));
    }
    match &l.stdio {
        Stdio::Pty { path } => {
            props.push(("TTYPath", Value::from(path.as_str())));
            props.push(("StandardInput", Value::from("tty")));
            props.push(("StandardOutput", Value::from("tty")));
            props.push(("StandardError", Value::from("tty")));
        }
        Stdio::Pipe { fds } => {
            props.push(("StandardInputFileDescriptor", Value::Fd(Fd::from(fds[0].as_fd()))));
            props.push(("StandardOutputFileDescriptor", Value::Fd(Fd::from(fds[1].as_fd()))));
            props.push(("StandardErrorFileDescriptor", Value::Fd(Fd::from(fds[2].as_fd()))));
        }
    }
    let aux: Vec<(&str, Vec<(&str, Value)>)> = Vec::new();
    let reply = conn.call_method(
        Some(DEST),
        PATH,
        Some(MANAGER),
        "StartTransientUnit",
        &(l.name.as_str(), "fail", props, aux),
    )?;
    let job: OwnedObjectPath = reply.body().deserialize()?;
    Ok(job.to_string())
}

fn get(conn: &Connection, name: &str, iface: &str, prop: &str) -> zbus::Result<OwnedValue> {
    let reply = conn.call_method(
        Some(DEST),
        unit_path(name).as_str(),
        Some("org.freedesktop.DBus.Properties"),
        "Get",
        &(iface, prop),
    )?;
    reply.body().deserialize()
}

fn get_string(conn: &Connection, name: &str, iface: &str, prop: &str) -> zbus::Result<String> {
    Ok(String::try_from(get(conn, name, iface, prop)?)?)
}

fn get_i32(conn: &Connection, name: &str, iface: &str, prop: &str) -> zbus::Result<i32> {
    Ok(i32::try_from(get(conn, name, iface, prop)?)?)
}

/// Whether the unit has finished (after its start job is gone).
pub fn finished(conn: &Connection, name: &str) -> zbus::Result<bool> {
    let state = get_string(conn, name, "org.freedesktop.systemd1.Unit", "ActiveState")?;
    Ok(state == "inactive" || state == "failed")
}

pub fn exit(conn: &Connection, name: &str) -> zbus::Result<Exit> {
    const SERVICE: &str = "org.freedesktop.systemd1.Service";
    let code = get_i32(conn, name, SERVICE, "ExecMainCode")?;
    let status = get_i32(conn, name, SERVICE, "ExecMainStatus")?;
    Ok(match code {
        libc::CLD_EXITED => Exit::Exited(status),
        libc::CLD_KILLED | libc::CLD_DUMPED => Exit::Killed(status),
        _ => Exit::NotRun(get_string(conn, name, SERVICE, "Result").unwrap_or_else(|_| "unknown".into())),
    })
}

pub fn kill(conn: &Connection, name: &str, signal: i32) -> zbus::Result<()> {
    conn.call_method(Some(DEST), PATH, Some(MANAGER), "KillUnit", &(name, "main", signal))?;
    Ok(())
}

pub fn stop(conn: &Connection, name: &str) {
    let _ = conn.call_method(Some(DEST), PATH, Some(MANAGER), "StopUnit", &(name, "replace"));
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn unit_paths_are_escaped() {
        assert_eq!(
            unit_path("doas-1000-ab.service"),
            "/org/freedesktop/systemd1/unit/doas_2d1000_2dab_2eservice"
        );
    }
}
