use windows_sys::Win32::System::WindowsProgramming::{
    QueryInterruptTime, QueryUnbiasedInterruptTime,
};

const TICK_NS: u64 = 100;

pub(in crate::platform::record::hangs) fn slept_ns() -> u64 {
    let (mut awake, mut total) = (0, 0);
    if unsafe { QueryUnbiasedInterruptTime(&mut awake) } == 0 {
        return 0;
    }
    unsafe { QueryInterruptTime(&mut total) };
    total.saturating_sub(awake).saturating_mul(TICK_NS)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::platform::record::hangs::awake::CLOCK_NOISE_NS;

    #[test]
    fn both_clocks_answer_and_a_machine_that_stays_awake_adds_no_sleep() {
        let mut awake = 0;
        assert_ne!(unsafe { QueryUnbiasedInterruptTime(&mut awake) }, 0);
        assert_ne!(awake, 0);
        let first = slept_ns();
        for _ in 0..100_000 {
            assert!(slept_ns().abs_diff(first) < CLOCK_NOISE_NS);
        }
    }
}
