//! What the client and the helper say to each other.
//!
//! One `SOCK_SEQPACKET` connection per request, so every message is one
//! packet and its file descriptors arrive with it. Each packet is one JSON
//! value. The client sends a [`Request`] (with the pty's slave, or its own
//! stdin, stdout and stderr) and then, while the command runs, any
//! [`ClientMsg`]. The helper sends [`Reply`]s.
//!
//! The request is a closed schema on purpose: the helper builds the unit from
//! nothing but these fields, and renders the polkit prompt from the same
//! parsed value, so what is shown is what runs. Unknown fields are refused.

use std::io;
use std::mem;
use std::os::fd::{FromRawFd, OwnedFd, RawFd};

use serde::{Deserialize, Serialize};

/// Where `stewos-elevate.socket` listens.
pub const SOCKET: &str = "/run/stewos-elevate.sock";

/// The largest packet either side sends. A packet is bounded by the socket's
/// send buffer (`net.core.wmem_default`, 208 KiB), so the request has to fit
/// under it; an argv that does not is refused by the client with a message.
pub const MAX_MESSAGE: usize = 192 * 1024;

/// The protocol version. Client and helper come from one package, so this
/// only matters across a switch, when an old client may meet a new helper.
pub const VERSION: u32 = 1;

/// Which command the client was run as. It names the unit and prefixes the
/// helper's messages; it does not change what may run.
#[derive(Serialize, Deserialize, Debug, Clone, Copy, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum Mode {
    Doas,
    Run0,
}

impl Mode {
    pub fn name(self) -> &'static str {
        match self {
            Mode::Doas => "doas",
            Mode::Run0 => "run0",
        }
    }
}

#[derive(Serialize, Deserialize, Debug, Clone, PartialEq, Eq)]
#[serde(rename_all = "lowercase", deny_unknown_fields)]
pub enum Command {
    /// Run this argv. argv[0] is resolved by the helper, on the unit's PATH.
    Argv(Vec<String>),
    /// The target user's login shell.
    Shell,
}

#[derive(Serialize, Deserialize, Debug, Clone, Copy, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum Stdio {
    /// One fd: the slave of a pty the client allocated and forwards.
    Pty,
    /// Three fds: the client's own stdin, stdout and stderr.
    Pipe,
}

impl Stdio {
    pub fn fds(self) -> usize {
        match self {
            Stdio::Pty => 1,
            Stdio::Pipe => 3,
        }
    }
}

#[derive(Serialize, Deserialize, Debug, Clone, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct Request {
    pub version: u32,
    pub mode: Mode,
    pub command: Command,
    /// The target user; root when absent.
    pub user: Option<String>,
    /// The target group; the user's primary group when absent.
    pub group: Option<String>,
    /// The unit's working directory, absolute.
    pub cwd: String,
    /// Inherited variables. The helper keeps only the names on its own
    /// allowlist, whatever the client sends; these are not shown.
    pub env: Vec<(String, String)>,
    /// Variables asked for explicitly (`run0 --setenv`). Shown in the prompt.
    pub setenv: Vec<(String, String)>,
    pub stdio: Stdio,
    pub umask: u32,
    /// False for `doas -n` / `run0 --no-ask-password`: polkit may not ask.
    pub interactive: bool,
}

#[derive(Serialize, Deserialize, Debug, Clone, PartialEq, Eq)]
#[serde(tag = "type", rename_all = "lowercase", deny_unknown_fields)]
pub enum ClientMsg {
    /// Send this signal to the command's main process.
    Signal { signal: i32 },
}

#[derive(Serialize, Deserialize, Debug, Clone, PartialEq, Eq)]
#[serde(tag = "type", rename_all = "lowercase", deny_unknown_fields)]
pub enum Reply {
    /// polkit said yes; the unit is being started.
    Authorized,
    /// polkit said no, or was not allowed to ask.
    Denied { message: String },
    /// Anything else that stops the request, with the status to exit with.
    Error { message: String, status: i32 },
    /// The command exited.
    Exited { status: i32 },
    /// The command was killed by a signal.
    Killed { signal: i32 },
}

/// The signals a client may forward. Anything else is refused: this is the
/// one way the client reaches the running unit, and it has no business
/// sending SIGKILL's friends to it through root.
pub const FORWARDED_SIGNALS: &[i32] = &[
    libc::SIGHUP,
    libc::SIGINT,
    libc::SIGQUIT,
    libc::SIGTERM,
    libc::SIGUSR1,
    libc::SIGUSR2,
    libc::SIGWINCH,
    libc::SIGCONT,
];

/// Sends one packet, with `fds` attached.
pub fn send(sock: RawFd, value: &impl Serialize, fds: &[RawFd]) -> io::Result<()> {
    let data = serde_json::to_vec(value).map_err(io::Error::other)?;
    if data.len() > MAX_MESSAGE {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            format!(
                "the request is {} KiB; at most {} KiB fits through the socket",
                data.len() / 1024,
                MAX_MESSAGE / 1024
            ),
        ));
    }
    let mut iov = libc::iovec {
        iov_base: data.as_ptr() as *mut _,
        iov_len: data.len(),
    };
    let fd_bytes = mem::size_of_val(fds);
    let space = if fds.is_empty() {
        0
    } else {
        unsafe { libc::CMSG_SPACE(fd_bytes as u32) as usize }
    };
    let mut control = vec![0u8; space];
    let mut msg: libc::msghdr = unsafe { mem::zeroed() };
    msg.msg_iov = &mut iov;
    msg.msg_iovlen = 1;
    if !fds.is_empty() {
        msg.msg_control = control.as_mut_ptr() as *mut _;
        msg.msg_controllen = space as _;
        unsafe {
            let cmsg = libc::CMSG_FIRSTHDR(&msg);
            (*cmsg).cmsg_level = libc::SOL_SOCKET;
            (*cmsg).cmsg_type = libc::SCM_RIGHTS;
            (*cmsg).cmsg_len = libc::CMSG_LEN(fd_bytes as u32) as _;
            std::ptr::copy_nonoverlapping(
                fds.as_ptr() as *const u8,
                libc::CMSG_DATA(cmsg),
                fd_bytes,
            );
        }
    }
    loop {
        let n = unsafe { libc::sendmsg(sock, &msg, libc::MSG_NOSIGNAL) };
        if n >= 0 {
            return Ok(());
        }
        let err = io::Error::last_os_error();
        if err.kind() != io::ErrorKind::Interrupted {
            return Err(err);
        }
    }
}

