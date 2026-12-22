use std::collections::{HashMap, HashSet};
use std::sync::Arc;
use std::sync::atomic::Ordering;
use std::time::Duration;

use ardia_state::closed::{CleanedUp, ClosedTab};
use ardia_state::sync::{ProfileLink, SyncDoc};
use ardia_state::sync_engine::hlc_wall;
use ardia_state::sync_engine::scope::ScopeState;
use ardia_state::{BrowserState, Millis, ProfileId};
use parking_lot::Mutex;
use serde_json::Value;

use crate::adapters::CycleContext;
use crate::adapters::pinned::open_tabs::{OPEN_TAB, OPEN_TABS_ON, open_tabs_on};
use crate::tabs_away::TabsAway;
use crate::{AFTER_EDIT_MS, SyncEngine};

const DAY_MS: Millis = 24 * 60 * 60 * 1000;
const JOINED_FOR_MS: Millis = 7 * DAY_MS;

pub fn remember(away: &TabsAway, doc: &Mutex<SyncDoc>, mut cleaned_up: Vec<CleanedUp>) -> bool {
    if !cleaned_up.is_empty() {
        let doc = doc.lock();
        cleaned_up.retain(|(profile, ..)| doc.profiles.contains_key(profile.as_str()));
    }
    let any = !cleaned_up.is_empty();
    away.cleaned(cleaned_up);
    any
}

pub fn added(prev: &BrowserState, next: &BrowserState) -> Vec<CleanedUp> {
    if Arc::ptr_eq(&prev.closed, &next.closed) {
        return Vec::new();
    }
    let before = prev.closed.cleaned_tabs.iter().map(|c| c.id.as_str());
    let before: HashSet<&str> = before.collect();
    let entries = next.closed.cleaned_tabs.iter();
    entries
        .filter(|c| !before.contains(c.id.as_str()))
        .filter_map(ClosedTab::cleaned_up)
        .collect()
}

fn open_here<'a>(s: &'a BrowserState, profile: &'a ProfileId) -> impl Iterator<Item = &'a str> {
    let tabs = s.tabs.values().filter(move |t| t.profile_id == *profile);
    let parked = s.persisted.parked_pins.get(profile).into_iter();
    let parked = parked.flat_map(|parked| &parked.tabs);
    tabs.map(|t| t.pin_key())
        .chain(parked.map(|pin| pin.id.as_str()))
}

pub fn recently_cleaned(s: &BrowserState, profile: &ProfileId) -> HashSet<String> {
    s.closed
        .cleaned_tabs
        .iter()
        .filter(|c| c.tab.profile_id == *profile)
        .filter_map(ClosedTab::sync_key)
        .collect()
}

pub fn cleaned_so_far(s: &BrowserState) -> Vec<CleanedUp> {
    let profiles = s.profiles.keys();
    let open: HashMap<&ProfileId, HashSet<&str>> = profiles
        .map(|profile| (profile, open_here(s, profile).collect()))
        .collect();
    let recent = s.closed.cleaned_tabs.iter();
    let recent = recent.filter_map(ClosedTab::cleaned_up);
    let all = s.closed.away_since_load.iter().cloned().chain(recent);
    all.filter(|(profile, key, _)| {
        let open = open.get(profile);
        open.is_none_or(|open| !open.contains(key.as_str()))
    })
    .collect()
}

pub fn note(
    away: &TabsAway,
    doc: &Mutex<SyncDoc>,
    prev: &BrowserState,
    next: &BrowserState,
) -> bool {
    let remembered = remember(away, doc, added(prev, next));
    let mut open_again = added(next, prev);
    open_again.retain(|(profile, key, _)| {
        let mut tabs = next.tabs.values();
        tabs.any(|t| t.profile_id == *profile && t.pin_key() == key)
    });
    let restored = !open_again.is_empty();
    away.open_again(|| {
        open_again
            .into_iter()
            .map(|(profile, key, _)| (profile, key))
    });
    remembered || restored
}

fn really_closed(state: &ScopeState, key: &str, now: Millis) -> bool {
    let (Some(on), Some(tab)) = (
        state.records.get(OPEN_TABS_ON),
        state.records.get(&format!("{OPEN_TAB}{key}")),
    ) else {
        return false;
    };
    tab.v.is_null()
        && open_tabs_on(Some(&on.v)) == Some(true)
        && tab.h > on.h
        && now - hlc_wall(&tab.h) >= DAY_MS
}

#[derive(Default)]
struct ReadSinceLoad(HashSet<ProfileId>);

