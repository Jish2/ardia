use std::fs;
use std::io::ErrorKind;
use std::sync::atomic::{AtomicBool, Ordering};

use parking_lot::Mutex;

use crate::persistence::{DataDir, PersistError};

pub(super) const UNFINISHED_STARTS: &str = "launch-starts.txt";
pub(super) const KEPT_COUNT: &str = "launch-starts-before-sign-out.txt";
const LONGEST_COUNT: usize = 32;

pub(super) fn start_settled(dir: &DataDir) -> Result<bool, PersistError> {
    let count = dir.read(UNFINISHED_STARTS, LONGEST_COUNT)?;
    Ok(count.is_some_and(|count| count.trim_ascii() == b"0"))
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Step {
    Lock,
    Write,
}

#[derive(Default)]
pub struct SignOut {
    asked: AtomicBool,
    count_kept: Mutex<bool>,
}

impl SignOut {
    pub fn asked(&self) {
        self.asked.store(true, Ordering::SeqCst);
    }

    pub fn cancelled(&self) -> bool {
        self.asked.swap(false, Ordering::SeqCst)
    }

    pub fn note_the_latest(&self, dir: &DataDir) -> Result<(), PersistError> {
        self.note_the_latest_in_steps(dir, |_| {})
    }

    pub(super) fn note_the_latest_in_steps(
        &self,
        dir: &DataDir,
        reached: impl Fn(Step),
    ) -> Result<(), PersistError> {
        reached(Step::Lock);
        let mut count_kept = self.count_kept.lock();
        let asked = self.asked.load(Ordering::SeqCst);
        reached(Step::Write);
        if asked {
            *count_kept |= keep_the_count(dir)?;
        } else if *count_kept {
            put_the_count_back(dir)?;
            *count_kept = false;
        }
        Ok(())
    }
}

fn keep_the_count(dir: &DataDir) -> Result<bool, PersistError> {
    ardia_profile::strict::blocking(ardia_profile::strict::Blocking::File);
    let (starts, kept) = (dir.path(UNFINISHED_STARTS)?, dir.path(KEPT_COUNT)?);
    dir.fence().commit(|| match fs::rename(&starts, &kept) {
        Ok(()) => Ok(true),
        Err(problem) if problem.kind() == ErrorKind::NotFound => Ok(false),
        Err(problem) => Err(problem),
    })
}

fn put_the_count_back(dir: &DataDir) -> Result<(), PersistError> {
    ardia_profile::strict::blocking(ardia_profile::strict::Blocking::File);
    let (starts, kept) = (dir.path(UNFINISHED_STARTS)?, dir.path(KEPT_COUNT)?);
    dir.fence().commit(|| {
        if let Err(problem) = fs::hard_link(&kept, &starts)
            && problem.kind() != ErrorKind::AlreadyExists
        {
            return Err(problem);
        }
        fs::remove_file(&kept)
    })
}
