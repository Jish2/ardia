use super::sign_out::{KEPT_COUNT, Step, UNFINISHED_STARTS};
use super::*;
use crate::persistence::session::{DAILY_BACKUP, SessionSource};
use crate::state::BrowserState;

mod clock;
mod failed_write;
mod links;
mod orders;
mod sign_out;
mod walk;

const SAVED: &str = include_str!("../../tests/fixtures/session-v12.json");
const STAMP: &str = "20261222-081500";
const JUST_SET_ASIDE: GuardNote = GuardNote {
    set_aside: true,
    settled_before: false,
};
const UNFINISHED: GuardNote = GuardNote {
    set_aside: false,
    settled_before: false,
};
const SETTLED: GuardNote = GuardNote {
    set_aside: false,
    settled_before: true,
};

fn data_dir() -> (tempfile::TempDir, DataDir) {
    let folder = tempfile::tempdir().expect("a folder");
    let dir = DataDir::new(folder.path());
    (folder, dir)
}

fn put_aside(dir: &DataDir, stamp: &str, session: &[u8]) -> std::path::PathBuf {
    let folder = dir.root().join(RECOVERY_FOLDER).join(stamp);
    fs::create_dir_all(&folder).expect("a recovery folder");
    fs::write(folder.join(SESSION), session).expect("a set-aside session");
    folder.join(SESSION)
}

fn saved_session(dir: &DataDir) -> Option<Vec<u8>> {
    fs::read(dir.root().join(SESSION)).ok()
}

fn opened(dir: &DataDir, note: GuardNote) -> Opened {
    let opened = open(dir.clone(), LoadOptions::default(), Some(note)).expect("a store");
    assert!(opened.problem.is_none(), "{:?}", opened.problem);
    opened
}

fn addresses(state: &BrowserState) -> Vec<String> {
    let mut found: Vec<String> = state
        .tabs
        .values()
        .filter(|tab| !tab.url.is_empty())
        .map(|tab| tab.url.clone())
        .collect();
    found.sort();
    found
}

fn shows_a_saved_page(state: &BrowserState) -> bool {
    state
        .windows
        .values()
        .filter_map(|window| window.active_tab_ids.get(&window.profile_id))
        .any(|tab| !state.tabs[tab].url.is_empty())
}

#[test]
fn the_set_aside_session_opens_unloaded_and_the_next_start_is_normal() {
    let (_folder, dir) = data_dir();
    let mut doc: Value = serde_json::from_str(SAVED).unwrap();
    doc["windows"][0]["activeTabIds"]["p-mwur3ykub40s-av"] = "tab-mwur3ykub40s-ax".into();
    let saved = doc.to_string();
    dir.write_atomic(SESSION, saved.as_bytes()).unwrap();
    let (usual, _, _) = load_state(&dir, LoadOptions::default(), now_ms());
    assert!(shows_a_saved_page(&usual));
    let theirs = usual.settings.restore_tabs_unloaded;
    assert!(!theirs);
    dir.remove(SESSION).unwrap();
    let aside = put_aside(&dir, STAMP, saved.as_bytes());

    let rescued = opened(&dir, JUST_SET_ASIDE);
    let state = rescued.store.snapshot();
    assert_eq!(rescued.report.source, SessionSource::Primary);
    assert!(rescued.tabs_unloaded);
    assert_eq!(addresses(&state), addresses(&usual));
    assert!(state.tabs.values().all(|tab| !tab.page.has_page()));
    assert!(!shows_a_saved_page(&state));
    assert_eq!(state.settings.restore_tabs_unloaded, theirs);
    assert_eq!(state.settings_meta, usual.settings_meta);
    rescued
        .store
        .shutdown_by(std::time::Instant::now() + std::time::Duration::from_secs(20));
    let written: Value = serde_json::from_slice(&saved_session(&dir).unwrap()).unwrap();
    assert_ne!(written["settings"]["restoreTabsUnloaded"], true);

    let dir = DataDir::new(dir.root());
    let next = opened(&dir, SETTLED);
    assert!(!next.tabs_unloaded);
    assert_eq!(addresses(&next.store.snapshot()), addresses(&usual));
    assert!(!dir.exists(TRIED));
    assert_eq!(fs::read(aside).unwrap(), saved.as_bytes());
}

