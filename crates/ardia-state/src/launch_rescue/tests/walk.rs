use std::collections::HashSet;

use super::*;

mod both;

const UNFINISHED_STARTS_BEFORE_RECOVERY: u32 = 2;
const CRASHES_BEFORE_AN_EMPTY_START: usize = 4;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
enum Ending {
    BeforeTheApp,
    Early,
    Settles,
    QuitsNormally,
    SignsOut,
    CancelsASignOutThenEndsEarly,
    CantWriteTheSessionAndEndsEarly,
}

const ENDINGS: [Ending; 4] = [
    Ending::BeforeTheApp,
    Ending::Early,
    Ending::Settles,
    Ending::QuitsNormally,
];

const SIGN_OUTS: [Ending; 4] = [
    Ending::Early,
    Ending::SignsOut,
    Ending::CancelsASignOutThenEndsEarly,
    Ending::BeforeTheApp,
];

const FAILED_WRITES: [Ending; 4] = [
    Ending::Early,
    Ending::CantWriteTheSessionAndEndsEarly,
    Ending::BeforeTheApp,
    Ending::Settles,
];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Clock {
    Steady,
    LocalTimeJumpsBack,
    SetBack,
}

impl Clock {
    fn set_aside_at(self, start: usize) -> SetAside {
        let jumped_back = 59 - start;
        let (named, made) = match self {
            Clock::Steady => (start, start),
            Clock::LocalTimeJumpsBack => (jumped_back, start),
            Clock::SetBack => (jumped_back, jumped_back),
        };
        SetAside {
            made: clock::at(made as u64),
            stamp: format!("20261222-0815{named:02}"),
        }
    }
}

trait Disk {
    fn begins(&mut self, _ending: Ending) {}
    fn unfinished_starts(&self) -> u32;
    fn guard_counts(&mut self, unfinished: u32);
    fn sign_out_asked(&mut self);
    fn sign_out_cancelled(&mut self);
    fn set_aside(&mut self, folder: SetAside) -> bool;
    fn prepare(&mut self, note: GuardNote, session_fits: bool) -> bool;
    fn session(&self) -> Option<u32>;
    fn save(&mut self, version: u32);
    fn aside(&self) -> Vec<(String, u32)>;
    fn settle(&mut self);
    fn remembers_a_try(&self) -> bool;
}

#[derive(PartialEq, Eq, Hash)]
struct Begun {
    ending: Ending,
    unfinished: u32,
    before_the_sign_out: Option<u32>,
    session: Option<u32>,
    aside: Vec<u32>,
    tried: Option<(Option<usize>, usize)>,
}

#[derive(Default)]
struct Model {
    begun: Vec<Begun>,
    session: Option<u32>,
    aside: Vec<SetAside>,
    versions: Vec<u32>,
    tried: Option<Try>,
    unfinished: u32,
    before_the_sign_out: Option<u32>,
}

impl Disk for Model {
    fn begins(&mut self, ending: Ending) {
        let place = |stamp: &str| self.aside.iter().position(|one| one.stamp == stamp);
        let tried = self.tried.as_ref();
        self.begun.push(Begun {
            ending,
            unfinished: self.unfinished,
            before_the_sign_out: self.before_the_sign_out,
            session: self.session,
            aside: self.versions.clone(),
            tried: tried.map(|one| (place(&one.stamp), one.known.len())),
        });
    }

    fn unfinished_starts(&self) -> u32 {
        self.unfinished
    }

    fn guard_counts(&mut self, unfinished: u32) {
        self.unfinished = unfinished;
    }

    fn sign_out_asked(&mut self) {
        self.before_the_sign_out = Some(std::mem::take(&mut self.unfinished));
    }

    fn sign_out_cancelled(&mut self) {
        self.unfinished = self.before_the_sign_out.take().unwrap_or(self.unfinished);
    }

    fn set_aside(&mut self, folder: SetAside) -> bool {
        let Some(moved) = self.session.take() else {
            return false;
        };
        self.aside.push(folder);
        self.versions.push(moved);
        true
    }

