use std::path::Path;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use ardia_fs::durable::refuse_writes_to;
use ardia_state::actions::{Action, NewTab, ProfilePatch, Topics};
use ardia_state::ids::IdGen;
use ardia_state::persistence::session::{LoadOptions, session_from_doc};
use ardia_state::sync_api::SyncState;
use ardia_state::{BrowserState, BrowserStore, Interest, ProfileId, Subscription, TabId};
use parking_lot::Mutex;
use serde_json::{Value, json};
use tempfile::TempDir;

use crate::SyncEngine;
use crate::adapters::pinned::open_tabs::closed_open_tabs;
use crate::choices::{SyncChoice, write_choices_on};
use crate::crash_tests::{FaultFs, stored_doc};
use crate::keys::{FileKeyStore, KeyStore};
use crate::rebase_tests::{create_profile, default_profile, del_profile};
use crate::store::{RealFs, migrate};
use crate::tabs_away::FILE;
use crate::tests::{Mac, fresh_store, mac, mac_with_fs, open_engine, open_win, pstr, tmp};

#[path = "cleaned_deleted_profile_tests.rs"]
mod cleaned_deleted_profile_tests;
#[path = "cleaned_file_tests.rs"]
mod cleaned_file_tests;

const PAGE: &str = "https://cleaned.example/";

fn watch_closes(m: &Mac) -> Subscription {
    let before = Mutex::new(m.store.read(BrowserState::tab_diff_snapshot));
    let engine = Arc::downgrade(&m.engine);
    let topics = Topics::TABS | Topics::PROFILES | Topics::GROUPS | Topics::WINDOWS;
    m.store.subscribe(Interest::Topics(topics), move |update| {
        let next = update.state.tab_diff_snapshot();
        let prev = std::mem::replace(&mut *before.lock(), next);
        if let Some(engine) = engine.upgrade() {
            engine.note_cleaned_tabs(&prev, &update.state);
            let closes = closed_open_tabs(&prev, &update.state, false);
            if !closes.is_empty() && engine.enabled() {
                engine.record_open_tab_closes(&closes);
            }
        }
    })
}

fn sync_open_tabs(m: &Mac, profile: &ProfileId, on: bool) {
    switch_open_tabs(&m.store, &m.engine, profile, on);
}

fn switch_open_tabs(store: &BrowserStore, engine: &SyncEngine, profile: &ProfileId, on: bool) {
    let patch = ProfilePatch {
        sync_tabs: Some(on),
        ..ProfilePatch::default()
    };
    let profile = profile.clone();
    let update = Action::UpdateProfile {
        profile: profile.clone(),
        patch,
    };
    store.dispatch(update).unwrap();
    assert!(engine.set_open_tabs_synced(&profile, on));
}

struct Pair {
    folder: TempDir,
    disk: Arc<FaultFs>,
    here: Mac,
    there: Mac,
    words: String,
    _watches: [Subscription; 2],
}

impl Pair {
    fn new() -> Pair {
        let disk = Arc::new(FaultFs::default());
        let here = mac_with_fs("cleaned-here", disk.clone());
        let (folder, there) = (tmp(), mac("cleaned-there"));
        for m in [&here, &there] {
            open_win(&m.store, &default_profile(), Some("file:///home.html"));
        }
        let path = here.turn_on_dir(folder.path());
        sync_open_tabs(&here, &default_profile(), true);
        here.cycles(2);
        let words = here.words();
        there.engine.enter_phrase(&path, &words).unwrap();
        let _watches = [watch_closes(&here), watch_closes(&there)];
        let pair = Pair {
            folder,
            disk,
            here,
            there,
            words,
            _watches,
        };
        pair.settle();
        pair
    }

    fn settle(&self) {
        for _ in 0..4 {
            self.there.cycles(1);
            self.here.cycles(1);
        }
    }

    fn open_everywhere(&self) -> TabId {
        let tab = open_behind(&self.here, &default_profile());
        self.settle();
        assert!(holds(&self.there, &tab), "the tab reached the other device");
        tab
    }

    fn assert_only_there(&self, tab: &TabId, when: &str) {
        assert!(holds(&self.there, tab), "{when}: still open there");
        assert!(!holds(&self.here, tab), "{when}: open again here");
    }
}

