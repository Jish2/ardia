use std::sync::mpsc;

use super::*;
use crate::adapters::pinned::open_tabs::OPEN_TAB;
use crate::tab_lists;

const LONG: Duration = Duration::from_secs(20);

fn file_of(m: &Mac) -> std::path::PathBuf {
    m.data.path().join(FILE)
}

#[test]
fn a_damaged_file_never_keeps_sync_from_opening() {
    let _quiet = ardia_telemetry::test_client::quiet_unless_counting();
    let rubbish: [&[u8]; 5] = [
        b"",
        b"{",
        br#"{"v":1,"profiles":["default"]}"#,
        br#"{"v":1,"profiles":{"default":{"a":"soon"}}}"#,
        br#"{"v":9,"profiles":{"default":{"a":{"at":1}}}}"#,
    ];
    for bytes in rubbish {
        let folder = tmp();
        let dir = waiting_store(folder.path());
        std::fs::write(dir.path().join(FILE), bytes).unwrap();
        assert!(FileKeyStore::new(dir.path()).save(&[9u8; 32], "DEV"));
        for launch in ["moving", "moved"] {
            let store = fresh_store(launch);
            open_win(&store, &default_profile(), Some("file:///home.html"));
            let engine = open_engine(dir.path(), store, launch);
            engine.run_cycle_now(false, false);
            let (state, inner) = (engine.published().status.state, engine.inner.lock());
            let open = state != SyncState::Locked && !inner.writer.deferred();
            assert!(open && inner.writer.problem().is_none(), "{launch}");
            drop(inner);
            assert!(engine.enabled(), "{launch}");
            engine.shutdown_by(Instant::now() + LONG);
        }
    }
}

#[test]
fn while_the_file_cannot_be_read_no_missing_tab_opens_and_all_else_syncs() {
    let still_a_folder = |file: &Path| assert!(file.is_dir(), "it was left alone");
    without_the_list(|file| std::fs::create_dir(file).unwrap(), still_a_folder);
}

#[test]
fn a_file_with_a_higher_version_opens_no_missing_tab_and_stays_as_it_is() {
    let newer = br#"{ "v": 2, "profiles": { "default": { "a": 7 } } }"#;
    let same_bytes = |file: &Path| assert_eq!(std::fs::read(file).unwrap(), newer);
    without_the_list(|file| std::fs::write(file, newer).unwrap(), same_bytes);
}

fn without_the_list(block: impl Fn(&Path), assert_left_alone: impl Fn(&Path)) {
    let pair = Pair::new();
    let known = pair.open_everywhere();
    let cleaned_meanwhile = pair.open_everywhere();
    clean(&pair.here.store, &known);
    pair.settle();
    pair.here.engine.shutdown_by(Instant::now() + LONG);
    let saved = std::fs::read(file_of(&pair.here)).unwrap();
    std::fs::remove_file(file_of(&pair.here)).unwrap();
    block(&file_of(&pair.here));

    let store = launched_later(&pair.here.store, 0, "unreadable");
    empty_recently_cleaned(&store);
    let again = open_engine(pair.here.data.path(), store.clone(), &pair.here.name);
    let before = store.read(BrowserState::tab_diff_snapshot);
    clean(&store, &cleaned_meanwhile);
    again.note_cleaned_tabs(&before, &store.snapshot());
    empty_recently_cleaned(&store);
    let never_cleaned = open_behind(&pair.there, &default_profile());
    rename(&pair.there, &default_profile(), "Renamed there");
    let sync = || {
        for _ in 0..4 {
            pair.there.cycles(1);
            again.run_cycle_now(false, false);
        }
    };
    sync();
    assert_eq!(again.published().status.state, SyncState::Updated);
    assert_eq!(
        store.snapshot().profiles[&default_profile()].name,
        "Renamed there"
    );
    for tab in [&known, &cleaned_meanwhile, &never_cleaned] {
        assert!(!open_in(&store, tab), "opened without the list");
        assert!(holds(&pair.there, tab), "closed on the other device");
    }
    let taken_in = again.inner.lock().scopes.values().any(|scope| {
        let key = format!("{OPEN_TAB}{never_cleaned}");
        scope.base.contains_key(&key)
    });
    assert!(
        taken_in,
        "sync counts it as done, so nothing sends it again"
    );
    assert_left_alone(&file_of(&pair.here));

    if file_of(&pair.here).is_dir() {
        std::fs::remove_dir(file_of(&pair.here)).unwrap();
    }
    std::fs::write(file_of(&pair.here), saved).unwrap();
    sync();
    assert!(open_in(&store, &never_cleaned), "it opens now");
    assert!(!open_in(&store, &known) && !open_in(&store, &cleaned_meanwhile));
    for tab in [&known, &cleaned_meanwhile] {
        assert!(stored_time(pair.here.data.path(), tab).is_some());
    }
}

