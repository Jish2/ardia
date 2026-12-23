use crate::control_doorbell::{
    tests::{coordinator_with_control, open_questions, settling_rig_in},
    *,
};
use crate::control_peer::{ControlPeer, HALF_HOUR_SECONDS, PeerToken, Policy};
use crate::coordinator::{AppCoordinator, ShellEffect};
use std::os::unix::net::UnixStream as Stream;
use std::sync::{Arc, atomic::AtomicBool};
use std::time::Duration;

#[test]
fn a_linux_relaunch_can_open_links_without_program_access() {
    for control_on in [false, true] {
        let (app, _) = coordinator_with_control(control_on);
        app.set_control_policy(Policy {
            own_code: Some(crate::control_peer::resolve_self()),
            ..Policy::default()
        });
        let (stream, _peer) = Stream::pair().expect("pair");
        let grant = app
            .admit_control_peer(40, &stream, &AtomicBool::new(false))
            .expect("the second launch can hand off links");
        assert!(grant.launch_only);
        assert_eq!(
            app.answer_control_from(
                40,
                "open_url",
                &serde_json::json!({"url": "https://a.test"})
            )
            .expect("a launch link opens"),
            serde_json::json!({"opened": true})
        );
        assert_eq!(
            app.answer_control_from(
                40,
                "open_urls",
                &serde_json::json!({"urls": ["https://b.test", "https://a.test"]})
            )
            .expect("a launch's links open as one batch"),
            serde_json::json!({"opened": 2})
        );
        assert!(app.control_admits(40, "open_window").is_ok());
        for method in ["status", "subscribe", "quit"] {
            assert!(app.control_admits(40, method).is_err(), "{method}");
        }
        assert_eq!(app.claim_control_token_scope(40), None);
    }
}

#[test]
fn a_linux_launch_after_an_update_replaced_the_running_browser_still_hands_off_links() {
    let me = std::fs::read_link("/proc/self/exe")
        .expect("own executable")
        .into_os_string()
        .into_string()
        .expect("utf-8 path");
    let folder = std::path::Path::new(&me)
        .parent()
        .expect("folder")
        .display()
        .to_string();
    for (own, admitted) in [
        (format!("{me} (deleted)"), true),
        (format!("{folder}/chrome (deleted)"), false),
        ("/usr/lib/ardia/ardia (deleted)".to_owned(), false),
    ] {
        let (app, _) = coordinator_with_control(false);
        app.set_control_policy(Policy {
            own_code: Some(crate::control_peer::ControlPeer::unknown(1)),
            own_executable: Some(own.clone()),
            ..Policy::default()
        });
        let (stream, _peer) = Stream::pair().expect("pair");
        let grant = app.admit_control_peer(40, &stream, &AtomicBool::new(false));
        assert_eq!(
            grant.as_ref().is_ok_and(|grant| grant.launch_only),
            admitted,
            "{own}"
        );
    }
}

struct RunningProgram(PeerToken);

impl PeerSource for RunningProgram {
    fn identify(&self, _: std::os::fd::RawFd) -> Option<(ControlPeer, PeerToken)> {
        Some((crate::control_peer::resolve(&self.0), self.0))
    }

    fn alive(&self, token: &PeerToken) -> bool {
        crate::control_peer::alive(token)
    }
}

fn linux_rig(data: &std::path::Path) -> Arc<AppCoordinator> {
    let (app, _) = settling_rig_in(Some(data.to_owned()));
    app.set_waker(|| {});
    app.start();
    app.dispatch_action(ardia_state::Action::UpdateSettings {
        patch: ardia_state::settings::SettingsPatch::new().set("cliControl", true),
        from_sync: false,
    })
    .expect("settings");
    app.pump();
    app.set_control_policy(Policy::default());
    app
}

