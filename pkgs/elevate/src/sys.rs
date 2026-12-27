//! Thin wrappers over the syscalls and /proc files both halves need.

use std::ffi::{CStr, CString};
use std::fs;
use std::io;
use std::mem;
use std::os::fd::{AsRawFd, FromRawFd, OwnedFd, RawFd};

/// `SO_PEERPIDFD` (Linux 6.5). Not in every libc crate release yet; the value
/// is the same on every architecture NixOS builds for.
const SO_PEERPIDFD: libc::c_int = 77;

pub fn check(ret: libc::c_int) -> io::Result<libc::c_int> {
    if ret < 0 {
        Err(io::Error::last_os_error())
    } else {
        Ok(ret)
    }
}

pub struct Cred {
    pub pid: i32,
    pub uid: u32,
}

/// Who is on the other end of a unix socket, as the kernel recorded it at
/// connect time.
pub fn peer_cred(sock: RawFd) -> io::Result<Cred> {
    let mut cred: libc::ucred = unsafe { mem::zeroed() };
    let mut len = mem::size_of::<libc::ucred>() as libc::socklen_t;
    check(unsafe {
        libc::getsockopt(
            sock,
            libc::SOL_SOCKET,
            libc::SO_PEERCRED,
            &mut cred as *mut _ as *mut _,
            &mut len,
        )
    })?;
    Ok(Cred {
        pid: cred.pid,
        uid: cred.uid,
    })
}

/// A pidfd for the socket's peer. Unlike a pid, it cannot come to mean a
/// different process.
pub fn peer_pidfd(sock: RawFd) -> io::Result<OwnedFd> {
    let mut fd: libc::c_int = -1;
    let mut len = mem::size_of::<libc::c_int>() as libc::socklen_t;
    check(unsafe {
        libc::getsockopt(
            sock,
            libc::SOL_SOCKET,
            SO_PEERPIDFD,
            &mut fd as *mut _ as *mut _,
            &mut len,
        )
    })?;
    Ok(unsafe { OwnedFd::from_raw_fd(fd) })
}

/// Whether the process a pidfd refers to is still running. While it is, its
/// pid cannot have been reused, so what was read from /proc/<pid> before
/// this returned true was read about that process.
pub fn pidfd_alive(fd: &OwnedFd) -> bool {
    unsafe {
        libc::syscall(
            libc::SYS_pidfd_send_signal,
            fd.as_raw_fd(),
            0,
            std::ptr::null::<libc::siginfo_t>(),
            0,
        ) == 0
    }
}

pub struct ProcStat {
    pub ppid: i32,
    pub tty_nr: u32,
}

pub fn proc_stat(pid: i32) -> io::Result<ProcStat> {
    let stat = fs::read_to_string(format!("/proc/{pid}/stat"))?;
    // The command name is in parentheses and may itself contain them; the
    // fields after it start after the last ')'.
    let rest = stat
        .rsplit_once(')')
        .map(|(_, r)| r)
        .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidData, "bad stat"))?;
    let fields: Vec<&str> = rest.split_whitespace().collect();
    let field = |n: usize| -> io::Result<&str> {
        // fields[0] is field 3 (state).
        fields
            .get(n - 3)
            .copied()
            .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidData, "short stat"))
    };
    let parse = |s: &str| s.parse::<i64>().map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e));
    Ok(ProcStat {
        ppid: parse(field(4)?)? as i32,
        tty_nr: parse(field(7)?)? as u32,
    })
}

pub fn proc_comm(pid: i32) -> String {
    fs::read_to_string(format!("/proc/{pid}/comm"))
        .map(|s| s.trim_end_matches('\n').to_string())
        .unwrap_or_else(|_| "?".into())
}

/// The last component of a process's cgroup v2 path (`app-zsh-1234.scope`,
/// `session-2.scope`), for the prompt. The caller cannot choose it the way
/// it chooses its comm, short of systemd starting it in a unit so named.
pub fn proc_cgroup_leaf(pid: i32) -> Option<String> {
    let cgroup = fs::read_to_string(format!("/proc/{pid}/cgroup")).ok()?;
    let path = cgroup.lines().find_map(|l| l.strip_prefix("0::"))?;
    path.rsplit('/').next().filter(|s| !s.is_empty()).map(str::to_string)
}

/// A receive timeout on a socket; zero turns it off.
pub fn set_recv_timeout(fd: RawFd, secs: i64) -> io::Result<()> {
    let tv = libc::timeval { tv_sec: secs, tv_usec: 0 };
    check(unsafe {
        libc::setsockopt(
            fd,
            libc::SOL_SOCKET,
            libc::SO_RCVTIMEO,
            &tv as *const _ as *const _,
            mem::size_of::<libc::timeval>() as libc::socklen_t,
        )
    })?;
    Ok(())
}

