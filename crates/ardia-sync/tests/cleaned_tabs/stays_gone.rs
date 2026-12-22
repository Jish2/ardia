use super::*;

fn clean_up_with_a_list_of(listed: usize, count: usize) {
    let mut pair = Pair::new();
    let mut gone = pair.open_and_clean("older", listed);
    pair.settle();
    pair.here.assert_gone(&gone, "after the first clean-up");
    assert_eq!(pair.here.listed_as_cleaned(), listed);
    gone.extend(pair.open_and_clean("newer", count));
    pair.settle();
    let when = format!("{count} cleaned with {listed} in Recently Cleaned");
    pair.here.assert_gone(&gone, &when);
    pair.assert_still_open_there(&gone);
}

#[test]
fn with_an_empty_list() {
    clean_up_with_a_list_of(0, 6);
}

#[test]
fn with_an_almost_full_list() {
    clean_up_with_a_list_of(97, 6);
}

#[test]
fn with_a_full_list() {
    clean_up_with_a_list_of(100, 10);
}

#[test]
fn in_one_clean_up_larger_than_the_list() {
    clean_up_with_a_list_of(0, 150);
}

#[test]
fn when_one_more_tab_follows_a_larger_clean_up() {
    clean_up_with_a_list_of(150, 1);
}

#[test]
fn when_recently_cleaned_loses_its_entries() {
    let mut pair = Pair::new();
    let gone = pair.open_and_clean("page", 6);
    pair.settle();
    pair.drop_recently_cleaned();
    pair.settle();
    pair.here
        .assert_gone(&gone, "with Recently Cleaned emptied");
}

#[test]
fn after_eight_days_and_a_relaunch() {
    let mut pair = Pair::new();
    let gone = pair.open_and_clean("page", 6);
    pair.settle();
    pair.pass(8 * DAY);
    pair.settle();
    pair.here.assert_gone(&gone, "eight days later");
    pair.here.relaunch();
    pair.settle();
    pair.here.assert_gone(&gone, "eight days later, relaunched");
}

#[test]
fn when_a_week_ends_before_the_first_launch_after_the_update() {
    let mut pair = Pair::new();
    let window = pair.here.window();
    let tabs = pair.here.open_many(&window, "page", 6);
    pair.settle();
    let gone = pair.here.clean(tabs);
    assert_eq!(gone.len(), 6);
    pair.here.away = Arc::default();
    pair.pass(8 * DAY);
    pair.here.relaunch();
    pair.settle();
    pair.here
        .assert_gone(&gone, "first launch after the update");
}

#[test]
fn after_eight_days_and_another_clean_up() {
    let mut pair = Pair::new();
    let mut gone = pair.open_and_clean("page", 6);
    pair.settle();
    pair.pass(8 * DAY);
    gone.extend(pair.open_and_clean("later", 1));
    pair.settle();
    pair.here
        .assert_gone(&gone, "eight days and one clean-up later");
}

fn rounds_of_the_timer(first: usize, other_device: bool) {
    let mut pair = Pair::new();
    pair.here.clean_up_every_day();
    let window = pair.here.window();
    let mut gone = Keys::new();
    let mut returned = Vec::new();
    for (pages, count) in [("first", first), ("second", 1)] {
        pair.here.open_many(&window, pages, count);
        pair.settle();
        pair.pass(25 * HOUR);
        gone.extend(pair.here.timer_fires());
    }
    assert_eq!(gone.len(), first + 1);
    for _ in 0..8 {
        for _ in 0..3 {
            pair.here.sync(&pair.folder);
            if other_device {
                pair.there.sync(&pair.folder);
            }
        }
        returned.push(pair.here.open_again(&gone).len());
        pair.pass(auto_clean_up::RECHECK_MS);
        pair.here.timer_fires();
    }
    assert!(
        returned.iter().all(|back| *back == 0),
        "{} tabs cleaned by the timer, open again in each half hour that followed: {returned:?}",
        gone.len()
    );
}