fn first_settle(cx: &CycleContext, profile: &ProfileId) -> bool {
    let mut memory = cx.memory.lock();
    let read = memory.slot::<ReadSinceLoad>("tabs-away-since-load");
    read.0.insert(profile.clone())
}

pub fn settle(
    cx: &CycleContext,
    profile: &ProfileId,
    state: &ScopeState,
    tabs_sync: bool,
    at: Millis,
) {
    let retires = |link: &ProfileLink| link.extra.get("retire") == Some(&Value::Bool(true));
    let mut linked = cx.doc.lock().profiles.clone();
    linked.retain(|_, link| !retires(link));
    cx.away.with(|list| {
        let s = cx.host.state();
        let open: HashSet<&str> = open_here(&s, profile).collect();
        let stays_away = |key: &str| {
            let may_have_a_record = tabs_sync
                || !state.joined
                || state.records.contains_key(&format!("{OPEN_TAB}{key}"));
            may_have_a_record && !open.contains(key) && !really_closed(state, key, at)
        };
        list.keep_profiles(|id| s.profiles.contains_key(id) || linked.contains_key(id));
        list.keep_keys(profile, stays_away);
        let recent = s.closed.cleaned_tabs.iter();
        let recent = recent.filter_map(ClosedTab::cleaned_up);
        let first = first_settle(cx, profile);
        let since_load = s.closed.away_since_load.iter().filter(|_| first);
        for tab in recent.chain(since_load.cloned()) {
            if tab.0 == *profile && stays_away(&tab.1) {
                list.add(tab);
            }
        }
    });
}

pub fn kept_away<'a>(
    cx: &CycleContext,
    profile: &ProfileId,
    keys: impl Iterator<Item = &'a str> + Clone,
) -> HashSet<String> {
    let listed = cx.away.if_loaded(|list| {
        let times = list.times(profile);
        let listed = |key: &&str| times.is_some_and(|times| times.contains_key(*key));
        keys.clone().filter(listed).map(str::to_owned).collect()
    });
    listed.unwrap_or_else(|| keys.map(str::to_owned).collect())
}

pub fn too_old_to_join<'a>(
    cx: &CycleContext,
    profile: &ProfileId,
    now: Millis,
    keys: impl Iterator<Item = &'a str>,
) -> HashSet<String> {
    let lately = |at: Millis| (-DAY_MS..=JOINED_FOR_MS).contains(&now.saturating_sub(at));
    let old = cx.away.if_loaded(|list| {
        let times = list.times(profile);
        let time = |key: &str| times.and_then(|times| times.get(key));
        let old = keys.filter(|key| time(key).is_some_and(|at| !lately(*at)));
        old.map(str::to_owned).collect()
    });
    old.unwrap_or_default()
}

impl SyncEngine {
    #[cfg(any(test, feature = "test-hooks"))]
    pub fn tabs_away(&self) -> &TabsAway {
        &self.away
    }

    pub fn note_cleaned_tabs(&self, prev: &BrowserState, next: &BrowserState) {
        if !self.quitting.load(Ordering::Acquire) && note(&self.away, &self.doc, prev, next) {
            self.schedule(Duration::from_millis(AFTER_EDIT_MS));
        }
    }

    pub fn drop_open_cleaned_tabs(&self) {
        self.away.open_again(|| {
            let s = self.host.state();
            let open = |id: &ProfileId| -> Vec<(ProfileId, String)> {
                let keys = open_here(&s, id).map(str::to_owned);
                keys.map(|key| (id.clone(), key)).collect()
            };
            s.profiles.keys().flat_map(open).collect::<Vec<_>>()
        });
        if !self.quitting.load(Ordering::Acquire) {
            self.schedule(Duration::from_millis(AFTER_EDIT_MS));
        }
    }

    pub fn note_deleted_profiles(&self) {
        let any = !self.host.state().sync_retired().is_empty();
        if any && !self.quitting.load(Ordering::Acquire) {
            self.schedule(Duration::from_millis(AFTER_EDIT_MS));
        }
    }

    pub(crate) fn save_without_deleted_profiles(&self) -> bool {
        let s = self.host.state();
        let mut deleted = s.sync_retired();
        deleted.retain(|id| !s.profiles.contains_key(id.as_str()));
        let dropped = deleted.is_empty() || {
            let keep = |id: &str| !deleted.iter().any(|gone| gone == id);
            self.away.with(|list| list.keep_profiles(keep)).is_some()
        };
        self.away.save() && dropped
    }

    pub(crate) fn remember_cleaned_so_far(&self) {
        remember(&self.away, &self.doc, cleaned_so_far(&self.host.state()));
        self.away.save();
    }
}
