//! stewos-elevated: one request per process, started by
//! `stewos-elevate.socket` with the connection on fd 3.
//!
//! The helper is what makes the prompt honest. Who asks comes from the
//! kernel (SO_PEERCRED, SO_PEERPIDFD), never from the request. What the
//! prompt says and what the unit runs are built from the same parsed request
//! in [`Plan`], and the client has no other way to shape the unit.

use std::collections::HashMap;
use std::os::fd::{AsRawFd, OwnedFd, RawFd};
use std::os::unix::fs::PermissionsExt;
use std::path::Path;
use std::sync::mpsc;
use std::time::Duration;

use zbus::blocking::Connection;

use crate::client::{inherited, inherited_value};
use crate::proto::{self, ClientMsg, Command, Reply, Request, Stdio, FORWARDED_SIGNALS};
use crate::quote::{display, quote, quote_argv};
use crate::systemd::{self, Event, Exit, Launch};
use crate::{polkit, pty, sys};

/// The unit's PATH when the module does not say; `@user@` is the target.
const DEFAULT_PATH: &str = "/run/wrappers/bin:/etc/profiles/per-user/@user@/bin:/run/current-system/sw/bin";

/// Where the target's terminfo comes from: the system's and the target's
/// own profile, never a directory the caller names (TERMINFO is not
/// inherited, see [`crate::client::INHERITED`]).
const TERMINFO_DIRS: &str = "/run/current-system/sw/share/terminfo:/etc/profiles/per-user/@user@/share/terminfo";

/// A failure to report to the client, with the status it should exit with.
#[derive(Debug)]
struct Fail(String, i32);

impl Fail {
    fn new(msg: impl Into<String>) -> Self {
        Fail(msg.into(), 1)
    }
}

impl From<zbus::Error> for Fail {
    fn from(e: zbus::Error) -> Self {
        Fail::new(format!("D-Bus: {e}"))
    }
}

pub fn main() -> i32 {
    // socket activation: exactly one fd, ours.
    let ours = std::env::var("LISTEN_PID").ok().and_then(|p| p.parse::<u32>().ok()) == Some(std::process::id());
    if !ours || std::env::var("LISTEN_FDS").as_deref() != Ok("1") {
        eprintln!("stewos-elevated: run by stewos-elevate.socket, not by hand");
        return 1;
    }
    let sock: RawFd = 3;
    match serve(sock) {
        Ok(()) => 0,
        Err(Fail(message, status)) => {
            eprintln!("stewos-elevated: {message}");
            let _ = proto::send(sock, &Reply::Error { message, status }, &[]);
            1
        }
    }
}

/// Who asked, as the kernel and /proc say.
struct Requester {
    pid: i32,
    uid: u32,
    name: String,
    /// The client, and the polkit subject. Held for as long as the request
    /// lasts, so `pid` cannot be reused while it is in the journal line.
    ///
    /// The subject is the client and not its parent (the shell): a kept
    /// authorisation then serves only doas runs polkit considers the same
    /// client -- same user, same parent, same cgroup, same terminal -- for
    /// polkit's five minutes, instead of anything the shell starts.
    pidfd: OwnedFd,
    /// "zsh (pid 47990, pts/3, session-2.scope)", for the prompt. The name
    /// is the parent's comm, which the parent chose itself: informational,
    /// never something to decide on.
    from: String,
}

fn requester(sock: RawFd) -> Result<Requester, Fail> {
    let cred = sys::peer_cred(sock).map_err(|e| Fail::new(format!("SO_PEERCRED: {e}")))?;
    // SO_PEERPIDFD (Linux 6.5) only. A pidfd_open(pid) fallback would be a
    // pid read and then opened, which is the race the pidfd exists to close.
    let pidfd = sys::peer_pidfd(sock).map_err(|e| Fail::new(format!("SO_PEERPIDFD: {e}")))?;
    let name = sys::user_by_uid(cred.uid)
        .ok()
        .flatten()
        .map(|p| p.name)
        .unwrap_or_else(|| cred.uid.to_string());

    let stat = sys::proc_stat(cred.pid).map_err(|e| Fail::new(format!("/proc/{}/stat: {e}", cred.pid)))?;
    let tty = sys::tty_name(stat.tty_nr).unwrap_or_else(|| "no tty".into());
    let from_pid = if stat.ppid > 1 { stat.ppid } else { cred.pid };
    let mut where_ = vec![format!("pid {from_pid}"), tty];
    if let Some(leaf) = sys::proc_cgroup_leaf(cred.pid) {
        where_.push(display(&leaf));
    }
    let from = format!("{} ({})", quote(&sys::proc_comm(from_pid)), where_.join(", "));

    // Everything above was read about the process the pidfd holds.
    if !sys::pidfd_alive(&pidfd) {
        return Err(Fail::new("the client exited"));
    }
    Ok(Requester {
        pid: cred.pid,
        uid: cred.uid,
        name,
        pidfd,
        from,
    })
}

