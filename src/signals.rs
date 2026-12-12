//! Like fping, SIGINT ends the run early but still prints the results and
//! summaries, and SIGQUIT prints interim statistics without stopping.

use std::io;
use std::os::fd::RawFd;
use std::sync::atomic::{AtomicBool, AtomicI32, Ordering};

/// Requests from signal handlers, checked by the engine between steps.
#[derive(Debug, Default)]
pub struct Signals {
    stop: AtomicBool,
    snapshot: AtomicBool,
}

impl Signals {
    pub const fn new() -> Self {
        Signals {
            stop: AtomicBool::new(false),
            snapshot: AtomicBool::new(false),
        }
    }

    pub fn request_stop(&self) {
        self.stop.store(true, Ordering::SeqCst);
    }

    pub fn request_snapshot(&self) {
        self.snapshot.store(true, Ordering::SeqCst);
    }

    pub fn stop_requested(&self) -> bool {
        self.stop.load(Ordering::SeqCst)
    }

    /// True once per SIGQUIT received.
    pub fn take_snapshot(&self) -> bool {
        self.snapshot.swap(false, Ordering::SeqCst)
    }
}

pub static RECEIVED: Signals = Signals::new();

/// Read end of a pipe the handler writes to, so a signal that lands between
/// the engine's checks and its poll(2) still wakes the poll.
static WAKE_READ: AtomicI32 = AtomicI32::new(-1);
static WAKE_WRITE: AtomicI32 = AtomicI32::new(-1);

extern "C" fn handler(sig: libc::c_int) {
    match sig {
        libc::SIGINT => RECEIVED.request_stop(),
        libc::SIGQUIT => RECEIVED.request_snapshot(),
        _ => return,
    }
    let fd = WAKE_WRITE.load(Ordering::SeqCst);
    if fd >= 0 {
        // SAFETY: write(2) and errno access are async-signal-safe; errno is
        // restored so the interrupted code sees its own value.
        unsafe {
            let errno = *libc::__errno_location();
            libc::write(fd, b"!".as_ptr() as *const libc::c_void, 1);
            *libc::__errno_location() = errno;
        }
    }
}

fn set_action(sig: libc::c_int, action: libc::sighandler_t) -> io::Result<()> {
    // SAFETY: a zeroed sigaction with an empty mask is valid; the handler
    // only touches atomics and calls write(2). No SA_RESTART, so a blocking
    // poll(2) returns at once.
    unsafe {
        let mut sa: libc::sigaction = std::mem::zeroed();
        sa.sa_sigaction = action;
        libc::sigemptyset(&mut sa.sa_mask);
        if libc::sigaction(sig, &sa, std::ptr::null_mut()) != 0 {
            return Err(io::Error::last_os_error());
        }
    }
    Ok(())
}

/// Catches SIGINT and SIGQUIT for the duration of the run.
pub fn install() -> io::Result<()> {
    if WAKE_READ.load(Ordering::SeqCst) < 0 {
        let mut fds = [0; 2];
        // SAFETY: fds has room for the two descriptors pipe2(2) returns.
        if unsafe { libc::pipe2(fds.as_mut_ptr(), libc::O_NONBLOCK | libc::O_CLOEXEC) } != 0 {
            return Err(io::Error::last_os_error());
        }
        WAKE_READ.store(fds[0], Ordering::SeqCst);
        WAKE_WRITE.store(fds[1], Ordering::SeqCst);
    }
    let h = handler as extern "C" fn(libc::c_int) as libc::sighandler_t;
    set_action(libc::SIGINT, h)?;
    set_action(libc::SIGQUIT, h)
}

/// Puts back the default actions, so a Ctrl-C while the results are being
/// written ends the process as usual.
pub fn restore() {
    let _ = set_action(libc::SIGINT, libc::SIG_DFL);
    let _ = set_action(libc::SIGQUIT, libc::SIG_DFL);
}

/// The descriptor to add to a poll(2) set, if the handlers are installed.
pub fn wake_fd() -> Option<RawFd> {
    let fd = WAKE_READ.load(Ordering::SeqCst);
    (fd >= 0).then_some(fd)
}

/// Empties the wake pipe once the poll has returned.
pub fn drain(fd: RawFd) {
    let mut buf = [0u8; 64];
    // SAFETY: buf is valid for writes of buf.len() bytes; the pipe is non-blocking.
    while unsafe { libc::read(fd, buf.as_mut_ptr() as *mut libc::c_void, buf.len()) } > 0 {}
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn snapshot_is_taken_once() {
        let s = Signals::new();
        assert!(!s.take_snapshot());
        s.request_snapshot();
        assert!(s.take_snapshot());
        assert!(!s.take_snapshot());
        assert!(!s.stop_requested());
        s.request_stop();
        assert!(s.stop_requested());
        assert!(s.stop_requested());
    }

    /// A caught signal sets its flag and wakes a poll that is already
    /// waiting or about to wait. The only test that touches the handlers.
    #[test]
    fn caught_signals_set_flags_and_wake_poll() {
        use std::time::{Duration, Instant};
        assert_eq!(wake_fd(), None);
        install().unwrap();
        let fd = wake_fd().unwrap();
        // SAFETY: raise(3) only delivers the signal to this thread.
        unsafe { libc::raise(libc::SIGQUIT) };
        assert!(RECEIVED.take_snapshot());
        assert!(!RECEIVED.stop_requested());
        // The byte the handler wrote ends the poll at once and is drained.
        let start = Instant::now();
        crate::engine::poll(&mut [], Duration::from_secs(10)).unwrap();
        assert!(start.elapsed() < Duration::from_secs(5));
        let start = Instant::now();
        crate::engine::poll(&mut [], Duration::from_millis(30)).unwrap();
        assert!(start.elapsed() >= Duration::from_millis(25));
        unsafe { libc::raise(libc::SIGINT) };
        assert!(RECEIVED.stop_requested());
        restore();
        // Default actions again, so SIGINT isn't raised a second time here.
        let mut old: libc::sigaction = unsafe { std::mem::zeroed() };
        unsafe { libc::sigaction(libc::SIGINT, std::ptr::null(), &mut old) };
        assert_eq!(old.sa_sigaction, libc::SIG_DFL);
        assert_eq!(wake_fd(), Some(fd));
    }
}