#[test]
fn through_eight_rounds_of_the_timer() {
    rounds_of_the_timer(60, true);
}

#[test]
fn through_eight_rounds_of_the_timer_with_more_than_the_list_holds() {
    rounds_of_the_timer(130, true);
}

#[test]
fn through_eight_rounds_of_the_timer_with_no_other_device_running() {
    rounds_of_the_timer(130, false);
}

#[test]
fn when_the_timer_sweeps_a_second_window_after_a_larger_first_one() {
    let mut pair = Pair::new();
    pair.here.clean_up_every_day();
    let first = pair.here.window();
    let second = pair.here.open_window();
    pair.here.open_many(&first, "first", 150);
    pair.here.open_many(&second, "second", 10);
    pair.settle();
    pair.pass(25 * HOUR);
    let gone = pair.here.timer_fires();
    assert_eq!(gone.len(), 160);
    pair.settle();
    pair.here.assert_gone(&gone, "one sweep of two windows");
}

#[test]
fn undo_brings_cleaned_tabs_back_once() {
    let mut pair = Pair::new();
    pair.open_and_clean("older", 100);
    let cleaned = pair.open_and_clean("newer", 6);
    pair.settle();
    pair.here.undo_clean_up(&cleaned);
    pair.here.assert_open_once(&cleaned, "right after Undo");
    pair.settle();
    pair.here
        .assert_open_once(&cleaned, "after Undo and a sync");
    let pages: Vec<String> = pair
        .here
        .state()
        .tabs
        .values()
        .filter(|t| t.url.starts_with("https://newer"))
        .map(|t| t.url.clone())
        .collect();
    assert_eq!(pages.len(), 6, "{pages:?}");
}

#[test]
fn tabs_closed_by_hand_stay_closed_everywhere_and_undo_restores_them_once() {
    let mut pair = Pair::new();
    let window = pair.here.window();
    pair.here.open_many(&window, "page", 40);
    pair.settle();
    let gone: Keys = pair.here.keys().into_iter().collect();
    assert_eq!(gone.len(), 40);
    pair.here.act(Action::ClearUnpinned {
        window: window.clone(),
    });
    pair.here.assert_gone(&gone, "right after Clear");
    pair.settle();
    pair.here.assert_gone(&gone, "after Clear and a sync");
    pair.there.assert_gone(&gone, "after Clear and a sync");
    pair.here.act(Action::UndoClear { window });
    pair.settle();
    pair.here.assert_open_once(&gone, "after Undo and a sync");
    pair.there.assert_open_once(&gone, "after Undo and a sync");
    let tabs = gone.iter().map(|key| TabId::new(key.as_str())).collect();
    pair.here.act(Action::CloseTabs {
        tabs,
        last_closes_window: false,
    });
    pair.settle();
    pair.pass(8 * DAY);
    pair.here.relaunch();
    pair.there.relaunch();
    pair.settle();
    pair.here
        .assert_gone(&gone, "eight days after closing them");
    pair.there
        .assert_gone(&gone, "eight days after closing them");
}

#[test]
fn after_a_hundred_and_one_single_clean_ups() {
    let mut pair = Pair::new();
    let window = pair.here.window();
    let tabs = pair.here.open_many(&window, "single", 101);
    pair.settle();
    let gone: Keys = tabs
        .into_iter()
        .flat_map(|tab| pair.here.clean(vec![tab]))
        .collect();
    assert_eq!(gone.len(), 101);
    pair.settle();
    pair.here.assert_gone(&gone, "101 clean-ups of one tab");
    pair.assert_still_open_there(&gone);
}