/// A user or group name that can go into the prompt's message as it is:
/// no `$(`, which polkit would expand, and nothing to escape.
fn plain_name(name: &str) -> bool {
    let body = name.strip_suffix('$').unwrap_or(name);
    !body.is_empty() && body.bytes().all(|b| b.is_ascii_alphanumeric() || b"._-".contains(&b))
}

/// The request, resolved: exactly what will run and exactly what is shown.
#[derive(Debug, PartialEq)]
struct Plan {
    exec_path: String,
    pub argv: Vec<String>,
    user: sys::Passwd,
    group: Option<String>,
    cwd: String,
    env: Vec<String>,
    message: String,
    details: HashMap<String, String>,
    command_line: String,
}

/// Resolves a request against a target user. Pure apart from looking at the
/// filesystem for argv[0], so it is tested on its own.
fn plan(req: &Request, target: sys::Passwd, requester: &str, requester_uid: u32, from: &str, path_template: &str) -> Result<Plan, Fail> {
    let name = req.mode.name();
    if !req.cwd.starts_with('/') {
        return Err(Fail::new("the working directory must be absolute"));
    }
    let path = path_template.replace("@user@", &target.name);

    if !plain_name(&target.name) || req.group.as_deref().is_some_and(|g| !plain_name(g)) {
        return Err(Fail::new("user and group names must be plain ([A-Za-z0-9._-])"));
    }

    // systemd changes directory as the target user, where doas would have
    // handed over a directory the process already had. One the target cannot
    // enter (alice's 0700 home, for `doas -u bob`) would fail the unit, and
    // quietly running somewhere else would run a different command: so it
    // is refused before anything is asked.
    if !sys::searchable_by(&req.cwd, &target) {
        return Err(Fail::new(format!(
            "{} cannot enter {}: cd somewhere {} can reach{}",
            target.name,
            display(&req.cwd),
            target.name,
            match req.mode {
                proto::Mode::Run0 => ", or pass -D",
                proto::Mode::Doas => "",
            }
        )));
    }
    let cwd = req.cwd.clone();

    let (exec_path, argv) = match &req.command {
        Command::Shell => {
            let shell = if target.shell.is_empty() { "/bin/sh".to_string() } else { target.shell.clone() };
            (shell.clone(), vec![shell])
        }
        Command::Argv(argv) => {
            let first = argv.first().ok_or_else(|| Fail::new("empty command"))?;
            // A relative path means what it meant where it was typed.
            let resolved = resolve(first, &req.cwd, &path)
                .ok_or_else(|| Fail(format!("{name}: {first}: command not found"), 127))?;
            (resolved, argv.clone())
        }
    };
    if argv.iter().chain([&cwd, &exec_path]).any(|a| a.contains('\0')) {
        return Err(Fail::new("NUL in the command"));
    }

    // What runs: argv[0] stays as typed, the file is the resolved one. What
    // is shown: the resolved path in argv[0]'s place, so the prompt names
    // the file that will be executed.
    let mut shown = vec![exec_path.clone()];
    shown.extend(argv.iter().skip(1).cloned());
    let command_line = quote_argv(&shown);

    let mut env = vec![
        format!("HOME={}", target.home),
        format!("USER={}", target.name),
        format!("LOGNAME={}", target.name),
        format!("SHELL={}", if target.shell.is_empty() { "/bin/sh" } else { &target.shell }),
        format!("PATH={path}"),
        format!("TERMINFO_DIRS={}", TERMINFO_DIRS.replace("@user@", &target.name)),
        format!("DOAS_USER={requester}"),
        format!("SUDO_USER={requester}"),
        format!("SUDO_UID={requester_uid}"),
        format!("SUDO_GID={}", sys::user_by_name(requester).ok().flatten().map(|p| p.gid).unwrap_or(requester_uid)),
    ];
    for (k, v) in &req.env {
        if inherited(k) && inherited_value(v) {
            env.push(format!("{k}={v}"));
        }
    }
    for (k, v) in &req.setenv {
        if !crate::cli::valid_env_name(k) || v.contains('\0') {
            return Err(Fail::new(format!("bad --setenv {k}")));
        }
        env.push(format!("{k}={v}"));
    }

    // The message is what every agent shows, pkttyagent included (which
    // shows nothing else), so the command is in it: as `$(command_line)`,
    // which polkitd replaces with the detail's value in one pass -- an
    // inserted value is not scanned again, so an argument that says
    // `$(from)` stays those characters. Only plain names (see plain_name)
    // are written into the template itself.
    let what = match req.command {
        Command::Shell => "Open a shell",
        Command::Argv(_) => "Run",
    };
    let mut message = format!("{what} as {}", target.name);
    if let Some(g) = &req.group {
        message.push_str(&format!(" with group {g}"));
    }
    message.push_str(": $(command_line) in $(directory)");
    if !req.setenv.is_empty() {
        message.push_str(", with $(environment)");
    }

    let mut details = HashMap::from([
        ("command_line".to_string(), command_line.clone()),
        ("arguments".to_string(), argv.len().to_string()),
        ("directory".to_string(), display(&cwd)),
        ("from".to_string(), from.to_string()),
        ("polkit.message".to_string(), message.clone()),
    ]);
    if !req.setenv.is_empty() {
        let set: Vec<String> = req.setenv.iter().map(|(k, v)| format!("{k}={}", quote(v))).collect();
        details.insert("environment".into(), set.join(" "));
    }

    Ok(Plan {
        exec_path,
        argv,
        user: target,
        group: req.group.clone(),
        cwd,
        env,
        message,
        details,
        command_line,
    })
}

