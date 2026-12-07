//! Time for the whole lib: `Instant`, `sleep` and the Unix time. Natively these are std's. On
//! wasm32-unknown-unknown std's panic at run time (no clock, no sleep), so there the page gives them:
//! `now_ms` is `performance.now()`, and `sleep_ms` a timer the wasm waits on (a suspending import with
//! JSPI, so the page's other promises still run). clippy.toml bans the std ones everywhere else, so a
//! new `std::time::Instant::now()` fails the clippy step rather than the page.

#[cfg(not(target_family = "wasm"))]
mod imp {
    pub use std::time::Instant;

    #[allow(clippy::disallowed_methods)]
    pub fn sleep(d: std::time::Duration) {
        std::thread::sleep(d)
    }

    #[allow(clippy::disallowed_methods)]
    pub fn unix_secs() -> u64 {
        std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0)
    }

    /// The nanoseconds within the current Unix second, for nonces that only need to differ run to run
    #[allow(clippy::disallowed_methods)]
    pub fn unix_subsec_nanos() -> u32 {
        std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.subsec_nanos()).unwrap_or(0)
    }
}

#[cfg(target_family = "wasm")]
mod imp {
    use std::time::Duration;

    #[link(wasm_import_module = "dory_clock")]
    extern "C" {
        /// `performance.now()`: milliseconds, fractional
        fn now_ms() -> f64;
        /// Milliseconds since 1970 (`Date.now()`)
        fn unix_ms() -> f64;
        /// Waits that long; the page's side resolves a timer
        fn sleep_ms(ms: f64);
    }

    /// A point in time, from `performance.now()`
    #[derive(Debug, Clone, Copy, PartialEq, PartialOrd)]
    pub struct Instant(f64);

    impl Instant {
        pub fn now() -> Instant {
            Instant(unsafe { now_ms() })
        }

        pub fn duration_since(&self, earlier: Instant) -> Duration {
            Duration::from_secs_f64(((self.0 - earlier.0) / 1000.0).max(0.0))
        }

        pub fn saturating_duration_since(&self, earlier: Instant) -> Duration {
            self.duration_since(earlier)
        }

        pub fn elapsed(&self) -> Duration {
            Instant::now().duration_since(*self)
        }

        pub fn checked_add(&self, d: Duration) -> Option<Instant> {
            Some(*self + d)
        }
    }

    impl std::ops::Add<Duration> for Instant {
        type Output = Instant;
        fn add(self, d: Duration) -> Instant {
            Instant(self.0 + d.as_secs_f64() * 1000.0)
        }
    }

    impl std::ops::AddAssign<Duration> for Instant {
        fn add_assign(&mut self, d: Duration) {
            *self = *self + d;
        }
    }

    impl std::ops::Sub<Instant> for Instant {
        type Output = Duration;
        fn sub(self, o: Instant) -> Duration {
            self.duration_since(o)
        }
    }

    pub fn sleep(d: Duration) {
        unsafe { sleep_ms(d.as_secs_f64() * 1000.0) }
    }

    pub fn unix_secs() -> u64 {
        (unsafe { unix_ms() } / 1000.0) as u64
    }

    /// `Date.now()` only has milliseconds, so this is in steps of 1 ms
    pub fn unix_subsec_nanos() -> u32 {
        ((unsafe { unix_ms() } % 1000.0) * 1e6) as u32
    }
}

pub use imp::{sleep, unix_secs, unix_subsec_nanos, Instant};
