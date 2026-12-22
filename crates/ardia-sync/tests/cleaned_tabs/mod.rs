mod live_folder;
mod orders;
mod restart;
mod start_fresh;
mod stays_gone;
mod windows;

use std::collections::BTreeSet;
use std::sync::Arc;
use std::sync::atomic::{AtomicI64, Ordering};

use ardia_state::actions::{Action, NewTab, Outcome, PageUpdate, Topics};
use ardia_state::ids::IdGen;
use ardia_state::persistence::session::{LoadOptions, SessionData, session_from_doc};
use ardia_state::settings::SettingsPatch;
use ardia_state::sync::{ProfileLink, SyncDoc};
use ardia_state::sync_engine::scope::{
    Listing, ScopeOptions, ScopeState, SyncScopeArgs, Transport, TransportError, sync_scope,
};
use ardia_state::sync_engine::{Clock, SyncRecord, format_hlc};
use ardia_state::windows::WindowKind;
use ardia_state::{
    BrowserState, BrowserStore, Interest, ProfileId, Subscription, TabId, WindowId, auto_clean_up,
    clean_up,
};
use ardia_sync::adapters::pinned;
use ardia_sync::adapters::pinned::open_tabs::{OPEN_TAB, OPEN_TABS_ON, closed_open_tabs};
use ardia_sync::adapters::tabs::record_open_tab_closes;
use ardia_sync::adapters::{AdapterMemory, CycleContext, CycleView, DeviceDetails};
use ardia_sync::host::SyncHost;
use ardia_sync::tab_lists;
use ardia_sync::tabs_away::{TabsAway, Times};
use parking_lot::Mutex;
use serde_json::Value;

const START: i64 = 1_795_000_000_000;
const SYNC_EVERY: i64 = 15_000;
const HOUR: i64 = 60 * 60 * 1000;
const DAY: i64 = 24 * HOUR;
const HOME: &str = "file:///home.html";

type Keys = BTreeSet<String>;

fn profile() -> ProfileId {
    ProfileId::default_profile()
}

fn restoring() -> LoadOptions {
    LoadOptions {
        restore_session: Some(true),
        ..LoadOptions::default()
    }
}

#[derive(Default)]
struct Folder {
    during_the_next_read: Mutex<Option<Box<dyn FnOnce() + Send>>>,
    files: Mutex<Vec<(String, String)>>,
    written: AtomicI64,
}

impl Folder {
    fn writes(&self) -> i64 {
        self.written.load(Ordering::SeqCst)
    }
}

impl Transport for Folder {
    fn write(&self, _scope: &str, payload: &str) -> Result<String, TransportError> {
        let id = format!("F{:025}", self.written.fetch_add(1, Ordering::SeqCst));
        self.files.lock().push((id.clone(), payload.to_owned()));
        Ok(id)
    }

    fn read(&self, _scope: &str, known: &[String]) -> Result<Listing, TransportError> {
        let during = self.during_the_next_read.lock().take();
        during.into_iter().for_each(|during| during());
        let mut listing = Listing::default();
        for (id, payload) in self.files.lock().iter() {
            listing.present.push(id.clone());
            if !known.contains(id) {
                listing.files.push((id.clone(), payload.clone()));
            }
        }
        Ok(listing)
    }

    fn remove(&self, _scope: &str, ids: &[String]) -> Result<(), TransportError> {
        self.files.lock().retain(|(id, _)| !ids.contains(id));
        Ok(())
    }
}

struct Device {
    name: &'static str,
    store: Arc<BrowserStore>,
    doc: Arc<Mutex<SyncDoc>>,
    data: tempfile::TempDir,
    away: Arc<TabsAway>,
    scope: ScopeState,
    clock: Clock,
    memory: Arc<Mutex<AdapterMemory>>,
    now: Arc<AtomicI64>,
    launches: usize,
    _watch: Subscription,
}

