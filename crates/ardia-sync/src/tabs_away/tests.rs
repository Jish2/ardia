use std::fs;

use serde_json::json;
use tempfile::TempDir;

use super::*;

const LONG_KEY: &str = "00000000-0000-4000-8000-000000000001";

fn profile() -> ProfileId {
    ProfileId::default_profile()
}

fn tab(key: &str, at: Millis) -> CleanedUp {
    (profile(), key.to_owned(), at)
}

fn folder() -> TempDir {
    tempfile::tempdir().unwrap()
}

fn file(dir: &TempDir) -> PathBuf {
    dir.path().join(FILE)
}

fn backup(dir: &TempDir) -> PathBuf {
    durable::backup_path(&file(dir)).unwrap()
}

fn away(dir: &TempDir) -> TabsAway {
    TabsAway::in_folder(dir.path())
}

fn on_disk(dir: &TempDir) -> Value {
    serde_json::from_slice(&fs::read(file(dir)).unwrap()).unwrap()
}

fn document(keys: Value) -> Value {
    json!({ "v": 1, "profiles": { "default": keys } })
}

fn write(path: &Path, value: &Value) {
    fs::write(path, serde_json::to_vec(value).unwrap()).unwrap();
}

fn listed(away: &TabsAway) -> Option<Vec<String>> {
    away.with(|list| {
        let times = list.times(&profile()).into_iter().flatten();
        times.map(|(key, _)| key.clone()).collect()
    })
}

fn writes_of(work: impl FnOnce()) -> usize {
    let before = WRITES.with(std::cell::Cell::get);
    work();
    WRITES.with(std::cell::Cell::get) - before
}

#[test]
fn many_keys_are_one_write_and_known_keys_are_none() {
    let dir = folder();
    let away = away(&dir);
    assert_eq!(writes_of(|| assert!(away.save())), 0);
    assert!(!file(&dir).exists(), "nothing was noted");
    let many = || (0..500).map(|n| tab(&format!("tab-{n}"), 7));
    away.cleaned(many());
    away.open_again(|| [(profile(), "tab-1".to_owned())]);
    assert_eq!(writes_of(|| assert!(away.save())), 1);
    assert_eq!(listed(&away).unwrap().len(), 499);
    away.cleaned(many().filter(|(_, key, _)| key != "tab-1"));
    away.open_again(|| [(profile(), "never-cleaned".to_owned())]);
    assert_eq!(writes_of(|| assert!(away.save())), 0);
}

#[test]
fn the_file_holds_keys_and_times_and_keeps_what_it_does_not_know() {
    let dir = folder();
    let first = away(&dir);
    first.cleaned([tab("a", 7)]);
    assert!(first.save());
    assert_eq!(on_disk(&dir), document(json!({ "a": 7 })));
    let mut newer = document(json!({ "a": 7 }));
    newer["later"] = json!({ "x": [1, "two"] });
    write(&file(&dir), &newer);
    let next = away(&dir);
    next.cleaned([tab("b", 9)]);
    assert!(next.save());
    newer["profiles"]["default"]["b"] = json!(9);
    assert_eq!(on_disk(&dir), newer);
}

#[test]
fn cleaned_restored_and_cleaned_again_ends_as_cleaned() {
    let dir = folder();
    let away = away(&dir);
    let restored = || [(profile(), "a".to_owned())];
    away.cleaned([tab("a", 1)]);
    away.open_again(restored);
    away.cleaned([tab("a", 2)]);
    assert_eq!(listed(&away).unwrap(), ["a"]);
    away.cleaned([tab("a", 3)]);
    away.open_again(restored);
    assert_eq!(listed(&away).unwrap(), [""; 0]);
    away.cleaned([tab("a", 5), tab("a", 4)]);
    assert!(away.save());
    assert_eq!(on_disk(&dir), document(json!({ "a": 5 })), "the later time");
}

