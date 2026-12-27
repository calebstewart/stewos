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

/// The process polkit decides about: the client, by the pidfd the kernel
/// gave the helper for it. There is no pid-and-start-time fallback; that
/// form can be raced, and every polkit this module runs with takes pidfds.
pub struct Subject<'a> {
    pub pidfd: &'a OwnedFd,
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
    let subject: HashMap<&str, Value> = HashMap::from([
        ("pidfd", Value::Fd(Fd::from(subject.pidfd.as_fd()))),
        ("uid", Value::I32(subject.uid as i32)),
    ]);
    let reply = conn.call_method(
        Some(DEST),
        PATH,
        Some(IFACE),
        "CheckAuthorization",
        &(("unix-process", subject), ACTION, details, flags, cancellation_id),
    )?;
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
/// may do this for its own session, and only for it. Authorisations kept
/// by an agent registered for a single process (pkttyagent) are scoped to
/// that process instead; polkit lets nobody revoke those, and they expire.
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
