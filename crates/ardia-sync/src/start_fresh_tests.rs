use std::sync::Arc;
use std::time::{Duration, Instant};

use ardia_state::actions::{Action, NewTab, ProfilePatch};
use ardia_state::ids::IdGen;
use ardia_state::persistence::session::{LoadOptions, session_from_doc};
use ardia_state::settings::SettingsPatch;
use ardia_state::{BrowserState, BrowserStore, ProfileId};
use serde_json::Value;
use tempfile::TempDir;

use crate::rebase_tests::{create_profile, default_profile};
use crate::tabs_away::FILE;
use crate::tests::{Mac, fresh_store, mac, open_engine, open_win, tmp};

const HOME: &str = "file:///home.html";
const LEFT: [&str; 3] = ["left0", "left1", "left2"];
const OPEN: [&str; 2] = ["open0", "open1"];

struct Two {
    _folder: TempDir,
    path: String,
    words: String,
    here: Mac,
    there: Mac,
}

fn page(name: &str) -> String {
    format!("https://{name}.example/")
}

fn open(m: &Mac, names: &[&str]) {
    open_as(m, &default_profile(), names);
}

fn open_as(m: &Mac, profile: &ProfileId, names: &[&str]) {
    let state = m.store.snapshot();
    let window = state.main_window_for(Some(profile)).cloned().unwrap();
    for name in names {
        let tab = NewTab {
            url: Some(page(name)),
            background: true,
            ..NewTab::default()
        };
        let window = window.clone();
        m.store.dispatch(Action::NewTab { window, tab }).unwrap();
    }
}

fn copies(m: &Mac, names: &[&str]) -> Vec<usize> {
    let state = m.store.snapshot();
    let count = |name: &&str| state.tabs.values().filter(|t| t.url == page(name)).count();
    names.iter().map(count).collect()
}

fn sync_open_tabs(m: &Mac, profile: &ProfileId, on: bool) {
    let patch = ProfilePatch {
        sync_tabs: Some(on),
        ..ProfilePatch::default()
    };
    let update = Action::UpdateProfile {
        profile: profile.clone(),
        patch,
    };
    m.store.dispatch(update).unwrap();
    let switched = m.engine.set_open_tabs_synced(profile, on);
    assert!(switched, "All Open Tabs: {on}");
}

fn restore_at_start(store: &BrowserStore, on: bool) {
    let patch = SettingsPatch::new().set("restoreSession", on);
    let from_sync = false;
    let update = Action::UpdateSettings { patch, from_sync };
    store.dispatch(update).unwrap();
}

fn loaded(session: &str) -> BrowserState {
    let saved: Value = serde_json::from_str(session).unwrap();
    let saved = saved.as_object().unwrap().clone();
    let (data, _) = session_from_doc(saved, LoadOptions::default());
    BrowserState::from_session(data, ardia_state::store::now_ms())
}

impl Two {
    fn new() -> Two {
        let (folder, here, there) = (tmp(), mac("fresh-here"), mac("fresh-there"));
        for m in [&here, &there] {
            open_win(&m.store, &default_profile(), Some(HOME));
        }
        let path = here.turn_on_dir(folder.path());
        sync_open_tabs(&here, &default_profile(), true);
        here.cycles(2);
        let words = here.words();
        there.engine.enter_phrase(&path, &words).unwrap();
        let two = Two {
            _folder: folder,
            path,
            words,
            here,
            there,
        };
        two.settle();
        two
    }

    fn after_a_fresh_start() -> Two {
        let mut two = Two::new();
        open(&two.here, &LEFT);
        two.settle();
        assert_eq!(copies(&two.there, &LEFT), [1; 3], "they arrived there");
        two.start_fresh();
        two.settle();
        two.assert_left_out("after the fresh start");
        two
    }

    fn settle(&self) {
        for _ in 0..4 {
            self.there.cycles(1);
            self.here.cycles(1);
        }
    }

    fn start_with(&mut self, store: Arc<BrowserStore>) {
        let deadline = Instant::now() + Duration::from_secs(20);
        let closed = self.here.engine.shutdown_by(deadline);
        assert!(closed.finished && closed.succeeded, "a clean quit");
        self.here.store = store;
        self.here.engine = open_engine(
            self.here.data.path(),
            self.here.store.clone(),
            &self.here.name,
        );
        open_win(&self.here.store, &default_profile(), Some(HOME));
    }

    fn start_from_the_session_before(&mut self, restores: bool) {
        restore_at_start(&self.here.store, restores);
        let before = self.here.store.snapshot().session_json();
        restore_at_start(&self.here.store, false);
        self.start_fresh();
        let state = loaded(&before);
        let ids = IdGen::with_launch("after-the-crash");
        self.start_with(Arc::new(BrowserStore::in_memory(state, ids)));
    }

    fn listed(&self, profile: &ProfileId) -> usize {
        let keys = self.here.engine.tabs_away().if_loaded(|list| {
            let times = list.times(profile);
            times.map_or(0, |times| times.len())
        });
        keys.expect("the list was read")
    }

    fn start_fresh(&mut self) {
        restore_at_start(&self.here.store, false);
        let state = loaded(&self.here.store.snapshot().session_json());
        let ids = IdGen::with_launch("fresh-again");
        let store = Arc::new(BrowserStore::in_memory(state, ids));
        restore_at_start(&store, true);
        self.start_with(store);
    }

    fn assert_left_out(&self, when: &str) {
        assert_eq!(copies(&self.here, &LEFT), [0; 3], "{when}: away here");
        assert_eq!(copies(&self.there, &LEFT), [1; 3], "{when}: open there");
    }
}