#[test]
fn undo_then_closing_by_hand_closes_the_tab_everywhere() {
    let mut pair = Pair::new();
    let cleaned = pair.open_and_clean("page", 1);
    pair.settle();
    pair.here.undo_clean_up(&cleaned);
    pair.settle();
    pair.here.assert_open_once(&cleaned, "after Undo");
    pair.assert_still_open_there(&cleaned);
    pair.here.show_home();
    let tabs = pair.here.state().tabs.values().cloned().collect::<Vec<_>>();
    let tabs = tabs
        .iter()
        .filter(|t| cleaned.contains(t.pin_key()))
        .map(|t| t.id.clone())
        .collect();
    pair.here.act(Action::CloseTabs {
        tabs,
        last_closes_window: false,
    });
    pair.settle();
    pair.here.assert_gone(&cleaned, "closed by hand after Undo");
    pair.there
        .assert_gone(&cleaned, "closed by hand after Undo");
}

fn clear_and_undo_elsewhere_after(wait: i64, forgets: bool) -> (Pair, Keys) {
    let mut pair = Pair::new();
    let cleaned = pair.open_and_clean("page", 1);
    pair.settle();
    if forgets {
        pair.drop_recently_cleaned();
    }
    let window = pair.there.window();
    pair.there.act(Action::ClearUnpinned {
        window: window.clone(),
    });
    pair.settle();
    pair.there.assert_gone(&cleaned, "after Clear");
    pair.pass(wait);
    pair.settle();
    pair.there.act(Action::UndoClear { window });
    pair.settle();
    pair.there.assert_open_once(&cleaned, "after Undo of Clear");
    (pair, cleaned)
}

#[test]
fn clear_and_undo_on_another_computer_does_not_open_a_tab_cleaned_here() {
    let (mut pair, cleaned) = clear_and_undo_elsewhere_after(0, true);
    pair.here.assert_gone(&cleaned, "Clear and Undo elsewhere");
    pair.pass(2 * DAY);
    pair.here.relaunch();
    pair.settle();
    pair.here.assert_gone(&cleaned, "two days later");
    pair.assert_still_open_there(&cleaned);
}

#[test]
fn a_tab_deleted_for_a_day_and_brought_back_elsewhere_opens_once_recently_cleaned_forgot_it() {
    let (pair, cleaned) = clear_and_undo_elsewhere_after(DAY, true);
    pair.here
        .assert_open_once(&cleaned, "deleted, then brought back elsewhere");
}

#[test]
fn a_tab_deleted_for_a_day_and_brought_back_elsewhere_stays_away_while_recently_cleaned_has_it() {
    let (pair, cleaned) = clear_and_undo_elsewhere_after(DAY, false);
    assert_eq!(pair.here.listed_as_cleaned(), 1);
    pair.here
        .assert_gone(&cleaned, "Recently Cleaned still has it");
}

#[test]
fn what_aged_out_is_read_once_so_a_key_dropped_later_stays_dropped() {
    let mut pair = Pair::new();
    let gone = pair.open_and_clean("page", 1);
    pair.settle();
    pair.pass(8 * DAY);
    pair.here.relaunch();
    assert_eq!(pair.here.state().closed.away_since_load.len(), 1);
    pair.here.sync(&pair.folder);
    pair.here.assert_gone(&gone, "aged out");
    pair.here.away.with(|list| {
        list.keep_keys(&profile(), |_| false);
    });
    assert_eq!(pair.here.away_times().len(), 0);
    pair.settle();
    pair.here.assert_open_once(&gone, "its key was dropped");
}

#[test]
fn a_list_with_no_record_behind_it_survives_syncs_and_a_reload() {
    let mut pair = Pair::new();
    pair.here.set_away("not-loaded-yet", START);
    let list = pair.here.away_times();
    pair.settle();
    pair.here.relaunch();
    pair.settle();
    assert_eq!(list.len(), 1);
    assert_eq!(pair.here.away_times(), list);
}

fn still_listed_after(deleted_ago: i64, switch: Option<(bool, i64)>) -> bool {
    let mut pair = Pair::new();
    pair.settle();
    let record = |at: i64, v: Value| SyncRecord {
        h: format_hlc(at, 0, "other"),
        v,
        o: ("other".into(), 1),
    };
    let key = format!("{OPEN_TAB}deleted");
    let here = &mut pair.here;
    let deleted_at = here.now() + SYNC_EVERY - deleted_ago;
    here.scope.put_record(&key, record(deleted_at, Value::Null));
    match switch {
        Some((on, later)) => {
            let value = serde_json::json!({ "on": on });
            let switched = record(deleted_at + later, value);
            here.scope.put_record(OPEN_TABS_ON, switched);
        }
        None => here.scope.drop_record(OPEN_TABS_ON),
    }
    here.set_away("deleted", START);
    here.sync(&pair.folder);
    here.away_times().contains_key("deleted")
}