/// argv[0] as an absolute path: relative to `cwd` when it has a slash, else
/// the first executable file on `path` (the unit's PATH, not the client's).
fn resolve(arg0: &str, cwd: &str, path: &str) -> Option<String> {
    let executable = |p: &Path| {
        p.metadata()
            .map(|m| m.is_file() && m.permissions().mode() & 0o111 != 0)
            .unwrap_or(false)
    };
    if arg0.contains('/') {
        let p = if arg0.starts_with('/') { arg0.to_string() } else { format!("{}/{arg0}", cwd.trim_end_matches('/')) };
        return executable(Path::new(&p)).then_some(p);
    }
    path.split(':')
        .filter(|d| d.starts_with('/'))
        .map(|d| format!("{}/{arg0}", d.trim_end_matches('/')))
        .find(|p| executable(Path::new(p)))
}

/// How long a client has to send its request after connecting. Without a
/// limit, a member of wheel could hold any number of root helpers open.
const REQUEST_TIMEOUT: i64 = 10;

/// Stops the unit when dropped, unless it finished: whatever goes wrong
/// after the start (a D-Bus error reading its state, a panic, the helper
/// being stopped) the command does not outlive the request.
struct UnitGuard<'a> {
    conn: &'a Connection,
    name: &'a str,
    armed: bool,
}

impl Drop for UnitGuard<'_> {
    fn drop(&mut self) {
        if self.armed {
            systemd::stop(self.conn, self.name);
        }
    }
}

