use std::path::Path;
use std::process::{Command, Stdio};

use super::*;

const CASE: &str = "FAKE_ENGINE_FIRST_START";
const CASES: [&str; 3] = ["quit", "continue", "background"];
const LINK: &str = "https://fake-engine.test/while-asking";

const OLD_FILES: [(&str, &str); 3] = [
    (
        "downloads.json",
        r#"{"version":1,"items":[],"note":"earlier"}"#,
    ),
    ("session-backup-2.json", r#"{"version":11,"earlier":2}"#),
    ("Backups", "a file where the backups folder goes"),
];

pub(super) fn run_each_in_its_own_process() {
    let exe = std::env::current_exe().expect("the harness knows where it is");
    for case in CASES {
        let ended = Command::new(&exe)
            .env(CASE, case)
            .stdin(Stdio::null())
            .status()
            .expect("the harness starts itself again");
        assert!(ended.success(), "first start, {case}: {ended}");
    }
}

pub(super) fn run_named() -> bool {
    let Ok(case) = std::env::var(CASE) else {
        return false;
    };
    let data = tempfile::tempdir().expect("a scratch data folder");
    std::fs::write(data.path().join("session.json"), r#"{"version":11}"#).unwrap();
    for (name, text) in OLD_FILES {
        std::fs::write(data.path().join(name), text).unwrap();
    }
    unsafe {
        std::env::set_var("ARDIA_DATA_DIR", data.path());
        std::env::set_var("ARDIA_TEST_ADOPT", "1");
        std::env::remove_var("ARDIA_TEST_REFUSAL_ANSWER");
        match case.as_str() {
            "background" => std::env::set_var("ARDIA_BACKGROUND", "1"),
            _ => std::env::remove_var("ARDIA_BACKGROUND"),
        }
    }
    *UI_THREAD.lock().unwrap() = Some(std::thread::current().id());
    let app = App::load();
    match case.as_str() {
        "quit" => quits(&app, data.path()),
        "continue" => continues(&app, data.path()),
        "background" => ends_in_the_background(&app, data.path()),
        other => panic!("no first start case is called {other}"),
    }
    std::mem::forget(app);
    std::mem::forget(data);
    eprintln!("fake_engine: first start, {case}: all checks passed");
    true
}

fn assert_old_files_unchanged(data: &Path) {
    for (name, text) in OLD_FILES {
        assert_eq!(
            std::fs::read_to_string(data.join(name)).ok().as_deref(),
            Some(text),
            "{name} is as the earlier app left it"
        );
    }
}

fn wait_for_the_question(app: &App) -> u64 {
    app.start();
    let mut dialog = None;
    pump_until("the question about the backup to show", 60, || {
        dialog = platform::shown_window("Ardia");
        dialog.is_some()
    });
    assert!(
        ATTACHED.lock().unwrap().is_empty(),
        "no browser window opens before the answer"
    );
    assert!(calls("tab.create").is_empty());
    dialog.expect("shown")
}

fn quits(app: &App, data: &Path) {
    let dialog = wait_for_the_question(app);
    assert!(calls("app.quit").is_empty());
    platform::close_natively(dialog);
    pump_until("the app to ask for the quit", 30, || {
        !calls("app.quit").is_empty()
    });
    assert!(ATTACHED.lock().unwrap().is_empty());
    app.stop();
    assert_eq!(
        std::fs::read_to_string(data.join("session.json")).unwrap(),
        r#"{"version":11}"#
    );
    assert_old_files_unchanged(data);
}

fn continues(app: &App, data: &Path) {
    let dialog = wait_for_the_question(app);
    send_event("bridge", json!({ "event": "openUrls", "urls": [LINK] }));
    platform::press_down_then_enter(dialog);
    pump_until("a browser window after the answer", 60, || {
        !ATTACHED.lock().unwrap().is_empty()
    });
    pump_until("the link that came while the question showed", 30, || {
        calls("tab.create")
            .iter()
            .any(|call| call.args["url"] == LINK)
    });
    assert!(calls("app.quit").is_empty());
    assert_old_files_unchanged(data);
    app.stop();
    assert_old_files_unchanged(data);
    assert!(data.join("session.json").is_file());
}

fn ends_in_the_background(app: &App, data: &Path) {
    let started = unsafe { (app.start)(table()) };
    assert_ne!(started, ARDIA_APP_START_OK, "nobody is there to answer");
    let failure = text(unsafe { (app.failure)() });
    assert!(failure.contains("couldn't back up"), "{failure}");
    assert_eq!(platform::shown_window("Ardia"), None);
    assert!(ATTACHED.lock().unwrap().is_empty());
    assert_eq!(
        std::fs::read_to_string(data.join("session.json")).unwrap(),
        r#"{"version":11}"#
    );
    assert_old_files_unchanged(data);
}