fn admit_answering(
    app: &Arc<AppCoordinator>,
    connection: u64,
    choice: usize,
) -> (Result<Grant, Option<Outcome>>, Option<Question>) {
    let (stream, other) = Stream::pair().expect("pair");
    let admitting = {
        let app = app.clone();
        std::thread::spawn(move || {
            let _other = other;
            app.admit_control_peer(connection, &stream, &AtomicBool::new(false))
                .map_err(|refused| refused.map(|refused| refused.outcome))
        })
    };
    let deadline = std::time::Instant::now() + Duration::from_secs(20);
    let mut asked = None;
    while !admitting.is_finished() {
        app.pump();
        for effect in app.take_effects() {
            if let ShellEffect::AskControlPeer { question, .. } = effect {
                app.answer_control_peer(question.ask, PromptResult::Chose(Some(choice)));
                asked = Some(question);
            }
        }
        assert!(std::time::Instant::now() < deadline, "no admission");
        std::thread::sleep(Duration::from_millis(5));
    }
    (admitting.join().expect("admitting"), asked)
}

#[test]
fn a_linux_program_can_be_remembered_and_its_changed_file_is_asked_about_again() {
    use crate::control_peer::linux_tests::programs;
    let _scope = crate::control_scope::ControlScope::isolated();
    let data = tempfile::tempdir().expect("data");
    let folder = tempfile::tempdir().expect("folder");
    let path = programs::install(folder.path());
    let shown = path.to_str().expect("utf-8").to_owned();
    let app = linux_rig(data.path());
    let first = programs::run(&path);
    app.set_control_peers(Arc::new(RunningProgram(first.token)));
    let (granted, asked) = admit_answering(&app, 1, 2);
    let asked = asked.expect("the first connection is asked about");
    assert!(asked.remember);
    assert_eq!(
        asked.titles(),
        REMEMBER_CHOICES
            .iter()
            .map(|(title, _)| *title)
            .collect::<Vec<_>>()
    );
    assert_eq!(asked.path, shown);
    let key = format!("code:{}:{shown}", programs::hash_of(&path));
    assert_eq!(
        granted.expect("Always Allow lets it in").key.as_deref(),
        Some(key.as_str())
    );
    let saved = crate::control_approvals::load(data.path(), now_seconds()).entries;
    assert_eq!(
        saved
            .iter()
            .map(|a| (a.key.as_str(), a.until))
            .collect::<Vec<_>>(),
        vec![(key.as_str(), None)]
    );
    let (again, asked_again) = admit_answering(&app, 2, 3);
    assert_eq!(asked_again, None, "a remembered program isn't asked again");
    assert_eq!(
        again.expect("let straight back in").key.as_deref(),
        Some(key.as_str())
    );
    drop(first);
    programs::change(&path);
    let changed = programs::run(&path);
    app.set_control_peers(Arc::new(RunningProgram(changed.token)));
    let before = now_seconds();
    let (granted, asked) = admit_answering(&app, 3, 1);
    assert!(asked.expect("the changed file is asked about").remember);
    let changed_key = format!("code:{}:{shown}", programs::hash_of(&path));
    assert_ne!(changed_key, key);
    assert_eq!(
        granted
            .expect("Allow for 30 Minutes lets it in")
            .key
            .as_deref(),
        Some(changed_key.as_str())
    );
    let saved = crate::control_approvals::load(data.path(), now_seconds()).entries;
    let until = saved
        .iter()
        .find(|a| a.key == changed_key)
        .and_then(|a| a.until)
        .expect("a timed approval");
    assert!(
        until >= before + HALF_HOUR_SECONDS - 1.0
            && until <= now_seconds() + HALF_HOUR_SECONDS + 1.0
    );
}

#[test]
fn a_deleted_linux_program_is_only_offered_allow_once_and_nothing_is_saved() {
    use crate::control_peer::linux_tests::programs;
    let _scope = crate::control_scope::ControlScope::isolated();
    let data = tempfile::tempdir().expect("data");
    let folder = tempfile::tempdir().expect("folder");
    let path = programs::install(folder.path());
    let app = linux_rig(data.path());
    let running = programs::run(&path);
    std::fs::remove_file(&path).expect("remove");
    app.set_control_peers(Arc::new(RunningProgram(running.token)));
    let (granted, asked) = admit_answering(&app, 1, 0);
    let asked = asked.expect("asked");
    assert!(!asked.remember);
    assert_eq!(asked.titles(), vec!["Allow Once", "Don't Allow"]);
    assert_eq!(granted.expect("Allow Once lets it in").key, None);
    assert!(
        crate::control_approvals::load(data.path(), now_seconds())
            .entries
            .is_empty()
    );
}

