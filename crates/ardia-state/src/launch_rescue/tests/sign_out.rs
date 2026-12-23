use super::*;

pub(super) fn count_the_guard_reads(dir: &DataDir) -> u32 {
    let text = fs::read_to_string(dir.root().join(UNFINISHED_STARTS)).unwrap_or_default();
    let first = text.split_whitespace().next();
    first.and_then(|count| count.parse().ok()).unwrap_or(0)
}

pub(super) fn the_guard_writes(dir: &DataDir, unfinished: u32) {
    let starts = dir.root().join(UNFINISHED_STARTS);
    let staged = dir.root().join(format!("{UNFINISHED_STARTS}.tmp"));
    fs::write(&staged, format!("{unfinished}\n")).unwrap();
    fs::rename(staged, starts).unwrap();
}

pub(super) fn asked(dir: &DataDir) -> SignOut {
    let sign_out = SignOut::default();
    sign_out.asked();
    sign_out.note_the_latest(dir).unwrap();
    sign_out
}

pub(super) fn cancelled(sign_out: &SignOut, dir: &DataDir) {
    sign_out.cancelled();
    sign_out.note_the_latest(dir).unwrap();
}

fn guarded_start(dir: &DataDir, stamp: &str) -> GuardNote {
    let before = count_the_guard_reads(dir);
    if before >= 2 {
        let session = saved_session(dir).unwrap();
        fs::remove_file(dir.root().join(SESSION)).unwrap();
        put_aside(dir, stamp, &session);
    }
    the_guard_writes(dir, if before >= 2 { 1 } else { before + 1 });
    GuardNote {
        set_aside: before >= 2,
        settled_before: before == 0,
    }
}

fn starts_file(dir: &DataDir) -> String {
    fs::read_to_string(dir.root().join(UNFINISHED_STARTS)).unwrap()
}

#[test]
fn two_starts_ended_by_an_unnoticed_sign_out_bring_the_tabs_back_at_the_third() {
    let (_folder, dir) = data_dir();
    dir.write_atomic(SESSION, SAVED.as_bytes()).unwrap();
    let theirs = addresses(&load_state(&dir, LoadOptions::default(), now_ms()).0);
    for stamp in ["20261222-081500", "20261222-081510"] {
        assert!(!prepare(&dir, guarded_start(&dir, stamp)).unwrap());
    }
    let third = opened(&dir, guarded_start(&dir, "20261222-081520"));
    assert!(third.tabs_unloaded);
    assert_eq!(addresses(&third.store.snapshot()), theirs);
}

#[test]
fn a_start_ended_by_a_sign_out_does_not_count() {
    let (_folder, dir) = data_dir();
    dir.write_atomic(SESSION, SAVED.as_bytes()).unwrap();
    for _ in 0..4 {
        assert_eq!(guarded_start(&dir, STAMP), SETTLED);
        let sign_out = asked(&dir);
        sign_out.asked();
        sign_out.note_the_latest(&dir).unwrap();
        assert_eq!(count_the_guard_reads(&dir), 0);
    }
    assert_eq!(saved_session(&dir).unwrap(), SAVED.as_bytes());
}

#[test]
fn a_crash_after_a_cancelled_sign_out_still_counts() {
    let (_folder, dir) = data_dir();
    dir.write_atomic(SESSION, SAVED.as_bytes()).unwrap();
    for before in 0..2 {
        guarded_start(&dir, STAMP);
        let sign_out = asked(&dir);
        cancelled(&sign_out, &dir);
        cancelled(&sign_out, &dir);
        assert_eq!(starts_file(&dir), format!("{}\n", before + 1));
        assert!(!dir.exists(KEPT_COUNT));
    }
    assert_eq!(guarded_start(&dir, STAMP), JUST_SET_ASIDE);
}

#[test]
fn a_cancelled_sign_out_never_uncounts_a_finished_start() {
    for finished_while_asked in [false, true] {
        let (_folder, dir) = data_dir();
        the_guard_writes(&dir, if finished_while_asked { 2 } else { 0 });
        let sign_out = asked(&dir);
        if finished_while_asked {
            the_guard_writes(&dir, 0);
        }
        cancelled(&sign_out, &dir);
        assert_eq!(starts_file(&dir), "0\n");
        assert!(!dir.exists(KEPT_COUNT));
    }
}

#[test]
fn a_count_kept_by_an_earlier_start_is_never_put_back() {
    let (_folder, dir) = data_dir();
    the_guard_writes(&dir, 2);
    asked(&dir);
    assert!(dir.exists(KEPT_COUNT));
    let next = SignOut::default();
    cancelled(&next, &dir);
    assert_eq!(count_the_guard_reads(&dir), 0);
    next.asked();
    next.note_the_latest(&dir).unwrap();
    cancelled(&next, &dir);
    assert_eq!(count_the_guard_reads(&dir), 0);
}

#[test]
fn a_try_is_remembered_while_a_sign_out_waits_for_an_answer() {
    let (_folder, dir) = data_dir();
    dir.write_atomic(TRIED, b"{\"setAside\":\"20261222-081500\"}")
        .unwrap();
    the_guard_writes(&dir, 1);
    asked(&dir);
    forget_if_settled(&dir).unwrap();
    assert!(dir.exists(TRIED));
}

#[test]
fn a_missing_count_stays_missing_and_a_strange_one_comes_back_as_it_was() {
    let (_folder, dir) = data_dir();
    cancelled(&asked(&dir), &dir);
    assert!(!dir.exists(UNFINISHED_STARTS) && !dir.exists(KEPT_COUNT));
    for strange in ["", "soon\n", "-1\n", "0 \n", "0 soon\n"] {
        fs::write(dir.root().join(UNFINISHED_STARTS), strange).unwrap();
        cancelled(&asked(&dir), &dir);
        assert_eq!(starts_file(&dir), strange);
    }
}