/// A controlling terminal's name from stat's `tty_nr`, for the prompt.
pub fn tty_name(tty_nr: u32) -> Option<String> {
    if tty_nr == 0 {
        return None;
    }
    let major = (tty_nr >> 8) & 0xfff;
    let minor = (tty_nr & 0xff) | ((tty_nr >> 12) & 0xfff00);
    Some(match major {
        136..=143 => format!("pts/{}", (major - 136) * 256 + minor),
        4 if minor < 64 => format!("tty{minor}"),
        4 => format!("ttyS{}", minor - 64),
        _ => format!("tty {major}:{minor}"),
    })
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Passwd {
    pub name: String,
    pub uid: u32,
    pub gid: u32,
    pub home: String,
    pub shell: String,
}

fn passwd_from(pw: &libc::passwd) -> Passwd {
    let s = |p: *const libc::c_char| {
        if p.is_null() {
            String::new()
        } else {
            unsafe { CStr::from_ptr(p) }.to_string_lossy().into_owned()
        }
    };
    Passwd {
        name: s(pw.pw_name),
        uid: pw.pw_uid,
        gid: pw.pw_gid,
        home: s(pw.pw_dir),
        shell: s(pw.pw_shell),
    }
}

pub fn user_by_name(name: &str) -> io::Result<Option<Passwd>> {
    let cname = CString::new(name).map_err(|e| io::Error::new(io::ErrorKind::InvalidInput, e))?;
    lookup_pw(|pw, buf, len, out| unsafe { libc::getpwnam_r(cname.as_ptr(), pw, buf, len, out) })
}

pub fn user_by_uid(uid: u32) -> io::Result<Option<Passwd>> {
    lookup_pw(|pw, buf, len, out| unsafe { libc::getpwuid_r(uid, pw, buf, len, out) })
}

fn lookup_pw(
    f: impl Fn(*mut libc::passwd, *mut libc::c_char, usize, *mut *mut libc::passwd) -> libc::c_int,
) -> io::Result<Option<Passwd>> {
    let mut size = 4096;
    loop {
        let mut pw: libc::passwd = unsafe { mem::zeroed() };
        let mut buf = vec![0 as libc::c_char; size];
        let mut out: *mut libc::passwd = std::ptr::null_mut();
        let ret = f(&mut pw, buf.as_mut_ptr(), buf.len(), &mut out);
        if ret == libc::ERANGE && size < 1 << 20 {
            size *= 2;
            continue;
        }
        if ret != 0 {
            return Err(io::Error::from_raw_os_error(ret));
        }
        return Ok(if out.is_null() { None } else { Some(passwd_from(&pw)) });
    }
}

pub fn group_exists(name: &str) -> io::Result<bool> {
    let cname = CString::new(name).map_err(|e| io::Error::new(io::ErrorKind::InvalidInput, e))?;
    let mut size = 4096;
    loop {
        let mut gr: libc::group = unsafe { mem::zeroed() };
        let mut buf = vec![0 as libc::c_char; size];
        let mut out: *mut libc::group = std::ptr::null_mut();
        let ret = unsafe { libc::getgrnam_r(cname.as_ptr(), &mut gr, buf.as_mut_ptr(), buf.len(), &mut out) };
        if ret == libc::ERANGE && size < 1 << 20 {
            size *= 2;
            continue;
        }
        if ret != 0 {
            return Err(io::Error::from_raw_os_error(ret));
        }
        return Ok(!out.is_null());
    }
}

/// The groups `user` is in (primary included), as initgroups would set them.
pub fn groups_of(user: &Passwd) -> Vec<u32> {
    let Ok(name) = CString::new(user.name.as_str()) else {
        return vec![user.gid];
    };
    let mut n: libc::c_int = 64;
    loop {
        let mut groups = vec![0 as libc::gid_t; n as usize];
        let ret = unsafe { libc::getgrouplist(name.as_ptr(), user.gid, groups.as_mut_ptr(), &mut n) };
        if ret >= 0 {
            groups.truncate(n as usize);
            return groups;
        }
        if n > 65536 {
            return vec![user.gid];
        }
    }
}

/// Whether `user` can reach `dir`: search permission on every directory
/// from / down, by mode bits. ACLs are not consulted, so this can say no to
/// a directory an ACL opens; the cost is only starting in the user's home.
pub fn searchable_by(dir: &str, user: &Passwd) -> bool {
    use std::os::unix::fs::MetadataExt;
    if user.uid == 0 {
        return true;
    }
    let groups = groups_of(user);
    let mut path = std::path::PathBuf::from("/");
    let components: Vec<_> = std::path::Path::new(dir).components().skip(1).collect();
    for i in 0..=components.len() {
        let Ok(m) = fs::metadata(&path) else { return false };
        if !m.is_dir() {
            return false;
        }
        let mode = m.mode();
        let bit = if m.uid() == user.uid {
            mode & 0o100
        } else if groups.contains(&m.gid()) {
            mode & 0o010
        } else {
            mode & 0o001
        };
        if bit == 0 {
            return false;
        }
        if let Some(c) = components.get(i) {
            path.push(c);
        }
    }
    true
}

pub fn isatty(fd: RawFd) -> bool {
    unsafe { libc::isatty(fd) == 1 }
}

/// `n` random bytes, hex-encoded.
pub fn random_hex(n: usize) -> io::Result<String> {
    let mut buf = vec![0u8; n];
    let got = unsafe { libc::getrandom(buf.as_mut_ptr() as *mut _, n, 0) };
    if got as usize != n {
        return Err(io::Error::last_os_error());
    }
    Ok(buf.iter().map(|b| format!("{b:02x}")).collect())
}

/// A device's major number, for checking that an fd is a pty slave.
pub fn fd_rdev_major(fd: RawFd) -> io::Result<Option<u32>> {
    let mut st: libc::stat = unsafe { mem::zeroed() };
    check(unsafe { libc::fstat(fd, &mut st) })?;
    if st.st_mode & libc::S_IFMT != libc::S_IFCHR {
        return Ok(None);
    }
    Ok(Some(libc::major(st.st_rdev)))
}

/// Blocks these signals and returns a signalfd that reads them.
pub fn signalfd(signals: &[i32]) -> io::Result<OwnedFd> {
    unsafe {
        let mut set: libc::sigset_t = mem::zeroed();
        libc::sigemptyset(&mut set);
        for &s in signals {
            libc::sigaddset(&mut set, s);
        }
        check(libc::sigprocmask(libc::SIG_BLOCK, &set, std::ptr::null_mut()))?;
        let fd = check(libc::signalfd(-1, &set, libc::SFD_CLOEXEC))?;
        Ok(OwnedFd::from_raw_fd(fd))
    }
}

/// Reads one signal number from a signalfd.
pub fn read_signal(fd: RawFd) -> io::Result<i32> {
    let mut info: libc::signalfd_siginfo = unsafe { mem::zeroed() };
    let n = unsafe {
        libc::read(
            fd,
            &mut info as *mut _ as *mut _,
            mem::size_of::<libc::signalfd_siginfo>(),
        )
    };
    if n as usize != mem::size_of::<libc::signalfd_siginfo>() {
        return Err(io::Error::last_os_error());
    }
    Ok(info.ssi_signo as i32)
}

pub fn set_nonblocking(fd: RawFd, on: bool) -> io::Result<()> {
    let flags = check(unsafe { libc::fcntl(fd, libc::F_GETFL) })?;
    let flags = if on { flags | libc::O_NONBLOCK } else { flags & !libc::O_NONBLOCK };
    check(unsafe { libc::fcntl(fd, libc::F_SETFL, flags) })?;
    Ok(())
}

pub fn write_all(fd: RawFd, mut data: &[u8]) -> io::Result<()> {
    while !data.is_empty() {
        let n = unsafe { libc::write(fd, data.as_ptr() as *const _, data.len()) };
        if n < 0 {
            let err = io::Error::last_os_error();
            match err.kind() {
                io::ErrorKind::Interrupted => continue,
                io::ErrorKind::WouldBlock => {
                    let mut p = libc::pollfd { fd, events: libc::POLLOUT, revents: 0 };
                    unsafe { libc::poll(&mut p, 1, -1) };
                    continue;
                }
                _ => return Err(err),
            }
        }
        data = &data[n as usize..];
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tty_names() {
        assert_eq!(tty_name(0), None);
        assert_eq!(tty_name((136 << 8) | 3), Some("pts/3".into()));
        assert_eq!(tty_name((137 << 8) | 1), Some("pts/257".into()));
        assert_eq!(tty_name((4 << 8) | 2), Some("tty2".into()));
    }

    #[test]
    fn our_own_stat() {
        let me = std::process::id() as i32;
        let st = proc_stat(me).unwrap();
        assert_eq!(st.ppid, unsafe { libc::getppid() });
        // a build sandbox may have no cgroup v2 entry; only check the shape.
        if let Some(leaf) = proc_cgroup_leaf(me) {
            assert!(!leaf.contains('/'));
        }
    }
}