fn open_behind(m: &Mac, profile: &ProfileId) -> TabId {
    let window = m.store.snapshot().main_window_for(Some(profile)).cloned();
    let tab = NewTab {
        url: Some(PAGE.into()),
        background: true,
        ..NewTab::default()
    };
    let window = window.unwrap();
    let opened = m.store.dispatch(Action::NewTab { window, tab });
    opened.unwrap().tab.unwrap()
}

fn holds(m: &Mac, tab: &TabId) -> bool {
    let state = m.store.snapshot();
    state.tabs.values().any(|t| t.pin_key() == tab.as_str())
}

fn clean(store: &BrowserStore, tab: &TabId) {
    let tabs = vec![tab.clone()];
    store.dispatch(Action::CleanUpTabs { tabs }).unwrap();
    assert!(!store.snapshot().tabs.contains_key(tab));
}

fn empty_recently_cleaned(store: &BrowserStore) {
    let mut next = (*store.snapshot()).clone();
    Arc::make_mut(&mut next.closed).cleaned_tabs.clear();
    store.replace(next);
}

fn listed(m: &Mac, tab: &TabId) -> bool {
    lists(&m.engine, tab)
}

fn lists(engine: &SyncEngine, tab: &TabId) -> bool {
    assert!(engine.away.save());
    let list = std::fs::read_to_string(engine.data_dir.join(FILE));
    list.is_ok_and(|list| list.contains(&format!("\"{tab}\"")))
}

fn sync_id_of(m: &Mac, profile: &ProfileId) -> String {
    let doc = m.engine.doc.lock();
    doc.profiles[profile.as_str()].sync_id.clone()
}

#[test]
fn a_clean_up_while_a_sync_is_running_is_remembered() {
    let pair = Pair::new();
    let tab = pair.open_everywhere();
    let (store, cleaned) = (pair.here.store.clone(), tab.clone());
    let done = AtomicBool::new(false);
    pair.here.engine.hooks.lock().snapshot_taken = Some(Arc::new(move || {
        if !done.swap(true, Ordering::SeqCst) {
            clean(&store, &cleaned);
            empty_recently_cleaned(&store);
        }
    }));
    pair.settle();
    pair.assert_only_there(&tab, "cleaned during a sync");
}

#[test]
fn the_saved_list_is_enough_after_a_relaunch() {
    let pair = Pair::new();
    let tab = pair.open_everywhere();
    clean(&pair.here.store, &tab);
    pair.settle();
    empty_recently_cleaned(&pair.here.store);
    let cleaned_at = time_of(&pair.here, &tab);
    assert!(cleaned_at.is_some());
    let deadline = Instant::now() + Duration::from_secs(20);
    let closed = pair.here.engine.shutdown_by(deadline);
    assert!(closed.finished && closed.succeeded);
    let (data, store) = (pair.here.data.path(), pair.here.store.clone());
    let again = open_engine(data, store, &pair.here.name);
    for _ in 0..4 {
        again.run_cycle_now(false, false);
    }
    pair.assert_only_there(&tab, "relaunched");
    assert_eq!(time_in(&again, &tab), cleaned_at);
}

fn rename(m: &Mac, profile: &ProfileId, name: &str) {
    let patch = ProfilePatch {
        name: Some(name.into()),
        ..ProfilePatch::default()
    };
    let profile = profile.clone();
    let update = Action::UpdateProfile { profile, patch };
    m.store.dispatch(update).unwrap();
}

#[test]
fn a_profile_renamed_while_sync_was_off_keeps_its_cleaned_tab_away() {
    let pair = Pair::new();
    let work = create_profile(&pair.here.store, "Work");
    open_win(&pair.here.store, &work, Some("file:///work.html"));
    pair.settle();
    sync_open_tabs(&pair.here, &work, true);
    let tab = open_behind(&pair.here, &work);
    pair.settle();
    let first = sync_id_of(&pair.here, &work);
    clean(&pair.here.store, &tab);
    pair.settle();
    let path = pstr(pair.folder.path());
    for name in ["Office", "Work"] {
        pair.here.engine.stop(false);
        rename(&pair.here, &work, name);
        empty_recently_cleaned(&pair.here.store);
        pair.here.engine.enter_phrase(&path, &pair.words).unwrap();
        pair.settle();
        assert!(!holds(&pair.here, &tab), "renamed to {name}");
    }
    assert_eq!(sync_id_of(&pair.here, &work), first, "its old data again");
}

