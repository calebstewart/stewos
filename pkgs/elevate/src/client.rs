//! `doas` and `run0`: build the request, hand it to stewos-elevated, and
//! then be the command's terminal until it exits.
//!
//! Nothing here is trusted by the helper. The client only decides what to
//! *ask* for; who is asking and what the prompt says are the helper's.

use std::collections::HashMap;
use std::ffi::OsString;
use std::io;
use std::os::fd::{AsRawFd, FromRawFd, OwnedFd, RawFd};
use std::os::unix::ffi::OsStringExt;
use std::os::unix::process::CommandExt;
use std::process::{Child, Stdio as ProcStdio};

use crate::cli::{self, Action, Invocation};
use crate::proto::{self, ClientMsg, Mode, Reply, Request, Stdio};
use crate::pty::{self, Raw};
use crate::{polkit, sys};

/// Inherited variables the client offers. The helper filters again with
/// the same functions; the client's filtering only keeps the request small.
///
/// Only names a terminal and a locale: nothing that names a file or a
/// socket (TERMINFO, NIX_PATH, SSH_AUTH_SOCK), because the prompt does not
/// show inherited variables and anything that points root at a path the
/// caller chose would be a hidden part of the command. Those are passed
/// explicitly (`env VAR=... cmd`, `run0 --setenv`), and then the prompt
/// shows them. The helper sets TERMINFO_DIRS itself.
pub const INHERITED: &[&str] = &["TERM", "COLORTERM", "LANG", "LANGUAGE"];

pub fn inherited(name: &str) -> bool {
    INHERITED.contains(&name) || (name.starts_with("LC_") && cli::valid_env_name(name))
}

/// Whether an inherited variable's value is passed on. A terminal or locale
/// name is short printable ASCII; `/` would let `TERM=../../tmp/x` or
/// `LANG=/tmp/x` name a file to load, and `%` is glibc's locale-path syntax.
pub fn inherited_value(value: &str) -> bool {
    value.len() <= 64 && value.bytes().all(|b| (0x21..=0x7e).contains(&b) && b != b'/' && b != b'%')
}

const PKTTYAGENT: &str = match option_env!("ELEVATE_PKTTYAGENT") {
    Some(p) => p,
    None => "pkttyagent",
};

pub fn main(mode: Mode, args: Vec<OsString>) -> i32 {
    let name = mode.name();
    let args: Vec<String> = match args.into_iter().map(OsString::into_string).collect() {
        Ok(a) => a,
        Err(_) => {
            eprintln!("{name}: arguments must be UTF-8: systemd cannot pass anything else");
            return 1;
        }
    };
    match cli::parse(mode, &args) {
        Err(e) => {
            eprintln!("{name}: {e}");
            1
        }
        Ok(Action::Help) => {
            println!("{}", cli::usage(mode));
            0
        }
        Ok(Action::Version) => {
            println!("{name} (stewos-elevate {})", env!("CARGO_PKG_VERSION"));
            0
        }
        Ok(Action::Revoke) => match revoke() {
            Ok(()) => 0,
            Err(e) => {
                eprintln!("{name}: {e}");
                1
            }
        },
        Ok(Action::Run(inv)) => match run(mode, inv) {
            Ok(status) => status,
            Err(e) => {
                eprintln!("{name}: {e}");
                1
            }
        },
    }
}

/// `doas -L`: drop this session's kept authorisations, and say what it
/// cannot drop. An authorisation given through a terminal prompt is scoped
/// to the process pkttyagent was started for, and polkit lets no one revoke
/// those; they lapse after five minutes, and only serve other doas runs
/// from the same parent process, cgroup and terminal.
fn revoke() -> Result<(), String> {
    const NOTE: &str = "authorisations given at a terminal prompt cannot be revoked; they lapse within five minutes";
    let conn = zbus::blocking::Connection::system().map_err(|e| e.to_string())?;
    let Some(session) = logind_session(&conn) else {
        return Err(format!("not in a login session: {NOTE}"));
    };
    polkit::revoke_session(&conn, &session).map_err(|e| e.to_string())?;
    eprintln!("doas: revoked this session's authorisations ({NOTE})");
    Ok(())
}

