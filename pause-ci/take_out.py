import sys

own = "crates/ardia-app/src/sync_engine/ui_bridge/own_try.rs"
bridge = "crates/ardia-app/src/sync_engine/ui_bridge.rs"
control = "crates/ardia-app/src/control_ops/sync.rs"
paused = "crates/ardia-app/src/sync_engine/ui_bridge/paused.rs"
loads = "crates/ardia-app/src/sync_engine/unfinished_loads.rs"

sets = {
    "D": [
        (own, "own.stops_running > 0", "own.stops_running > 99"),
        (own, "init.closed || init.load != Load::Paused || own.step", "init.closed || own.step"),
        (own, "let noted = loads.note_try(&crate::cli::current_app_version());", "loads.note_try(&crate::cli::current_app_version());\n    let noted = true;"),
        (paused, "SyncState::Updated => !own_try::note_round_done(coordinator),", "SyncState::Updated => {\n            own_try::note_round_done(coordinator);\n            true\n        }"),
        (paused, "(Load::Resumed, Step::Running) => loads.take_back_try(),", "(Load::Resumed, Step::Running) => {}"),
        (loads, "tried_by.as_deref() != Some(version)", "tried_by.is_none() || version.is_empty()"),
    ],
    "E": [
        (own, "loads.note_try(&crate::cli::current_app_version())", "!crate::cli::current_app_version().is_empty()"),
        (own, "init.closed || init.load", "init.load"),
        (paused, "(Load::Allowed, _) | (Load::Resumed, Step::RoundDone) => loads.forget(),", "(Load::Allowed, _) => loads.forget(),"),
    ],
    "G": [
        (bridge, "init.building && init.load != Load::Paused", "init.building"),
        (bridge, "                return;\n            }\n            paused::settle_after_a_while(&me, load, consent.clone());\n", "                return;\n            }\n"),
        (paused, "        if resumed {\n", "        if resumed && closed {\n"),
        (paused, "settled(coordinator, |load| load == since)", "settled(coordinator, |load| load == since || load == Load::Resumed)"),
        (control, "if !paused && let Err(e)", "if let Err(e)"),
    ],
    "F": [
        (paused, "        own_try::wait_for_the_try(coordinator);\n", ""),
        (own, "let Some(_serial) = drain_save.try_lock() else {", "let _serial = drain_save.try_lock();\n    if coordinator.is_shutting_down() {"),
        (loads, "            let tries_itself = tried_by.as_deref() != Some(version);", "            let tries_itself = tried_by.as_deref() == Some(version);"),
    ],
}

for path, old, new in sets[sys.argv[1]]:
    text = open(path).read()
    assert text.count(old) == 1, (path, text.count(old), old)
    open(path, "w").write(text.replace(old, new))