fn bring_back(store: &BrowserStore) {
    let id = store.snapshot().closed.cleaned_tabs[0].id.clone();
    let restore = Action::RestoreClosed { id, window: None };
    store.dispatch(restore).unwrap();
}

fn close_the_window(store: &BrowserStore) {
    let window = store.snapshot().window_order[0].clone();
    store.dispatch(Action::CloseWindow { window }).unwrap();
}

fn bring_back_and_close_the_window(store: &BrowserStore) {
    bring_back(store);
    close_the_window(store);
}

#[test]
fn a_tab_brought_back_while_sync_links_its_profile_stays_off_the_list() {
    let pair = Pair::new();
    let tab = pair.open_everywhere();
    clean(&pair.here.store, &tab);
    pair.settle();
    pair.here.engine.stop(false);
    let patch = ProfilePatch {
        sync_tabs: Some(false),
        ..ProfilePatch::default()
    };
    let profile = default_profile();
    let off = Action::UpdateProfile { profile, patch };
    pair.here.store.dispatch(off).unwrap();
    assert!(listed(&pair.here, &tab), "the clean-up is remembered");
    let (store, done) = (pair.here.store.clone(), AtomicBool::new(false));
    let topics = Interest::Topics(Topics::PROFILES);
    let _linking = pair.here.store.subscribe(topics, move |update| {
        let on = update.state.profiles[&default_profile()].sync_tabs;
        if on && !done.swap(true, Ordering::SeqCst) {
            bring_back_and_close_the_window(&store);
        }
    });
    let path = pstr(pair.folder.path());
    pair.here.engine.enter_phrase(&path, &pair.words).unwrap();
    pair.settle();
    let state = pair.here.store.snapshot();
    assert!(state.closed.cleaned_tabs.is_empty(), "it was brought back");
    assert!(!listed(&pair.here, &tab), "the finished sync put it back");
}

#[test]
fn undo_while_sync_is_off_counts_once_it_is_on_again() {
    let pair = Pair::new();
    let tab = pair.open_everywhere();
    clean(&pair.here.store, &tab);
    pair.settle();
    pair.here.engine.stop(false);
    assert!(listed(&pair.here, &tab), "the clean-up is remembered");
    bring_back_and_close_the_window(&pair.here.store);
    assert!(!listed(&pair.here, &tab), "Undo counts while sync is off");
    let home = Some("file:///home.html");
    open_win(&pair.here.store, &default_profile(), home);
    let path = pstr(pair.folder.path());
    pair.here.engine.enter_phrase(&path, &pair.words).unwrap();
    pair.settle();
    assert!(holds(&pair.here, &tab) && holds(&pair.there, &tab));
}

fn keys_of_the_page(m: &Mac) -> Vec<String> {
    let state = m.store.snapshot();
    let tabs = state.tabs.values().filter(|t| t.url == PAGE);
    let mut keys: Vec<String> = tabs.map(|t| t.pin_key().to_owned()).collect();
    keys.sort();
    keys
}

fn now() -> i64 {
    ardia_state::store::now_ms()
}

#[test]
fn a_page_cleaned_long_ago_keeps_its_own_tab_while_joining_sync() {
    const DAY: i64 = 24 * 60 * 60 * 1000;
    for (age, joins) in [(8 * DAY, false), (DAY, true)] {
        let pair = Pair::new();
        let theirs = pair.open_everywhere();
        clean(&pair.here.store, &theirs);
        pair.settle();
        empty_recently_cleaned(&pair.here.store);
        pair.here.engine.away.with(|list| {
            list.remove(&default_profile(), theirs.as_str());
            list.add((default_profile(), theirs.to_string(), now() - age));
        });
        pair.here.engine.stop(false);
        let again = open_behind(&pair.here, &default_profile());
        let path = pstr(pair.folder.path());
        pair.here.engine.enter_phrase(&path, &pair.words).unwrap();
        pair.settle();
        let (theirs, again) = (theirs.to_string(), again.to_string());
        if joins {
            assert_eq!(keys_of_the_page(&pair.here), std::slice::from_ref(&theirs));
            assert_eq!(keys_of_the_page(&pair.there), [theirs]);
        } else {
            let mut both = [theirs, again.clone()];
            both.sort();
            assert_eq!(keys_of_the_page(&pair.here), [again]);
            assert_eq!(keys_of_the_page(&pair.there), both);
        }
    }
}