/// The logind session polkit will count us as in, by polkit's own rule
/// (polkitbackendsessionmonitor-systemd.c): the session our cgroup is in;
/// else, if our cgroup belongs to a user (user-1000.slice), that user's
/// display session. A terminal on the desktop is the second case: it runs
/// under user@.service, which is in no session, and polkit still routes its
/// requests to the graphical session's agent (strata's). Deciding on the
/// first step alone made the client start pkttyagent as the subject's own
/// agent there, which polkit prefers to the session's.
fn logind_session(conn: &zbus::blocking::Connection) -> Option<String> {
    const DEST: &str = "org.freedesktop.login1";
    const MANAGER: &str = "org.freedesktop.login1.Manager";
    let pid = std::process::id();
    let property = |path: &str, iface: &str, name: &str| -> Option<zbus::zvariant::OwnedValue> {
        conn.call_method(Some(DEST), path, Some("org.freedesktop.DBus.Properties"), "Get", &(iface, name))
            .ok()?
            .body()
            .deserialize()
            .ok()
    };
    let path = |method: &str| -> Option<zbus::zvariant::OwnedObjectPath> {
        conn.call_method(Some(DEST), "/org/freedesktop/login1", Some(MANAGER), method, &(pid,))
            .ok()?
            .body()
            .deserialize()
            .ok()
    };
    if let Some(session) = path("GetSessionByPID") {
        let id = property(session.as_str(), "org.freedesktop.login1.Session", "Id")?;
        return String::try_from(id).ok();
    }
    // GetUserByPID goes by the cgroup's owner, as sd_pid_get_owner_uid does.
    let user = path("GetUserByPID")?;
    let display = property(user.as_str(), "org.freedesktop.login1.User", "Display")?;
    let (id, _): (String, zbus::zvariant::OwnedObjectPath) = display.try_into().ok()?;
    (!id.is_empty()).then_some(id)
}

