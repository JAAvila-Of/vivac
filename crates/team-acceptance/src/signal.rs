//! A stop request from `SIGINT` or `SIGTERM`, as a flag the code reads.
//!
//! The handler only stores to an atomic, which is all a handler may do. On
//! Windows nothing is installed and a run is ended with its own time limit.

use std::sync::atomic::{AtomicBool, Ordering};

static STOP: AtomicBool = AtomicBool::new(false);

#[cfg(unix)]
mod hook {
    use std::sync::atomic::Ordering;

    const SIGINT: i32 = 2;
    const SIGTERM: i32 = 15;

    extern "C" {
        fn signal(number: i32, handler: extern "C" fn(i32)) -> usize;
    }

    extern "C" fn stop(_number: i32) {
        super::STOP.store(true, Ordering::Relaxed);
    }

    pub fn install() {
        // SAFETY: `signal` is called with two valid signal numbers and a
        // handler that only stores to an atomic.
        unsafe {
            signal(SIGINT, stop);
            signal(SIGTERM, stop);
        }
    }
}

#[cfg(not(unix))]
mod hook {
    pub fn install() {}
}

pub fn install() {
    hook::install();
}

pub fn stopped() -> bool {
    STOP.load(Ordering::Relaxed)
}