fn time_of(m: &Mac, tab: &TabId) -> Option<i64> {
    time_in(&m.engine, tab)
}

fn time_in(engine: &SyncEngine, tab: &TabId) -> Option<i64> {
    let time = engine.away.with(|list| {
        let times = list.times(&default_profile());
        times.and_then(|times| times.get(tab.as_str())).copied()
    });
    time.unwrap()
}

#[test]
fn all_of_sync_off_and_on_keeps_a_cleaned_tab_away() {
    let pair = Pair::new();
    let tab = pair.open_everywhere();
    clean(&pair.here.store, &tab);
    pair.settle();
    let cleaned_at = time_of(&pair.here, &tab);
    assert!(cleaned_at.is_some());
    pair.here.engine.stop(false);
    empty_recently_cleaned(&pair.here.store);
    let path = pstr(pair.folder.path());
    pair.here.engine.enter_phrase(&path, &pair.words).unwrap();
    pair.settle();
    pair.assert_only_there(&tab, "sync off and on");
    assert_eq!(time_of(&pair.here, &tab), cleaned_at);
}

#[test]
fn all_open_tabs_off_and_on_keeps_a_cleaned_tab_away() {
    let pair = Pair::new();
    let tab = pair.open_everywhere();
    clean(&pair.here.store, &tab);
    pair.settle();
    sync_open_tabs(&pair.here, &default_profile(), false);
    pair.settle();
    let state = pair.there.store.snapshot();
    let off = !state.profiles[&default_profile()].sync_tabs;
    assert!(off, "the switch reached the other device");
    empty_recently_cleaned(&pair.here.store);
    sync_open_tabs(&pair.here, &default_profile(), true);
    pair.settle();
    pair.assert_only_there(&tab, "All Open Tabs off and on");
}

#[test]
fn the_switch_arriving_from_another_computer_opens_nothing_cleaned_here() {
    let pair = Pair::new();
    let known = pair.open_everywhere();
    sync_open_tabs(&pair.here, &default_profile(), false);
    pair.settle();
    let never_synced = open_behind(&pair.here, &default_profile());
    for tab in [&known, &never_synced] {
        clean(&pair.here.store, tab);
    }
    pair.settle();
    empty_recently_cleaned(&pair.here.store);
    sync_open_tabs(&pair.there, &default_profile(), true);
    pair.settle();
    let state = pair.here.store.snapshot();
    let on = state.profiles[&default_profile()].sync_tabs;
    assert!(on, "the switch arrived from the other computer");
    pair.assert_only_there(&known, "the switch arrived");
    assert!(!holds(&pair.here, &never_synced) && !holds(&pair.there, &never_synced));
}

#[test]
fn a_profile_off_and_on_keeps_a_cleaned_tab_away() {
    let pair = Pair::new();
    let tab = pair.open_everywhere();
    clean(&pair.here.store, &tab);
    pair.settle();
    assert!(
        pair.here
            .engine
            .set_profile_synced(&default_profile(), false)
    );
    pair.settle();
    empty_recently_cleaned(&pair.here.store);
    assert!(
        pair.here
            .engine
            .set_profile_synced(&default_profile(), true)
    );
    pair.settle();
    pair.assert_only_there(&tab, "the profile's sync off and on");
}

#[test]
fn a_tab_deleted_elsewhere_stays_listed_for_now() {
    let pair = Pair::new();
    let tab = pair.open_everywhere();
    clean(&pair.here.store, &tab);
    pair.settle();
    assert!(listed(&pair.here, &tab), "the clean-up is remembered");
    let close = Action::CloseTabs {
        tabs: vec![tab.clone()],
        last_closes_window: false,
    };
    pair.there.store.dispatch(close).unwrap();
    pair.settle();
    assert!(!holds(&pair.there, &tab) && !holds(&pair.here, &tab));
    empty_recently_cleaned(&pair.here.store);
    pair.settle();
    assert!(listed(&pair.here, &tab), "Undo there could bring it back");
}