#[test]
fn a_session_that_opens_fresh_windows_by_choice_still_does() {
    let (_folder, dir) = data_dir();
    let mut doc: Value = serde_json::from_str(SAVED).unwrap();
    doc["settings"]["restoreSession"] = false.into();
    put_aside(&dir, STAMP, doc.to_string().as_bytes());
    let state = opened(&dir, JUST_SET_ASIDE).store.snapshot();
    assert!(!state.settings.restore_session);
    assert!(!state.settings.restore_tabs_unloaded);
    assert!(state.windows.is_empty());
}

#[test]
fn a_damaged_or_oversized_set_aside_session_falls_back_to_the_daily_backup() {
    let expected = addresses(&{
        let (_folder, dir) = data_dir();
        dir.write_atomic(SESSION, SAVED.as_bytes()).unwrap();
        load_state(&dir, LoadOptions::default(), now_ms()).0
    });
    for damage in ["cut short", "too large", "not text"] {
        let (_folder, dir) = data_dir();
        let backup = format!("{{\"backupAt\":{},\"session\":{SAVED}}}", now_ms());
        dir.write_atomic(&format!("{DAILY_BACKUP}1.json"), backup.as_bytes())
            .unwrap();
        let aside = put_aside(&dir, STAMP, &SAVED.as_bytes()[..SAVED.len() / 2]);
        if damage == "too large" {
            let file = File::options().write(true).open(&aside).unwrap();
            file.set_len(Limits::SESSION.max_bytes as u64 + 9).unwrap();
        }
        if damage == "not text" {
            let mut bytes = SAVED.as_bytes().to_vec();
            let title = SAVED.find("site-1.example").unwrap();
            bytes[title] = 0xff;
            fs::write(&aside, bytes).unwrap();
        }
        let size = fs::metadata(&aside).unwrap().len();
        let rescued = opened(&dir, JUST_SET_ASIDE);
        assert!(
            matches!(rescued.report.source, SessionSource::Backup { .. }),
            "{damage}: {:?}",
            rescued.report
        );
        assert!(rescued.tabs_unloaded, "{damage}");
        assert_eq!(addresses(&rescued.store.snapshot()), expected, "{damage}");
        assert_eq!(fs::metadata(&aside).unwrap().len(), size, "{damage}");
    }
}

#[test]
fn nothing_to_bring_back_opens_empty() {
    let (_folder, dir) = data_dir();
    assert!(!prepare(&dir, JUST_SET_ASIDE).unwrap());
    fs::create_dir_all(dir.root().join(RECOVERY_FOLDER).join(STAMP)).unwrap();
    assert!(!prepare(&dir, JUST_SET_ASIDE).unwrap());
    assert!(!dir.exists(SESSION) && !dir.exists(TRIED));
    let opened = opened(&dir, JUST_SET_ASIDE);
    assert_eq!(opened.report.source, SessionSource::Fresh);
    assert!(!opened.tabs_unloaded);
}

#[test]
fn only_the_newest_folder_with_an_exact_timestamp_counts() {
    let (_folder, dir) = data_dir();
    put_aside(&dir, "20251231-235959", b"older");
    put_aside(&dir, STAMP, b"newest");
    for name in [
        "20261222-0815000",
        "20261222-08150",
        "20261222_081501",
        "20261222-081501 ",
        "20261322-081500",
        "20261200-081500",
        "20261222-241500",
        "20261222-086000",
        "20261222-081560",
        "2026122\u{0662}-08150",
        "99999999-999999",
        "zzz",
    ] {
        assert!(!is_stamp(name), "{name}");
    }
    for name in ["20261222-0815000", "20261322-081500", "zzz"] {
        put_aside(&dir, name, b"wrong name");
    }
    fs::write(
        dir.root().join(RECOVERY_FOLDER).join("20270101-000000"),
        b"a file",
    )
    .unwrap();
    assert!(prepare(&dir, JUST_SET_ASIDE).unwrap());
    assert_eq!(saved_session(&dir).unwrap(), b"newest");
}

