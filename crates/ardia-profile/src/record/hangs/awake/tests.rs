use std::sync::{MutexGuard, PoisonError};
use std::time::Duration;

use super::*;
use crate::record::{
    self, FrozenClock, Hang, STALL_FLOOR_US, freeze_clock, main_busy_began, main_busy_ended,
    mark_main_thread, recent_hangs, reset_for_tests, span,
};
use crate::tests::GLOBALS;
use crate::{Span, freeze};

const SECOND_NS: u64 = 1_000_000_000;
const HOUR_NS: u64 = 3_600 * SECOND_NS;
const LIVE_NS: u64 = 10 * SECOND_NS;

struct Machine {
    clock: FrozenClock,
    clock_counts_sleep: bool,
    _alone: MutexGuard<'static, ()>,
}

impl Machine {
    fn new(clock_counts_sleep: bool) -> Self {
        let alone = GLOBALS.lock().unwrap_or_else(PoisonError::into_inner);
        let machine = Self {
            clock: freeze_clock(SECOND_NS),
            clock_counts_sleep,
            _alone: alone,
        };
        machine.restart();
        machine
    }

    fn restart(&self) {
        reset_for_tests();
        mark_main_thread();
        self.work(SECOND_NS);
    }

    fn work(&self, ns: u64) {
        self.clock.advance(Duration::from_nanos(ns));
    }

    fn sleep(&self, ns: u64) {
        if self.clock_counts_sleep {
            slept_for_tests(ns);
            self.work(ns);
        }
    }

    fn look(&self) {
        freeze::look_for_tests(turn_now_ns());
    }

    fn turn(&self, inside: impl FnOnce(&Self)) -> Vec<Hang> {
        main_busy_began(now_ns());
        inside(self);
        main_busy_ended(now_ns());
        recent_hangs()
    }
}

fn on_every_machine(check: impl Fn(&Machine)) {
    for clock_counts_sleep in [true, false] {
        check(&Machine::new(clock_counts_sleep));
    }
}

fn lengths(hangs: &[Hang]) -> Vec<u64> {
    hangs.iter().map(|hang| hang.us).collect()
}

#[test]
fn only_a_made_up_sleep_counts_in_tests() {
    let _machine = Machine::new(true);
    slept_for_tests(HOUR_NS);
    for _ in 0..1_000_000 {
        assert_eq!(slept_ns(), HOUR_NS);
    }
}

#[test]
fn a_sleep_before_a_short_turn_returns_is_no_freeze() {
    on_every_machine(|machine| {
        let hangs = machine.turn(|machine| {
            machine.work(5_000_000);
            machine.sleep(2 * HOUR_NS);
            machine.work(5_000_000);
        });
        assert_eq!(hangs, []);
        assert_eq!(record::take_period_longest_stall(), 0);
        assert_eq!(crate::report::last_freeze_text(), None);
    });
}

#[test]
fn a_real_freeze_keeps_only_its_awake_time_across_several_sleeps() {
    on_every_machine(|machine| {
        let hangs = machine.turn(|machine| {
            machine.sleep(HOUR_NS);
            machine.work(SECOND_NS);
            machine.look();
            machine.sleep(SECOND_NS);
            machine.look();
            machine.work(2 * SECOND_NS);
            machine.sleep(3 * HOUR_NS);
            machine.look();
        });
        assert_eq!(lengths(&hangs), [3_000_000]);
        assert_eq!(hangs[0].unmeasured_ms, 3_000);
        assert!(hangs[0].samples.is_some_and(|samples| samples > 0));
    });
}

#[test]
fn a_freeze_reports_itself_live_after_ten_awake_seconds_not_after_a_sleep() {
    on_every_machine(|machine| {
        machine.turn(|machine| {
            for _ in 0..3 {
                machine.work(SECOND_NS);
                machine.look();
            }
            machine.sleep(HOUR_NS);
            machine.look();
            assert_eq!(record::take_queued_hangs(), []);
            machine.work(7 * SECOND_NS);
            machine.look();
            let live = record::take_queued_hangs();
            assert_eq!(lengths(&live), [10_000_000]);
            assert!(live[0].ongoing);
        });
    });
}

#[test]
fn a_span_drops_the_sleep_inside_it_and_keeps_its_length_after_one() {
    on_every_machine(|machine| {
        let slept_inside = machine.turn(|machine| {
            let measured = span(Span::SessionSave);
            machine.work(SECOND_NS);
            machine.sleep(HOUR_NS);
            drop(measured);
        });
        assert_eq!(lengths(&slept_inside), [1_000_000]);
        machine.restart();
        let slept_before = machine.turn(|machine| {
            machine.sleep(HOUR_NS);
            let measured = span(Span::SessionSave);
            for _ in 0..3 {
                machine.work(SECOND_NS);
                machine.look();
            }
            drop(measured);
        });
        assert_eq!(lengths(&slept_before), [3_000_000]);
        assert_eq!(slept_before[0].samples, Some(3));
        machine.restart();
        let short = machine.turn(|machine| {
            let measured = span(Span::SessionSave);
            machine.sleep(HOUR_NS);
            drop(measured);
        });
        assert_eq!(short, []);
        assert_eq!(crate::report::last_freeze_text(), None);
    });
}

