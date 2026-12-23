use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use ardia_state::actions::{Action, ProfilePatch};
use ardia_state::model::TabPage;
use ardia_state::tabs::Tab;
use ardia_state::{BrowserState, TabId};
use serde_json::json;
use tempfile::TempDir;

use crate::rebase_tests::default_profile;
use crate::tab_lists;
use crate::tabs_away::TabsAway;
use crate::tests::{Mac, fresh_store, mac, open_engine, open_win, tmp};
use crate::{SyncEngine, now_ms};

const KEYS: usize = 19_700;
const HOME: &str = "file:///home.html";

fn key(n: usize) -> String {
    format!("tab-m9x4k2q1-{n}")
}

fn put_tabs(m: &Mac, ids: impl Iterator<Item = String>) -> Vec<TabId> {
    let profile = default_profile();
    let mut next = (*m.store.snapshot()).clone();
    let window = next.main_window_for(Some(&profile)).cloned().unwrap();
    let mut added = Vec::new();
    let tabs = Arc::make_mut(&mut next.tabs);
    for id in ids {
        let url = format!("https://{id}.example/");
        let id = TabId::new(id);
        let mut tab = Tab::new(id.clone(), window.clone(), profile.clone(), &url, now_ms());
        tab.page = TabPage::LOADED;
        tabs.insert(id.clone(), Arc::new(tab));
        added.push(id);
    }
    let windows = Arc::make_mut(&mut next.windows);
    let window = Arc::make_mut(windows.get_mut(&window).unwrap());
    window.tab_ids.extend(added.iter().cloned());
    m.store.replace(next);
    added
}

fn live_records(m: &Mac) -> usize {
    let inner = m.engine.inner.lock();
    let records = inner.scopes.values().flat_map(|s| s.records.iter());
    records
        .filter(|(k, r)| k.starts_with("otab:t:") && !r.v.is_null())
        .count()
}

fn listed(m: &Mac) -> usize {
    let keys = m.engine.tabs_away().with(|list| {
        let times = list.times(&default_profile());
        times.map_or(0, |times| times.len())
    });
    keys.unwrap()
}

struct Case {
    m: Mac,
    _folder: TempDir,
    what: String,
}

fn case(name: &str, records: usize, keys: usize) -> Case {
    let (folder, mut m) = (tmp(), mac(name));
    let profile = default_profile();
    open_win(&m.store, &profile, Some(HOME));
    m.turn_on_dir(folder.path());
    let patch = ProfilePatch {
        sync_tabs: Some(true),
        ..ProfilePatch::default()
    };
    let update = Action::UpdateProfile {
        profile: profile.clone(),
        patch,
    };
    m.store.dispatch(update).unwrap();
    assert!(m.engine.set_open_tabs_synced(&profile, true), "tabs sync");
    m.cycles(2);
    if records > 0 {
        put_tabs(&m, (0..records).map(key));
        m.cycles(3);
    }
    assert_eq!(live_records(&m), records, "{name}: tabs in the shared data");
    let closed = m
        .engine
        .shutdown_by(Instant::now() + Duration::from_secs(20));
    assert!(closed.finished && closed.succeeded, "{name}: a clean quit");
    let list = TabsAway::in_folder(m.data.path());
    let at = now_ms();
    list.cleaned((0..keys).map(|n| (profile.clone(), key(n), at)));
    assert!(list.save(), "{name}: the list is written");
    m.store = fresh_store(&format!("{name}-again"));
    open_win(&m.store, &profile, Some(HOME));
    m.engine = open_engine(m.data.path(), m.store.clone(), &m.name);
    Case {
        m,
        _folder: folder,
        what: format!("list {keys:>5} shared tabs {records:>5}"),
    }
}

fn ms(work: impl FnOnce()) -> f64 {
    let began = Instant::now();
    work();
    began.elapsed().as_secs_f64() * 1000.
}

fn report(what: &str, case: &str, mut times: Vec<f64>) {
    times.sort_by(f64::total_cmp);
    let at = |share: usize| times[(times.len() * share / 100).min(times.len() - 1)];
    println!(
        "COST {what:<34} {case}: usual {:.3} slowest-5% {:.3} max {:.3} ms ({} times)",
        at(50),
        at(95),
        times[times.len() - 1],
        times.len()
    );
}

fn compare(what: &str, cases: &[&Case], times: usize, mut work: impl FnMut(&Mac, usize) -> f64) {
    let mut all = vec![Vec::new(); cases.len()];
    for n in 0..times {
        for at in 0..cases.len() {
            let at = (at + n) % cases.len();
            all[at].push(work(&cases[at].m, n));
        }
    }
    for (case, times) in cases.iter().zip(all) {
        report(what, &case.what, times);
    }
}

fn note(m: &Mac, tabs: Vec<TabId>) -> f64 {
    let prev = m.store.read(BrowserState::tab_diff_snapshot);
    m.store.dispatch(Action::CleanUpTabs { tabs }).unwrap();
    let next = m.store.snapshot();
    ms(|| m.engine.note_cleaned_tabs(&prev, &next))
}