fn serve(sock: RawFd) -> Result<(), Fail> {
    let who = requester(sock)?;

    sys::set_recv_timeout(sock, REQUEST_TIMEOUT).map_err(|e| Fail::new(format!("SO_RCVTIMEO: {e}")))?;
    let (req, fds): (Request, Vec<OwnedFd>) = match proto::recv(sock, 3) {
        Ok(Some(x)) => x,
        Ok(None) => return Ok(()),
        Err(e) if matches!(e.raw_os_error(), Some(libc::EAGAIN)) => return Err(Fail::new("no request in time")),
        Err(e) => return Err(Fail::new(format!("bad request: {e}"))),
    };
    // From here the client may stay quiet for as long as its command runs.
    sys::set_recv_timeout(sock, 0).map_err(|e| Fail::new(format!("SO_RCVTIMEO: {e}")))?;
    if req.version != proto::VERSION {
        return Err(Fail::new(format!(
            "client speaks protocol {}, helper {}: the system was switched underneath it, run it again",
            req.version,
            proto::VERSION
        )));
    }
    if fds.len() != req.stdio.fds() {
        return Err(Fail::new("wrong number of file descriptors"));
    }
    let tty_path = match req.stdio {
        Stdio::Pty => {
            // It has to be a pty slave: systemd will open it by path, as root.
            match sys::fd_rdev_major(fds[0].as_raw_fd()) {
                Ok(Some(major)) if (136..=143).contains(&major) => {}
                _ => return Err(Fail::new("the pty is not a pty")),
            }
            Some(pty::slave_path(&fds[0]).map_err(|e| Fail::new(e.to_string()))?)
        }
        Stdio::Pipe => None,
    };

    let target_name = req.user.clone().unwrap_or_else(|| "root".into());
    let target = sys::user_by_name(&target_name)
        .map_err(|e| Fail::new(format!("looking up {target_name}: {e}")))?
        .ok_or_else(|| Fail::new(format!("no such user: {target_name}")))?;
    if let Some(g) = &req.group {
        if !sys::group_exists(g).unwrap_or(false) {
            return Err(Fail::new(format!("no such group: {g}")));
        }
    }

    let path_template = std::env::var("ELEVATE_PATH").unwrap_or_else(|_| DEFAULT_PATH.into());
    let plan = plan(&req, target, &who.name, who.uid, &who.from, &path_template)?;

    let conn = Connection::system()?;
    authorize(&conn, sock, &who, &plan, req.interactive)?;
    proto::send(sock, &Reply::Authorized, &[]).map_err(|e| Fail::new(e.to_string()))?;

    let unit = format!(
        "{}-{}-{}.service",
        req.mode.name(),
        who.uid,
        sys::random_hex(6).map_err(|e| Fail::new(e.to_string()))?
    );
    eprintln!(
        "{} (uid {}, pid {}) runs as {}: {}",
        who.name, who.uid, who.pid, plan.user.name, plan.command_line
    );

    // Bounded, so a client sending signals as fast as it can cannot grow the
    // helper's memory; signals beyond the bound are dropped (try_send).
    let (tx, rx) = mpsc::sync_channel(64);
    systemd::subscribe(&conn)?;
    systemd::watch(&conn, &unit, tx.clone())?;
    watch_client(sock, tx);

    let launch = Launch {
        name: unit.clone(),
        description: format!("[{}] {}", req.mode.name(), plan.command_line),
        exec_path: plan.exec_path.clone(),
        argv: plan.argv.clone(),
        user: plan.user.name.clone(),
        group: plan.group.clone(),
        cwd: plan.cwd.clone(),
        env: plan.env.clone(),
        umask: req.umask & 0o777,
        stdio: match &tty_path {
            Some(path) => systemd::Stdio::Pty { path: path.clone() },
            None => systemd::Stdio::Pipe { fds: [&fds[0], &fds[1], &fds[2]] },
        },
    };
    let mut guard = UnitGuard { conn: &conn, name: &unit, armed: true };
    let job = systemd::start(&conn, &launch)?;
    drop(launch);
    // Our copies of the client's fds are kept until the start job is done:
    // for a pty, systemd opens the slave by path only when it runs the
    // command, and until then the client's copy and ours are all that keep
    // it from hanging up.
    let mut fds = Some(fds);

    let mut job_done = false;
    loop {
        match rx.recv_timeout(Duration::from_secs(5)) {
            Ok(Event::JobRemoved { job: j, result }) if j == job => {
                job_done = true;
                if result != "done" {
                    eprintln!("{unit}: start job {result}");
                }
            }
            Ok(Event::JobRemoved { .. }) | Ok(Event::UnitChanged) => {}
            Err(mpsc::RecvTimeoutError::Timeout) => {
                // JobRemoved can be lost (a full match queue): the unit
                // having no job any more says the same.
                if !job_done && !systemd::has_job(&conn, &unit)? {
                    job_done = true;
                }
            }
            Ok(Event::Signal(sig)) => {
                if FORWARDED_SIGNALS.contains(&sig) {
                    let _ = systemd::kill(&conn, &unit, sig);
                }
            }
            Ok(Event::ClientGone) | Err(mpsc::RecvTimeoutError::Disconnected) => {
                // As run0 does when it is killed: the command goes with it
                // (the guard stops the unit).
                return Ok(());
            }
        }
        if job_done {
            drop(fds.take());
            if systemd::finished(&conn, &unit)? {
                break;
            }
        }
    }
    drop(fds);
    guard.armed = false;

    let reply = match systemd::exit(&conn, &unit)? {
        Exit::Exited(status) => Reply::Exited { status },
        Exit::Killed(signal) => Reply::Killed { signal },
        Exit::NotRun(result) => Reply::Error {
            message: format!("the command did not start ({result}); see journalctl -u {unit}"),
            status: 1,
        },
    };
    let _ = proto::send(sock, &reply, &[]);
    Ok(())
}

