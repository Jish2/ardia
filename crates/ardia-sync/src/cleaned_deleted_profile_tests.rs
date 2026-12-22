use ardia_state::sync::ProfileLink;

use super::*;
use crate::crash_tests::copy_tree;
use crate::rebase_tests::{pin_urls, pinned_set, retired_has};

const LONG: Duration = Duration::from_secs(20);

struct OffWithTwoLists {
    m: Mac,
    work: ProfileId,
}

impl OffWithTwoLists {
    fn new() -> OffWithTwoLists {
        let m = mac("deleted-profile");
        let home = Some("file:///home.html");
        open_win(&m.store, &default_profile(), home);
        let work = create_profile(&m.store, "Work");
        m.engine.away.cleaned([
            (default_profile(), "kept-tab".to_owned(), 1),
            (work.clone(), "work-tab".to_owned(), 2),
        ]);
        assert!(m.engine.away.save() && !m.engine.enabled());
        OffWithTwoLists { m, work }
    }

    fn file(&self) -> std::path::PathBuf {
        self.m.data.path().join(FILE)
    }

    fn saved(&self) -> String {
        std::fs::read_to_string(self.file()).unwrap()
    }

    fn assert_only_the_deleted_part_went(&self, before: &str) {
        let list: Value = serde_json::from_str(before).unwrap();
        let kept = format!(r#""default":{}"#, list["profiles"]["default"]);
        let after = self.saved();
        assert!(before.contains(&kept) && after.contains(&kept), "{after}");
        assert!(!after.contains("work-tab"), "{after}");
        assert!(!after.contains(self.work.as_str()), "{after}");
    }

    fn delete_and_quit_before_the_write(&self) {
        del_profile(&self.m.store, &self.work);
        self.m.engine.shutdown_by(Instant::now() + LONG);
        assert!(self.saved().contains("work-tab"), "not written yet");
        assert!(retired_has(&self.m.store, &self.work));
    }

    fn launch(&self, store: &Arc<BrowserStore>) -> Arc<SyncEngine> {
        let engine = open_engine(self.m.data.path(), store.clone(), &self.m.name);
        assert!(!engine.enabled(), "sync is off");
        engine
    }

    fn next_launch(&self, from: &BrowserStore, name: &str) -> Arc<BrowserStore> {
        let store = launched_later(from, 0, name);
        self.launch(&store).shutdown_by(Instant::now() + LONG);
        store
    }
}

#[test]
fn a_profile_deleted_while_sync_is_off_takes_its_part_of_the_file_along() {
    let off = OffWithTwoLists::new();
    let before = off.saved();
    let engine = &off.m.engine;
    del_profile(&off.m.store, &off.work);
    engine.schedule.lock().due = None;
    engine.note_deleted_profiles();
    assert!(engine.schedule.lock().due.is_some(), "a save is asked for");
    engine.run_cycle_now(false, false);
    off.assert_only_the_deleted_part_went(&before);
}

#[test]
fn a_restart_between_the_deletion_and_the_write_repeats_the_write() {
    let off = OffWithTwoLists::new();
    let before = off.saved();
    off.delete_and_quit_before_the_write();
    let next = off.next_launch(&off.m.store, "after-the-deletion");
    off.assert_only_the_deleted_part_went(&before);
    assert!(!retired_has(&next, &off.work), "the note has done its work");
}

#[test]
fn a_deletion_stays_noted_until_the_file_is_written_without_it() {
    let off = OffWithTwoLists::new();
    let before = off.saved();
    off.delete_and_quit_before_the_write();
    let refused = refuse_writes_to(&off.file());
    let next = off.next_launch(&off.m.store, "cannot-write");
    assert!(retired_has(&next, &off.work), "the file still has it");
    assert_eq!(off.saved(), before);
    drop(refused);

    std::fs::remove_file(off.file()).unwrap();
    std::fs::create_dir(off.file()).unwrap();
    let next = off.next_launch(&next, "cannot-read");
    assert!(retired_has(&next, &off.work), "nobody knows what is in it");
    std::fs::remove_dir(off.file()).unwrap();
    std::fs::write(off.file(), &before).unwrap();

    let next = off.next_launch(&next, "works-again");
    off.assert_only_the_deleted_part_went(&before);
    assert!(!retired_has(&next, &off.work));
}

#[test]
fn a_profile_list_that_could_not_be_read_drops_nothing() {
    let off = OffWithTwoLists::new();
    let before = off.saved();
    let mut session: Value = serde_json::from_str(&off.m.store.snapshot().session_json()).unwrap();
    session["profiles"] = json!("damaged");
    let session = session.as_object().unwrap().clone();
    let (session, _) = session_from_doc(session, LoadOptions::default());
    let state = BrowserState::from_session(session, now());
    let ids = IdGen::with_launch("damaged-profiles");
    let store = Arc::new(BrowserStore::in_memory(state, ids));
    assert!(!store.snapshot().profiles.contains_key(&off.work));
    let engine = off.launch(&store);
    engine.run_cycle_now(false, false);
    assert_eq!(off.saved(), before);
}

#[test]
fn a_profile_that_exists_again_keeps_its_part_of_the_file() {
    let off = OffWithTwoLists::new();
    let before = off.saved();
    let mut next = (*off.m.store.snapshot()).clone();
    let extra = &mut Arc::make_mut(&mut next.persisted).extra;
    extra.insert("syncRetired".to_owned(), json!([off.work.as_str()]));
    off.m.store.replace(next);
    assert!(retired_has(&off.m.store, &off.work));
    off.m.engine.run_cycle_now(false, false);
    let next = off.next_launch(&off.m.store, "exists-again");
    assert!(next.snapshot().profiles.contains_key(&off.work));
    assert_eq!(off.saved(), before);
}

#[derive(Debug, PartialEq)]
struct Work {
    name: String,
    pins: std::collections::BTreeSet<String>,
    tabs: std::collections::BTreeSet<String>,
}

struct WorkOnBoth {
    pair: Pair,
    work: ProfileId,
    theirs: ProfileId,
    sync_id: String,
}

impl WorkOnBoth {
    fn new() -> WorkOnBoth {
        let pair = Pair::new();
        let (here, there) = (&pair.here, &pair.there);
        let home = Some("file:///home.html");
        let work = create_profile(&here.store, "Work");
        open_win(&here.store, &work, home);
        pair.settle();
        let sync_id = sync_id_of(here, &work);
        let theirs = there.engine.add_remote_profile(&sync_id).unwrap();
        open_win(&there.store, &theirs, home);
        pair.settle();
        sync_open_tabs(there, &theirs, true);
        pin_urls(
            &there.store,
            &there.engine,
            &theirs,
            &["https://pin.example/"],
        );
        open_behind(there, &theirs);
        pair.settle();
        let both = WorkOnBoth {
            pair,
            work,
            theirs,
            sync_id,
        };
        let there = both.on_the_other_computer();
        assert!(there.pins.len() == 1 && there.tabs.contains(PAGE));
        let reached = pinned_set(&both.pair.here.store, &both.work);
        assert_eq!(reached, there.pins, "this computer synced them too");
        both
    }