struct Bench {
    app: Arc<AppCoordinator>,
    window: gpui::AnyWindowHandle,
    data: tempfile::TempDir,
    _folder: tempfile::TempDir,
    _program: crate::control_peer::linux_tests::programs::Program,
}

struct Waiting {
    connection: u64,
    program: Option<Stream>,
    stop: Arc<AtomicBool>,
    admitting: Option<std::thread::JoinHandle<Result<Grant, Option<Outcome>>>>,
}

impl Drop for Waiting {
    fn drop(&mut self) {
        self.stop.store(true, std::sync::atomic::Ordering::Release);
        if let Some(admitting) = self.admitting.take() {
            let _ = admitting.join();
        }
    }
}

impl Bench {
    fn new(cx: &mut gpui::TestAppContext) -> Self {
        use crate::control_peer::linux_tests::programs;
        let data = tempfile::tempdir().expect("data");
        let folder = tempfile::tempdir().expect("folder");
        let path = programs::install(folder.path());
        let app = linux_rig(data.path());
        let program = programs::run(&path);
        app.set_control_peers(Arc::new(RunningProgram(program.token)));
        cx.update(|cx| cx.set_prompt_builder(gpui::fallback_prompt_renderer));
        let window = cx.add_window(|_, _| gpui::Empty).into();
        Self {
            app,
            window,
            data,
            _folder: folder,
            _program: program,
        }
    }

    fn connect(&self, connection: u64) -> Waiting {
        let (stream, program) = Stream::pair().expect("pair");
        let stop = Arc::new(AtomicBool::new(false));
        let (app, stopping) = (self.app.clone(), stop.clone());
        let admitting = std::thread::spawn(move || {
            app.admit_control_peer(connection, &stream, &stopping)
                .map_err(|refused| refused.map(|refused| refused.outcome))
        });
        Waiting {
            connection,
            program: Some(program),
            stop,
            admitting: Some(admitting),
        }
    }

    fn step(&self, cx: &mut gpui::TestAppContext) {
        self.app.pump();
        for effect in self.app.take_effects() {
            match effect {
                ShellEffect::AskControlPeer { question, window } => {
                    let window = window.expect("a window to ask in");
                    self.app
                        .bridge
                        .lock()
                        .gpui
                        .insert(window.clone(), self.window);
                    cx.update(|cx| present(&self.app, question, Some(window), cx));
                }
                ShellEffect::DismissControlPeer { ask } => cx.update(|cx| dismiss(ask, cx)),
                _ => {}
            }
        }
        cx.run_until_parked();
    }

    fn until(
        &self,
        cx: &mut gpui::TestAppContext,
        what: &str,
        mut held: impl FnMut(&Self, &mut gpui::TestAppContext) -> bool,
    ) {
        let deadline = std::time::Instant::now() + Duration::from_secs(10);
        while !held(self, cx) {
            assert!(std::time::Instant::now() < deadline, "after 10 s: {what}");
            self.step(cx);
            std::thread::sleep(Duration::from_millis(5));
        }
    }

    fn drawn(&self, cx: &mut gpui::TestAppContext) -> Option<gpui::EntityId> {
        self.window
            .update(cx, |_, window, _| window.active_prompt_id())
            .ok()
            .flatten()
    }

    fn ask_something_else(
        &self,
        cx: &mut gpui::TestAppContext,
    ) -> futures::channel::oneshot::Receiver<usize> {
        self.window
            .update(cx, |_, window, cx| {
                let buttons = ["Quit", "Keep Downloading"];
                window.prompt(gpui::PromptLevel::Warning, "Quit?", None, &buttons, cx)
            })
            .expect("the window is open")
    }

    fn close_question(&self, cx: &mut gpui::TestAppContext) {
        self.window
            .update(cx, |_, window, cx| {
                let shown = window.active_prompt_id().expect("a question");
                window.dismiss_prompt(shown, cx);
            })
            .expect("the window is open");
    }

    fn assert_paused(&self, cx: &mut gpui::TestAppContext, connection: u64, why: Unanswered) {
        let shown = self.drawn(cx);
        let refused = self.refused(cx, self.connect(connection));
        assert!(
            matches!(
                refused,
                Some(Outcome::Unanswered { why: told, seconds_left: 1..=30 }) if told == why
            ),
            "{refused:?}"
        );
        assert_eq!(self.drawn(cx), shown, "nothing new is asked");
    }

