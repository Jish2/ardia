use super::*;

fn left_open(pair: &mut Pair, count: usize) -> Keys {
    let window = pair.here.window();
    pair.here.open_many(&window, "left", count);
    pair.settle();
    pair.here.keys().into_iter().collect()
}

fn assert_nothing_was_removed(pair: &Pair, keys: &Keys) {
    pair.there.assert_open_once(keys, "the other computer");
    for key in keys {
        assert!(pair.here.has_live_record(key), "{key} here");
        assert!(pair.there.has_live_record(key), "{key} there");
    }
    let closes = pair.here.doc.lock().extra.get("tabCloses").cloned();
    assert_eq!(closes, None, "no close waits to be sent");
}

#[test]
fn tabs_left_out_by_start_fresh_stay_away_here_and_open_elsewhere() {
    let mut pair = Pair::new();
    let left = left_open(&mut pair, 3);
    assert_eq!(left.len(), 3);
    pair.here.start_fresh();
    pair.here.assert_gone(&left, "right after the start");
    pair.here.sync(&pair.folder);
    pair.here.assert_gone(&left, "after the first sync");
    for days in [0, 1, 8, 40] {
        pair.pass(days * DAY);
        let state = pair.there.state();
        let used = state.tabs.values().find(|t| left.contains(t.pin_key()));
        let tab = used.unwrap().id.clone();
        pair.there.act(Action::ActivateTab { tab });
        pair.settle();
        pair.here
            .assert_gone(&left, &format!("{days} more days on"));
        assert_nothing_was_removed(&pair, &left);
    }
}

#[test]
fn tabs_left_out_stay_away_at_the_next_starts_too() {
    let mut pair = Pair::new();
    let left = left_open(&mut pair, 3);
    pair.here.start_fresh();
    pair.settle();
    pair.here.relaunch();
    pair.settle();
    pair.here
        .assert_gone(&left, "after a start that restores tabs");
    pair.here.start_fresh();
    pair.settle();
    pair.here.assert_gone(&left, "after another fresh start");
    assert_nothing_was_removed(&pair, &left);
}

#[test]
fn a_start_that_restores_tabs_keeps_nothing_away() {
    let mut pair = Pair::new();
    let left = left_open(&mut pair, 3);
    pair.here.relaunch();
    pair.settle();
    pair.here.assert_open_once(&left, "restored");
    assert_nothing_was_removed(&pair, &left);
}

#[test]
fn reopening_the_window_brings_the_tabs_back_once() {
    let mut pair = Pair::new();
    let left = left_open(&mut pair, 3);
    pair.here.start_fresh();
    pair.settle();
    let id = pair.here.state().closed.windows[0].id.clone();
    pair.here.act(Action::RestoreClosed { id, window: None });
    pair.settle();
    pair.here.assert_open_once(&left, "reopened");
    pair.here.relaunch();
    pair.settle();
    pair.here.assert_open_once(&left, "reopened, then restored");
    assert_nothing_was_removed(&pair, &left);
}

#[test]
fn a_tab_opened_elsewhere_after_a_fresh_start_still_arrives() {
    let mut pair = Pair::new();
    let left = left_open(&mut pair, 1);
    pair.here.start_fresh();
    pair.settle();
    let window = pair.there.window();
    let new = pair.there.open(&window, "https://new.example/").to_string();
    pair.settle();
    pair.here
        .assert_open_once(&Keys::from([new]), "opened elsewhere");
    pair.here.assert_gone(&left, "left out");
}

#[test]
fn only_tabs_that_can_sync_are_kept_away() {
    let mut pair = Pair::new();
    let left = left_open(&mut pair, 3);
    pair.here.start_fresh();
    pair.settle();
    let listed = pair.here.away.if_loaded(|list| -> Keys {
        let times = list.times(&profile());
        times.unwrap().keys().cloned().collect()
    });
    assert_eq!(listed, Some(left), "not the file:// start page");
}