#[test]
fn only_an_old_deletion_newer_than_the_switch_being_on_takes_a_tab_off_the_list() {
    let old = 2 * DAY;
    assert!(still_listed_after(old, None), "no switch record");
    assert!(still_listed_after(old, Some((false, -1))), "switched off");
    assert!(still_listed_after(old, Some((true, 0))), "equal stamps");
    assert!(still_listed_after(old, Some((true, 1))), "on again later");
    assert!(!still_listed_after(old, Some((true, -1))), "a real close");
}

#[test]
fn a_deletion_counts_only_after_a_day_and_never_from_a_clock_ahead() {
    let on = Some((true, -1));
    assert!(still_listed_after(0, on), "just deleted");
    assert!(still_listed_after(DAY - 1, on), "almost a day");
    assert!(!still_listed_after(DAY, on), "a day");
    assert!(still_listed_after(-3 * DAY, on), "a clock three days ahead");
}

#[test]
fn a_clean_up_changes_nothing_that_is_shared() {
    let mut pair = Pair::new();
    pair.here.open_many(&pair.here.window(), "page", 6);
    pair.settle();
    pair.pass(13 * HOUR);
    pair.settle();
    let before = pair.folder.files.lock().clone();
    let cleaned = pair.here.clean_by_hand();
    assert_eq!(cleaned.len(), 6);
    pair.settle();
    let remembered = pair.here.away_times().len();
    assert_eq!(remembered, 6, "only this computer remembers it");
    assert_eq!(*pair.folder.files.lock(), before);
}

#[test]
fn undo_counts_even_if_the_window_closes_before_the_next_sync() {
    let mut pair = Pair::new();
    let cleaned = pair.open_and_clean("page", 1);
    pair.settle();
    pair.here.undo_clean_up(&cleaned);
    pair.here.assert_open_once(&cleaned, "right after Undo");
    let window = pair.here.window();
    pair.here.act(Action::CloseWindow { window });
    pair.here.open_window();
    pair.settle();
    pair.here.assert_open_once(&cleaned, "in a new window");
}

#[test]
fn one_computer_closing_what_another_still_uses_opens_nothing_here() {
    let mut pair = Pair::new();
    let cleaned = pair.open_and_clean("page", 1);
    pair.settle();
    pair.drop_recently_cleaned();
    let key = cleaned.first().unwrap();
    let stamp = format_hlc(pair.here.now() + 1, 0, "late");
    let late = serde_json::json!({
        "v": 1, "kind": "log", "device": "late", "seq": 1, "at": pair.here.now(),
        "ops": [{ "k": format!("{OPEN_TAB}{key}"), "h": stamp, "v": null }],
    });
    pair.folder.write("p:shared", &late.to_string()).unwrap();
    pair.here.sync(&pair.folder);
    let mut next = (*pair.there.state()).clone();
    let id = TabId::new(key.as_str());
    let tab = Arc::make_mut(&mut next.tabs).get_mut(&id).unwrap();
    Arc::make_mut(tab).title = "Still in use".into();
    pair.there.store.replace(next);
    pair.settle();
    pair.there
        .assert_open_once(&cleaned, "the later write wins");
    pair.here.assert_gone(&cleaned, "the later write wins");
}