    fn prepare(&mut self, note: GuardNote, session_fits: bool) -> bool {
        if note.settled_before {
            self.tried = None;
            return false;
        }
        let session_saved = self.session.is_some();
        match plan(note, self.tried.as_ref(), &self.aside, session_saved) {
            Plan::AsUsual => false,
            Plan::LeaveUnloaded => true,
            Plan::Reopen(_) if !session_fits => false,
            Plan::Reopen(stamp) => {
                let chosen = self.aside.iter().position(|one| one.stamp == stamp);
                self.session = chosen.map(|at| self.versions[at]);
                self.tried = Some(Try::of(stamp, &self.aside));
                true
            }
        }
    }

    fn session(&self) -> Option<u32> {
        self.session
    }

    fn save(&mut self, version: u32) {
        self.session = Some(version);
    }

    fn aside(&self) -> Vec<(String, u32)> {
        let stamps = self.aside.iter().map(|one| one.stamp.clone());
        stamps.zip(self.versions.iter().copied()).collect()
    }

    fn settle(&mut self) {
        self.tried = None;
    }

    fn remembers_a_try(&self) -> bool {
        self.tried.is_some()
    }
}

struct Files(tempfile::TempDir, DataDir, SignOut);

fn version_in(path: &Path) -> Option<u32> {
    fs::read_to_string(path).ok()?.trim().parse().ok()
}

impl Disk for Files {
    fn unfinished_starts(&self) -> u32 {
        sign_out::count_the_guard_reads(&self.1)
    }

    fn guard_counts(&mut self, unfinished: u32) {
        sign_out::the_guard_writes(&self.1, unfinished);
    }

    fn sign_out_asked(&mut self) {
        self.2 = sign_out::asked(&self.1);
    }

    fn sign_out_cancelled(&mut self) {
        sign_out::cancelled(&self.2, &self.1);
    }

    fn set_aside(&mut self, folder: SetAside) -> bool {
        let from = self.0.path().join(SESSION);
        let to = self.0.path().join(RECOVERY_FOLDER).join(folder.stamp);
        fs::create_dir_all(&to).unwrap();
        let moved = from.exists() && fs::rename(from, to.join(SESSION)).is_ok();
        clock::folder_made(&to, folder.made);
        moved
    }

    fn prepare(&mut self, note: GuardNote, session_fits: bool) -> bool {
        if session_fits {
            return prepare(&self.1, note).unwrap();
        }
        prepare_with(&self.1, note, |_| Err(failed_write::no_space())).unwrap_or(false)
    }

    fn session(&self) -> Option<u32> {
        version_in(&self.0.path().join(SESSION))
    }

    fn save(&mut self, version: u32) {
        fs::write(self.0.path().join(SESSION), version.to_string()).unwrap();
    }

    fn aside(&self) -> Vec<(String, u32)> {
        let Ok(folders) = fs::read_dir(self.0.path().join(RECOVERY_FOLDER)) else {
            return Vec::new();
        };
        folders
            .map(|folder| folder.unwrap())
            .filter_map(|folder| {
                let version = version_in(&folder.path().join(SESSION))?;
                Some((folder.file_name().into_string().unwrap(), version))
            })
            .collect()
    }

    fn settle(&mut self) {
        forget_if_settled(&self.1).unwrap();
    }

    fn remembers_a_try(&self) -> bool {
        self.1.exists(TRIED)
    }
}

#[derive(Debug, Default, PartialEq, Eq)]
struct Seen {
    rescues: usize,
    empty_starts: usize,
    empty_after_a_missed_reset: usize,
    most_crashes_in_a_row: usize,
}