#[test]
fn a_newer_folder_the_guard_left_empty_is_passed_over() {
    let (_folder, dir) = data_dir();
    put_aside(&dir, "20261222-081400", b"the last session");
    fs::create_dir_all(dir.root().join(RECOVERY_FOLDER).join(STAMP)).unwrap();
    assert!(prepare(&dir, UNFINISHED).unwrap());
    assert_eq!(saved_session(&dir).unwrap(), b"the last session");
}

#[test]
fn a_session_already_in_place_is_never_replaced() {
    for note in [JUST_SET_ASIDE, UNFINISHED, SETTLED] {
        let (_folder, dir) = data_dir();
        put_aside(&dir, STAMP, b"set aside");
        dir.write_atomic(SESSION, b"in place").unwrap();
        assert!(!prepare(&dir, note).unwrap());
        assert_eq!(saved_session(&dir).unwrap(), b"in place");
    }
}

#[test]
fn a_session_isnt_reopened_when_the_try_cant_be_remembered() {
    let (_folder, dir) = data_dir();
    put_aside(&dir, STAMP, SAVED.as_bytes());
    assert!(dir.fence().close(std::time::Duration::from_secs(1)));
    assert!(prepare(&dir, JUST_SET_ASIDE).is_err());
    assert!(!dir.exists(SESSION));
}

#[test]
fn a_damaged_memory_of_the_try_counts_as_a_try() {
    for memory in [&b"{"[..], b"[]", b"{\"setAside\":7}"] {
        let (_folder, dir) = data_dir();
        put_aside(&dir, STAMP, SAVED.as_bytes());
        dir.write_atomic(TRIED, memory).unwrap();
        assert!(!prepare(&dir, JUST_SET_ASIDE).unwrap());
        assert!(!dir.exists(SESSION));
        assert!(!prepare(&dir, SETTLED).unwrap());
        assert!(!dir.exists(TRIED));
    }
}

#[test]
fn a_try_is_forgotten_only_once_the_guard_counts_the_start_as_finished() {
    let (_folder, dir) = data_dir();
    put_aside(&dir, STAMP, SAVED.as_bytes());
    assert!(prepare(&dir, JUST_SET_ASIDE).unwrap());
    for (count, forgotten) in [("1\n", false), ("", false), ("0\n", true)] {
        dir.write_atomic(UNFINISHED_STARTS, count.as_bytes())
            .unwrap();
        forget_later(dir.clone(), Duration::ZERO)
            .unwrap()
            .join()
            .unwrap();
        assert_eq!(!dir.exists(TRIED), forgotten, "{count:?}");
    }
}

#[test]
fn a_second_set_aside_opens_empty_even_after_the_clock_went_back() {
    let (_folder, dir) = data_dir();
    put_aside(&dir, STAMP, b"first");
    assert!(prepare(&dir, JUST_SET_ASIDE).unwrap());
    dir.remove(SESSION).unwrap();
    put_aside(&dir, "20261222-071500", b"second");
    assert!(!prepare(&dir, JUST_SET_ASIDE).unwrap());
    assert!(!dir.exists(SESSION));
}

#[test]
fn the_guards_facts_are_read_strictly() {
    let facts = |before: Value, aside: Value, held: Value| {
        GuardNote::from_facts(&json!({
            "waitedForPreviousMs": 0,
            "unfinishedStartsBefore": before,
            "restoreStateSetAside": aside,
            "profileHeldByAnother": held,
        }))
    };
    assert_eq!(
        facts(2.into(), true.into(), false.into()),
        Some(JUST_SET_ASIDE)
    );
    assert_eq!(
        facts(1.into(), false.into(), false.into()),
        Some(UNFINISHED)
    );
    assert_eq!(facts(0.into(), false.into(), false.into()), Some(SETTLED));
    assert_eq!(facts(0.into(), false.into(), true.into()), None);
    assert_eq!(facts("2".into(), true.into(), false.into()), None);
    assert_eq!(facts(2.into(), 1.into(), false.into()), None);
    assert_eq!(GuardNote::from_facts(&json!({})), None);
    assert_eq!(GuardNote::from_facts(&json!([])), None);
}