fn undo(m: &Mac) -> f64 {
    let prev = m.store.read(BrowserState::tab_diff_snapshot);
    let id = prev.closed.cleaned_tabs.last().unwrap().id.clone();
    let restore = Action::RestoreClosed { id, window: None };
    m.store.dispatch(restore).unwrap();
    let next = m.store.snapshot();
    ms(|| m.engine.note_cleaned_tabs(&prev, &next))
}

fn while_busy(
    case: &Case,
    what: &str,
    tabs: &mut Vec<TabId>,
    busy: impl Fn(&SyncEngine, usize) + Sync,
) {
    let (stop, engine) = (AtomicBool::new(false), case.m.engine.clone());
    let mut times = Vec::new();
    std::thread::scope(|scope| {
        scope.spawn(|| {
            let mut n = 0;
            while !stop.load(Ordering::Relaxed) {
                busy(&engine, n);
                n += 1;
            }
            println!("COST ... {what}: {n} times behind it");
        });
        for _ in 0..50 {
            std::thread::sleep(Duration::from_millis(7));
            times.push(note(&case.m, vec![tabs.pop().unwrap()]));
        }
        stop.store(true, Ordering::Relaxed);
    });
    report(&format!("note 1 tab while {what}"), &case.what, times);
}

fn settle(m: &Mac) -> f64 {
    let inner = m.engine.inner.lock();
    let cx = m.engine.context(&inner, "dev", None);
    let mut scopes = inner.scopes.iter();
    let (_, state) = scopes.find(|(name, _)| name.starts_with("p:")).unwrap();
    ms(|| tab_lists::settle(&cx, &default_profile(), state, true, now_ms()))
}

fn drop_open_at_launch() {
    for keys in [0, KEYS] {
        let case = case(&format!("launch-{keys}"), 0, keys);
        case.m.cycles(1);
        for (first, last) in [(0, 1_000), (1_000, 5_000)] {
            put_tabs(&case.m, (first..last).map(|n| format!("tab-open-{n}")));
            let mut times = Vec::new();
            for _ in 0..40 {
                times.push(ms(|| case.m.engine.drop_open_cleaned_tabs()));
                assert_eq!(listed(&case.m), keys, "open tabs weren't listed");
            }
            report(&format!("launch with {last} open tabs"), &case.what, times);
        }
    }
}

#[test]
fn away_cost() {
    drop_open_at_launch();
    let empty = case("empty", 0, 0);
    let full = case("full", 0, KEYS);
    let shared = case("shared", KEYS, KEYS);
    let shared_empty = case("shared-empty", KEYS, 0);
    for case in [&empty, &full, &shared] {
        let first = ms(|| case.m.cycles(1));
        report("first round after a start", &case.what, vec![first]);
        case.m.cycles(2);
        assert_eq!(case.m.store.snapshot().tabs.len(), 1, "{}", case.what);
    }
    assert_eq!((listed(&empty.m), listed(&full.m)), (0, KEYS));
    assert_eq!((listed(&shared.m), live_records(&shared.m)), (KEYS, KEYS));

    let save = |m: &Mac, n: usize| {
        ms(|| {
            m.engine.edit_doc(|doc, _| {
                doc.extra.insert("probe".into(), json!(n));
                true
            });
        })
    };
    compare("ordinary save", &[&empty, &full], 150, save);
    compare("ordinary save", &[&shared_empty, &shared], 150, save);

    compare("settle alone", &[&empty, &full, &shared], 100, |m, _| {
        settle(m)
    });
    let round = |m: &Mac, _: usize| ms(|| m.cycles(1));
    compare(
        "round with nothing new",
        &[&empty, &full, &shared],
        60,
        round,
    );

    let mut own: Vec<Vec<TabId>> = Vec::new();
    for case in [&empty, &full, &shared] {
        let ids = (0..300).map(|n| format!("tab-own-{n}"));
        own.push(put_tabs(&case.m, ids));
        case.m.cycles(3);
    }
    let cases = [&empty, &full, &shared];
    for (what, count, times) in [("note 1 tab", 1, 60), ("note 30 tabs", 30, 3)] {
        for (case, own) in cases.iter().zip(&mut own) {
            let taken = (0..times).map(|_| own.split_off(own.len() - count));
            let times = taken.map(|tabs| note(&case.m, tabs)).collect();
            report(what, &case.what, times);
        }
    }
    compare("note 1 undo", &cases, 20, |m, _| undo(m));
    for (case, own) in cases.iter().zip(&mut own) {
        case.m.cycles(2);
        let mut times = Vec::new();
        for _ in 0..20 {
            note(&case.m, vec![own.pop().unwrap()]);
            times.push(ms(|| case.m.cycles(1)));
        }
        report("round after a clean-up", &case.what, times);
    }
    let last = &mut own[2];
    while_busy(&shared, "rounds run", last, |engine, _| {
        engine.run_cycle_now(false, false)
    });
    let first = &mut own[1];
    while_busy(&full, "the list is written", first, |engine, n| {
        let at = now_ms() + 1 + n as i64;
        engine
            .tabs_away()
            .cleaned([(default_profile(), key(0), at)]);
        assert!(engine.tabs_away().save(), "written");
    });

    let size = |m: &Mac| std::fs::metadata(m.data.path().join(crate::tabs_away::FILE));
    println!("COST file {} bytes", size(&full.m).unwrap().len());
}
