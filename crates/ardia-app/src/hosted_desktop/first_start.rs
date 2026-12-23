use std::cell::RefCell;
use std::sync::Arc;

use ardia_engine::{BrowserEngine, EngineEvent, EventSubscription};
use parking_lot::Mutex;

use crate::adopt::{Answer, Refusal, Unanswered};
use crate::instance::InstanceLock;

type RestOfTheStart = Box<dyn FnOnce() -> anyhow::Result<super::Booted>>;

struct Arrivals {
    kept: Arc<Mutex<Vec<EngineEvent>>>,
    _listening: EventSubscription,
}

impl Arrivals {
    fn until_the_app_listens(engine: &dyn BrowserEngine) -> Arrivals {
        let kept: Arc<Mutex<Vec<EngineEvent>>> = Arc::default();
        let listening = engine.subscribe();
        let (keeping, bus) = (kept.clone(), engine.events().clone());
        listening.set_tap(move |event| {
            if asks_for_pages(event) && bus.subscriber_count() == 1 {
                keeping.lock().push(event.clone());
            }
        });
        Arrivals {
            kept,
            _listening: listening,
        }
    }

    fn take(self) -> Vec<EngineEvent> {
        std::mem::take(&mut *self.kept.lock())
    }
}

struct Asking {
    instance: InstanceLock,
    engine: Arc<dyn BrowserEngine>,
    rest: Option<RestOfTheStart>,
    arrivals: Arrivals,
    app: Option<gpui::ApplicationHandle>,
}

thread_local! {
    static ASKING: RefCell<Option<Asking>> = const { RefCell::new(None) };
}

pub(super) fn is_asking() -> bool {
    ASKING.with(|slot| slot.try_borrow().map(|slot| slot.is_some()).unwrap_or(true))
}

pub(super) fn engine() -> Option<Arc<dyn BrowserEngine>> {
    ASKING.with(|slot| {
        let slot = slot.try_borrow().ok()?;
        slot.as_ref().map(|asking| asking.engine.clone())
    })
}

pub(super) fn refused(refusal: &Refusal) -> anyhow::Error {
    crate::adopt::refuse_without_backup(refusal);
    anyhow::anyhow!("Ardia didn't start because it couldn't back up its earlier data: {refusal}")
}

pub(super) fn ask(
    engine: Arc<dyn BrowserEngine>,
    app: gpui::Application,
    instance: InstanceLock,
    unanswered: Unanswered,
    rest: RestOfTheStart,
) -> anyhow::Result<()> {
    let refusal = unanswered.refusal().clone();
    let arrivals = Arrivals::until_the_app_listens(engine.as_ref());
    ASKING.set(Some(Asking {
        instance,
        engine,
        rest: Some(rest),
        arrivals,
        app: None,
    }));
    let app = app
        .with_quit_mode(gpui::QuitMode::Explicit)
        .run_embedded(move |cx| {
            crate::shell::claim_identity(cx);
            unanswered.ask(cx, answered)
        });
    if app.update(|cx| cx.windows().is_empty()) {
        drop(ASKING.take());
        return Err(refused(&refusal));
    }
    ASKING.with_borrow_mut(|slot| {
        if let Some(asking) = slot {
            asking.app = Some(app);
        }
    });
    log::info!("asking whether to start without a backup of the earlier data");
    Ok(())
}

fn answered(answer: Answer, refusal: Refusal, cx: &mut gpui::App) {
    let opened = ASKING.with_borrow(|slot| slot.as_ref().is_some_and(|it| it.app.is_some()));
    if !opened {
        return;
    }
    match answer {
        Answer::Quit => {
            crate::adopt::refuse_without_backup(&refusal);
            super::request_quit();
        }
        Answer::ContinueWithoutBackup => {
            if let Err(problem) = go_on(cx) {
                log::error!("Ardia couldn't start without a backup: {problem:#}");
                super::request_quit();
            }
        }
    }
}

fn go_on(cx: &mut gpui::App) -> anyhow::Result<()> {
    let Some(rest) =
        ASKING.with_borrow_mut(|slot| slot.as_mut().and_then(|asking| asking.rest.take()))
    else {
        return Ok(());
    };
    let booted = rest()?;
    let Some(asking) = ASKING.take() else {
        return Ok(());
    };
    super::HOSTED.set(Some(super::Hosted {
        instance: asking.instance,
        coordinator: booted.coordinator.clone(),
        app: asking.app,
        kept: booted.kept,
    }));
    crate::shell::install(
        cx,
        booted.coordinator,
        booted.wakes,
        crate::shell::ShellMode::Hosted,
    );
    for event in asking.arrivals.take() {
        asking.engine.events().publish(event);
    }
    Ok(())
}

fn asks_for_pages(event: &EngineEvent) -> bool {
    match event {
        EngineEvent::OpenUrls { .. } => true,
        EngineEvent::WindowRequested { private, urls, .. } => *private || !urls.is_empty(),
        _ => false,
    }
}

pub(super) fn stop() {
    let Some(asking) = ASKING.take() else {
        return;
    };
    let Asking { instance, app, .. } = asking;
    if let Some(app) = app {
        app.update(|cx| {
            for window in cx.windows() {
                let _ = window.update(cx, |_, window, _| window.remove_window());
            }
        });
    }
    drop(instance);
    log::info!("the engine is stopping: the question about the backup is closed");
}

#[cfg(test)]
mod tests {
    use super::*;
    use ardia_engine::LinkActivation;

    #[test]
    fn a_link_reaches_either_the_question_or_the_app_and_never_both() {
        let engine = ardia_engine::MockBrowserEngine::started();
        let link = |url: &str| EngineEvent::OpenUrls {
            urls: vec![url.to_owned()],
            sender: None,
            activation: LinkActivation::default(),
        };
        let arrivals = Arrivals::until_the_app_listens(&engine);
        engine.events().publish(link("https://before.test/"));
        engine.events().publish(EngineEvent::DockReopen);
        let app = engine.subscribe();
        engine.events().publish(link("https://during.test/"));
        assert_eq!(app.drain(), [link("https://during.test/")]);
        let kept = arrivals.take();
        assert_eq!(kept, [link("https://before.test/")]);
        assert_eq!(engine.events().subscriber_count(), 1);
        for event in kept {
            engine.events().publish(event);
        }
        assert_eq!(app.drain(), [link("https://before.test/")]);
    }

    #[test]
    fn a_link_opened_while_the_question_shows_is_kept_and_a_bare_second_launch_is_not() {
        let window = |private, urls: &[&str]| EngineEvent::WindowRequested {
            private,
            urls: urls.iter().map(|url| (*url).to_owned()).collect(),
            activation: LinkActivation::default(),
        };
        assert!(asks_for_pages(&window(false, &["https://a.test/"])));
        assert!(asks_for_pages(&window(true, &[])));
        assert!(!asks_for_pages(&window(false, &[])));
        assert!(!asks_for_pages(&EngineEvent::Started));
        assert!(asks_for_pages(&EngineEvent::OpenUrls {
            urls: vec!["https://a.test/".into()],
            sender: None,
            activation: LinkActivation::default(),
        }));
    }
}