/// Asks polkit, and cancels the question if the client goes away meanwhile.
fn authorize(conn: &Connection, sock: RawFd, who: &Requester, plan: &Plan, interactive: bool) -> Result<(), Fail> {
    // root asks nobody, as with doas.
    if who.uid == 0 {
        return Ok(());
    }
    let cancel_id = format!("stewos-elevate-{}", sys::random_hex(8).map_err(|e| Fail::new(e.to_string()))?);

    // The question blocks until the user answers; a thread watches for the
    // client hanging up meanwhile (^C, a closed terminal).
    let done = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
    let watcher = {
        let conn = conn.clone();
        let cancel_id = cancel_id.clone();
        let done = done.clone();
        std::thread::spawn(move || {
            while !done.load(std::sync::atomic::Ordering::SeqCst) {
                // Only the hang-up: asking for POLLIN would wake this loop
                // without pause for a client that sends early. POLLHUP and
                // POLLERR are reported whether asked for or not.
                let mut p = libc::pollfd { fd: sock, events: libc::POLLRDHUP, revents: 0 };
                let n = unsafe { libc::poll(&mut p, 1, 200) };
                if n > 0 && p.revents & (libc::POLLHUP | libc::POLLRDHUP | libc::POLLERR) != 0 {
                    polkit::cancel(&conn, &cancel_id);
                    return;
                }
            }
        })
    };

    let subject = polkit::Subject { pidfd: &who.pidfd, uid: who.uid };
    let outcome = polkit::check(conn, &subject, &plan.details, interactive, &cancel_id);
    done.store(true, std::sync::atomic::Ordering::SeqCst);
    let _ = watcher.join();

    match outcome {
        Ok(polkit::Outcome::Yes) => Ok(()),
        Ok(polkit::Outcome::Challenge) if interactive => Err(Fail::new(
            "Authentication required, and nothing could ask: no polkit agent serves this session and there is no terminal",
        )),
        Ok(polkit::Outcome::Challenge) => Err(Fail::new("Authentication required")),
        Ok(polkit::Outcome::Dismissed) => Err(Fail::new("Authentication was cancelled")),
        Ok(polkit::Outcome::No) => Err(Fail::new("Not authorized")),
        Err(zbus::Error::MethodError(name, msg, _)) if name.as_str().ends_with("Cancelled") => {
            Err(Fail::new(msg.unwrap_or_else(|| "cancelled".into())))
        }
        Err(e) => Err(Fail::new(format!("polkit: {e}"))),
    }
}