fn run(mode: Mode, inv: Invocation) -> Result<i32, String> {
    let name = mode.name();
    let stdin_tty = sys::isatty(0);
    let stdio = inv.stdio.unwrap_or(if stdin_tty && sys::isatty(1) && sys::isatty(2) {
        Stdio::Pty
    } else {
        Stdio::Pipe
    });

    let cwd = match inv.chdir {
        Some(d) => d,
        None => std::env::current_dir()
            .map_err(|e| format!("cannot read the current directory: {e}"))?
            .into_os_string()
            .into_string()
            .map_err(|_| "the current directory is not UTF-8".to_string())?,
    };
    if !cwd.starts_with('/') {
        return Err(format!("the working directory must be absolute: {cwd}"));
    }

    let env: Vec<(String, String)> = std::env::vars().filter(|(k, v)| inherited(k) && inherited_value(v)).collect();
    let here: HashMap<String, String> = std::env::vars().collect();
    let mut setenv = Vec::new();
    for (k, v) in inv.setenv {
        match v.or_else(|| here.get(&k).cloned()) {
            Some(v) => setenv.push((k, v)),
            None => return Err(format!("--setenv {k}: {k} is not set here")),
        }
    }

    let umask = unsafe {
        let m = libc::umask(0o022);
        libc::umask(m);
        m
    };

    let request = Request {
        version: proto::VERSION,
        mode,
        command: inv.command,
        user: inv.user,
        group: inv.group,
        cwd,
        env,
        setenv,
        stdio,
        umask: umask as u32,
        interactive: inv.interactive,
    };

    // Signals are read from a signalfd from here on, and stay blocked in
    // pkttyagent unless it unblocks them (see spawn_tty_agent).
    let sigfd = sys::signalfd(&[
        libc::SIGINT,
        libc::SIGTERM,
        libc::SIGHUP,
        libc::SIGQUIT,
        libc::SIGWINCH,
        libc::SIGCONT,
    ])
    .map_err(|e| format!("signalfd: {e}"))?;

    let sock = connect().map_err(|e| match e.raw_os_error() {
        Some(libc::ENOENT) | Some(libc::ECONNREFUSED) => {
            "stewos-elevate.socket is not running, so nothing can be elevated (systemd-run --pty still works)".to_string()
        }
        Some(libc::EACCES) => "only members of wheel may ask for this".to_string(),
        _ => format!("cannot reach stewos-elevated: {e}"),
    })?;

    // A text agent for when no graphical one serves this session (SSH, a
    // console). In a session (as polkit counts it; see logind_session) it is
    // a --fallback, so the session's own agent (strata's) keeps the request. Outside any session it must not be:
    // polkitd (128, get_authentication_agent_for_subject) gives up before
    // looking at fallbacks when the subject has no session, and there is no
    // session agent to defer to anyway.
    let mut agent = if inv.interactive && has_tty() {
        let in_session = zbus::blocking::Connection::system()
            .ok()
            .and_then(|c| logind_session(&c))
            .is_some();
        spawn_tty_agent(subject_pid(), in_session)
    } else {
        None
    };

    let pty = match stdio {
        Stdio::Pty => Some(
            pty::open(if stdin_tty { Some(0) } else { None }).map_err(|e| format!("cannot allocate a pty: {e}"))?,
        ),
        Stdio::Pipe => None,
    };
    let fds: Vec<RawFd> = match &pty {
        Some(p) => vec![p.slave.as_raw_fd()],
        None => vec![0, 1, 2],
    };
    proto::send(sock.as_raw_fd(), &request, &fds).map_err(|e| format!("cannot send the request: {e}"))?;
    // Our slave stays open until the command is done. Between the helper
    // closing its copy and systemd opening the path, nothing else holds it,
    // and a pty with no slave open makes the master read EIO; the command's
    // output would then be dropped.

    // Until polkit has answered, the user may still cancel with ^C.
    loop {
        let (sock_ready, sig_ready, _) = poll3(sock.as_raw_fd(), sigfd.as_raw_fd(), None, -1);
        if sig_ready {
            let sig = sys::read_signal(sigfd.as_raw_fd()).unwrap_or(0);
            if matches!(sig, libc::SIGINT | libc::SIGTERM | libc::SIGHUP | libc::SIGQUIT) {
                stop_agent(&mut agent);
                return Ok(128 + sig);
            }
            continue;
        }
        if sock_ready {
            match proto::recv::<Reply>(sock.as_raw_fd(), 0) {
                Ok(Some((Reply::Authorized, _))) => break,
                Ok(Some((reply, _))) => {
                    stop_agent(&mut agent);
                    return Ok(final_status(name, reply));
                }
                Ok(None) => {
                    stop_agent(&mut agent);
                    return Err("stewos-elevated went away (see journalctl -u 'stewos-elevate@*')".into());
                }
                Err(e) => {
                    stop_agent(&mut agent);
                    return Err(format!("bad reply from stewos-elevated: {e}"));
                }
            }
        }
    }
    stop_agent(&mut agent);

    match pty {
        Some(p) => forward_pty(name, &sock, &sigfd, p, stdin_tty),
        None => wait_pipe(name, &sock, &sigfd),
    }
}

fn connect() -> io::Result<OwnedFd> {
    unsafe {
        let fd = sys::check(libc::socket(libc::AF_UNIX, libc::SOCK_SEQPACKET | libc::SOCK_CLOEXEC, 0))?;
        let sock = OwnedFd::from_raw_fd(fd);
        let mut addr: libc::sockaddr_un = std::mem::zeroed();
        addr.sun_family = libc::AF_UNIX as libc::sa_family_t;
        for (i, b) in proto::SOCKET.bytes().enumerate() {
            addr.sun_path[i] = b as libc::c_char;
        }
        sys::check(libc::connect(
            fd,
            &addr as *const _ as *const libc::sockaddr,
            std::mem::size_of::<libc::sockaddr_un>() as libc::socklen_t,
        ))?;
        Ok(sock)
    }
}

/// The process polkit will be asked about: the client itself, which is
/// what the helper reads from SO_PEERPIDFD. This is only for pkttyagent.
fn subject_pid() -> i32 {
    std::process::id() as i32
}

fn has_tty() -> bool {
    std::fs::OpenOptions::new().read(true).write(true).open("/dev/tty").is_ok()
}