#[test]
fn a_deleted_profile_takes_its_list_along() {
    let pair = Pair::new();
    let work = create_profile(&pair.here.store, "Work");
    open_win(&pair.here.store, &work, Some("file:///work.html"));
    pair.settle();
    sync_open_tabs(&pair.here, &work, true);
    let tab = open_behind(&pair.here, &work);
    pair.settle();
    clean(&pair.here.store, &tab);
    pair.settle();
    assert!(listed(&pair.here, &tab), "the clean-up is remembered");
    del_profile(&pair.here.store, &work);
    pair.settle();
    assert!(!listed(&pair.here, &tab), "the profile is gone");
}

fn waiting_store(folder: &Path) -> TempDir {
    let fixtures = concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/src/store/fixtures/with-device"
    );
    let dir = tmp();
    for file in std::fs::read_dir(fixtures).unwrap().map(Result::unwrap) {
        std::fs::copy(file.path(), dir.path().join(file.file_name())).unwrap();
    }
    let path = dir.path().join(migrate::LEGACY_DOC);
    let mut doc: Value = serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
    doc["folder"] = json!(pstr(folder));
    std::fs::write(&path, serde_json::to_vec(&doc).unwrap()).unwrap();
    assert!(migrate::deferred(&RealFs, dir.path()), "waiting to move");
    dir
}

#[test]
fn a_sync_without_changes_saves_nothing() {
    let pair = Pair::new();
    let tab = pair.open_everywhere();
    clean(&pair.here.store, &tab);
    pair.settle();
    assert!(listed(&pair.here, &tab));
    let saved = || {
        let inner = pair.here.engine.inner.lock();
        inner.writer.head().unwrap().id
    };
    let before = saved();
    let _refused = refuse_writes_to(&pair.here.data.path().join(FILE));
    pair.here.cycles(2);
    assert!(pair.here.engine.away.save(), "the list was written again");
    assert!(saved() == before, "the saved document was written again");
}

struct UpdateLaunch {
    data: TempDir,
    folder: TempDir,
    store: Arc<BrowserStore>,
    tab: TabId,
    words: String,
}

const WEEK_AND_A_DAY: i64 = 8 * 24 * 60 * 60 * 1000;

fn launched_later(store: &BrowserStore, later: i64, name: &str) -> Arc<BrowserStore> {
    let saved: Value = serde_json::from_str(&store.snapshot().session_json()).unwrap();
    let options = LoadOptions {
        restore_session: Some(true),
        ..LoadOptions::default()
    };
    let (session, _) = session_from_doc(saved.as_object().unwrap().clone(), options);
    let state = BrowserState::from_session(session, now() + later);
    Arc::new(BrowserStore::in_memory(state, IdGen::with_launch(name)))
}

fn first_launch_after_the_update(later: i64) -> UpdateLaunch {
    let (data, folder, store) = (tmp(), tmp(), fresh_store("before-the-update"));
    let window = open_win(&store, &default_profile(), Some("file:///home.html"));
    let engine = open_engine(data.path(), store.clone(), "before-the-update");
    engine.turn_on(&pstr(folder.path())).unwrap();
    let words = engine.recovery_words().unwrap().join(" ");
    engine.run_cycle_now(false, false);
    switch_open_tabs(&store, &engine, &default_profile(), true);
    let tab = NewTab {
        url: Some(PAGE.into()),
        background: true,
        ..NewTab::default()
    };
    let opened = store.dispatch(Action::NewTab { window, tab }).unwrap();
    let tab = opened.tab.unwrap();
    engine.run_cycle_now(false, false);
    clean(&store, &tab);
    engine.run_cycle_now(false, false);
    engine.shutdown_by(Instant::now() + Duration::from_secs(20));
    drop(engine);
    for name in [FILE.to_owned(), format!("{FILE}.bak")] {
        let _ = std::fs::remove_file(data.path().join(name));
    }
    UpdateLaunch {
        data,
        folder,
        store: launched_later(&store, later, "after-the-update"),
        tab,
        words,
    }
}

fn open_in(store: &BrowserStore, tab: &TabId) -> bool {
    let state = store.snapshot();
    state.tabs.values().any(|t| t.pin_key() == tab.as_str())
}