#[test]
fn a_crash_at_any_step_of_a_write_leaves_the_old_list_or_the_new_one() {
    let (old, new) = (json!({ "a": 1 }), json!({ "a": 1, "b": 2 }));
    let bytes = serde_json::to_vec(&document(new)).unwrap();
    let options = Options::keeping_backup(valid).private();
    let mut seen = Vec::new();
    for steps in 0..=durable::plan::KEEPING_BACKUP.len() {
        for earlier in [None, Some(&old)] {
            let dir = folder();
            if let Some(earlier) = earlier {
                write(&file(&dir), &document(earlier.clone()));
            }
            durable::replace_then_stop_after(&file(&dir), &bytes, options, steps).unwrap();
            let after = away(&dir);
            let keys = listed(&after).expect("the list can be read");
            let was = earlier.map_or(vec![], |_| vec!["a"]);
            assert!(keys == was || keys == ["a", "b"], "step {steps}: {keys:?}");
            seen.push(keys.len());
            after.cleaned([tab("c", 3)]);
            assert!(after.save(), "step {steps}: the next write works");
            assert!(listed(&away(&dir)).unwrap().contains(&"c".to_owned()));
        }
    }
    assert!(seen.contains(&0) && seen.contains(&1) && seen.contains(&2));
}

fn with_a_good_copy(primary: &[u8]) -> TempDir {
    let dir = folder();
    write(&backup(&dir), &document(json!({ "good": 1 })));
    fs::write(file(&dir), primary).unwrap();
    dir
}

fn too_big() -> Vec<u8> {
    let mut big = document(json!({ "big": 1 }));
    big["padding"] = json!("x".repeat(MOST_BYTES));
    serde_json::to_vec(&big).unwrap()
}

#[test]
fn a_damaged_or_oversized_file_is_read_from_its_last_good_copy() {
    let whole = serde_json::to_vec(&document(json!({ "a": 1 }))).unwrap();
    let damaged = [
        Vec::new(),
        whole[..whole.len() / 2].to_vec(),
        b"[]".to_vec(),
        br#"{"v":1,"profiles":{"default":{"a":"soon"}}}"#.to_vec(),
        br#"{"v":1,"profiles":{"default":["a"]}}"#.to_vec(),
        br#"{"profiles":{}}"#.to_vec(),
        too_big(),
    ];
    for (case, bytes) in damaged.iter().enumerate() {
        let dir = with_a_good_copy(bytes);
        let after = away(&dir);
        assert_eq!(listed(&after).unwrap(), ["good"], "case {case}");
        assert!(after.save());
        assert_eq!(on_disk(&dir), document(json!({ "good": 1 })), "mended");
        assert_eq!(listed(&away(&dir)).unwrap(), ["good"], "case {case}");
        let copy = fs::read(backup(&dir)).unwrap();
        assert!(valid(&copy), "case {case}: the good copy stays good");
        fs::write(file(&dir), bytes).unwrap();
        fs::write(backup(&dir), bytes).unwrap();
        let empty = away(&dir);
        assert_eq!(listed(&empty).unwrap(), [""; 0], "case {case}");
        empty.cleaned([tab("b", 2)]);
        assert!(empty.save());
        assert_eq!(on_disk(&dir), document(json!({ "b": 2 })));
    }
}

#[test]
fn a_save_keeps_the_list_before_it_as_the_good_copy() {
    let dir = folder();
    let first = away(&dir);
    for (key, at) in [("a", 1), ("b", 2)] {
        first.cleaned([tab(key, at)]);
        assert!(first.save());
    }
    fs::write(file(&dir), b"{").unwrap();
    assert_eq!(listed(&away(&dir)).unwrap(), ["a"]);
}

#[test]
fn a_missing_file_is_read_from_its_last_good_copy() {
    let dir = with_a_good_copy(b"");
    fs::remove_file(file(&dir)).unwrap();
    let after = away(&dir);
    assert_eq!(listed(&after).unwrap(), ["good"]);
    assert!(after.save());
    assert_eq!(on_disk(&dir), document(json!({ "good": 1 })), "mended");
}