/// Starts pkttyagent for `pid` and waits until it has registered.
fn spawn_tty_agent(pid: i32, fallback: bool) -> Option<Child> {
    let mut pipe = [0; 2];
    if unsafe { libc::pipe2(pipe.as_mut_ptr(), libc::O_CLOEXEC) } != 0 {
        return None;
    }
    let (read, write) = unsafe { (OwnedFd::from_raw_fd(pipe[0]), OwnedFd::from_raw_fd(pipe[1])) };
    let write_fd = write.as_raw_fd();
    let mut cmd = std::process::Command::new(PKTTYAGENT);
    cmd.arg("--notify-fd").arg(write_fd.to_string());
    if fallback {
        cmd.arg("--fallback");
    }
    cmd.arg("--process")
        .arg(pid.to_string())
        .stdin(ProcStdio::null())
        .stdout(ProcStdio::null());
    unsafe {
        cmd.pre_exec(move || {
            // Keep the notify fd across exec, and give the agent the default
            // signal mask, which our signalfd changed.
            let flags = libc::fcntl(write_fd, libc::F_GETFD);
            libc::fcntl(write_fd, libc::F_SETFD, flags & !libc::FD_CLOEXEC);
            let mut set: libc::sigset_t = std::mem::zeroed();
            libc::sigemptyset(&mut set);
            libc::sigprocmask(libc::SIG_SETMASK, &set, std::ptr::null_mut());
            Ok(())
        });
    }
    let child = match cmd.spawn() {
        Ok(c) => c,
        Err(e) => {
            eprintln!("warning: cannot start {PKTTYAGENT}: {e}");
            return None;
        }
    };
    drop(write);
    // EOF once it has registered (it closes the fd) or exited.
    let mut buf = [0u8; 16];
    while unsafe { libc::read(read.as_raw_fd(), buf.as_mut_ptr() as *mut _, buf.len()) } > 0 {}
    Some(child)
}

fn stop_agent(agent: &mut Option<Child>) {
    if let Some(mut child) = agent.take() {
        unsafe { libc::kill(child.id() as i32, libc::SIGTERM) };
        let _ = child.wait();
    }
}

/// Status for a reply that ends the request.
fn final_status(name: &str, reply: Reply) -> i32 {
    match reply {
        Reply::Exited { status } => status,
        Reply::Killed { signal } => 128 + signal,
        Reply::Denied { message } => {
            eprintln!("{name}: {message}");
            1
        }
        Reply::Error { message, status } => {
            eprintln!("{name}: {message}");
            status
        }
        Reply::Authorized => {
            eprintln!("{name}: protocol error: authorised twice");
            1
        }
    }
}

/// Polls the socket, the signalfd and optionally one more fd. Returns
/// which are ready (readable or hung up).
fn poll3(a: RawFd, b: RawFd, c: Option<RawFd>, timeout: i32) -> (bool, bool, bool) {
    let mut fds = vec![
        libc::pollfd { fd: a, events: libc::POLLIN, revents: 0 },
        libc::pollfd { fd: b, events: libc::POLLIN, revents: 0 },
    ];
    if let Some(c) = c {
        fds.push(libc::pollfd { fd: c, events: libc::POLLIN, revents: 0 });
    }
    let n = unsafe { libc::poll(fds.as_mut_ptr(), fds.len() as _, timeout) };
    if n <= 0 {
        return (false, false, false);
    }
    let ready = |p: &libc::pollfd| p.revents != 0;
    (ready(&fds[0]), ready(&fds[1]), fds.get(2).map(ready).unwrap_or(false))
}

fn forward_signal(sock: &OwnedFd, signal: i32) {
    let _ = proto::send(sock.as_raw_fd(), &ClientMsg::Signal { signal }, &[]);
}

/// Pipe mode: the command has our fds; wait for it, forwarding signals.
fn wait_pipe(name: &str, sock: &OwnedFd, sigfd: &OwnedFd) -> Result<i32, String> {
    loop {
        let (sock_ready, sig_ready, _) = poll3(sock.as_raw_fd(), sigfd.as_raw_fd(), None, -1);
        if sig_ready {
            if let Ok(sig) = sys::read_signal(sigfd.as_raw_fd()) {
                if sig != libc::SIGWINCH {
                    forward_signal(sock, sig);
                }
            }
        }
        if sock_ready {
            return match proto::recv::<Reply>(sock.as_raw_fd(), 0) {
                Ok(Some((reply, _))) => Ok(final_status(name, reply)),
                Ok(None) => Err("stewos-elevated went away before the command finished".into()),
                Err(e) => Err(format!("bad reply from stewos-elevated: {e}")),
            };
        }
    }
}