fn lose_the_key(dir: &Path) {
    let device = stored_doc(dir)["deviceId"].as_str().unwrap().to_owned();
    FileKeyStore::new(dir).delete(&device);
}

fn stored_time(dir: &Path, tab: &TabId) -> Option<i64> {
    let list = std::fs::read(dir.join(FILE)).ok()?;
    let list: Value = serde_json::from_slice(&list).unwrap();
    list["profiles"]["default"][tab.as_str()].as_i64()
}

#[test]
fn entries_that_aged_out_are_saved_as_soon_as_sync_has_loaded() {
    let _quiet = ardia_telemetry::test_client::quiet_unless_counting();
    for locked in [false, true] {
        let after = first_launch_after_the_update(WEEK_AND_A_DAY);
        assert_eq!(after.store.snapshot().closed.away_since_load.len(), 1);
        let dir = after.data.path();
        assert_eq!(stored_time(dir, &after.tab), None);
        if locked {
            lose_the_key(dir);
        }
        let engine = open_engine(dir, after.store, "after-the-update");
        let state = engine.published().status.state;
        assert_eq!(state == SyncState::Locked, locked);
        assert!(stored_time(dir, &after.tab).is_some(), "locked: {locked}");
    }
}

#[test]
fn entries_noted_at_launch_survive_a_failed_save() {
    let _quiet = ardia_telemetry::test_client::quiet_unless_counting();
    let after = first_launch_after_the_update(0);
    let dir = after.data.path();
    let refused = refuse_writes_to(&dir.join(FILE));
    let engine = open_engine(dir, after.store.clone(), "after-the-update");
    engine.run_cycle_now(false, false);
    assert_eq!(engine.published().status.state, SyncState::Updated);
    assert!(!open_in(&after.store, &after.tab), "kept away from memory");
    assert_eq!(stored_time(dir, &after.tab), None, "the disk refused it");
    drop(refused);
    empty_recently_cleaned(&after.store);
    engine.run_cycle_now(false, false);
    assert!(
        stored_time(dir, &after.tab).is_some(),
        "the next save has it"
    );
}

#[test]
fn a_large_clean_up_while_sync_is_locked_keeps_older_tabs_away() {
    let _quiet = ardia_telemetry::test_client::quiet_unless_counting();
    let after = first_launch_after_the_update(0);
    let (dir, store) = (after.data.path(), &after.store);
    lose_the_key(dir);
    let engine = open_engine(dir, store.clone(), "after-the-update");
    assert_eq!(engine.published().status.state, SyncState::Locked);
    let cleaned_at = store.snapshot().closed.cleaned_tabs[0].closed_at;
    assert_eq!(stored_time(dir, &after.tab), Some(cleaned_at));
    let window = store.snapshot().window_order[0].clone();
    let open = |n: i32| {
        let tab = NewTab {
            url: Some(format!("https://many{n}.example/")),
            background: true,
            ..NewTab::default()
        };
        let window = window.clone();
        let opened = store.dispatch(Action::NewTab { window, tab }).unwrap();
        opened.tab.unwrap()
    };
    let tabs: Vec<TabId> = (0..101).map(open).collect();
    store.dispatch(Action::CleanUpTabs { tabs }).unwrap();
    let state = store.snapshot();
    let mut listed = state.closed.cleaned_tabs.iter();
    assert!(!listed.any(|c| c.tab.url == PAGE), "it was pushed out");
    let folder = pstr(after.folder.path());
    engine.enter_phrase(&folder, &after.words).unwrap();
    for _ in 0..4 {
        engine.run_cycle_now(false, false);
    }
    assert_eq!(engine.published().status.state, SyncState::Updated);
    assert!(!open_in(store, &after.tab), "the older tab came back");
}

#[test]
fn noting_what_is_already_known_never_tries_to_save() {
    let _quiet = ardia_telemetry::test_client::quiet_unless_counting();
    let after = first_launch_after_the_update(0);
    let dir = after.data.path();
    let first = open_engine(dir, after.store.clone(), "first");
    first.run_cycle_now(false, false);
    first.shutdown_by(Instant::now() + Duration::from_secs(20));
    drop(first);
    assert!(stored_time(dir, &after.tab).is_some());
    let _refused = refuse_writes_to(&dir.join(FILE));
    let engine = open_engine(dir, after.store, "second");
    engine.run_cycle_now(false, false);
    assert!(
        engine.away.save(),
        "it went on to save, though nothing was new"
    );
}