fn walk(
    disk: &mut impl Disk,
    endings: &[Ending],
    crashing: Option<u32>,
    clock: Clock,
    seen: &mut Seen,
) {
    let mut latest = 1;
    let mut unfinished_in_a_row = 0;
    let mut crashes = 0;
    let mut quit_with_a_try = false;
    let mut missed_reset = false;
    let mut kept: Vec<(String, u32)> = Vec::new();
    disk.save(latest);
    for (start, ending) in endings.iter().enumerate() {
        disk.begins(*ending);
        let unfinished = disk.unfinished_starts();
        let recovers = unfinished >= UNFINISHED_STARTS_BEFORE_RECOVERY;
        let note = GuardNote {
            settled_before: unfinished == 0,
            set_aside: recovers && disk.set_aside(clock.set_aside_at(start)),
        };
        disk.guard_counts(if recovers { 1 } else { unfinished + 1 });
        let now_kept = disk.aside();
        assert!(
            kept.iter().all(|one| now_kept.contains(one)),
            "{endings:?} at {start}"
        );
        kept = now_kept;
        missed_reset |= quit_with_a_try && *ending == Ending::BeforeTheApp;
        quit_with_a_try = false;
        let mut finishes = false;
        if *ending != Ending::BeforeTheApp {
            let session_fits = *ending != Ending::CantWriteTheSessionAndEndsEarly;
            let unloaded = disk.prepare(note, session_fits);
            assert_eq!(disk.aside().len(), kept.len(), "{endings:?} at {start}");
            let opened = disk.session();
            seen.rescues += usize::from(unloaded);
            if opened.is_none() {
                seen.empty_starts += 1;
                let after_enough = unfinished_in_a_row >= CRASHES_BEFORE_AN_EMPTY_START;
                seen.empty_after_a_missed_reset += usize::from(!after_enough);
                assert!(
                    after_enough || missed_reset || !session_fits,
                    "{endings:?} opened empty at {start}"
                );
            } else {
                assert!(
                    opened == Some(latest) || clock == Clock::SetBack,
                    "{endings:?} opened {opened:?} at {start}, not {latest}"
                );
                assert!(
                    unloaded || unfinished_in_a_row < 2,
                    "{endings:?} at {start}"
                );
            }
            if *ending == Ending::CancelsASignOutThenEndsEarly {
                let counted = disk.unfinished_starts();
                disk.sign_out_asked();
                assert_eq!(disk.unfinished_starts(), 0);
                disk.sign_out_cancelled();
                assert_eq!(disk.unfinished_starts(), counted);
            }
            let crashed = opened.is_some() && opened == crashing;
            crashes = if crashed { crashes + 1 } else { 0 };
            seen.most_crashes_in_a_row = seen.most_crashes_in_a_row.max(crashes);
            finishes = !crashed
                && !matches!(
                    ending,
                    Ending::Early
                        | Ending::CancelsASignOutThenEndsEarly
                        | Ending::CantWriteTheSessionAndEndsEarly
                );
        }
        assert!(
            disk.session() == Some(latest) || kept.iter().any(|(_, version)| *version == latest),
            "{endings:?} lost the session at {start}"
        );
        if finishes {
            if *ending == Ending::SignsOut {
                disk.sign_out_asked();
            } else {
                disk.guard_counts(0);
            }
            if *ending == Ending::Settles {
                disk.settle();
            }
            quit_with_a_try = disk.remembers_a_try();
            missed_reset = false;
            unfinished_in_a_row = 0;
            latest += 1;
            disk.save(latest);
        } else {
            unfinished_in_a_row += 1;
        }
    }
}

fn every_sequence(endings: &[Ending], starts: u32, mut visit: impl FnMut(&[Ending])) {
    for mut index in 0..endings.len().pow(starts) {
        let sequence: Vec<Ending> = (0..starts)
            .map(|_| {
                let ending = endings[index % endings.len()];
                index /= endings.len();
                ending
            })
            .collect();
        visit(&sequence);
    }
}

fn real_files_match_the_model(starts: &[Ending], crashing: Option<u32>, clock: Clock) {
    let mut seen = Seen::default();
    let mut compared = HashSet::new();
    every_sequence(starts, 5, |endings| {
        let mut model = Model::default();
        walk(&mut model, endings, crashing, clock, &mut seen);
        let before = compared.len();
        compared.extend(model.begun);
        if compared.len() > before {
            let both = &mut both::Both::new();
            walk(both, endings, crashing, clock, &mut Seen::default());
        }
    });
    assert!(seen.rescues > 0 && seen.empty_starts > 0, "{seen:?}");
}

