use std::collections::HashMap;
use std::sync::Arc;

use crate::control_doorbell::{PromptResult, Question, TITLE, shown_window_unavailable};
use crate::coordinator::AppCoordinator;

struct OpenPrompt {
    coordinator: std::sync::Weak<AppCoordinator>,
    window: gpui::AnyWindowHandle,
    fallback: Option<gpui::EntityId>,
}

thread_local! {
    static OPEN_PROMPTS: std::cell::RefCell<HashMap<u64, OpenPrompt>> =
        std::cell::RefCell::new(HashMap::new());
}

fn settle_open_prompt(ask: u64, result: PromptResult) {
    let opened = OPEN_PROMPTS.with(|open| open.borrow_mut().remove(&ask));
    if let Some(coordinator) = opened.and_then(|open| open.coordinator.upgrade()) {
        coordinator.answer_control_peer(ask, result);
    }
}

fn prompt_buttons(question: &Question) -> Vec<gpui::PromptButton> {
    let cancel = question.cancel_choice();
    question
        .titles()
        .into_iter()
        .enumerate()
        .map(|(index, title)| {
            if index == cancel {
                gpui::PromptButton::cancel(title)
            } else {
                gpui::PromptButton::new(title)
            }
        })
        .collect()
}

pub fn present(
    coordinator: &Arc<AppCoordinator>,
    question: Question,
    window: Option<ardia_state::WindowId>,
    cx: &mut gpui::App,
) {
    let ask = question.ask;
    let policy = coordinator.control_policy();
    let parent = (!shown_window_unavailable(coordinator.config().background, &policy))
        .then_some(window)
        .flatten()
        .and_then(|window| coordinator.gpui_window(&window));
    let buttons = prompt_buttons(&question);
    let message = question.message();
    let asked = parent.and_then(|handle| {
        handle
            .update(cx, |_, window, cx| {
                if window.has_active_prompt() {
                    return None;
                }
                let answer = window.prompt(
                    gpui::PromptLevel::Warning,
                    TITLE,
                    Some(&message),
                    &buttons,
                    cx,
                );
                Some((answer, handle, window.active_prompt_id()))
            })
            .ok()
    });
    let (answer, window, fallback) = match asked {
        Some(Some(shown)) => shown,
        unasked => {
            let _counting = question.asked_under.enter();
            let result = if unasked.is_some() {
                PromptResult::Busy
            } else {
                PromptResult::Unshown
            };
            coordinator.answer_control_peer(ask, result);
            return;
        }
    };
    question.count_shown();
    OPEN_PROMPTS.with(|open| {
        open.borrow_mut().insert(
            ask,
            OpenPrompt {
                coordinator: Arc::downgrade(coordinator),
                window,
                fallback,
            },
        );
    });
    let count = buttons.len();
    let carried = question.asked_under;
    cx.spawn(async move |cx| {
        let result = match answer.await {
            Ok(index) => PromptResult::Chose(Some(index).filter(|index| *index < count)),
            Err(_) if window.update(cx, |_, _, _| ()).is_ok() => PromptResult::Replaced,
            Err(_) => PromptResult::Chose(None),
        };
        let _counting = carried.enter();
        settle_open_prompt(ask, result);
    })
    .detach();
}

pub fn dismiss(ask: u64, cx: &mut gpui::App) {
    if let Some(open) = OPEN_PROMPTS.with(|prompts| prompts.borrow_mut().remove(&ask)) {
        if let Some(id) = open.fallback {
            let _ = open
                .window
                .update(cx, |_, window, cx| window.dismiss_prompt(id, cx));
        }
        if let Some(coordinator) = open.coordinator.upgrade() {
            coordinator.answer_control_peer(ask, PromptResult::Chose(None));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::control_doorbell::tests::{ask_to_show, settling_rig_in, shown_count};

    fn question(ask: u64, remember: bool) -> Question {
        Question {
            ask,
            name: "ardia".into(),
            signed_by: "Not signed".into(),
            path: "/usr/bin/ardia".into(),
            identifier: "ardia".into(),
            remember,
            deadline: 0.0,
            asked_under: crate::counted::carried(),
        }
    }

    #[gpui::test]
    fn a_question_counts_as_shown_only_when_a_window_draws_it(cx: &mut gpui::TestAppContext) {
        let _scope = crate::control_scope::ControlScope::isolated();
        let _started = crate::telemetry::test_client::start_isolated(true);
        let (app, _) = settling_rig_in(None);
        cx.update(|cx| cx.set_prompt_builder(gpui::fallback_prompt_renderer));
        let id = ardia_state::WindowId::new("w");
        let window: gpui::AnyWindowHandle = cx.add_window(|_, _| gpui::Empty).into();
        app.bridge.lock().gpui.insert(id.clone(), window);
        let show = |ask, window| {
            let _ = shown_count();
            let question = ask_to_show(&app, question(ask, true));
            cx.update(|cx| present(&app, question, window, cx));
            cx.run_until_parked();
            shown_count()
        };
        assert_eq!(show(1, None), 0, "no window can show it");
        assert_eq!(show(2, Some(id.clone())), 1, "the window draws it");
        assert_eq!(show(3, Some(id)), 0, "another question is open there");
    }

    #[test]
    fn the_desktop_prompt_offers_the_mac_choices_with_the_last_one_as_cancel() {
        for remember in [true, false] {
            let question = question(1, remember);
            let buttons = prompt_buttons(&question);
            let labels: Vec<&str> = buttons.iter().map(|b| b.label().as_ref()).collect();
            assert_eq!(labels, question.titles());
            let cancels: Vec<usize> = (0..buttons.len())
                .filter(|&index| buttons[index].is_cancel())
                .collect();
            assert_eq!(cancels, vec![question.cancel_choice()]);
        }
    }
}