fn park(store: &BrowserStore, tab: &TabId) {
    let mut next = (*store.snapshot()).clone();
    let mut pin = json!(next.closed.cleaned_tabs[0].tab);
    pin["id"] = json!(tab.as_str());
    let pins = json!({ "tabs": [pin], "groups": [] });
    let pins = serde_json::from_value(pins).unwrap();
    let saved = Arc::make_mut(&mut next.persisted);
    saved.parked_pins.insert(default_profile(), pins);
    store.replace(next);
}

fn listed_at_a_locked_launch(change: impl FnOnce(&UpdateLaunch)) -> bool {
    let after = first_launch_after_the_update(0);
    change(&after);
    assert_eq!(after.store.snapshot().closed.cleaned_tabs.len(), 1);
    let dir = after.data.path();
    lose_the_key(dir);
    let _engine = open_engine(dir, after.store, "locked");
    stored_time(dir, &after.tab).is_some()
}

#[test]
fn a_tab_open_or_parked_at_launch_is_not_noted_from_an_older_entry() {
    let _quiet = ardia_telemetry::test_client::quiet_unless_counting();
    assert!(listed_at_a_locked_launch(|_| {}));
    let open_again = listed_at_a_locked_launch(|after| {
        let older = after.store.snapshot().closed.cleaned_tabs[0].clone();
        let id = older.id.clone();
        let restore = Action::RestoreClosed { id, window: None };
        after.store.dispatch(restore).unwrap();
        assert!(open_in(&after.store, &after.tab));
        let mut next = (*after.store.snapshot()).clone();
        assert!(next.closed.cleaned_tabs.is_empty(), "restored");
        Arc::make_mut(&mut next.closed).cleaned_tabs.push(older);
        after.store.replace(next);
    });
    assert!(!open_again, "its tab is open");
    let parked = listed_at_a_locked_launch(|after| {
        park(&after.store, &after.tab);
    });
    assert!(!parked, "its pin is parked");
}

fn opens_again_after(
    locked: bool,
    back: impl FnOnce(&BrowserStore, &TabId),
    gone_again: impl FnOnce(&BrowserStore),
) {
    let pair = Pair::new();
    let tab = pair.open_everywhere();
    clean(&pair.here.store, &tab);
    pair.settle();
    let deadline = Instant::now() + Duration::from_secs(20);
    pair.here.engine.shutdown_by(deadline);
    let data = pair.here.data.path();
    if locked {
        lose_the_key(data);
    }
    let store = launched_later(&pair.here.store, 0, "next-launch");
    let again = open_engine(data, store.clone(), &pair.here.name);
    let state = again.published().status.state;
    assert_eq!(state == SyncState::Locked, locked);
    back(&store, &tab);
    assert!(lists(&again, &tab), "the watcher hasn't started yet");
    again.schedule.lock().due = None;
    again.drop_open_cleaned_tabs();
    assert!(!lists(&again, &tab), "it is here again");
    assert!(again.schedule.lock().due.is_some(), "a sync is asked for");
    gone_again(&store);
    if locked {
        let path = pstr(pair.folder.path());
        again.enter_phrase(&path, &pair.words).unwrap();
    }
    for _ in 0..4 {
        pair.there.cycles(1);
        again.run_cycle_now(false, false);
    }
    assert!(holds(&pair.there, &tab), "still open there");
    assert!(open_in(&store, &tab), "it opens here again");
}

fn close_and_open_a_new_window(store: &BrowserStore) {
    close_the_window(store);
    open_win(store, &default_profile(), Some("file:///home.html"));
}

#[test]
fn a_tab_restored_before_the_watcher_started_leaves_the_list() {
    opens_again_after(
        false,
        |store, _| bring_back(store),
        close_and_open_a_new_window,
    );
}

#[test]
fn a_tab_restored_before_the_watcher_started_while_locked_leaves_the_list() {
    opens_again_after(
        true,
        |store, _| bring_back(store),
        close_and_open_a_new_window,
    );
}