fn watch_closes(
    store: &BrowserStore,
    doc: &Arc<Mutex<SyncDoc>>,
    away: &Arc<TabsAway>,
) -> Subscription {
    let before = Mutex::new(store.read(BrowserState::tab_diff_snapshot));
    let (doc, away) = (Arc::clone(doc), Arc::clone(away));
    let topics = Topics::TABS
        | Topics::PROFILES
        | Topics::GROUPS
        | Topics::WINDOWS
        | Topics::PINS
        | Topics::FOCUS;
    store.subscribe(Interest::Topics(topics), move |update| {
        let next = update.state.tab_diff_snapshot();
        let prev = std::mem::replace(&mut *before.lock(), next);
        let closes = closed_open_tabs(&prev, &update.state, false);
        record_open_tab_closes(&mut doc.lock(), &closes);
        tab_lists::note(&away, &doc, &prev, &update.state);
    })
}

fn launch(state: BrowserState, ids: &str, now: &Arc<AtomicI64>) -> Arc<BrowserStore> {
    let clock = Arc::clone(now);
    Arc::new(BrowserStore::in_memory_with_clock(
        state,
        IdGen::with_launch(ids),
        move || clock.load(Ordering::SeqCst),
    ))
}

impl Device {
    fn new(name: &'static str, now: &Arc<AtomicI64>) -> Device {
        let fresh = SessionData::fresh(LoadOptions::default());
        let mut state = BrowserState::from_session(fresh, now.load(Ordering::SeqCst));
        let profiles = Arc::make_mut(&mut state.profiles);
        Arc::make_mut(profiles.get_mut(&profile()).unwrap()).sync_tabs = true;
        let store = launch(state, name, now);
        let mut doc = SyncDoc {
            enabled: true,
            device_id: Some(name.into()),
            ..SyncDoc::default()
        };
        let link = ProfileLink {
            sync_id: "shared".into(),
            enabled: true,
            extra: Default::default(),
        };
        doc.profiles.insert(profile().to_string(), link);
        let doc = Arc::new(Mutex::new(doc));
        let wall = Arc::clone(now);
        let data = tempfile::tempdir().unwrap();
        let away = Arc::new(TabsAway::in_folder(data.path()));
        let device = Device {
            name,
            _watch: watch_closes(&store, &doc, &away),
            store,
            doc,
            data,
            away,
            scope: ScopeState::default(),
            clock: Clock::with_clock(name, None, Arc::new(move || wall.load(Ordering::SeqCst))),
            memory: Arc::default(),
            now: Arc::clone(now),
            launches: 1,
        };
        device.open_window();
        device
    }

    fn now(&self) -> i64 {
        self.now.load(Ordering::SeqCst)
    }

    fn state(&self) -> Arc<BrowserState> {
        self.store.snapshot()
    }

    fn act(&self, action: Action) -> Outcome {
        self.store.dispatch(action).unwrap()
    }

    fn open_window(&self) -> WindowId {
        let opened = self.act(Action::OpenWindow {
            kind: WindowKind::Main,
            profile: Some(profile()),
            url: Some(HOME.into()),
            frame: None,
        });
        opened.window.unwrap()
    }

    fn window(&self) -> WindowId {
        self.state().window_order[0].clone()
    }

    fn open(&self, window: &WindowId, url: &str) -> TabId {
        let opened = self.act(Action::NewTab {
            window: window.clone(),
            tab: NewTab {
                url: Some(url.into()),
                background: true,
                ..NewTab::default()
            },
        });
        opened.tab.unwrap()
    }

    fn open_many(&self, window: &WindowId, pages: &str, count: usize) -> Vec<TabId> {
        (0..count)
            .map(|n| self.open(window, &format!("https://{pages}{n}.example/")))
            .collect()
    }

    fn show_home(&self) {
        let state = self.state();
        let window = self.window();
        let home = state.windows[&window]
            .tab_ids
            .iter()
            .find(|id| state.tabs[*id].url == HOME)
            .unwrap();
        self.act(Action::ActivateTab { tab: home.clone() });
    }