#[test]
fn no_sequence_of_eight_starts_loses_a_fine_session() {
    let mut seen = Seen::default();
    every_sequence(&ENDINGS, 8, |endings| {
        let model = &mut Model::default();
        walk(model, endings, None, Clock::Steady, &mut seen);
    });
    assert!(seen.rescues > 0 && seen.empty_starts > 0, "{seen:?}");
}

#[test]
fn a_crashing_session_gets_an_empty_start_after_at_most_four_crashes() {
    for crashing in 1..=3 {
        let mut seen = Seen::default();
        every_sequence(&ENDINGS, 8, |endings| {
            let model = &mut Model::default();
            walk(model, endings, Some(crashing), Clock::Steady, &mut seen);
        });
        assert_eq!(seen.most_crashes_in_a_row, CRASHES_BEFORE_AN_EMPTY_START);
        assert!(seen.empty_starts > 0, "{seen:?}");
    }
}

#[test]
fn real_files_match_the_model_for_a_fine_session() {
    real_files_match_the_model(&ENDINGS[..3], None, Clock::Steady);
}

#[test]
fn real_files_match_the_model_for_a_crashing_session() {
    real_files_match_the_model(&ENDINGS[..3], Some(1), Clock::Steady);
}

#[test]
fn real_files_match_the_model_when_the_clock_jumps_back() {
    real_files_match_the_model(&ENDINGS[..3], None, Clock::LocalTimeJumpsBack);
    real_files_match_the_model(&ENDINGS[..3], Some(1), Clock::SetBack);
}

#[test]
fn a_clock_that_jumps_back_loses_nothing_and_keeps_the_crash_limit() {
    for clock in [Clock::LocalTimeJumpsBack, Clock::SetBack] {
        for crashing in [None, Some(1), Some(2)] {
            let mut seen = Seen::default();
            every_sequence(&ENDINGS, 8, |endings| {
                walk(&mut Model::default(), endings, crashing, clock, &mut seen);
            });
            let most = crashing.map_or(0, |_| CRASHES_BEFORE_AN_EMPTY_START);
            assert_eq!(seen.most_crashes_in_a_row, most, "{clock:?}");
            assert!(seen.rescues > 0 && seen.empty_starts > 0, "{seen:?}");
        }
    }
}

#[test]
fn real_files_match_the_model_when_starts_end_with_a_sign_out() {
    real_files_match_the_model(&SIGN_OUTS[..3], None, Clock::Steady);
    real_files_match_the_model(&SIGN_OUTS[..3], Some(1), Clock::Steady);
}

#[test]
fn sign_outs_never_lose_a_fine_session_or_hide_a_crashing_one() {
    for crashing in [None, Some(1), Some(2)] {
        let mut seen = Seen::default();
        every_sequence(&SIGN_OUTS, 8, |endings| {
            let model = &mut Model::default();
            walk(model, endings, crashing, Clock::Steady, &mut seen);
        });
        assert!(seen.rescues > 0 && seen.empty_starts > 0, "{seen:?}");
        let most = crashing.map_or(0, |_| CRASHES_BEFORE_AN_EMPTY_START);
        assert_eq!(seen.most_crashes_in_a_row, most);
    }
}

#[test]
fn real_files_match_the_model_when_the_session_cant_be_written() {
    real_files_match_the_model(&FAILED_WRITES[..3], None, Clock::Steady);
    real_files_match_the_model(&FAILED_WRITES[..3], Some(1), Clock::Steady);
}

#[test]
fn a_failed_write_loses_nothing_and_keeps_the_crash_limit() {
    for crashing in [None, Some(1), Some(2)] {
        let mut seen = Seen::default();
        every_sequence(&FAILED_WRITES, 8, |endings| {
            let model = &mut Model::default();
            walk(model, endings, crashing, Clock::Steady, &mut seen);
        });
        assert!(seen.rescues > 0 && seen.empty_starts > 0, "{seen:?}");
        let most = crashing.map_or(0, |_| CRASHES_BEFORE_AN_EMPTY_START);
        assert_eq!(seen.most_crashes_in_a_row, most);
    }
}
