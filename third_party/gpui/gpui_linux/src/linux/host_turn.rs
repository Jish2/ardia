use std::{
    cell::Cell,
    io,
    os::fd::{AsRawFd as _, FromRawFd as _, OwnedFd, RawFd},
    time::Duration,
};

use super::HostWatch;

pub(crate) const HOST_SHARE: Duration = Duration::from_millis(8);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum HostTurnEnd {
    Task(u64),
    Limit,
}

pub(crate) struct TurnLimit(OwnedFd);

impl TurnLimit {
    pub(crate) fn new() -> io::Result<Self> {
        let raw = unsafe {
            libc::timerfd_create(
                libc::CLOCK_MONOTONIC,
                libc::TFD_NONBLOCK | libc::TFD_CLOEXEC,
            )
        };
        if raw < 0 {
            return Err(io::Error::last_os_error());
        }
        Ok(Self(unsafe { OwnedFd::from_raw_fd(raw) }))
    }

    pub(crate) fn fd(&self) -> RawFd {
        self.0.as_raw_fd()
    }

    fn set(&self, after: Duration) -> io::Result<()> {
        let timespec = |duration: Duration| libc::timespec {
            tv_sec: duration.as_secs() as libc::time_t,
            tv_nsec: duration.subsec_nanos() as libc::c_long,
        };
        let spec = libc::itimerspec {
            it_interval: timespec(Duration::ZERO),
            it_value: timespec(after),
        };
        if unsafe { libc::timerfd_settime(self.fd(), 0, &spec, std::ptr::null_mut()) } < 0 {
            return Err(io::Error::last_os_error());
        }
        Ok(())
    }
}

pub(crate) struct HostTurn {
    limit: TurnLimit,
    pub(crate) limit_watch: HostWatch,
    running: Cell<Option<u64>>,
    begun: Cell<u64>,
}

impl HostTurn {
    pub(crate) fn new(limit: TurnLimit, limit_watch: HostWatch) -> Self {
        Self {
            limit,
            limit_watch,
            running: Cell::new(None),
            begun: Cell::new(0),
        }
    }

    pub(crate) fn begin(&self) -> io::Result<u64> {
        self.limit.set(HOST_SHARE)?;
        let turn = self.begun.get() + 1;
        self.begun.set(turn);
        self.running.set(Some(turn));
        Ok(turn)
    }

    pub(crate) fn end(&self, by: HostTurnEnd) -> bool {
        let ends = match (self.running.get(), by) {
            (Some(running), HostTurnEnd::Task(turn)) => running == turn,
            (Some(_), HostTurnEnd::Limit) => is_readable(self.limit.fd()),
            (None, _) => false,
        };
        if ends {
            self.running.set(None);
            if let Err(error) = self.limit.set(Duration::ZERO) {
                log::error!("stopping the limit of the host's turn: {error}");
            }
        }
        ends
    }
}

pub(crate) fn is_readable(fd: RawFd) -> bool {
    let mut poll = libc::pollfd {
        fd,
        events: libc::POLLIN,
        revents: 0,
    };
    unsafe { libc::poll(&mut poll, 1, 0) > 0 && poll.revents & libc::POLLIN != 0 }
}

#[cfg(test)]
impl HostTurn {
    pub(crate) fn is_running(&self) -> bool {
        self.running.get().is_some()
    }

    pub(crate) fn run_out(&self) {
        self.limit.set(Duration::from_nanos(1)).unwrap();
        while !is_readable(self.limit.fd()) {
            std::thread::yield_now();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn host_turn() -> HostTurn {
        HostTurn::new(TurnLimit::new().unwrap(), HostWatch(1))
    }

    #[test]
    fn whichever_end_comes_second_ends_nothing() {
        let host_turn = host_turn();
        let turn = host_turn.begin().unwrap();
        host_turn.run_out();
        assert!(host_turn.end(HostTurnEnd::Task(turn)));
        assert!(!host_turn.end(HostTurnEnd::Limit));
        assert!(!is_readable(host_turn.limit.fd()));

        let turn = host_turn.begin().unwrap();
        host_turn.run_out();
        assert!(host_turn.end(HostTurnEnd::Limit));
        assert!(!host_turn.end(HostTurnEnd::Task(turn)));
        assert!(!is_readable(host_turn.limit.fd()));
    }

    #[test]
    fn an_end_left_from_an_earlier_turn_doesnt_end_the_next_one() {
        let host_turn = host_turn();
        let earlier = host_turn.begin().unwrap();
        host_turn.run_out();
        assert!(host_turn.end(HostTurnEnd::Limit));
        let turn = host_turn.begin().unwrap();
        host_turn.limit.set(Duration::from_secs(3600)).unwrap();
        assert!(!host_turn.end(HostTurnEnd::Task(earlier)));
        assert!(!host_turn.end(HostTurnEnd::Limit));
        assert!(host_turn.is_running());
        host_turn.run_out();
        assert!(host_turn.end(HostTurnEnd::Limit));
        assert!(!host_turn.end(HostTurnEnd::Task(turn)));
    }
}
