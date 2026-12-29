//! The client's pty: allocated here, as run0 allocates its own, so the
//! command gets a terminal of its own (job control, no access to ours) and we
//! copy between the two.

use std::ffi::CStr;
use std::io;
use std::mem;
use std::os::fd::{AsRawFd, FromRawFd, OwnedFd, RawFd};

use crate::sys::check;

pub struct Pty {
    pub master: OwnedFd,
    pub slave: OwnedFd,
}

/// A new pty whose slave starts with `like`'s settings and size, when `like`
/// is a terminal.
pub fn open(like: Option<RawFd>) -> io::Result<Pty> {
    unsafe {
        let m = check(libc::posix_openpt(libc::O_RDWR | libc::O_NOCTTY | libc::O_CLOEXEC))?;
        let master = OwnedFd::from_raw_fd(m);
        check(libc::grantpt(m))?;
        check(libc::unlockpt(m))?;
        let mut name = [0 as libc::c_char; 128];
        let ret = libc::ptsname_r(m, name.as_mut_ptr(), name.len());
        if ret != 0 {
            return Err(io::Error::from_raw_os_error(ret));
        }
        let s = check(libc::open(
            CStr::from_ptr(name.as_ptr()).as_ptr(),
            libc::O_RDWR | libc::O_NOCTTY | libc::O_CLOEXEC,
        ))?;
        let slave = OwnedFd::from_raw_fd(s);
        if let Some(fd) = like {
            let mut t: libc::termios = mem::zeroed();
            if libc::tcgetattr(fd, &mut t) == 0 {
                libc::tcsetattr(s, libc::TCSANOW, &t);
            }
            copy_size(fd, m);
        }
        Ok(Pty { master, slave })
    }
}

/// Gives `to` the window size of `from`.
pub fn copy_size(from: RawFd, to: RawFd) {
    unsafe {
        let mut ws: libc::winsize = mem::zeroed();
        if libc::ioctl(from, libc::TIOCGWINSZ, &mut ws) == 0 {
            libc::ioctl(to, libc::TIOCSWINSZ, &ws);
        }
    }
}

/// Our terminal in raw mode for as long as this lives; restored when it is
/// dropped, on every way out of the client.
pub struct Raw {
    fd: RawFd,
    saved: libc::termios,
}

impl Raw {
    pub fn enter(fd: RawFd) -> io::Result<Raw> {
        unsafe {
            let mut saved: libc::termios = mem::zeroed();
            check(libc::tcgetattr(fd, &mut saved))?;
            let mut raw = saved;
            // Output processing off too: the slave already turned the
            // command's \n into \r\n, and doing it again here gives \r\r\n.
            libc::cfmakeraw(&mut raw);
            check(libc::tcsetattr(fd, libc::TCSANOW, &raw))?;
            Ok(Raw { fd, saved })
        }
    }

    /// Back into raw mode after something (a SIGCONT) may have reset it.
    pub fn reapply(&self) {
        unsafe {
            let mut raw = self.saved;
            libc::cfmakeraw(&mut raw);
            libc::tcsetattr(self.fd, libc::TCSANOW, &raw);
        }
    }
}

impl Drop for Raw {
    fn drop(&mut self) {
        unsafe {
            libc::tcsetattr(self.fd, libc::TCSADRAIN, &self.saved);
        }
    }
}

/// The slave's path, as systemd needs it for `TTYPath`.
pub fn slave_path(fd: &OwnedFd) -> io::Result<String> {
    let link = std::fs::read_link(format!("/proc/self/fd/{}", fd.as_raw_fd()))?;
    link.into_os_string()
        .into_string()
        .map_err(|_| io::Error::new(io::ErrorKind::InvalidData, "pty path is not UTF-8"))
}