/// Receives one packet and the fds that came with it. `Ok(None)` is the
/// other side hanging up.
pub fn recv<T: for<'de> Deserialize<'de>>(
    sock: RawFd,
    max_fds: usize,
) -> io::Result<Option<(T, Vec<OwnedFd>)>> {
    let mut data = vec![0u8; MAX_MESSAGE];
    let mut iov = libc::iovec {
        iov_base: data.as_mut_ptr() as *mut _,
        iov_len: data.len(),
    };
    // Room for one more fd than allowed, so too many is seen rather than
    // silently truncated.
    let space = unsafe { libc::CMSG_SPACE(((max_fds + 1) * mem::size_of::<RawFd>()) as u32) as usize };
    let mut control = vec![0u8; space];
    let mut msg: libc::msghdr = unsafe { mem::zeroed() };
    msg.msg_iov = &mut iov;
    msg.msg_iovlen = 1;
    msg.msg_control = control.as_mut_ptr() as *mut _;
    msg.msg_controllen = space as _;
    let n = loop {
        let n = unsafe { libc::recvmsg(sock, &mut msg, libc::MSG_CMSG_CLOEXEC) };
        if n >= 0 {
            break n as usize;
        }
        let err = io::Error::last_os_error();
        if err.kind() != io::ErrorKind::Interrupted {
            return Err(err);
        }
    };

    // Take ownership of every fd first, so an error below closes them.
    let mut fds = Vec::new();
    unsafe {
        let mut cmsg = libc::CMSG_FIRSTHDR(&msg);
        while !cmsg.is_null() {
            if (*cmsg).cmsg_level == libc::SOL_SOCKET && (*cmsg).cmsg_type == libc::SCM_RIGHTS {
                let len = (*cmsg).cmsg_len as usize - libc::CMSG_LEN(0) as usize;
                let count = len / mem::size_of::<RawFd>();
                let base = libc::CMSG_DATA(cmsg) as *const RawFd;
                for i in 0..count {
                    fds.push(OwnedFd::from_raw_fd(std::ptr::read_unaligned(base.add(i))));
                }
            }
            cmsg = libc::CMSG_NXTHDR(&msg, cmsg);
        }
    }

    if n == 0 && fds.is_empty() {
        return Ok(None);
    }
    if msg.msg_flags & libc::MSG_TRUNC != 0 {
        return Err(io::Error::new(io::ErrorKind::InvalidData, "message too large"));
    }
    if msg.msg_flags & libc::MSG_CTRUNC != 0 || fds.len() > max_fds {
        return Err(io::Error::new(io::ErrorKind::InvalidData, "too many file descriptors"));
    }
    let value = serde_json::from_slice(&data[..n])
        .map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e))?;
    Ok(Some((value, fds)))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::fd::AsRawFd;

    #[test]
    fn unknown_fields_are_refused() {
        let json = r#"{"version":1,"mode":"doas","command":{"argv":["true"]},"user":null,
            "group":null,"cwd":"/","env":[],"setenv":[],"stdio":"pipe","umask":18,
            "interactive":true,"properties":[["ExecStart","x"]]}"#;
        assert!(serde_json::from_str::<Request>(json).is_err());
    }

    #[test]
    fn a_request_round_trips() {
        let r = Request {
            version: VERSION,
            mode: Mode::Run0,
            command: Command::Shell,
            user: Some("postgres".into()),
            group: None,
            cwd: "/tmp".into(),
            env: vec![("TERM".into(), "xterm".into())],
            setenv: vec![],
            stdio: Stdio::Pty,
            umask: 0o022,
            interactive: false,
        };
        let s = serde_json::to_string(&r).unwrap();
        assert_eq!(serde_json::from_str::<Request>(&s).unwrap(), r);
    }

    #[test]
    fn packets_carry_fds() {
        let mut sv = [0; 2];
        assert_eq!(
            unsafe { libc::socketpair(libc::AF_UNIX, libc::SOCK_SEQPACKET, 0, sv.as_mut_ptr()) },
            0
        );
        let (a, b) = unsafe { (OwnedFd::from_raw_fd(sv[0]), OwnedFd::from_raw_fd(sv[1])) };
        send(a.as_raw_fd(), &Reply::Exited { status: 3 }, &[0, 1]).unwrap();
        let (reply, fds): (Reply, _) = recv(b.as_raw_fd(), 3).unwrap().unwrap();
        assert_eq!(reply, Reply::Exited { status: 3 });
        assert_eq!(fds.len(), 2);
        // Too many is an error, not a truncation.
        send(a.as_raw_fd(), &Reply::Authorized, &[0, 1, 2]).unwrap();
        assert!(recv::<Reply>(b.as_raw_fd(), 1).is_err());
        drop(a);
        assert!(recv::<Reply>(b.as_raw_fd(), 0).unwrap().is_none());
    }
}
