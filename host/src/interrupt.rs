//! Ctrl-C while a command has something on the target to put back (a part file's `[reads]` setup, G7100).
//! [`arm`] catches the first Ctrl-C as a flag that [`crate::live::run`] and the host loops look at: the probe's
//! script is told to stop, and the command ends the normal way, putting things back. A second Ctrl-C does what
//! Ctrl-C always does (the process ends), in case putting things back is what hangs. Not armed, Ctrl-C is
//! untouched. On wasm there is no Ctrl-C: arming does nothing.
//!
//! A session's client stops a long request the same way (dulse-design docs/152 §152.2 item 3): a session request
//! runs armed, and [`cancel`] (`dory serve`'s `{"cancel": ID}` line) or the page's Stop button is a Ctrl-C for
//! that request alone. On the page [`hit`] asks the page (its `cancelled` import), since the page can't write
//! into the wasm while a request is suspended in it.

use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};

static HIT: AtomicBool = AtomicBool::new(false);
static ARMED: AtomicUsize = AtomicUsize::new(0);

thread_local! {
    /// This thread's own cancel, set from another thread (a `dory serve --ws` connection's reader): one connection's
    /// Stop doesn't stop another connection's request
    static FLAG: std::cell::RefCell<Option<std::sync::Arc<AtomicBool>>> = const { std::cell::RefCell::new(None) };
}

/// The flag that cancels this thread's requests (None: only Ctrl-C and [`cancel`] do)
pub fn set_cancel_flag(f: Option<std::sync::Arc<AtomicBool>>) {
    FLAG.with(|k| *k.borrow_mut() = f);
}

#[cfg(test)]
thread_local!(static TEST_HIT: std::cell::Cell<bool> = const { std::cell::Cell::new(false) });

#[cfg(target_family = "wasm")]
#[link(wasm_import_module = "dory_page")]
extern "C" {
    /// The page's Stop was pressed since this request started: 1, else 0
    fn cancelled() -> i32;
}

/// Ctrl-C (or a client's cancel) came while armed
pub fn hit() -> bool {
    #[cfg(test)]
    if TEST_HIT.with(|h| h.get()) {
        return true;
    }
    #[cfg(target_family = "wasm")]
    if ARMED.load(Ordering::SeqCst) > 0 && unsafe { cancelled() } != 0 {
        HIT.store(true, Ordering::SeqCst);
    }
    HIT.load(Ordering::SeqCst) || FLAG.with(|k| k.borrow().as_ref().is_some_and(|f| f.load(Ordering::SeqCst)))
}

/// A client's cancel: the request running now (armed) stops as it would on Ctrl-C. Nothing running: nothing to do.
pub fn cancel() {
    if ARMED.load(Ordering::SeqCst) > 0 {
        HIT.store(true, Ordering::SeqCst);
    }
}

/// A Ctrl-C would be caught now (so a loop should wake up now and then to look)
pub fn armed() -> bool {
    #[cfg(test)]
    if TEST_HIT.with(|h| h.get()) {
        return true;
    }
    ARMED.load(Ordering::SeqCst) > 0
}

/// In a test: this thread sees a Ctrl-C (other test threads don't)
#[cfg(test)]
pub fn test_hit(on: bool) {
    TEST_HIT.with(|h| h.set(on));
}

/// Held while the command has something to put back; dropping it lets Ctrl-C be Ctrl-C again
pub struct Guard(());

impl Drop for Guard {
    fn drop(&mut self) {
        if ARMED.fetch_sub(1, Ordering::SeqCst) == 1 {
            os::remove();
            HIT.store(false, Ordering::SeqCst);
        }
    }
}

pub fn arm() -> Guard {
    if ARMED.fetch_add(1, Ordering::SeqCst) == 0 {
        HIT.store(false, Ordering::SeqCst);
        os::install();
    }
    Guard(())
}

#[cfg(windows)]
mod os {
    use std::sync::atomic::Ordering;
    type Handler = unsafe extern "system" fn(u32) -> i32;

    #[link(name = "kernel32")]
    extern "system" {
        fn SetConsoleCtrlHandler(handler: Option<Handler>, add: i32) -> i32;
    }

    unsafe extern "system" fn on_ctrl(kind: u32) -> i32 {
        // 0 CTRL_C_EVENT, 1 CTRL_BREAK_EVENT; closing the console or logging off: as always
        if kind > 1 {
            return 0;
        }
        // the first one is ours; the second one ends the process as usual
        i32::from(!super::HIT.swap(true, Ordering::SeqCst))
    }

    pub fn install() {
        unsafe { SetConsoleCtrlHandler(Some(on_ctrl), 1) };
    }

    pub fn remove() {
        unsafe { SetConsoleCtrlHandler(Some(on_ctrl), 0) };
    }
}

#[cfg(unix)]
mod os {
    use std::sync::atomic::Ordering;
    const SIGINT: i32 = 2;
    const SIG_DFL: usize = 0;

    extern "C" {
        fn signal(sig: i32, handler: usize) -> usize;
    }

    extern "C" fn on_int(_: i32) {
        super::HIT.store(true, Ordering::SeqCst);
        // the next one ends the process as usual
        unsafe { signal(SIGINT, SIG_DFL) };
    }

    pub fn install() {
        unsafe { signal(SIGINT, on_int as extern "C" fn(i32) as usize) };
    }

    pub fn remove() {
        unsafe { signal(SIGINT, SIG_DFL) };
    }
}

#[cfg(not(any(windows, unix)))]
mod os {
    pub fn install() {}
    pub fn remove() {}
}