#[test]
fn only_a_settle_or_a_save_reads_the_disk() {
    let dir = folder();
    write(&file(&dir), &document(json!({ "a": 1 })));
    let away = away(&dir);
    away.cleaned([tab("b", 2)]);
    let count = || away.if_loaded(|list| list.times(&profile()).unwrap().len());
    assert_eq!(count(), None);
    assert!(away.save());
    assert_eq!(count(), Some(2));
}

#[test]
fn a_missing_file_without_a_copy_is_an_empty_list() {
    let dir = folder();
    assert_eq!(listed(&away(&dir)).unwrap(), [""; 0]);
    assert!(!file(&dir).exists());
}

#[test]
fn a_higher_version_is_left_byte_for_byte_and_new_keys_wait() {
    let soon = || Instant::now() + std::time::Duration::from_secs(20);
    let shape_fits = br#"{ "v": 2, "profiles": { "default": { "a": 7 } } }"#.as_slice();
    let shape_changed = br#"{ "v": 2, "profiles": { "default": { "a": { "at": 7 } } } }"#;
    for newer in [shape_fits, shape_changed] {
        for only_the_copy in [false, true] {
            let dir = folder();
            let held = if only_the_copy {
                backup(&dir)
            } else {
                write(&backup(&dir), &document(json!({ "older": 1 })));
                file(&dir)
            };
            fs::write(&held, newer).unwrap();
            assert!(!valid(newer));
            let quits = away(&dir);
            quits.cleaned([tab("b", 2)]);
            assert!(quits.close_by(soon()));
            let away = away(&dir);
            away.cleaned([tab("b", 2)]);
            assert_eq!(listed(&away), None);
            assert!(!away.save());
            assert_eq!(fs::read(&held).unwrap(), newer);
            assert_eq!(file(&dir).exists(), !only_the_copy);
            write(&held, &document(json!({ "a": 1 })));
            assert!(away.save());
            assert_eq!(on_disk(&dir), document(json!({ "a": 1, "b": 2 })));
        }
    }
}

#[cfg(windows)]
#[test]
fn a_file_another_program_holds_is_saved_once_it_lets_go() {
    use std::os::windows::fs::OpenOptionsExt;
    const NOTHING: u32 = 0;
    const READING: u32 = 1;
    const READING_AND_WRITING: u32 = 3;
    for shared in [NOTHING, READING, READING_AND_WRITING] {
        let dir = folder();
        write(&file(&dir), &document(json!({ "a": 1 })));
        let away = away(&dir);
        away.cleaned([tab("b", 2)]);
        let mut open = fs::OpenOptions::new();
        let held = open.read(true).share_mode(shared).open(file(&dir)).unwrap();
        assert!(!away.save(), "sharing {shared}");
        drop(held);
        assert_eq!(on_disk(&dir), document(json!({ "a": 1 })), "untouched");
        assert!(away.save(), "sharing {shared}");
        assert_eq!(on_disk(&dir), document(json!({ "a": 1, "b": 2 })));
    }
}

#[test]
fn keys_noted_while_the_file_cannot_be_read_are_added_once_it_can() {
    let dir = folder();
    let saved = document(json!({ "known": 1, "restored": 1 }));
    fs::create_dir(file(&dir)).unwrap();
    let away = away(&dir);
    away.cleaned([tab("first", 2), tab("second", 3)]);
    away.open_again(|| [(profile(), "restored".to_owned())]);
    for _ in 0..3 {
        assert_eq!(listed(&away), None);
        assert!(!away.save());
    }
    assert!(file(&dir).is_dir(), "it was left alone");
    away.cleaned([tab("third", 4)]);
    fs::remove_dir(file(&dir)).unwrap();
    write(&file(&dir), &saved);
    assert_eq!(writes_of(|| assert!(away.save())), 1);
    let all = json!({ "known": 1, "first": 2, "second": 3, "third": 4 });
    assert_eq!(on_disk(&dir), document(all));
}