#[test]
fn a_tab_opened_elsewhere_that_arrives_late_opens_here() {
    let mut two = Two::after_a_fresh_start();
    open(&two.there, &["late"]);
    two.start_fresh();
    for _ in 0..3 {
        two.here.cycles(1);
    }
    assert_eq!(copies(&two.here, &["late"]), [0], "it hasn't arrived");
    two.settle();
    assert_eq!(copies(&two.here, &["late"]), [1], "it opens here");
    two.assert_left_out("the late tab changes nothing else");
}

#[test]
fn after_a_lost_session_open_tabs_come_back_and_left_out_ones_stay_away() {
    let mut two = Two::after_a_fresh_start();
    open(&two.here, &OPEN);
    two.settle();
    two.start_with(fresh_store("fresh-lost"));
    two.settle();
    assert_eq!(copies(&two.here, &OPEN), [1; 2], "they come back");
    assert_eq!(
        copies(&two.there, &OPEN),
        [1; 2],
        "nothing was closed there"
    );
    two.assert_left_out("after the lost session");
}

#[test]
fn after_all_open_tabs_off_and_on_left_out_tabs_stay_away() {
    let two = Two::after_a_fresh_start();
    open(&two.here, &OPEN);
    two.settle();
    sync_open_tabs(&two.here, &default_profile(), false);
    two.settle();
    sync_open_tabs(&two.here, &default_profile(), true);
    two.settle();
    assert_eq!(copies(&two.here, &OPEN), [1; 2], "open tabs stay open");
    assert_eq!(copies(&two.there, &OPEN), [1; 2], "there too");
    two.assert_left_out("after off and on");
}

#[test]
fn after_setting_sync_up_again_left_out_tabs_stay_away() {
    let two = Two::after_a_fresh_start();
    open(&two.here, &OPEN);
    two.settle();
    two.here.engine.stop(false);
    let again = two.here.engine.enter_phrase(&two.path, &two.words);
    assert!(again.is_ok(), "sync is set up again");
    two.settle();
    assert_eq!(copies(&two.here, &OPEN), [1; 2], "open tabs stay open");
    assert_eq!(copies(&two.there, &OPEN), [1; 2], "there too");
    two.assert_left_out("after a new setup");
}

#[test]
fn a_second_profile_keeps_its_left_out_tabs_away_also_after_a_lost_session() {
    let mut two = Two::new();
    let work = create_profile(&two.here.store, "Work");
    open_win(&two.here.store, &work, Some(HOME));
    two.settle();
    sync_open_tabs(&two.here, &work, true);
    open_as(&two.here, &work, &LEFT);
    two.settle();
    let sync_id = two.here.engine.doc.lock().profiles[work.as_str()]
        .sync_id
        .clone();

    two.start_fresh();
    open_win(&two.here.store, &work, Some(HOME));
    two.settle();
    assert_eq!(copies(&two.here, &LEFT), [0; 3], "after the fresh start");
    assert_eq!(two.listed(&work), 3, "on the second profile's list");

    two.start_with(fresh_store("fresh-lost-work"));
    two.settle();
    let state = two.here.store.snapshot();
    assert!(!state.profiles.contains_key(&work), "the session lost it");
    let added = two.here.engine.add_remote_profile(&sync_id);
    assert_eq!(added, Some(work.clone()), "added back");
    open_win(&two.here.store, &work, Some(HOME));
    two.settle();
    assert_eq!(copies(&two.here, &LEFT), [0; 3], "after it was added back");
    assert_eq!(two.listed(&work), 3, "still on its list");
}

#[test]
fn a_crash_before_the_fresh_session_is_saved_closes_nothing() {
    let mut two = Two::new();
    open(&two.here, &LEFT);
    two.settle();
    two.start_from_the_session_before(true);
    two.settle();
    assert_eq!(copies(&two.here, &LEFT), [1; 3], "restored here");
    assert_eq!(copies(&two.there, &LEFT), [1; 3], "open there");
    assert_eq!(two.listed(&default_profile()), 0, "open tabs aren't listed");
}

#[test]
fn a_crash_before_the_fresh_session_is_saved_leaves_the_tabs_out_again() {
    let mut two = Two::new();
    open(&two.here, &LEFT);
    two.settle();
    two.start_from_the_session_before(false);
    two.settle();
    two.assert_left_out("after the crash and another fresh start");
}

#[test]
fn a_list_that_cannot_be_read_at_a_fresh_start_loses_no_tab_it_left_out() {
    let mut two = Two::new();
    open(&two.here, &LEFT);
    two.settle();
    let file = two.here.data.path().join(FILE);
    assert!(!file.exists(), "nothing was left out yet");
    std::fs::create_dir(&file).unwrap();
    two.start_fresh();
    open(&two.there, &["late"]);
    two.settle();
    two.assert_left_out("while the list can't be read");
    assert_eq!(
        copies(&two.here, &["late"]),
        [0],
        "nothing opens until then"
    );
    std::fs::remove_dir(&file).unwrap();
    two.settle();
    two.assert_left_out("once it can be read");
    assert_eq!(copies(&two.here, &["late"]), [1], "the late tab opens");
    assert_eq!(two.listed(&default_profile()), 3, "all are on the list");
    let saved: Value = serde_json::from_slice(&std::fs::read(&file).unwrap()).unwrap();
    let saved = saved["profiles"]["default"].as_object().unwrap();
    assert_eq!(saved.len(), 3, "and in the file");
}