#[test]
fn a_noted_freeze_that_shrinks_below_the_floor_leaves_no_note_behind() {
    let machine = Machine::new(true);
    main_busy_began(now_ns());
    let since = now_ns();
    machine.work(2 * SECOND_NS);
    record::main_stuck(since, now_ns(), freeze::take(since));
    assert!(record::stuck().is_some());
    slept_for_tests(2 * SECOND_NS);
    crate::wait_report_wake(Some(Duration::ZERO));
    main_busy_ended(now_ns());
    assert_eq!(recent_hangs(), []);
    assert_eq!(record::stuck(), None);
    assert!(
        crate::wait_report_wake(Some(Duration::ZERO)),
        "the reporter isn't told to take the note back"
    );
}

#[test]
fn a_sleep_between_turns_leaves_the_next_turn_alone() {
    on_every_machine(|machine| {
        machine.turn(|machine| machine.work(1_000_000));
        machine.sleep(HOUR_NS);
        let hangs = machine.turn(|machine| machine.work(SECOND_NS));
        assert_eq!(lengths(&hangs), [1_000_000]);
    });
}

#[derive(Clone, Copy, Debug)]
enum Step {
    ShortWork,
    LongWork,
    Nap,
    Night,
    Look,
}

const STEPS: [Step; 5] = [
    Step::ShortWork,
    Step::LongWork,
    Step::Nap,
    Step::Night,
    Step::Look,
];
const DEPTH: u32 = 5;

#[test]
fn every_order_of_work_sleep_and_looks_reports_exactly_the_awake_time() {
    on_every_machine(|machine| {
        for path in 0..STEPS.len().pow(DEPTH) {
            machine.restart();
            let mut rest = path;
            let steps = [(); DEPTH as usize].map(|()| {
                let step = STEPS[rest % STEPS.len()];
                rest /= STEPS.len();
                step
            });
            let mut awake_ns = 0;
            main_busy_began(now_ns());
            for step in steps {
                match step {
                    Step::ShortWork => {
                        machine.work(SECOND_NS / 10);
                        awake_ns += SECOND_NS / 10;
                    }
                    Step::LongWork => {
                        machine.work(6 * SECOND_NS);
                        awake_ns += 6 * SECOND_NS;
                    }
                    Step::Nap => machine.sleep(SECOND_NS),
                    Step::Night => machine.sleep(9 * HOUR_NS),
                    Step::Look => {
                        machine.look();
                        for live in record::take_queued_hangs() {
                            assert_eq!(live.us, awake_ns / 1_000, "{steps:?}");
                            assert!(awake_ns >= LIVE_NS, "{steps:?}");
                        }
                    }
                }
                assert_eq!(turn_now_ns(), SECOND_NS + awake_ns, "{steps:?}");
            }
            main_busy_ended(now_ns());
            let expected: Vec<u64> = (awake_ns / 1_000 >= STALL_FLOOR_US)
                .then_some(awake_ns / 1_000)
                .into_iter()
                .collect();
            assert_eq!(lengths(&recent_hangs()), expected, "{steps:?}");
        }
    });
}

#[test]
fn a_span_that_starts_anywhere_in_a_turn_reports_exactly_its_own_awake_time() {
    let steps = [
        (SECOND_NS / 10, 0),
        (6 * SECOND_NS, 0),
        (0, SECOND_NS),
        (0, HOUR_NS),
    ];
    on_every_machine(|machine| {
        for path in 0..steps.len().pow(4) {
            let steps: [_; 4] =
                std::array::from_fn(|at| steps[path / steps.len().pow(at as u32) % steps.len()]);
            for begins_at in 0..steps.len() {
                machine.restart();
                let hangs = machine.turn(|machine| {
                    let mut measured = None;
                    for (at, (work_ns, sleep_ns)) in steps.into_iter().enumerate() {
                        if at == begins_at {
                            measured = Some(span(Span::SessionSave));
                        }
                        machine.work(work_ns);
                        machine.sleep(sleep_ns);
                    }
                    drop(measured);
                });
                let awake_us = |steps: &[(u64, u64)]| -> u64 {
                    steps.iter().map(|(work_ns, _)| work_ns / 1_000).sum()
                };
                let expected: Vec<u64> = [awake_us(&steps[begins_at..]), awake_us(&steps)]
                    .into_iter()
                    .find(|us| *us >= STALL_FLOOR_US)
                    .into_iter()
                    .collect();
                assert_eq!(lengths(&hangs), expected, "{steps:?} from {begins_at}");
            }
        }
    });
}

#[test]
fn the_unmeasured_tail_leaves_out_only_the_sleep_after_the_last_work() {
    on_every_machine(|machine| {
        for before_ns in [0, SECOND_NS, HOUR_NS] {
            for after_ns in [0, SECOND_NS, HOUR_NS] {
                machine.restart();
                let hangs = machine.turn(|machine| {
                    machine.sleep(before_ns);
                    let measured = span(Span::SessionSave);
                    machine.work(SECOND_NS / 10);
                    drop(measured);
                    machine.work(SECOND_NS);
                    machine.sleep(after_ns);
                    machine.work(SECOND_NS);
                });
                assert_eq!(lengths(&hangs), [2_100_000]);
                assert_eq!(hangs[0].unmeasured_ms, 2_000, "{before_ns} {after_ns}");
            }
        }
    });
}
