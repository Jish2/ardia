use std::collections::BTreeMap;
use std::io::{self, Read};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Instant;

use ardia_fs::durable::{self, Options};
use ardia_fs::opened_file::{self, Links, Opened};
use ardia_state::closed::CleanedUp;
use ardia_state::{Millis, ProfileId};
use parking_lot::Mutex;
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};

pub const FILE: &str = "sync-tabs-away.json";
pub const MOST_KEYS: usize = 20_000;
pub const MOST_BYTES: usize = 16 << 20;
const VERSION: u64 = 1;

#[cfg(test)]
mod tests;
#[cfg(test)]
thread_local! {
    pub static WRITES: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

pub type Times = BTreeMap<String, Millis>;

#[derive(Serialize, Deserialize)]
struct Document {
    v: u64,
    profiles: BTreeMap<String, Times>,
    #[serde(flatten)]
    unknown: Map<String, Value>,
}

impl Default for Document {
    fn default() -> Document {
        Document {
            v: VERSION,
            profiles: BTreeMap::new(),
            unknown: Map::new(),
        }
    }
}

enum Found {
    Missing,
    Damaged,
    Good(Document),
}

fn parse(bytes: &[u8]) -> io::Result<Found> {
    #[derive(Deserialize)]
    struct Version {
        v: u64,
    }
    if bytes.len() > MOST_BYTES {
        return Ok(Found::Damaged);
    }
    let document = serde_json::from_slice::<Document>(bytes).ok();
    if let Some(document) = document.filter(|document| document.v <= VERSION) {
        return Ok(Found::Good(document));
    }
    match serde_json::from_slice::<Version>(bytes) {
        Ok(Version { v }) if v > VERSION => Err(io::Error::other(format!(
            "a newer version of Ardia wrote it (format {v})"
        ))),
        _ => Ok(Found::Damaged),
    }
}

fn valid(bytes: &[u8]) -> bool {
    matches!(parse(bytes), Ok(Found::Good(_)))
}

fn look(path: &Path) -> io::Result<Found> {
    let (file, meta) = match opened_file::open(path, Links::Follow) {
        Opened::Missing => return Ok(Found::Missing),
        Opened::Failed(problem) => return Err(problem),
        Opened::File(file, meta) => (file, meta),
    };
    if !meta.is_file() {
        return Err(io::Error::other("not a regular file"));
    }
    let mut bytes = Vec::new();
    file.take(MOST_BYTES as u64 + 1).read_to_end(&mut bytes)?;
    parse(&bytes)
}

fn read(path: &Path) -> io::Result<List> {
    let found = look(path)?;
    if let Found::Good(document) = found {
        return Ok(List::of(document));
    }
    let copy = durable::backup_path(path).map(|path| look(&path));
    match copy.transpose()? {
        Some(Found::Good(document)) => {
            log::warn!("[sync] {FILE} is missing or damaged; read its last good copy");
            Ok(List {
                unsaved: true,
                ..List::of(document)
            })
        }
        None | Some(Found::Missing) if matches!(found, Found::Missing) => Ok(List::default()),
        _ => {
            log::warn!("[sync] {FILE} is damaged and has no good copy, so it starts empty");
            Ok(List::default())
        }
    }
}

#[derive(Default)]
pub struct List {
    document: Document,
    unsaved: bool,
    said_full: bool,
    said_unsaved: bool,
}

impl List {
    fn of(document: Document) -> List {
        List {
            document,
            ..List::default()
        }
    }

    pub fn times(&self, profile: &ProfileId) -> Option<&Times> {
        self.document.profiles.get(profile.as_str())
    }

    pub fn add(&mut self, (profile, key, at): CleanedUp) {
        let keys = self.document.profiles.entry(profile.to_string());
        let keys = keys.or_default();
        let known = keys.get(&key).copied();
        if known.is_some_and(|known| known >= at) {
            return;
        }
        if known.is_none() && keys.len() >= MOST_KEYS {
            if !std::mem::replace(&mut self.said_full, true) {
                log::warn!("[sync] {FILE} is full, so newly cleaned tabs aren't added");
            }
            return;
        }
        keys.insert(key, at);
        self.unsaved = true;
    }

    pub fn remove(&mut self, profile: &ProfileId, key: &str) {
        if let Some(keys) = self.document.profiles.get_mut(profile.as_str()) {
            self.unsaved |= keys.remove(key).is_some();
        }
    }

    pub fn keep_keys(&mut self, profile: &ProfileId, mut keep: impl FnMut(&str) -> bool) {
        let Some(keys) = self.document.profiles.get_mut(profile.as_str()) else {
            return;
        };
        let before = keys.len();
        keys.retain(|key, _| keep(key));
        self.unsaved |= keys.len() != before;
    }

    pub fn keep_profiles(&mut self, keep: impl Fn(&str) -> bool) {
        let before = self.document.profiles.len();
        self.document.profiles.retain(|id, _| keep(id));
        self.unsaved |= self.document.profiles.len() != before;
    }

    fn write(&mut self, path: &Path) -> bool {
        if !self.unsaved {
            return true;
        }
        #[cfg(test)]
        WRITES.with(|writes| writes.set(writes.get() + 1));
        let written = serde_json::to_vec(&self.document)
            .map_err(io::Error::from)
            .and_then(|bytes| {
                if bytes.len() > MOST_BYTES {
                    return Err(io::Error::other("the list is too big to be read again"));
                }
                let options = Options::keeping_backup(valid).private();
                durable::replace_durably(path, &bytes, options)
            });
        self.unsaved = written.is_err();
        match written {
            Ok(()) => self.said_unsaved = false,
            Err(problem) if !self.said_unsaved => {
                self.said_unsaved = true;
                log::warn!("[sync] {FILE} couldn't be saved and will be tried again: {problem}");
            }
            Err(_) => {}
        }
        !self.unsaved
    }
}

enum Change {
    Cleaned(CleanedUp),
    OpenAgain(ProfileId, String),
}

#[derive(Default)]
pub struct TabsAway {
    path: Option<PathBuf>,
    waiting: Mutex<Vec<Change>>,
    list: Mutex<Option<List>>,
    said_unreadable: AtomicBool,
    closed: AtomicBool,
}

impl TabsAway {
    pub fn in_folder(data_dir: &Path) -> TabsAway {
        TabsAway {
            path: Some(data_dir.join(FILE)),
            ..TabsAway::default()
        }
    }

    pub fn cleaned(&self, tabs: impl IntoIterator<Item = CleanedUp>) {
        self.waiting
            .lock()
            .extend(tabs.into_iter().map(Change::Cleaned));
    }

    pub fn open_again<T>(&self, tabs: impl FnOnce() -> T)
    where
        T: IntoIterator<Item = (ProfileId, String)>,
    {
        let mut waiting = self.waiting.lock();
        let tabs = tabs().into_iter();
        waiting.extend(tabs.map(|(profile, key)| Change::OpenAgain(profile, key)));
    }

    pub fn with<R>(&self, work: impl FnOnce(&mut List) -> R) -> Option<R> {
        let mut list = self.list.lock();
        self.load(&mut list);
        self.current(&mut list).map(work)
    }

    pub fn if_loaded<R>(&self, work: impl FnOnce(&List) -> R) -> Option<R> {
        self.current(&mut self.list.lock()).map(|list| work(list))
    }

    pub fn save(&self) -> bool {
        self.write(&mut self.list.lock())
    }

    pub fn close_by(&self, deadline: Instant) -> bool {
        let Some(mut list) = self.list.try_lock_until(deadline) else {
            self.closed.store(true, Ordering::Release);
            return false;
        };
        let in_time = Instant::now() < deadline;
        let saved = !self.changed(&list) || in_time && self.write(&mut list);
        self.closed.store(true, Ordering::Release);
        if !saved {
            log::warn!("[sync] the tabs that were cleaned up couldn't be saved at quit");
        }
        true
    }

    fn changed(&self, list: &Option<List>) -> bool {
        list.as_ref().is_some_and(|list| list.unsaved) || !self.waiting.lock().is_empty()
    }

    fn write(&self, list: &mut Option<List>) -> bool {
        let Some(path) = self.path.as_ref().filter(|_| self.changed(list)) else {
            return true;
        };
        if self.closed.load(Ordering::Acquire) {
            return false;
        }
        self.load(list);
        self.current(list).is_some_and(|list| list.write(path))
    }

    fn load(&self, list: &mut Option<List>) {
        if list.is_none() {
            *list = self.read();
        }
    }

    fn current<'a>(&self, list: &'a mut Option<List>) -> Option<&'a mut List> {
        let list = list.as_mut()?;
        let changes = std::mem::take(&mut *self.waiting.lock());
        for change in changes {
            match change {
                Change::Cleaned(tab) => list.add(tab),
                Change::OpenAgain(profile, key) => list.remove(&profile, &key),
            }
        }
        Some(list)
    }

    fn read(&self) -> Option<List> {
        let Some(path) = &self.path else {
            return Some(List::default());
        };
        let read = read(path);
        if let Err(problem) = &read
            && !self.said_unreadable.swap(true, Ordering::Relaxed)
        {
            log::warn!(
                "[sync] {FILE} can't be read, so no tabs from other devices open here until it can: {problem}"
            );
        }
        read.ok()
    }
}
