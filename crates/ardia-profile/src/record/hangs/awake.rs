#[cfg_attr(windows, path = "awake/platform/windows.rs")]
#[cfg_attr(not(windows), path = "awake/platform/steady.rs")]
mod platform;
#[cfg(test)]
mod tests;

use std::sync::atomic::{AtomicU64, Ordering::Relaxed};

use crate::record::now_ns;

pub(super) const CLOCK_NOISE_NS: u64 = 50_000_000;
static SLEPT_BEFORE_TURN_NS: AtomicU64 = AtomicU64::new(u64::MAX);
#[cfg(test)]
static TEST_SLEPT_NS: AtomicU64 = AtomicU64::new(0);

pub(crate) fn slept_ns() -> u64 {
    #[cfg(not(test))]
    {
        platform::slept_ns()
    }
    #[cfg(test)]
    {
        TEST_SLEPT_NS.load(Relaxed)
    }
}

pub(super) fn turn_began() {
    SLEPT_BEFORE_TURN_NS.store(slept_ns(), Relaxed);
}

pub(crate) fn slept_since_ns(before_ns: u64) -> u64 {
    let slept = slept_ns().saturating_sub(before_ns);
    if slept < CLOCK_NOISE_NS { 0 } else { slept }
}

pub(super) fn slept_this_turn_ns() -> u64 {
    slept_since_ns(SLEPT_BEFORE_TURN_NS.load(Relaxed))
}

pub(crate) fn turn_now_ns() -> u64 {
    now_ns().saturating_sub(slept_this_turn_ns())
}

#[cfg(test)]
pub(crate) fn slept_for_tests(ns: u64) {
    TEST_SLEPT_NS.fetch_add(ns, Relaxed);
}

#[cfg(test)]
pub(super) fn reset_for_tests() {
    TEST_SLEPT_NS.store(0, Relaxed);
    SLEPT_BEFORE_TURN_NS.store(u64::MAX, Relaxed);
}