    fn keys(&self) -> Vec<String> {
        let state = self.state();
        let web = state
            .tabs
            .values()
            .filter(|t| t.url.starts_with("https://"));
        web.map(|t| t.pin_key().to_owned()).collect()
    }

    fn clean(&self, tabs: Vec<TabId>) -> Keys {
        let before: Keys = self.keys().into_iter().collect();
        self.act(Action::CleanUpTabs { tabs });
        let after: Keys = self.keys().into_iter().collect();
        before.difference(&after).cloned().collect()
    }

    fn clean_by_hand(&self) -> Keys {
        let state = self.state();
        let window = self.window();
        let unused = clean_up::inactive_after_ms(&state);
        self.clean(clean_up::clean_up_candidates(
            &state,
            window.as_str(),
            unused,
            self.now(),
        ))
    }

    fn clean_up_every_day(&self) {
        self.act(Action::UpdateSettings {
            patch: SettingsPatch::new().set("cleanUpInactiveTabsAfterMinutes", 1440.0),
            from_sync: false,
        });
    }

    fn timer_fires(&self) -> Keys {
        let after = auto_clean_up::inactive_for(&self.state()).unwrap();
        let now = self.now();
        let mut swept = Keys::new();
        for window in self.state().window_order.iter() {
            let sweep = auto_clean_up::window_sweep(&self.state(), window, after, None, now);
            if !sweep.tabs.is_empty() {
                swept.extend(self.clean(sweep.tabs));
            }
        }
        for (window, limit) in auto_clean_up::hidden_sweep_limits(&self.state(), after, now) {
            let sweep =
                auto_clean_up::window_sweep(&self.state(), &window, after, Some(limit), now);
            if !sweep.tabs.is_empty() {
                swept.extend(self.clean(sweep.tabs));
            }
        }
        swept
    }

    fn undo_clean_up(&self, keys: &Keys) {
        let state = self.state();
        for entry in &state.closed.cleaned_tabs {
            let id = entry.tab_id.as_ref().map(|id| id.as_str().to_owned());
            if entry
                .pin_key
                .clone()
                .or(id)
                .is_some_and(|k| keys.contains(&k))
            {
                self.act(Action::RestoreClosed {
                    id: entry.id.clone(),
                    window: Some(entry.window_id.clone()),
                });
            }
        }
    }

    fn listed_as_cleaned(&self) -> usize {
        self.state().closed.cleaned_tabs.len()
    }

    fn open_again(&self, gone: &Keys) -> Keys {
        self.keys()
            .into_iter()
            .filter(|k| gone.contains(k))
            .collect()
    }

    fn assert_gone(&self, gone: &Keys, when: &str) {
        let back = self.open_again(gone);
        let live = back.iter().filter(|key| self.has_live_record(key)).count();
        assert!(
            back.is_empty(),
            "{when}: {} of {} removed tabs are open again on {} ({live} have a live sync record, \
             Recently Cleaned holds {})",
            back.len(),
            gone.len(),
            self.name,
            self.listed_as_cleaned(),
        );
    }

    fn assert_open_once(&self, keys: &Keys, when: &str) {
        for key in keys {
            let copies = self.keys().iter().filter(|k| *k == key).count();
            assert_eq!(copies, 1, "{when}: {key} on {}", self.name);
        }
    }

    fn away_times(&self) -> Times {
        let times = self.away.with(|list| list.times(&profile()).cloned());
        times.unwrap().unwrap_or_default()
    }

    fn set_away(&self, key: &str, at: i64) {
        let set = self.away.with(|list| {
            list.remove(&profile(), key);
            list.add((profile(), key.to_owned(), at));
        });
        set.unwrap();
    }

    fn has_live_record(&self, key: &str) -> bool {
        let record = self.scope.records.get(&format!("{OPEN_TAB}{key}"));
        record.is_some_and(|r| !r.v.is_null())
    }

