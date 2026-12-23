use std::fs::{self, File};
use std::io::{self, Read};
use std::path::Path;
use std::sync::Arc;
use std::thread::JoinHandle;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use serde_json::{Value, json};

use crate::persistence::session::{LoadOptions, LoadReport, SESSION, SessionFiles};
use crate::persistence::{DataDir, Limits, PersistError};
use crate::store::{BrowserStore, load_state, now_ms};

mod sign_out;
pub use sign_out::SignOut;

pub const RECOVERY_FOLDER: &str = "Recovery";
pub const TRIED: &str = "launch-rescue.json";
const GUARD_HAS_SETTLED_AFTER: Duration = Duration::from_secs(20);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct GuardNote {
    pub set_aside: bool,
    pub settled_before: bool,
}

impl GuardNote {
    pub fn from_facts(facts: &Value) -> Option<GuardNote> {
        if facts.get("profileHeldByAnother")?.as_bool()? {
            return None;
        }
        Some(GuardNote {
            set_aside: facts.get("restoreStateSetAside")?.as_bool()?,
            settled_before: facts.get("unfinishedStartsBefore")?.as_u64()? == 0,
        })
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Plan<'a> {
    AsUsual,
    LeaveUnloaded,
    Reopen(&'a str),
}

#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
struct SetAside {
    made: SystemTime,
    stamp: String,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
struct Try {
    stamp: String,
    known: Vec<String>,
}

impl Try {
    fn of(stamp: &str, found: &[SetAside]) -> Try {
        Try {
            stamp: stamp.to_owned(),
            known: found.iter().map(|one| one.stamp.clone()).collect(),
        }
    }

    fn nothing_set_aside_since(&self, found: &[SetAside]) -> bool {
        found.iter().all(|one| self.known.contains(&one.stamp))
    }
}

fn plan<'a>(
    note: GuardNote,
    tried: Option<&Try>,
    found: &'a [SetAside],
    session_saved: bool,
) -> Plan<'a> {
    let chosen = match tried {
        _ if note.settled_before => None,
        None => found.iter().max(),
        Some(tried) if note.set_aside || !tried.nothing_set_aside_since(found) => None,
        Some(tried) => found.iter().find(|one| one.stamp == tried.stamp),
    };
    match chosen {
        None => Plan::AsUsual,
        Some(chosen) if !session_saved => Plan::Reopen(&chosen.stamp),
        Some(_) if tried.is_some() => Plan::LeaveUnloaded,
        Some(_) => Plan::AsUsual,
    }
}

fn is_stamp(name: &str) -> bool {
    let bytes = name.as_bytes();
    let shaped = bytes.len() == 15
        && bytes.iter().enumerate().all(|(at, byte)| match at {
            8 => *byte == b'-',
            _ => byte.is_ascii_digit(),
        });
    let within = |at: usize, low: u8, high: u8| {
        let value = (bytes[at] - b'0') * 10 + (bytes[at + 1] - b'0');
        (low..=high).contains(&value)
    };
    shaped
        && within(4, 1, 12)
        && within(6, 1, 31)
        && within(9, 0, 23)
        && within(11, 0, 59)
        && within(13, 0, 59)
}

fn set_aside_in(folder: &fs::DirEntry) -> Option<SetAside> {
    let stamp = folder.file_name().into_string().ok()?;
    let about = fs::symlink_metadata(folder.path()).ok()?;
    let holds_a_session = fs::symlink_metadata(folder.path().join(SESSION)).is_ok();
    (is_stamp(&stamp) && about.is_dir() && holds_a_session).then(|| SetAside {
        made: about.modified().unwrap_or(UNIX_EPOCH),
        stamp,
    })
}

fn set_aside_sessions(dir: &DataDir) -> Vec<SetAside> {
    let recovery = dir.root().join(RECOVERY_FOLDER);
    if !fs::symlink_metadata(&recovery).is_ok_and(|found| found.is_dir()) {
        return Vec::new();
    }
    let Ok(folders) = fs::read_dir(&recovery) else {
        return Vec::new();
    };
    folders
        .filter_map(Result::ok)
        .filter_map(|folder| set_aside_in(&folder))
        .collect()
}

fn read_up_to_the_limit(path: &Path) -> io::Result<Vec<u8>> {
    let mut bytes = Vec::new();
    File::open(path)?
        .take(Limits::SESSION.max_bytes as u64 + 1)
        .read_to_end(&mut bytes)?;
    Ok(bytes)
}

fn set_aside_session(dir: &DataDir, stamp: &str) -> Option<Vec<u8>> {
    let path = dir.root().join(RECOVERY_FOLDER).join(stamp).join(SESSION);
    fs::symlink_metadata(&path)
        .is_ok_and(|found| found.is_file())
        .then(|| read_up_to_the_limit(&path).unwrap_or_default())
}

fn tried(dir: &DataDir) -> Option<Try> {
    match dir.read_json(TRIED, Limits::DOCUMENT) {
        Ok(None) => None,
        Ok(Some(doc)) => Some(Try {
            stamp: doc["setAside"].as_str().unwrap_or_default().to_owned(),
            known: crate::json::strings(doc.get("known")),
        }),
        Err(_) => Some(Try::default()),
    }
}

fn reopen(
    dir: &DataDir,
    stamp: &str,
    found: &[SetAside],
    first_try: bool,
    write_session: impl FnOnce(&str) -> Result<bool, PersistError>,
) -> Result<bool, PersistError> {
    let Some(session) = set_aside_session(dir, stamp) else {
        return Ok(false);
    };
    let Try { stamp, known } = Try::of(stamp, found);
    let memory = json!({ "setAside": stamp, "known": known }).to_string();
    dir.write_atomic(TRIED, memory.as_bytes())?;
    let written = write_session(&String::from_utf8(session).unwrap_or_default());
    if written.is_err() && first_try && !dir.exists(SESSION) {
        let _ = forget_the_try(dir);
    }
    written
}

fn forget_the_try(dir: &DataDir) -> Result<(), PersistError> {
    if dir.exists(TRIED) {
        dir.remove(TRIED)?;
    }
    Ok(())
}

fn forget_if_settled(dir: &DataDir) -> Result<(), PersistError> {
    if sign_out::start_settled(dir)? {
        forget_the_try(dir)?;
    }
    Ok(())
}

fn forget_later(dir: DataDir, wait: Duration) -> io::Result<JoinHandle<()>> {
    std::thread::Builder::new()
        .name("ardia-launch-settled".into())
        .spawn(ardia_platform::scheduling::background(move || {
            std::thread::sleep(wait);
            let _ = forget_if_settled(&dir);
        }))
}

fn prepare(dir: &DataDir, note: GuardNote) -> Result<bool, PersistError> {
    prepare_with(dir, note, |session| {
        SessionFiles::new(dir.clone(), SESSION.to_owned()).write_session(session, now_ms())
    })
}

fn prepare_with(
    dir: &DataDir,
    note: GuardNote,
    write_session: impl FnOnce(&str) -> Result<bool, PersistError>,
) -> Result<bool, PersistError> {
    if note.settled_before {
        return forget_the_try(dir).map(|()| false);
    }
    let found = set_aside_sessions(dir);
    let before = tried(dir);
    match plan(note, before.as_ref(), &found, dir.exists(SESSION)) {
        Plan::AsUsual => Ok(false),
        Plan::LeaveUnloaded => Ok(true),
        Plan::Reopen(stamp) => reopen(dir, stamp, &found, before.is_none(), write_session),
    }
}

pub struct Opened {
    pub store: BrowserStore,
    pub report: LoadReport,
    pub tabs_unloaded: bool,
    pub problem: Option<PersistError>,
}

pub fn open(dir: DataDir, options: LoadOptions, note: Option<GuardNote>) -> io::Result<Opened> {
    let prepared = note.map_or(Ok(false), |note| prepare(&dir, note));
    let tabs_unloaded = matches!(prepared, Ok(true));
    let problem = prepared.err();
    if note.is_some() && dir.exists(TRIED) {
        let _ = forget_later(dir.clone(), GUARD_HAS_SETTLED_AFTER);
    }
    if !tabs_unloaded {
        let (store, report) = BrowserStore::open(dir, options)?;
        return Ok(Opened {
            store,
            report,
            tabs_unloaded,
            problem,
        });
    }
    let (as_chosen, _, _) = load_state(&dir, options, now_ms());
    let (store, report) = BrowserStore::open(
        dir,
        LoadOptions {
            restore_tabs_unloaded: Some(true),
            ..options
        },
    )?;
    store.edit(|opened| {
        let mut state = opened.clone();
        Arc::make_mut(&mut state.settings).restore_tabs_unloaded =
            as_chosen.settings.restore_tabs_unloaded;
        Some((state, ()))
    });
    Ok(Opened {
        store,
        report,
        tabs_unloaded,
        problem,
    })
}

#[cfg(test)]
mod tests;