/// Pty mode: copy our terminal to the pty and back until the command exits.
fn forward_pty(name: &str, sock: &OwnedFd, sigfd: &OwnedFd, pty: pty::Pty, stdin_tty: bool) -> Result<i32, String> {
    let m = pty.master.as_raw_fd();
    let raw = if stdin_tty { Raw::enter(0).ok() } else { None };
    let mut stdin_open = true;
    let mut master_open = true;
    let mut buf = vec![0u8; 64 * 1024];

    let status = loop {
        let mut fds = vec![
            libc::pollfd { fd: sock.as_raw_fd(), events: libc::POLLIN, revents: 0 },
            libc::pollfd { fd: sigfd.as_raw_fd(), events: libc::POLLIN, revents: 0 },
            libc::pollfd { fd: if master_open { m } else { -1 }, events: libc::POLLIN, revents: 0 },
            libc::pollfd { fd: if stdin_open && master_open { 0 } else { -1 }, events: libc::POLLIN, revents: 0 },
        ];
        if unsafe { libc::poll(fds.as_mut_ptr(), fds.len() as _, -1) } < 0 {
            continue;
        }

        if fds[1].revents != 0 {
            if let Ok(sig) = sys::read_signal(sigfd.as_raw_fd()) {
                match sig {
                    libc::SIGWINCH => pty::copy_size(if stdin_tty { 0 } else { 1 }, m),
                    libc::SIGCONT => {
                        if let Some(r) = &raw {
                            r.reapply();
                        }
                        forward_signal(sock, sig);
                    }
                    _ => forward_signal(sock, sig),
                }
            }
        }

        if fds[2].revents != 0 {
            let n = unsafe { libc::read(m, buf.as_mut_ptr() as *mut _, buf.len()) };
            if n > 0 {
                let _ = sys::write_all(1, &buf[..n as usize]);
            } else if n == 0 || io::Error::last_os_error().raw_os_error() == Some(libc::EIO) {
                // Cannot happen while we hold the slave; if it does, stop
                // polling a master that will only ever say this.
                master_open = false;
            }
        }

        if fds[3].revents != 0 {
            let n = unsafe { libc::read(0, buf.as_mut_ptr() as *mut _, buf.len()) };
            if n > 0 {
                let _ = sys::write_all(m, &buf[..n as usize]);
            } else if n == 0 {
                stdin_open = false;
                // End of piped input: the pty's EOF character, as a
                // terminal would send it.
                if !stdin_tty {
                    let _ = sys::write_all(m, &[4]);
                }
            }
        }

        if fds[0].revents != 0 {
            match proto::recv::<Reply>(sock.as_raw_fd(), 0) {
                Ok(Some((reply, _))) => break final_status(name, reply),
                Ok(None) => {
                    drop(raw);
                    return Err("stewos-elevated went away before the command finished".into());
                }
                Err(e) => {
                    drop(raw);
                    return Err(format!("bad reply from stewos-elevated: {e}"));
                }
            }
        }
    };

    // The command is gone, but what it wrote last may not have reached the
    // master yet: the tty layer passes it on from a work queue, and the exit
    // reply can win that race. Read until the pty has been quiet for 50 ms,
    // for at most two seconds (something it left behind may hold the slave
    // and keep writing).
    if master_open && sys::set_nonblocking(m, true).is_ok() {
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(2);
        while std::time::Instant::now() < deadline {
            let mut p = libc::pollfd { fd: m, events: libc::POLLIN, revents: 0 };
            if unsafe { libc::poll(&mut p, 1, 50) } <= 0 {
                break;
            }
            let n = unsafe { libc::read(m, buf.as_mut_ptr() as *mut _, buf.len()) };
            if n <= 0 {
                break;
            }
            let _ = sys::write_all(1, &buf[..n as usize]);
        }
    }
    drop(raw);
    Ok(status)
}

/// argv[0] as a string, for picking the mode.
pub fn program_name(arg0: &OsString) -> String {
    let bytes = arg0.clone().into_vec();
    let base = bytes.rsplit(|&b| b == b'/').next().unwrap_or(&[]);
    String::from_utf8_lossy(base).into_owned()
}