fn list_at_each_write(
    pair: &Pair,
    tab: &TabId,
    counts: impl Fn(&BrowserStore) -> bool + Send + Sync + 'static,
) -> Arc<Mutex<Vec<bool>>> {
    let written = Arc::new(Mutex::new(Vec::new()));
    let (seen, store) = (written.clone(), pair.here.store.clone());
    let (data, tab) = (pair.here.data.path().to_owned(), tab.clone());
    *pair.disk.before_writing.lock() = Some(Arc::new(move || {
        if counts(&store) {
            seen.lock().push(stored_time(&data, &tab).is_some());
        }
    }));
    written
}

#[test]
fn a_round_writes_the_list_before_it_saves_what_it_opened() {
    let pair = Pair::new();
    let cleaned = pair.open_everywhere();
    clean(&pair.here.store, &cleaned);
    pair.settle();
    let forgotten = pair.here.engine.away.with(|list| {
        list.remove(&default_profile(), cleaned.as_str());
    });
    assert!(forgotten.is_some() && pair.here.engine.away.save());
    assert_eq!(stored_time(pair.here.data.path(), &cleaned), None);
    let new = open_behind(&pair.there, &default_profile());
    pair.there.cycles(1);
    let opened = new.clone();
    let written = list_at_each_write(&pair, &cleaned, move |store| open_in(store, &opened));
    pair.here.cycles(1);
    assert!(holds(&pair.here, &new) && !holds(&pair.here, &cleaned));
    let written = std::mem::take(&mut *written.lock());
    assert!(!written.is_empty(), "the round saved what it opened");
    assert!(!written.contains(&false), "saved before the list was");
}

#[test]
fn a_list_that_was_not_read_yet_keeps_every_missing_tab_away() {
    let pair = Pair::new();
    let engine = &pair.here.engine;
    engine.shutdown_by(Instant::now() + LONG);
    let store = launched_later(&pair.here.store, 0, "not-read");
    let again = open_engine(pair.here.data.path(), store, &pair.here.name);
    let inner = again.inner.lock();
    let cx = again.context(&inner, "device", None);
    let kept = || tab_lists::kept_away(&cx, &default_profile(), ["a", "b"].into_iter());
    assert_eq!(kept().len(), 2, "not read yet");
    assert!(cx.away.with(|_| ()).is_some());
    assert_eq!(kept().len(), 0, "read, and neither is on it");
}

struct Apart {
    pair: Pair,
    open: TabId,
    cleaned: TabId,
}

impl Apart {
    fn new() -> Apart {
        let pair = Pair::new();
        let open = pair.open_everywhere();
        let cleaned = pair.open_everywhere();
        clean(&pair.here.store, &cleaned);
        pair.settle();
        empty_recently_cleaned(&pair.here.store);
        Apart {
            pair,
            open,
            cleaned,
        }
    }

    fn close_the_open_one(&self) {
        close_the_window(&self.pair.here.store);
        let home = Some("file:///home.html");
        open_win(&self.pair.here.store, &default_profile(), home);
        assert!(!holds(&self.pair.here, &self.open));
    }

    fn start_with_an_empty_session(&self) -> (Arc<BrowserStore>, Arc<SyncEngine>) {
        let store = fresh_store("empty-session");
        open_win(&store, &default_profile(), Some("file:///home.html"));
        let (data, name) = (self.pair.here.data.path(), &self.pair.here.name);
        (store.clone(), open_engine(data, store, name))
    }

    fn sync_with(&self, engine: &SyncEngine) {
        for _ in 0..4 {
            self.pair.there.cycles(1);
            engine.run_cycle_now(false, false);
        }
    }

    fn assert_as_it_was(&self, store: &BrowserStore, when: &str) {
        assert!(open_in(store, &self.open), "{when}: the open tab is back");
        assert!(
            !open_in(store, &self.cleaned),
            "{when}: the cleaned one too"
        );
        assert!(holds(&self.pair.there, &self.open), "{when}");
        assert!(holds(&self.pair.there, &self.cleaned), "{when}");
    }
}

