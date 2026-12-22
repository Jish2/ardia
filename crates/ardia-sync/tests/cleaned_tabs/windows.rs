use super::*;

#[derive(Clone, Copy, Debug)]
struct Case {
    second_profile: bool,
    by_timer: bool,
    synced: bool,
}

fn clean_in_one_of_two_windows(case: Case) {
    let mut pair = Pair::new();
    pair.here.clean_up_every_day();
    pair.here.act(Action::UpdateSettings {
        patch: SettingsPatch::new().set("shareTabsAcrossWindows", true),
        from_sync: false,
    });
    let first = pair.here.window();
    let second = pair.here.open_window();
    let tabs = pair.here.open_many(&first, "shared", 6);
    let gone: Keys = tabs.iter().map(|id| id.as_str().to_owned()).collect();
    let copies = pair.here.keys().len();
    assert_eq!(copies, 12, "{case:?}: both windows list the six tabs");
    if case.second_profile {
        let made = pair.here.act(Action::CreateProfile {
            name: "Work".into(),
            color: None,
            icon: None,
        });
        pair.here.act(Action::SwitchProfile {
            window: second.clone(),
            profile: made.profile.unwrap(),
        });
    }
    if case.synced {
        pair.settle();
    }
    pair.pass(25 * HOUR);
    let cleaned = if case.by_timer {
        pair.here.timer_fires()
    } else {
        pair.here.clean_by_hand()
    };
    assert_eq!(cleaned, gone, "{case:?}: the clean-up takes all six");
    pair.here.open(&second, "https://after.example/");
    if case.second_profile {
        pair.here.act(Action::SwitchProfile {
            window: second,
            profile: profile(),
        });
    }
    pair.here.open(&first, "https://later.example/");
    if case.synced {
        pair.settle();
    }
    pair.here.assert_gone(&gone, &format!("{case:?}"));
    pair.here.relaunch();
    if case.synced {
        pair.settle();
    }
    pair.here
        .assert_gone(&gone, &format!("{case:?}, relaunched"));
}

#[test]
fn shared_windows_do_not_hand_a_cleaned_tab_back() {
    for second_profile in [false, true] {
        for by_timer in [false, true] {
            for synced in [false, true] {
                clean_in_one_of_two_windows(Case {
                    second_profile,
                    by_timer,
                    synced,
                });
            }
        }
    }
}