/// Reads the client's messages after the request, from a thread of its own.
fn watch_client(sock: RawFd, tx: mpsc::SyncSender<Event>) {
    std::thread::spawn(move || loop {
        match proto::recv::<ClientMsg>(sock, 0) {
            Ok(Some((ClientMsg::Signal { signal }, _))) => {
                if let Err(mpsc::TrySendError::Disconnected(_)) = tx.try_send(Event::Signal(signal)) {
                    return;
                }
            }
            Ok(None) | Err(_) => {
                let _ = tx.send(Event::ClientGone);
                return;
            }
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::proto::Mode;

    fn root() -> sys::Passwd {
        sys::Passwd {
            name: "root".into(),
            uid: 0,
            gid: 0,
            home: "/root".into(),
            shell: "/bin/sh".into(),
        }
    }

    fn req(command: Command) -> Request {
        Request {
            version: proto::VERSION,
            mode: Mode::Doas,
            command,
            user: None,
            group: None,
            cwd: "/tmp".into(),
            env: vec![
                ("TERM".into(), "xterm".into()),
                ("LD_PRELOAD".into(), "/tmp/evil.so".into()),
                ("LANG".into(), "/tmp/evil".into()),
                ("TERMINFO".into(), "/tmp/terminfo".into()),
            ],
            setenv: vec![],
            stdio: Stdio::Pipe,
            umask: 0o022,
            interactive: true,
        }
    }

    fn sh_dir() -> String {
        // Wherever sh lives on the build machine.
        let sh = std::fs::canonicalize("/bin/sh").unwrap();
        sh.parent().unwrap().to_str().unwrap().to_string()
    }

    #[test]
    fn argv0_is_resolved_on_the_units_path() {
        let p = plan(&req(Command::Argv(vec!["sh".into(), "-c".into(), "echo hi".into()])), root(), "caleb", 1000, "zsh · pid 1 · pts/0", &sh_dir()).unwrap();
        assert!(p.exec_path.ends_with("/sh"), "{}", p.exec_path);
        assert_eq!(p.argv, vec!["sh", "-c", "echo hi"]);
        assert_eq!(p.command_line, format!("{} -c 'echo hi'", p.exec_path));
        assert_eq!(p.details["command_line"], p.command_line);
        assert_eq!(p.message, "Run as root: $(command_line) in $(directory)");
        assert_eq!(p.details["arguments"], "3");
    }

    #[test]
    fn unknown_commands_are_127() {
        let Err(Fail(msg, status)) = plan(&req(Command::Argv(vec!["no-such-command-xyz".into()])), root(), "caleb", 1000, "", "/nonexistent") else {
            panic!()
        };
        assert_eq!(status, 127);
        assert!(msg.contains("command not found"));
    }

    #[test]
    fn only_allowlisted_variables_are_inherited() {
        let p = plan(&req(Command::Shell), root(), "caleb", 1000, "", "/x").unwrap();
        assert!(p.env.contains(&"TERM=xterm".to_string()));
        assert!(p.env.contains(&"TERMINFO_DIRS=/run/current-system/sw/share/terminfo:/etc/profiles/per-user/root/share/terminfo".to_string()));
        assert!(!p.env.iter().any(|e| e.starts_with("LD_PRELOAD")));
        assert!(!p.env.iter().any(|e| e.starts_with("LANG=") || e.starts_with("TERMINFO=")));
        assert!(p.env.contains(&"DOAS_USER=caleb".to_string()));
        assert_eq!(p.message, "Open a shell as root: $(command_line) in $(directory)");
        assert!(!p.details.contains_key("environment"));
    }

    #[test]
    fn explicit_variables_are_shown() {
        let mut r = req(Command::Shell);
        r.setenv = vec![("FOO".into(), "a b".into())];
        let p = plan(&r, root(), "caleb", 1000, "", "/x").unwrap();
        assert_eq!(p.details["environment"], "FOO='a b'");
        assert!(p.env.contains(&"FOO=a b".to_string()));
        assert!(p.message.ends_with(", with $(environment)"));
    }

    #[test]
    fn an_unreachable_directory_is_refused() {
        use std::os::unix::fs::PermissionsExt;
        let dir = std::env::temp_dir().join(format!("elevate-test-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o700)).unwrap();
        let other = sys::Passwd { name: "nobody-here".into(), uid: 4242, gid: 4242, home: "/var/empty".into(), shell: "/bin/sh".into() };
        let mut r = req(Command::Shell);
        r.cwd = dir.to_str().unwrap().into();
        let Err(Fail(msg, _)) = plan(&r, other, "caleb", 1000, "", "/x") else { panic!() };
        assert!(msg.contains("nobody-here cannot enter"), "{msg}");
        // root can go anywhere.
        let p = plan(&r, root(), "caleb", 1000, "", "/x").unwrap();
        assert_eq!(p.cwd, r.cwd);
        std::fs::remove_dir(&dir).unwrap();
    }

    #[test]
    fn names_in_the_message_are_plain() {
        assert!(plain_name("wheel"));
        assert!(plain_name("svc-x.y_z"));
        assert!(plain_name("HOST$"));
        assert!(!plain_name("$(command_line)"));
        assert!(!plain_name(""));
        let mut r = req(Command::Shell);
        r.group = Some("a$(from)".into());
        assert!(plan(&r, root(), "caleb", 1000, "", "/x").is_err());
    }

    #[test]
    fn relative_paths_are_made_absolute() {
        let dir = sh_dir();
        let mut r = req(Command::Argv(vec!["./sh".into()]));
        r.cwd = dir.clone();
        let p = plan(&r, root(), "caleb", 1000, "", "/x").unwrap();
        assert_eq!(p.exec_path, format!("{dir}/./sh"));
    }
}