    fn refused(&self, cx: &mut gpui::TestAppContext, mut waiting: Waiting) -> Option<Outcome> {
        let connection = waiting.connection;
        self.until(cx, "the program is still waiting", |_, _| {
            waiting.admitting.as_ref().is_some_and(|a| a.is_finished())
        });
        let answer = waiting.admitting.take().expect("admitting").join();
        assert!(!self.app.control_connection_live(connection));
        assert!(
            crate::control_approvals::load(self.data.path(), now_seconds())
                .entries
                .is_empty()
        );
        answer.expect("admitting").expect_err("never a yes")
    }
}

#[gpui::test]
fn a_replaced_question_ends_at_once_and_only_the_first_time_may_come_right_back(
    cx: &mut gpui::TestAppContext,
) {
    let _threads = crate::test_fixtures::AppThreads::may_wake_windows(cx);
    let _scope = crate::control_scope::ControlScope::isolated();
    let bench = Bench::new(cx);
    for (connection, told) in [(1, Outcome::Replaced), (2, Unanswered::Replaced.paused())] {
        let waiting = bench.connect(connection);
        bench.until(cx, "no question", |bench, cx| bench.drawn(cx).is_some());
        let mut other = bench.ask_something_else(cx);
        let shown = bench.drawn(cx);
        assert_eq!(bench.refused(cx, waiting), Some(told));
        assert_eq!(bench.drawn(cx), shown, "the other question stays");
        assert_eq!(other.try_recv(), Ok(None));
        bench.close_question(cx);
    }
    bench.assert_paused(cx, 3, Unanswered::Replaced);
}

#[gpui::test]
fn a_question_ends_at_once_with_its_window_and_never_moves_to_the_next(
    cx: &mut gpui::TestAppContext,
) {
    let _threads = crate::test_fixtures::AppThreads::may_wake_windows(cx);
    let _scope = crate::control_scope::ControlScope::isolated();
    let mut bench = Bench::new(cx);
    let waiting = bench.connect(1);
    bench.until(cx, "no question", |bench, cx| bench.drawn(cx).is_some());
    bench
        .window
        .update(cx, |_, window, _| window.remove_window())
        .expect("the window is open");
    assert_eq!(
        bench.refused(cx, waiting),
        Some(Unanswered::WindowClosed.paused())
    );
    bench.window = cx.add_window(|_, _| gpui::Empty).into();
    bench.assert_paused(cx, 2, Unanswered::WindowClosed);
}

#[gpui::test]
fn a_programs_question_never_pushes_another_question_away(cx: &mut gpui::TestAppContext) {
    let _threads = crate::test_fixtures::AppThreads::may_wake_windows(cx);
    let _scope = crate::control_scope::ControlScope::isolated();
    let bench = Bench::new(cx);
    let mut other = bench.ask_something_else(cx);
    let shown = bench.drawn(cx);
    for (connection, told) in [(1, Outcome::Busy), (2, Unanswered::Busy.paused())] {
        let waiting = bench.connect(connection);
        assert_eq!(bench.refused(cx, waiting), Some(told));
        assert_eq!(bench.drawn(cx), shown, "the first question is still there");
        assert_eq!(other.try_recv(), Ok(None), "and still waits for its answer");
    }
    bench.assert_paused(cx, 3, Unanswered::Busy);
}

#[gpui::test]
fn a_program_that_gives_up_takes_its_question_with_it(cx: &mut gpui::TestAppContext) {
    let _threads = crate::test_fixtures::AppThreads::may_wake_windows(cx);
    let _scope = crate::control_scope::ControlScope::isolated();
    let bench = Bench::new(cx);
    let mut waiting = bench.connect(1);
    bench.until(cx, "no question", |bench, cx| bench.drawn(cx).is_some());
    drop(waiting.program.take());
    bench.until(cx, "the question stays", |bench, cx| {
        bench.drawn(cx).is_none()
    });
    assert_eq!(open_questions(&bench.app), (None, Vec::new()));
}
