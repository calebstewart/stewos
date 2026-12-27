//! polkit's Authority, as far as stewos-elevate needs it.

use std::collections::HashMap;
use std::os::fd::{AsFd, OwnedFd};

use zbus::blocking::Connection;
use zbus::zvariant::{Fd, Value};

pub const ACTION: &str = "art.calebstew.stewos.elevate";

const DEST: &str = "org.freedesktop.PolicyKit1";
const PATH: &str = "/org/freedesktop/PolicyKit1/Authority";
const IFACE: &str = "org.freedesktop.PolicyKit1.Authority";

/// CheckAuthorization's flag asking polkit to authenticate if it must.
const ALLOW_USER_INTERACTION: u32 = 1;

/// The process polkit decides about.
pub struct Subject<'a> {
    pub pidfd: &'a OwnedFd,
    pub pid: i32,
    pub start_time: u64,
    pub uid: u32,
}

pub enum Outcome {
    Yes,
    /// Authentication would be needed and was not allowed (`-n`).
    Challenge,
    /// The user cancelled the prompt.
    Dismissed,
    No,
}

/// Asks polkit about `subject` with `details`. polkitd takes details only
/// from root (or an action's owner), which is the whole reason this runs in
/// the helper. Blocks until the user answers.
pub fn check(
    conn: &Connection,
    subject: &Subject,
    details: &HashMap<String, String>,
    interactive: bool,
    cancellation_id: &str,
) -> zbus::Result<Outcome> {
    let flags = if interactive { ALLOW_USER_INTERACTION } else { 0 };
    // A pidfd subject first (polkit 124+): polkit then needs no pid and
    // start time, which a process can race. Older polkit refuses the key.
    let by_pidfd: HashMap<&str, Value> = HashMap::from([
        ("pidfd", Value::Fd(Fd::from(subject.pidfd.as_fd()))),
        ("uid", Value::I32(subject.uid as i32)),
    ]);
    let reply = conn.call_method(
        Some(DEST),
        PATH,
        Some(IFACE),
        "CheckAuthorization",
        &(("unix-process", by_pidfd), ACTION, details, flags, cancellation_id),
    );
    let reply = match reply {
        // Not knowing the key is an error before any prompt; a cancelled
        // prompt is not retried.
        Err(zbus::Error::MethodError(ref name, _, _)) if !name.as_str().starts_with("org.freedesktop.PolicyKit1.Error.Cancelled") => {
            let by_pid: HashMap<&str, Value> = HashMap::from([
                ("pid", Value::U32(subject.pid as u32)),
                ("start-time", Value::U64(subject.start_time)),
                ("uid", Value::I32(subject.uid as i32)),
            ]);
            conn.call_method(
                Some(DEST),
                PATH,
                Some(IFACE),
                "CheckAuthorization",
                &(("unix-process", by_pid), ACTION, details, flags, cancellation_id),
            )?
        }
        other => other?,
    };
    let (authorized, challenge, result): (bool, bool, HashMap<String, String>) = reply.body().deserialize()?;
    Ok(if authorized {
        Outcome::Yes
    } else if result.contains_key("polkit.dismissed") {
        Outcome::Dismissed
    } else if challenge {
        Outcome::Challenge
    } else {
        Outcome::No
    })
}

pub fn cancel(conn: &Connection, cancellation_id: &str) {
    let _ = conn.call_method(Some(DEST), PATH, Some(IFACE), "CancelCheckAuthorization", &(cancellation_id,));
}

/// Forgets every kept authorisation of a session (`doas -L`). Any process
/// may do this for its own session.
pub fn revoke_session(conn: &Connection, session_id: &str) -> zbus::Result<()> {
    let subject: HashMap<&str, Value> = HashMap::from([("session-id", Value::from(session_id))]);
    conn.call_method(
        Some(DEST),
        PATH,
        Some(IFACE),
        "RevokeTemporaryAuthorizations",
        &(("unix-session", subject),),
    )?;
    Ok(())
}