#[test]
fn a_pin_parked_before_the_watcher_started_leaves_the_list() {
    let unpark = |store: &BrowserStore| {
        let mut next = (*store.snapshot()).clone();
        Arc::make_mut(&mut next.persisted).parked_pins.clear();
        Arc::make_mut(&mut next.closed).cleaned_tabs.clear();
        store.replace(next);
    };
    opens_again_after(false, park, unpark);
}

#[test]
fn a_cleaned_tab_that_is_not_open_stays_listed_when_the_watcher_starts() {
    let pair = Pair::new();
    let tab = pair.open_everywhere();
    clean(&pair.here.store, &tab);
    pair.settle();
    let _refused = refuse_writes_to(&pair.here.data.path().join(FILE));
    pair.here.engine.drop_open_cleaned_tabs();
    assert!(listed(&pair.here, &tab), "nothing changed, nothing written");
}

#[test]
fn a_tab_cleaned_while_sync_was_off_stays_away_when_it_is_turned_on_weeks_later() {
    let pair = Pair::new();
    let tab = pair.open_everywhere();
    pair.here.engine.stop(false);
    clean(&pair.here.store, &tab);
    assert!(
        !listed(&pair.here, &tab),
        "nothing is noted while it is off"
    );
    let deadline = Instant::now() + Duration::from_secs(20);
    pair.here.engine.shutdown_by(deadline);
    let store = launched_later(&pair.here.store, WEEK_AND_A_DAY, "weeks-later");
    assert_eq!(store.snapshot().closed.away_since_load.len(), 1);
    let data = pair.here.data.path();
    let again = open_engine(data, store.clone(), &pair.here.name);
    assert!(!again.enabled(), "sync is still off");
    let path = pstr(pair.folder.path());
    again.enter_phrase(&path, &pair.words).unwrap();
    for _ in 0..4 {
        pair.there.cycles(1);
        again.run_cycle_now(false, false);
    }
    assert!(holds(&pair.there, &tab), "still open there");
    assert!(!open_in(&store, &tab), "open again here");
}

#[test]
fn opening_and_closing_a_tab_never_waits_for_a_running_sync() {
    let m = mac("not-waiting");
    let window = open_win(&m.store, &default_profile(), None);
    let before = m.store.read(BrowserState::tab_diff_snapshot);
    let tab = NewTab {
        url: Some(PAGE.into()),
        ..NewTab::default()
    };
    let tab = m
        .store
        .dispatch(Action::NewTab { window, tab })
        .unwrap()
        .tab;
    let opened = m.store.read(BrowserState::tab_diff_snapshot);
    let close = Action::CloseTabs {
        tabs: vec![tab.unwrap()],
        last_closes_window: false,
    };
    m.store.dispatch(close).unwrap();
    let closed = m.store.read(BrowserState::tab_diff_snapshot);
    assert_eq!(closed.closed.tabs.len(), 1, "a close by hand is listed");
    let engine = m.engine.clone();
    let (done, finished) = std::sync::mpsc::channel();
    let running_sync = m.engine.doc.lock();
    let watcher = std::thread::spawn(move || {
        for (prev, next) in [(&before, &opened), (&opened, &closed)] {
            engine.record_open_tab_closes(&closed_open_tabs(prev, next, false));
            engine.note_cleaned_tabs(prev, next);
        }
        done.send(()).unwrap();
    });
    let in_time = finished.recv_timeout(Duration::from_secs(5)).is_ok();
    drop(running_sync);
    watcher.join().unwrap();
    assert!(in_time, "the store watcher waited for the sync document");
}

#[test]
fn switching_sync_off_before_the_old_file_has_moved_leaves_the_list_alone() {
    let _quiet = ardia_telemetry::test_client::quiet_unless_counting();
    let folder = tmp();
    let dir = waiting_store(folder.path());
    let list = br#"{"v":1,"profiles":{"default":{"cleaned":7}}}"#;
    std::fs::write(dir.path().join(FILE), list).unwrap();
    let keys = Arc::new(FileKeyStore::new(dir.path()));
    let stop = [SyncChoice::Stop];
    let browser = fresh_store("stopping");
    let fs = Arc::new(RealFs);
    assert!(write_choices_on(
        &browser,
        keys,
        fs,
        dir.path(),
        &stop,
        false
    ));
    assert_eq!(stored_doc(dir.path())["enabled"], json!(false));
    assert_eq!(std::fs::read(dir.path().join(FILE)).unwrap(), list);
}