#[test]
fn after_a_lost_session_the_open_tabs_come_back_and_the_cleaned_ones_do_not() {
    let apart = Apart::new();
    apart.pair.here.engine.shutdown_by(Instant::now() + LONG);
    let (store, engine) = apart.start_with_an_empty_session();
    apart.sync_with(&engine);
    apart.assert_as_it_was(&store, "the session was lost");
}

#[test]
fn a_lost_session_keeps_the_list_of_a_profile_that_is_added_back() {
    let pair = Pair::new();
    let (here, home) = (&pair.here, Some("file:///home.html"));
    let work = create_profile(&here.store, "Work");
    open_win(&here.store, &work, home);
    pair.settle();
    sync_open_tabs(here, &work, true);
    let open = open_behind(here, &work);
    let cleaned = open_behind(here, &work);
    pair.settle();
    clean(&here.store, &cleaned);
    pair.settle();
    let sync_id = sync_id_of(here, &work);
    here.engine.shutdown_by(Instant::now() + LONG);
    let store = fresh_store("empty-session");
    open_win(&store, &default_profile(), home);
    let engine = open_engine(here.data.path(), store.clone(), &here.name);
    let sync = || {
        for _ in 0..4 {
            pair.there.cycles(1);
            engine.run_cycle_now(false, false);
        }
    };
    sync();
    assert!(!store.snapshot().profiles.contains_key(&work));
    assert_eq!(engine.add_remote_profile(&sync_id), Some(work.clone()));
    open_win(&store, &work, home);
    sync();
    assert!(open_in(&store, &open), "the open tab is back");
    assert!(!open_in(&store, &cleaned), "the cleaned one too");
}

#[test]
fn a_file_that_cannot_be_read_or_written_wakes_nothing_while_sync_is_off() {
    let (pair, _) = cleaned_just_before_a_quit();
    let engine = &pair.here.engine;
    engine.stop(false);
    let _refused = refuse_writes_to(&file_of(&pair.here));
    engine
        .away
        .cleaned([(default_profile(), "new".to_owned(), 1)]);
    engine.schedule.lock().due = None;
    engine.run_cycle_now(false, false);
    assert!(!engine.away.save(), "it is still waiting to be written");
    assert_eq!(engine.schedule.lock().due, None);
}

#[test]
fn after_open_tabs_off_and_on_the_open_tabs_come_back_and_the_cleaned_ones_do_not() {
    let apart = Apart::new();
    let here = &apart.pair.here;
    sync_open_tabs(here, &default_profile(), false);
    apart.pair.settle();
    apart.close_the_open_one();
    sync_open_tabs(here, &default_profile(), true);
    apart.pair.settle();
    apart.assert_as_it_was(&here.store, "All Open Tabs off and on");
}

#[test]
fn after_a_new_setup_the_open_tabs_come_back_and_the_cleaned_ones_do_not() {
    let path = |apart: &Apart| pstr(apart.pair.folder.path());
    let apart = Apart::new();
    let here = &apart.pair.here;
    here.engine.stop(false);
    apart.close_the_open_one();
    let words = &apart.pair.words;
    here.engine.enter_phrase(&path(&apart), words).unwrap();
    apart.pair.settle();
    apart.assert_as_it_was(&here.store, "sync off and set up again");

    let apart = Apart::new();
    let here = &apart.pair.here;
    here.engine.shutdown_by(Instant::now() + LONG);
    let data = here.data.path();
    std::fs::remove_dir_all(data.join("sync")).unwrap();
    let old = data.join("sync.json");
    if old.exists() {
        std::fs::remove_file(old).unwrap();
    }
    let (store, engine) = apart.start_with_an_empty_session();
    assert!(!engine.enabled(), "sync's own data is gone");
    let words = &apart.pair.words;
    engine.enter_phrase(&path(&apart), words).unwrap();
    apart.sync_with(&engine);
    apart.assert_as_it_was(&store, "sync's own data was deleted");
}

#[test]
fn turning_sync_off_leaves_the_file_byte_for_byte() {
    for delete_data in [false, true] {
        let apart = Apart::new();
        let here = &apart.pair.here;
        let before = std::fs::read(file_of(here)).unwrap();
        here.engine.stop(delete_data);
        here.engine.run_cycle_now(false, false);
        assert!(!here.engine.enabled());
        assert_eq!(std::fs::read(file_of(here)).unwrap(), before);
    }
}

