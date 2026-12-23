pub(in crate::platform::record::hangs) const fn slept_ns() -> u64 {
    0
}

#[cfg(test)]
mod tests {
    use std::time::Instant;

    const MAC_UPTIME_RAW: libc::clockid_t = 8;

    fn stops_in_sleep() -> libc::clockid_t {
        if ardia_platform::OsKind::current().is_mac() {
            MAC_UPTIME_RAW
        } else {
            libc::CLOCK_MONOTONIC
        }
    }

    fn read() -> (i64, i64) {
        let mut time: libc::timespec = unsafe { std::mem::zeroed() };
        assert_eq!(
            unsafe { libc::clock_gettime(stops_in_sleep(), &mut time) },
            0
        );
        (time.tv_sec, time.tv_nsec)
    }

    fn field(text: &str, name: &str) -> i64 {
        let (_, rest) = text.split_once(name).expect(text);
        let digits: String = rest
            .chars()
            .skip_while(|c| !c.is_ascii_digit())
            .take_while(char::is_ascii_digit)
            .collect();
        digits.parse().expect(text)
    }

    #[test]
    fn a_clock_that_stops_during_sleep_leaves_nothing_to_take_off() {
        assert_eq!(super::slept_ns(), 0);
    }

    #[test]
    fn instants_come_from_the_clock_that_stops_while_the_machine_sleeps() {
        let before = read();
        let text = format!("{:?}", Instant::now());
        let after = read();
        let now = (field(&text, "tv_sec"), field(&text, "tv_nsec"));
        assert!(
            before <= now && now <= after,
            "{before:?} {now:?} {after:?}"
        );
    }
}
