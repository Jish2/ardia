use ardia_state::model::LiveItem;

use super::*;

const PULL: &str = "https://github.com/a/b/pull/1";

fn live_item() -> LiveItem {
    LiveItem {
        folder_id: "folder".into(),
        item_id: "github:PR_1".into(),
        completed: false,
    }
}

#[test]
fn a_clean_up_takes_a_live_folder_tab_and_counts_it() {
    for by_timer in [false, true] {
        let pair = Pair::new();
        let here = &pair.here;
        here.clean_up_every_day();
        let window = here.window();
        let live = here.open(&window, PULL);
        here.act(Action::SetTabLiveItem {
            tab: live.clone(),
            live_item: Some(live_item()),
            home: Some(Some(PULL.into())),
        });
        let plain = here.open(&window, "https://plain.example/");
        pair.pass(25 * HOUR);
        let cleaned = if by_timer {
            here.timer_fires()
        } else {
            here.clean_by_hand()
        };
        let both: Keys = [live, plain].map(|id| id.as_str().to_owned()).into();
        assert_eq!(cleaned, both, "by the timer: {by_timer}");
        assert_eq!(here.listed_as_cleaned(), 2);
        here.undo_clean_up(&both);
        let state = here.state();
        let back: Vec<_> = state.tabs.values().filter(|t| t.url == PULL).collect();
        assert_eq!(back.len(), 1, "Undo brings the page back once");
        assert_eq!(back[0].live_item, None, "as a tab of its own");
    }
}
