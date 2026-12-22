use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant};

use ardia_state::actions::{Action, NewTab, ProfilePatch};
use ardia_state::ids::IdGen;
use ardia_state::persistence::session::{LoadOptions, session_from_doc};
use ardia_state::sync_api::SyncState;
use ardia_state::{BrowserState, BrowserStore, ProfileId};
use serde_json::{Value, json};

use crate::SyncEngine;
use crate::crash_tests::stored_doc;
use crate::keys::{FileKeyStore, KeyStore};
use crate::tests::{fresh_store, open_engine, open_win, pstr};

const LIST: &str = "sync-tabs-away.json";
const WAITING_FILE: &str = "sync.json";

fn close(engine: &SyncEngine) {
    engine.shutdown_by(Instant::now() + Duration::from_secs(20));
}

fn cycles(engine: &SyncEngine) {
    for _ in 0..3 {
        engine.run_cycle_now(false, false);
    }
}

fn read(path: &Path) -> Value {
    serde_json::from_slice(&fs::read(path).unwrap()).unwrap()
}

fn write_stores(root: &Path) {
    let (synced, vault) = (root.join("synced"), root.join("vault"));
    fs::create_dir_all(&synced).unwrap();
    fs::create_dir_all(&vault).unwrap();
    let profile = ProfileId::new("default");
    let store = fresh_store("writer");
    let window = open_win(&store, &profile, Some("file:///home.html"));
    let engine = open_engine(&synced, store.clone(), "writer");
    engine.turn_on(&pstr(&vault)).unwrap();
    cycles(&engine);
    let patch = ProfilePatch {
        sync_tabs: Some(true),
        ..ProfilePatch::default()
    };
    let on = Action::UpdateProfile {
        profile: profile.clone(),
        patch,
    };
    store.dispatch(on).unwrap();
    assert!(engine.set_open_tabs_synced(&profile, true));
    let tab = NewTab {
        url: Some("https://cleaned.example/".into()),
        background: true,
        ..NewTab::default()
    };
    let opened = store.dispatch(Action::NewTab { window, tab }).unwrap();
    cycles(&engine);
    let tabs = vec![opened.tab.unwrap()];
    store.dispatch(Action::CleanUpTabs { tabs }).unwrap();
    cycles(&engine);
    close(&engine);
    fs::write(root.join("session.json"), store.snapshot().session_json()).unwrap();
    let times = read(&synced.join(LIST))["profiles"]["default"].clone();
    assert_eq!(times.as_object().unwrap().len(), 1);

    let fixtures = concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/src/store/fixtures/with-device"
    );
    for name in ["waiting", "locked"] {
        let dir = root.join(name);
        fs::create_dir_all(&dir).unwrap();
        for file in fs::read_dir(fixtures).unwrap().map(Result::unwrap) {
            fs::copy(file.path(), dir.join(file.file_name())).unwrap();
        }
        let mut doc = read(&dir.join(WAITING_FILE));
        doc["folder"] = json!(pstr(&root.join("not-there")));
        fs::write(dir.join(WAITING_FILE), serde_json::to_vec(&doc).unwrap()).unwrap();
        let list =
            json!({ "v": 1, "profiles": { "default": { "cleaned": 1_795_000_000_000_i64 } } });
        fs::write(dir.join(LIST), serde_json::to_vec(&list).unwrap()).unwrap();
    }
    assert!(FileKeyStore::new(&root.join("waiting")).save(&[9u8; 32], "DEV"));
}

fn browser(root: &Path) -> Arc<BrowserStore> {
    let saved = read(&root.join("session.json"));
    let options = LoadOptions {
        restore_session: Some(true),
        ..LoadOptions::default()
    };
    let (session, _) = session_from_doc(saved.as_object().unwrap().clone(), options);
    let state = BrowserState::from_session(session, ardia_state::store::now_ms());
    let ids = IdGen::with_launch("loader");
    Arc::new(BrowserStore::in_memory(state, ids))
}

fn list_in(dir: &Path) -> Vec<u8> {
    fs::read(dir.join(LIST)).unwrap()
}

fn report(name: &str, before: &[u8], dir: &Path) {
    assert!(list_in(dir) == before, "{name}: the file is left alone");
    println!("LIST {name}: left alone");
}

fn change_a_setting(engine: &SyncEngine, dir: &Path) {
    let on = !read_doc(dir)["types"]["history"].as_bool().unwrap();
    assert!(engine.set_type_synced("history", on), "a setting is saved");
    close(engine);
    assert_eq!(read_doc(dir)["types"]["history"], json!(on));
}

fn read_doc(dir: &Path) -> Value {
    let waiting = dir.join(WAITING_FILE);
    let doc = waiting.exists().then(|| read(&waiting));
    let doc = doc.filter(|doc| doc.get("deviceId").is_some());
    doc.unwrap_or_else(|| stored_doc(dir))
}

fn load_stores(root: &Path) {
    let synced = root.join("synced");
    let before = list_in(&synced);
    let engine = open_engine(&synced, browser(root), "loader");
    cycles(&engine);
    assert!(engine.enabled());
    assert_eq!(engine.published().status.state, SyncState::Updated);
    change_a_setting(&engine, &synced);
    report("in the sync store", &before, &synced);

    let waiting = root.join("waiting");
    let before = list_in(&waiting);
    let engine = open_engine(&waiting, fresh_store("moving"), "loader");
    cycles(&engine);
    let (state, inner) = (engine.published().status.state, engine.inner.lock());
    let open = state != SyncState::Locked && !inner.writer.deferred();
    assert!(open && inner.writer.problem().is_none(), "after the move");
    drop(inner);
    assert!(engine.enabled());
    change_a_setting(&engine, &waiting);
    report("moved out of sync.json", &before, &waiting);

    let locked = root.join("locked");
    let before = list_in(&locked);
    let engine = open_engine(&locked, fresh_store("locked"), "loader");
    cycles(&engine);
    assert!(engine.enabled());
    assert_eq!(engine.published().status.state, SyncState::Locked);
    change_a_setting(&engine, &locked);
    report("waiting in sync.json", &before, &locked);
}

#[test]
fn stores_with_a_list_of_cleaned_tabs_load_and_save() {
    let part = |name: &str| std::env::var_os(name).map(PathBuf::from);
    match (part("ARDIA_LIST_WRITE"), part("ARDIA_LIST_LOAD")) {
        (Some(root), _) => write_stores(&root),
        (_, Some(root)) => load_stores(&root),
        _ => {
            let root = tempfile::tempdir().unwrap();
            write_stores(root.path());
            load_stores(root.path());
            load_stores(root.path());
        }
    }
}
