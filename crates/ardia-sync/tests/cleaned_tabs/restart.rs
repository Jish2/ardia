use std::path::Path;
use std::time::{Duration, Instant};

use ardia_state::DataDir;

use super::*;

const LONGEST_SAVE: Duration = Duration::from_secs(20);

fn open_from(dir: &Path) -> BrowserStore {
    let (store, _) = BrowserStore::open(DataDir::new(dir), restoring()).unwrap();
    store
}

fn wait_for_save(store: &BrowserStore) {
    store.flush_soon();
    let deadline = Instant::now() + LONGEST_SAVE;
    while store.has_unsaved_changes() {
        assert!(Instant::now() < deadline, "the session was never saved");
        std::thread::sleep(Duration::from_millis(5));
    }
}

fn saved_with_tabs(dir: &Path) -> (BrowserStore, Vec<TabId>) {
    let store = open_from(dir);
    let open_window = Action::OpenWindow {
        kind: WindowKind::Main,
        profile: Some(profile()),
        url: Some(HOME.into()),
        frame: None,
    };
    let window = store.dispatch(open_window).unwrap().window.unwrap();
    let tabs = (0..4)
        .map(|n| {
            let tab = NewTab {
                url: Some(format!("https://page{n}.example/")),
                background: true,
                ..NewTab::default()
            };
            let window = window.clone();
            store.dispatch(Action::NewTab { window, tab }).unwrap()
        })
        .map(|opened| opened.tab.unwrap())
        .collect();
    wait_for_save(&store);
    (store, tabs)
}

fn still_open(store: &BrowserStore, tabs: &[TabId]) -> usize {
    store.read(|s| tabs.iter().filter(|id| s.tabs.contains_key(*id)).count())
}

fn clean(store: &BrowserStore, tabs: &[TabId]) {
    let tabs = tabs.to_vec();
    store.dispatch(Action::CleanUpTabs { tabs }).unwrap();
}

#[test]
fn quitting_right_after_a_clean_up_keeps_the_tabs_gone() {
    let dir = tempfile::tempdir().unwrap();
    let (store, tabs) = saved_with_tabs(dir.path());
    clean(&store, &tabs);
    assert!(store.shutdown_by(Instant::now() + LONGEST_SAVE));
    drop(store);
    let store = open_from(dir.path());
    assert_eq!(still_open(&store, &tabs), 0);
    assert_eq!(store.read(|s| s.closed.cleaned_tabs.len()), tabs.len());
}

#[test]
fn a_crash_after_the_save_keeps_the_tabs_gone() {
    let dir = tempfile::tempdir().unwrap();
    let (store, tabs) = saved_with_tabs(dir.path());
    clean(&store, &tabs);
    wait_for_save(&store);
    assert!(store.abandon_unsaved(LONGEST_SAVE));
    drop(store);
    let store = open_from(dir.path());
    assert_eq!(still_open(&store, &tabs), 0);
    assert_eq!(store.read(|s| s.closed.cleaned_tabs.len()), tabs.len());
}

#[test]
fn a_crash_before_the_save_leaves_the_tabs_open_and_not_listed_twice() {
    let dir = tempfile::tempdir().unwrap();
    let (store, tabs) = saved_with_tabs(dir.path());
    store.hold_saves();
    clean(&store, &tabs);
    assert!(store.abandon_unsaved(LONGEST_SAVE));
    drop(store);
    let store = open_from(dir.path());
    assert_eq!(still_open(&store, &tabs), tabs.len());
    assert_eq!(store.read(|s| s.closed.cleaned_tabs.len()), 0);
}

fn load(saved: &Value, now: i64) -> BrowserState {
    let saved = saved.as_object().unwrap().clone();
    BrowserState::from_session(session_from_doc(saved, restoring()).0, now)
}

#[test]
fn entries_that_age_out_at_launch_leave_the_saved_session_as_it_was() {
    let mut pair = Pair::new();
    let cleaned = pair.open_and_clean("page", 6);
    let mut saved: Value = serde_json::from_str(&pair.here.state().session_json()).unwrap();
    let week_later = pair.here.now() + 8 * DAY;
    let aged = load(&saved, week_later);
    let keys: Keys = aged
        .closed
        .away_since_load
        .iter()
        .map(|k| k.1.clone())
        .collect();
    assert_eq!(keys, cleaned);
    assert!(aged.closed.cleaned_tabs.is_empty());
    saved["cleanedTabs"] = serde_json::json!([]);
    let without = load(&saved, week_later);
    assert!(without.closed.away_since_load.is_empty());
    assert_eq!(aged.session_json(), without.session_json());
}