    fn on_the_other_computer(&self) -> Work {
        let there = &self.pair.there.store;
        let state = there.snapshot();
        let tabs = state.tabs.values();
        let tabs = tabs.filter(|t| t.profile_id == self.theirs && t.pin.is_none());
        Work {
            name: state.profiles[&self.theirs].name.clone(),
            pins: pinned_set(there, &self.theirs),
            tabs: tabs.map(|t| t.url.clone()).collect(),
        }
    }

    fn links(&self, engine: &SyncEngine) -> usize {
        let doc = engine.doc.lock();
        let links = doc.profiles.keys();
        links.filter(|id| *id == self.work.as_str()).count()
    }

    fn sync_with(&self, engine: &SyncEngine) {
        for _ in 0..5 {
            engine.run_cycle_now(false, false);
            self.pair.there.cycles(1);
        }
    }
}

#[derive(Clone, Copy, Debug)]
enum TurnedOn {
    AsNewSetup,
    ByJoining,
}

fn links_and_note_after_one_round(how: TurnedOn, link_left_behind: bool) -> (usize, bool) {
    let both = WorkOnBoth::new();
    let (here, there) = (&both.pair.here, &both.pair.there);
    let before = both.on_the_other_computer();
    here.engine.stop(false);
    let listed = (both.work.clone(), "work-tab".to_owned(), 1);
    here.engine.away.cleaned([listed]);
    assert!(here.engine.away.save());
    del_profile(&here.store, &both.work);
    let _refused = refuse_writes_to(&here.data.path().join(FILE));
    here.engine.shutdown_by(Instant::now() + LONG);
    let store = launched_later(&here.store, 0, "old-note");
    let engine = open_engine(here.data.path(), store.clone(), &here.name);
    assert!(!engine.enabled());

    let new_folder = tmp();
    match how {
        TurnedOn::AsNewSetup => engine.turn_on(&pstr(new_folder.path())).unwrap(),
        TurnedOn::ByJoining => {
            let path = pstr(both.pair.folder.path());
            engine.enter_phrase(&path, &both.pair.words).unwrap();
        }
    }
    assert!(retired_has(&store, &both.work), "{how:?}: an old note");
    if link_left_behind {
        let link = ProfileLink {
            sync_id: both.sync_id.clone(),
            enabled: true,
            extra: Default::default(),
        };
        let mut doc = engine.doc.lock();
        doc.profiles.insert(both.work.to_string(), link);
    }
    engine.run_cycle_now(false, false);
    let after = (both.links(&engine), retired_has(&store, &both.work));

    if let TurnedOn::AsNewSetup = how {
        let words = engine.recovery_words().unwrap().join(" ");
        there.engine.stop(false);
        let path = pstr(new_folder.path());
        there.engine.enter_phrase(&path, &words).unwrap();
    }
    both.sync_with(&engine);
    assert_eq!(engine.published().status.state, SyncState::Updated);
    assert_eq!(both.on_the_other_computer(), before, "{how:?}");
    assert!(!retired_has(&store, &both.work), "{how:?}: gone at last");
    after
}

#[test]
fn an_old_deletion_note_costs_the_other_computer_nothing_when_sync_is_turned_on() {
    let _quiet = ardia_telemetry::test_client::quiet_unless_counting();
    for how in [TurnedOn::AsNewSetup, TurnedOn::ByJoining] {
        let after = links_and_note_after_one_round(how, false);
        assert_eq!(after, (0, false), "{how:?}: one round forgets it");
        let retired = links_and_note_after_one_round(how, true);
        assert_eq!(retired, (0, true), "{how:?}: a link left behind is retired");
    }
}

#[test]
fn a_saved_copy_of_sync_still_on_only_ends_sync_here_for_a_deleted_profile() {
    let _quiet = ardia_telemetry::test_client::quiet_unless_counting();
    let both = WorkOnBoth::new();
    let here = &both.pair.here;
    let before = both.on_the_other_computer();
    let saved_copy = tmp();
    copy_tree(here.data.path(), saved_copy.path());
    here.engine.stop(false);
    del_profile(&here.store, &both.work);
    let mut next = (*here.store.snapshot()).clone();
    let extra = &mut Arc::make_mut(&mut next.persisted).extra;
    extra.insert("syncMark".to_owned(), json!("sm-newer-than-the-copy"));
    here.store.replace(next);
    let store = launched_later(&here.store, 0, "saved-copy");
    assert!(retired_has(&store, &both.work));

    let engine = open_engine(saved_copy.path(), store.clone(), &here.name);
    assert!(engine.enabled(), "the copy still has sync on");
    assert_eq!(both.links(&engine), 1, "and the old link");
    both.sync_with(&engine);
    assert_eq!(engine.published().status.state, SyncState::Updated);
    assert_eq!(both.links(&engine), 0, "sync ended for it here");
    assert!(!retired_has(&store, &both.work));
    assert_eq!(both.on_the_other_computer(), before);
    let kept = both.pair.there.engine.doc.lock().profiles[both.theirs.as_str()].clone();
    assert!(kept.enabled && kept.sync_id == both.sync_id);
    let offered = engine.published().view.remote_profiles;
    assert!(offered.iter().any(|p| p.name == "Work"), "still in sync");
}
