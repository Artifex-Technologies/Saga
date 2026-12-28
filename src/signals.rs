//! Told to end by a signal: at a log-out or a shutdown (SIGTERM), in the terminal Notes was started from (Ctrl+C, or the terminal
//! closed). A program that does not listen ends at once, with what was changed last not on the disk yet.

use std::sync::atomic::{AtomicI32, Ordering};

/// Where the handler writes which signal came. (Of what a handler may do, that is about all.)
static TO: AtomicI32 = AtomicI32::new(-1);

extern "C" fn came(signal: libc::c_int) {
    // SAFETY: write(2) may be called in a handler; the byte lives on the stack, and errno is put back for whom it interrupted.
    unsafe {
        let errno = *libc::__errno_location();
        let byte = signal as u8;
        libc::write(TO.load(Ordering::SeqCst), (&raw const byte).cast(), 1);
        *libc::__errno_location() = errno;
    }
}

/// From now on `told` runs, on a thread that sleeps until then, when Notes is told to end. When it returns, Notes ends by that
/// signal.
pub fn listen(told: impl FnOnce() + Send + 'static) {
    let mut ends = [0; 2];
    // SAFETY: room for two; closed in a program that is started from here.
    if unsafe { libc::pipe2(ends.as_mut_ptr(), libc::O_CLOEXEC) } != 0 {
        return;
    }
    TO.store(ends[1], Ordering::SeqCst);
    let thread = std::thread::Builder::new().name("notes-signals".into()).spawn(move || {
        let mut byte = 0u8;
        // SAFETY: one byte into ours; a signal that comes meanwhile interrupts it.
        while unsafe { libc::read(ends[0], (&raw mut byte).cast(), 1) } != 1 {}
        told();
        // SAFETY: the signal does what it does to every other program.
        unsafe {
            libc::signal(byte.into(), libc::SIG_DFL);
            libc::raise(byte.into());
        }
    });
    if thread.is_err() {
        return;
    }
    for signal in [libc::SIGTERM, libc::SIGINT, libc::SIGHUP] {
        // SAFETY: an action all of whose parts are set; the handler does only what one may. (A program that is started from here has
        // the signals as they were: a handler does not outlive exec.)
        unsafe {
            let mut old: libc::sigaction = std::mem::zeroed();
            libc::sigaction(signal, std::ptr::null(), &mut old);
            // (started so that it outlives its terminal: nohup)
            if old.sa_sigaction == libc::SIG_IGN {
                continue;
            }
            let mut new: libc::sigaction = std::mem::zeroed();
            new.sa_sigaction = came as extern "C" fn(libc::c_int) as usize;
            new.sa_flags = libc::SA_RESTART;
            libc::sigemptyset(&mut new.sa_mask);
            libc::sigaction(signal, &new, std::ptr::null_mut());
        }
    }
}