    fn start_fresh(&mut self) {
        self.act(Action::UpdateSettings {
            patch: SettingsPatch::new().set("restoreSession", false),
            from_sync: false,
        });
        self.relaunch();
        self.act(Action::UpdateSettings {
            patch: SettingsPatch::new().set("restoreSession", true),
            from_sync: false,
        });
        self.open_window();
    }

    fn relaunch(&mut self) {
        let saved: Value = serde_json::from_str(&self.state().session_json()).unwrap();
        let Value::Object(saved) = saved else {
            panic!("the saved session is an object");
        };
        let (data, _) = session_from_doc(saved, restoring());
        let state = BrowserState::from_session(data, self.now());
        assert!(self.away.save());
        self.away = Arc::new(TabsAway::in_folder(self.data.path()));
        tab_lists::remember(&self.away, &self.doc, tab_lists::cleaned_so_far(&state));
        assert!(self.away.save());
        self.launches += 1;
        let ids = format!("{}-{}", self.name, self.launches);
        self.store = launch(state, &ids, &self.now);
        self._watch = watch_closes(&self.store, &self.doc, &self.away);
        self.memory = Arc::default();
    }

    fn sync(&mut self, folder: &Folder) {
        self.now.fetch_add(SYNC_EVERY, Ordering::SeqCst);
        let host = SyncHost::detached(Arc::clone(&self.store));
        let cx = CycleContext {
            view: CycleView::live(&host),
            host,
            doc: Arc::clone(&self.doc),
            away: Arc::clone(&self.away),
            device_id: self.name.into(),
            device_name: self.name.into(),
            app_records: Default::default(),
            memory: Arc::clone(&self.memory),
            details: DeviceDetails::default(),
            removed_profile_keys: Default::default(),
            removed_device_keys: Default::default(),
            keys: None,
        };
        let started = self.now();
        pinned::prepare_scope(&cx, &profile(), &mut self.scope, started);
        assert!(self.away.save());
        let mut adapters = pinned::adapters(&cx, &profile(), true);
        let wall = Arc::clone(&self.now);
        let now = move || wall.load(Ordering::SeqCst);
        sync_scope(SyncScopeArgs {
            scope: "p:shared",
            state: &mut self.scope,
            transport: folder,
            adapters: &mut adapters,
            clock: &mut self.clock,
            device: self.name,
            now: &now,
            options: ScopeOptions::default(),
        })
        .unwrap();
    }
}

struct Pair {
    folder: Folder,
    now: Arc<AtomicI64>,
    here: Device,
    there: Device,
}

impl Pair {
    fn new() -> Pair {
        let now = Arc::new(AtomicI64::new(START));
        Pair {
            folder: Folder::default(),
            here: Device::new("here", &now),
            there: Device::new("there", &now),
            now,
        }
    }

    fn pass(&self, time: i64) {
        self.now.fetch_add(time, Ordering::SeqCst);
    }

    fn settle(&mut self) {
        for _ in 0..3 {
            self.here.sync(&self.folder);
            self.there.sync(&self.folder);
        }
    }

    fn open_and_clean(&mut self, pages: &str, count: usize) -> Keys {
        if count == 0 {
            return Keys::new();
        }
        self.here.open_many(&self.here.window(), pages, count);
        self.settle();
        self.pass(13 * HOUR);
        let cleaned = self.here.clean_by_hand();
        assert_eq!(cleaned.len(), count, "the clean-up takes every unused tab");
        cleaned
    }

    fn assert_still_open_there(&self, keys: &Keys) {
        self.there
            .assert_open_once(keys, "cleaned on the other device");
    }

    fn drop_recently_cleaned(&self) {
        let mut next = (*self.here.state()).clone();
        Arc::make_mut(&mut next.closed).cleaned_tabs.clear();
        self.here.store.replace(next);
    }
}
