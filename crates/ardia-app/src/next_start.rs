use std::panic::{AssertUnwindSafe, catch_unwind};

use crate::quit_steps::Step;
use crate::shutdown_watchdog::during;

pub(crate) type Start = Box<dyn FnOnce()>;

pub(crate) struct NextStart(Option<Start>);

impl NextStart {
    pub(crate) fn note(choose: impl FnOnce() -> Option<Start>) -> Self {
        let chosen = catch_unwind(AssertUnwindSafe(|| during(Step::NextStart, choose)));
        Self(chosen.unwrap_or_else(|_| {
            log::error!("the app panicked while it chose what starts after it");
            None
        }))
    }

    pub(crate) fn start_if_saved(self, saved: bool) {
        let Some(start) = self.0.filter(|_| saved) else {
            return;
        };
        if catch_unwind(AssertUnwindSafe(|| during(Step::StartNext, start))).is_err() {
            log::error!("the app panicked while it started what comes after it");
        }
    }
}
