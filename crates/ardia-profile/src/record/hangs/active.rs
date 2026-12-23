mod awake;
mod runloop;
#[cfg(test)]
pub(crate) use awake::slept_for_tests;
pub(crate) use awake::{slept_ns, slept_since_ns, turn_now_ns};
pub(crate) use runloop::*;

include!("../hangs.rs");