#[test]
fn a_clean_up_while_locked_is_on_disk_without_a_quit() {
    let pair = Pair::new();
    let tab = pair.open_everywhere();
    pair.here.engine.shutdown_by(Instant::now() + LONG);
    let data = pair.here.data.path();
    lose_the_key(data);
    let store = launched_later(&pair.here.store, 0, "locked");
    let engine = open_engine(data, store.clone(), &pair.here.name);
    assert_eq!(engine.published().status.state, SyncState::Locked);
    engine.schedule.lock().due = None;
    let before = store.read(BrowserState::tab_diff_snapshot);
    clean(&store, &tab);
    engine.note_cleaned_tabs(&before, &store.snapshot());
    assert!(engine.schedule.lock().due.is_some(), "a save is asked for");
    engine.run_cycle_now(false, false);
    assert_eq!(engine.published().status.state, SyncState::Locked);
    assert!(stored_time(data, &tab).is_some());
}

fn cleaned_just_before_a_quit() -> (Pair, TabId) {
    let pair = Pair::new();
    let tab = pair.open_everywhere();
    clean(&pair.here.store, &tab);
    assert_eq!(stored_time(pair.here.data.path(), &tab), None);
    (pair, tab)
}

#[test]
fn a_quit_right_after_a_clean_up_saves_the_list() {
    let (pair, tab) = cleaned_just_before_a_quit();
    pair.here
        .engine
        .doc
        .lock()
        .extra
        .insert("changed".into(), json!(true));
    let written = list_at_each_write(&pair, &tab, |_| true);
    let settled = pair.here.engine.shutdown_by(Instant::now() + LONG);
    assert!(settled.finished && settled.succeeded);
    let written = std::mem::take(&mut *written.lock());
    assert!(!written.is_empty(), "the document was saved");
    assert!(!written.contains(&true), "the list came before it");
    assert!(stored_time(pair.here.data.path(), &tab).is_some());
}

#[test]
fn a_quit_without_changes_writes_no_list() {
    let (pair, _) = cleaned_just_before_a_quit();
    pair.settle();
    let _refused = refuse_writes_to(&file_of(&pair.here));
    let before = std::fs::metadata(file_of(&pair.here)).unwrap();
    pair.here.engine.shutdown_by(Instant::now() + LONG);
    assert!(pair.here.engine.away.save(), "nothing was left to write");
    let after = std::fs::metadata(file_of(&pair.here)).unwrap();
    assert_eq!(before.modified().unwrap(), after.modified().unwrap());
}

#[test]
fn a_quit_whose_time_is_over_skips_the_list() {
    let (pair, tab) = cleaned_just_before_a_quit();
    pair.here.engine.shutdown_by(Instant::now());
    assert_eq!(stored_time(pair.here.data.path(), &tab), None);
}

#[test]
fn a_quit_on_a_slow_disk_saves_the_document_first_and_ends_in_time() {
    let (pair, tab) = cleaned_just_before_a_quit();
    let engine = pair.here.engine.clone();
    let marker = "savedBeforeTheList";
    engine.doc.lock().extra.insert(marker.into(), json!(true));
    let (writing, started) = mpsc::channel();
    let (release, released) = mpsc::channel::<()>();
    let slow = std::thread::spawn({
        let engine = engine.clone();
        move || {
            engine.away.with(|_| {
                writing.send(()).unwrap();
                released.recv().unwrap();
            })
        }
    });
    started.recv().unwrap();
    let limit = Duration::from_secs(3);
    let began = Instant::now();
    let settled = engine.shutdown_by(began + limit);
    assert!(!settled.finished, "the folder isn't free yet");
    let took = began.elapsed();
    let data = pair.here.data.path();
    assert_eq!(stored_doc(data)[marker], json!(true), "the document");
    assert_eq!(stored_time(data, &tab), None, "the list had no time left");
    assert!(
        took < limit + LONG,
        "the quit waited for the disk: {took:?}"
    );
    release.send(()).unwrap();
    slow.join().unwrap();
}

#[test]
fn noting_a_clean_up_never_waits_for_a_slow_disk() {
    let pair = Pair::new();
    let tab = pair.open_everywhere();
    let engine = pair.here.engine.clone();
    let (done, finished) = mpsc::channel();
    let noting = pair.here.engine.away.with(|_| {
        let before = pair.here.store.read(BrowserState::tab_diff_snapshot);
        clean(&pair.here.store, &tab);
        let after = pair.here.store.snapshot();
        let noting = std::thread::spawn(move || {
            engine.note_cleaned_tabs(&before, &after);
            engine.drop_open_cleaned_tabs();
            done.send(()).unwrap();
        });
        let in_time = finished.recv_timeout(LONG).is_ok();
        assert!(in_time, "the main thread waited for the list");
        noting
    });
    noting.unwrap().join().unwrap();
    assert!(listed(&pair.here, &tab));
}