#[test]
fn within_a_week_opening_the_page_again_joins_the_other_computers_tab() {
    let mut pair = Pair::new();
    let cleaned = pair.open_and_clean("page", 1);
    pair.settle();
    pair.drop_recently_cleaned();
    let again = pair
        .here
        .open(&pair.here.window(), "https://page0.example/");
    pair.settle();
    assert_eq!(pair.here.keys().len(), 1);
    pair.here.assert_open_once(&cleaned, "the same page again");
    pair.assert_still_open_there(&cleaned);
    pair.here.act(Action::CloseTabs {
        tabs: vec![again],
        last_closes_window: false,
    });
    pair.settle();
    pair.here.assert_gone(&cleaned, "closed by hand");
    pair.there.assert_gone(&cleaned, "closed by hand");
}

const PAGE: &str = "https://daily.example/";

fn on_page(device: &Device) -> Keys {
    let state = device.state();
    let tabs = state.tabs.values().filter(|t| t.url == PAGE);
    let keys: Vec<String> = tabs.map(|t| t.pin_key().to_owned()).collect();
    let distinct: Keys = keys.iter().cloned().collect();
    assert_eq!(keys.len(), distinct.len(), "one tab per key");
    distinct
}

fn open_and_clean_page(pair: &mut Pair) -> Keys {
    let window = pair.here.window();
    let page = pair.here.open(&window, PAGE);
    pair.settle();
    assert_eq!(on_page(&pair.here).len(), 1);
    let cleaned = pair.here.clean(vec![page]);
    pair.settle();
    cleaned
}

#[test]
fn a_daily_page_never_piles_up_on_the_other_computer() {
    for (days, others) in [(5, 0), (3, 150)] {
        let mut pair = Pair::new();
        for day in 1..=days {
            open_and_clean_page(&mut pair);
            if others > 0 {
                let window = pair.here.window();
                let rest = pair.here.open_many(&window, &format!("day{day}-"), others);
                pair.settle();
                pair.here.clean(rest);
                assert_eq!(pair.here.listed_as_cleaned(), others);
            }
            pair.settle();
            let there = on_page(&pair.there).len();
            assert_eq!(there, 1, "day {day}, {others} other tabs a day");
            assert!(on_page(&pair.here).is_empty());
            pair.pass(DAY);
        }
    }
}

#[test]
fn after_a_week_opening_the_page_again_gives_each_computer_its_own_tab() {
    let mut pair = Pair::new();
    let theirs = open_and_clean_page(&mut pair);
    pair.pass(8 * DAY);
    pair.settle();
    let again = pair.here.open(&pair.here.window(), PAGE);
    pair.settle();
    let mine = on_page(&pair.here);
    assert_eq!(mine, Keys::from([again.as_str().to_owned()]));
    assert!(mine.is_disjoint(&theirs));
    let both: Keys = mine.union(&theirs).cloned().collect();
    assert_eq!(on_page(&pair.there), both);
    pair.here.act(Action::CloseTabs {
        tabs: vec![again],
        last_closes_window: false,
    });
    pair.settle();
    assert!(on_page(&pair.here).is_empty());
    assert_eq!(on_page(&pair.there), theirs, "their own tab stays");
}

fn close_the_window(pair: &mut Pair) {
    let window = pair.here.window();
    pair.here.act(Action::CloseWindow { window });
    pair.settle();
}

#[test]
fn a_page_never_cleaned_here_still_joins_the_waiting_tab() {
    let mut pair = Pair::new();
    pair.here.open(&pair.here.window(), PAGE);
    pair.settle();
    let theirs = on_page(&pair.there);
    close_the_window(&mut pair);
    let window = pair.here.open_window();
    pair.here.open(&window, PAGE);
    pair.settle();
    assert_eq!(on_page(&pair.here), theirs);
    assert_eq!(on_page(&pair.there), theirs);
}

#[test]
fn of_two_waiting_tabs_the_one_cleaned_long_ago_is_not_joined() {
    let mut pair = Pair::new();
    let long_ago = open_and_clean_page(&mut pair);
    pair.pass(8 * DAY);
    pair.settle();
    close_the_window(&mut pair);
    let other = pair.there.open(&pair.there.window(), PAGE);
    pair.settle();
    let window = pair.here.open_window();
    pair.here.open(&window, PAGE);
    pair.settle();
    let other = Keys::from([other.as_str().to_owned()]);
    assert_eq!(on_page(&pair.here), other);
    let both: Keys = long_ago.union(&other).cloned().collect();
    assert_eq!(on_page(&pair.there), both);
}