#[test]
fn a_damaged_file_waits_for_a_good_copy_that_cannot_be_read() {
    let dir = folder();
    fs::write(file(&dir), b"{").unwrap();
    fs::create_dir(backup(&dir)).unwrap();
    let away = away(&dir);
    away.cleaned([tab("a", 1)]);
    assert!(!away.save());
    assert_eq!(fs::read(file(&dir)).unwrap(), b"{");
    fs::remove_dir(backup(&dir)).unwrap();
    write(&backup(&dir), &document(json!({ "good": 1 })));
    assert!(away.save());
    assert_eq!(on_disk(&dir), document(json!({ "a": 1, "good": 1 })));
}

#[test]
fn a_failed_write_keeps_the_keys_and_is_tried_again() {
    let dir = folder();
    let away = away(&dir);
    away.cleaned([tab("a", 1)]);
    let refused = durable::refuse_writes_to(&file(&dir));
    assert!(!away.save());
    away.cleaned([tab("b", 2)]);
    assert!(!away.save());
    assert_eq!(listed(&away).unwrap(), ["a", "b"]);
    drop(refused);
    assert!(away.save());
    assert_eq!(on_disk(&dir), document(json!({ "a": 1, "b": 2 })));
}

fn full() -> impl Iterator<Item = CleanedUp> {
    (0..MOST_KEYS).map(|n| tab(&format!("{n:05}{}", &LONG_KEY[5..]), 1_795_000_000_000))
}

#[test]
fn a_full_list_takes_nothing_new_and_loses_nothing() {
    let dir = folder();
    let away = away(&dir);
    away.cleaned(full());
    assert!(away.save());
    let size = fs::metadata(file(&dir)).unwrap().len() as usize;
    assert!(size * 15 < MOST_BYTES, "15 full lists fit: {size} bytes");
    away.cleaned([tab("one-more", 1)]);
    assert_eq!(writes_of(|| assert!(away.save())), 0);
    let keys = listed(&away).unwrap();
    assert_eq!(keys.len(), MOST_KEYS);
    assert!(!keys.contains(&"one-more".to_owned()));
    away.cleaned([tab(&keys[0], 1_795_000_000_001)]);
    assert_eq!(writes_of(|| assert!(away.save())), 1, "a later time counts");
    let other = ProfileId::new("work");
    away.cleaned([(other.clone(), "one-more".to_owned(), 1)]);
    let others = away.with(|list| list.times(&other).unwrap().len());
    assert_eq!(others, Some(1), "each profile has its own room");
    away.open_again(|| [(profile(), keys[0].clone())]);
    away.cleaned([tab("one-more", 1)]);
    assert!(listed(&away).unwrap().contains(&"one-more".to_owned()));
}

#[test]
fn a_save_at_quit_starts_only_in_time_and_only_for_a_change() {
    let dir = folder();
    let late = away(&dir);
    late.cleaned([tab("a", 1)]);
    assert_eq!(writes_of(|| assert!(late.close_by(Instant::now()))), 0);
    assert!(!file(&dir).exists());
    let soon = Instant::now() + std::time::Duration::from_secs(20);
    let in_time = away(&dir);
    in_time.cleaned([tab("a", 1)]);
    assert_eq!(writes_of(|| assert!(in_time.close_by(soon))), 1);
    assert_eq!(on_disk(&dir), document(json!({ "a": 1 })));
    let unchanged = away(&dir);
    assert_eq!(listed(&unchanged).unwrap(), ["a"]);
    assert_eq!(writes_of(|| assert!(unchanged.close_by(soon))), 0);
}

#[test]
fn nothing_is_written_once_the_quit_has_given_up() {
    let dir = folder();
    let away = std::sync::Arc::new(away(&dir));
    let (holding, held) = std::sync::mpsc::channel();
    let (release, released) = std::sync::mpsc::channel::<()>();
    let hanging = std::thread::spawn({
        let away = away.clone();
        move || {
            away.with(|list| {
                holding.send(()).unwrap();
                released.recv().unwrap();
                list.add(tab("late", 1));
            });
            away.save()
        }
    });
    held.recv().unwrap();
    assert!(!away.close_by(Instant::now()), "it is still being used");
    release.send(()).unwrap();
    assert!(!hanging.join().unwrap(), "the late save was refused");
    assert!(!file(&dir).exists());
}