fn joins_when_cleaned_at(time: impl Fn(i64) -> i64) -> bool {
    let mut pair = Pair::new();
    let theirs = open_and_clean_page(&mut pair);
    pair.drop_recently_cleaned();
    let key = theirs.first().unwrap();
    pair.here.set_away(key, time(pair.here.now()));
    pair.settle();
    pair.here.assert_gone(&theirs, "whatever its time says");
    pair.here.open(&pair.here.window(), PAGE);
    pair.settle();
    let here = on_page(&pair.here);
    assert_eq!(here.len(), 1);
    here == theirs
}

#[test]
fn only_a_known_time_within_the_last_week_lets_a_page_join() {
    assert!(joins_when_cleaned_at(|now| now));
    assert!(joins_when_cleaned_at(|now| now - 7 * DAY + HOUR));
    assert!(!joins_when_cleaned_at(|now| now - 8 * DAY));
    assert!(joins_when_cleaned_at(|now| now + HOUR), "a clock set back");
    assert!(!joins_when_cleaned_at(|now| now + 3 * DAY));
    assert!(!joins_when_cleaned_at(|_| -5));
}

#[test]
fn syncs_without_changes_leave_the_times_alone() {
    let mut pair = Pair::new();
    open_and_clean_page(&mut pair);
    let before = pair.here.away_times();
    assert_eq!(before.len(), 1);
    for _ in 0..3 {
        pair.pass(HOUR);
        pair.settle();
    }
    assert_eq!(pair.here.away_times(), before);
}

fn retitle(device: &Device, key: &str, title: &str) {
    let update = PageUpdate {
        title: Some(title.into()),
        ..PageUpdate::default()
    };
    let tab = TabId::new(key);
    device.act(Action::UpdatePage { tab, update });
}

#[test]
fn a_tab_cleaned_in_the_middle_of_a_sync_is_not_opened_by_it() {
    let mut pair = Pair::new();
    let tab = pair.here.open(&pair.here.window(), PAGE);
    pair.settle();
    pair.pass(HOUR);
    retitle(&pair.there, tab.as_str(), "Edited elsewhere");
    pair.there.sync(&pair.folder);
    let (store, cleaned) = (pair.here.store.clone(), tab.clone());
    let clean_and_forget = move || {
        let tabs = vec![cleaned];
        store.dispatch(Action::CleanUpTabs { tabs }).unwrap();
        let mut next = (*store.snapshot()).clone();
        Arc::make_mut(&mut next.closed).cleaned_tabs.clear();
        store.replace(next);
    };
    *pair.folder.during_the_next_read.lock() = Some(Box::new(clean_and_forget));
    pair.here.sync(&pair.folder);
    let gone = Keys::from([tab.as_str().to_owned()]);
    pair.here.assert_gone(&gone, "the same sync");
    pair.settle();
    pair.here.assert_gone(&gone, "the syncs after it");
    pair.assert_still_open_there(&gone);
}

#[test]
fn a_synced_tab_that_moved_to_a_local_page_stays_gone_when_it_is_cleaned() {
    let mut pair = Pair::new();
    let tab = pair.here.open(&pair.here.window(), PAGE);
    pair.settle();
    let update = PageUpdate {
        url: Some("file:///local.html".into()),
        ..PageUpdate::default()
    };
    pair.here.act(Action::UpdatePage {
        tab: tab.clone(),
        update,
    });
    pair.settle();
    pair.here.clean(vec![tab.clone()]);
    pair.drop_recently_cleaned();
    let gone = Keys::from([tab.as_str().to_owned()]);
    for time in [0, 8 * DAY] {
        pair.pass(time);
        pair.here.relaunch();
        pair.settle();
        pair.here.assert_gone(&gone, "it had left the web");
    }
    pair.assert_still_open_there(&gone);
}
