use super::*;
use std::{path::PathBuf, sync::atomic::Ordering, time::Duration};

const MARKER: &str = "entry";

fn time(seconds: u64) -> SystemTime {
    SystemTime::UNIX_EPOCH + Duration::from_secs(seconds)
}

fn limits(bytes: impl Into<Option<u64>>, entries: impl Into<Option<usize>>) -> Limits {
    Limits {
        bytes: bytes.into(),
        entries: entries.into(),
    }
}

/// Entries by a short name, their size and the second of their last use.
fn inventory(entries: &[(&str, u64, u64)]) -> Inventory {
    let mut inventory = Inventory::default();
    for (name, bytes, used) in entries {
        inventory
            .insert((*name).into(), *bytes, time(*used))
            .unwrap();
    }
    inventory
}

/// Writes an entry named by 64 times the same digit, with a marker of this size.
fn entry(root: &Path, digit: char, bytes: usize, used: u64) -> PathBuf {
    let directory = root.join(digit.to_string().repeat(64));
    fs::create_dir(&directory).unwrap();
    let marker = directory.join(MARKER);
    fs::write(&marker, vec![0; bytes]).unwrap();
    mark_used(&marker, time(used)).unwrap();
    directory
}

fn scan(root: &Path) -> Inventory {
    Inventory::scan(root, MARKER, &AtomicBool::new(false)).unwrap()
}

#[test]
fn limits_are_positive_and_optional() {
    assert!(!limits(None, None).any());
    for valid in [
        limits(None, None),
        limits(1, None),
        limits(u64::MAX, 1),
        limits(None, MAX_ENTRIES),
    ] {
        assert!(valid.is_valid(), "{valid:?}");
        assert_eq!(valid.any(), valid != Limits::default());
    }
    for invalid in [limits(0, None), limits(1, 0), limits(None, MAX_ENTRIES + 1)] {
        assert!(!invalid.is_valid(), "{invalid:?}");
    }
}

#[test]
fn the_least_recently_used_entries_go_first_and_names_decide_a_tie() {
    let cache = inventory(&[
        ("d", 10, 1),
        ("c", 10, 1),
        ("b", 10, 3),
        ("a", 10, 4),
        ("e", 10, 2),
    ]);
    assert_eq!((cache.bytes(), cache.entries().len()), (50, 5));
    let excess = |limits| cache.excess(limits, None, |_| false).unwrap();
    let order = ["c", "d", "e", "b", "a"].map(String::from);
    for (limits, count) in [
        (limits(None, None), 0),
        (limits(50, 5), 0),
        (limits(49, None), 1),
        (limits(40, None), 1),
        (limits(39, None), 2),
        (limits(50, 2), 3),
        (limits(10, 4), 4),
        (limits(9, None), 5),
    ] {
        assert_eq!(excess(limits), (order[..count].to_vec(), true));
    }
}

#[test]
fn a_new_entry_counts_and_the_one_it_replaces_does_not() {
    let cache = inventory(&[("a", 10, 1), ("b", 20, 2), ("c", 30, 3)]);
    let excess = |limits, incoming| cache.excess(limits, Some(incoming), |_| false).unwrap();
    let names = |names: &[&str]| names.iter().map(|name| String::from(*name)).collect();
    assert_eq!(excess(limits(60, None), ("d", 10)), (names(&["a"]), true));
    assert_eq!(
        excess(limits(60, None), ("d", 11)),
        (names(&["a", "b"]), true)
    );
    assert_eq!(excess(limits(None, 3), ("d", 1)), (names(&["a"]), true));
    // The oldest entry stays when it is the one that is written anew.
    assert_eq!(excess(limits(60, 3), ("a", 10)), (names(&[]), true));
    assert_eq!(excess(limits(60, 3), ("a", 11)), (names(&["b"]), true));
    assert_eq!(excess(limits(9, 3), ("a", 10)), (names(&["b", "c"]), false));
}

#[test]
fn entries_to_keep_stay_even_if_the_limits_do_not_hold() {
    let cache = inventory(&[("a", 10, 1), ("b", 10, 2), ("c", 10, 3), ("d", 10, 4)]);
    let excess = |limits| {
        cache
            .excess(limits, None, |name| ["a", "c"].contains(&name))
            .unwrap()
    };
    let names = |names: &[&str]| names.iter().map(|name| String::from(*name)).collect();
    assert_eq!(excess(limits(30, None)), (names(&["b"]), true));
    assert_eq!(excess(limits(None, 2)), (names(&["b", "d"]), true));
    assert_eq!(excess(limits(None, 1)), (names(&["b", "d"]), false));
    assert_eq!(excess(limits(1, None)), (names(&["b", "d"]), false));
}

/// The rule of the decoded cache up to 1.2.9: look for the oldest entry again after every deletion.
fn one_by_one(cache: &Inventory, limits: Limits, incoming: Option<(&str, u64)>) -> Vec<String> {
    let (replacing, bytes) = incoming.unzip();
    let mut entries = cache.entries.clone();
    let mut names = Vec::new();
    loop {
        let others = entries
            .iter()
            .filter(|(name, _)| Some(name.as_str()) != replacing);
        let total = others.clone().map(|(_, entry)| entry.0).sum::<u64>() + bytes.unwrap_or(0);
        let count = others.clone().count() + usize::from(incoming.is_some());
        let oldest = others.min_by_key(|(name, (_, used))| (*used, *name));
        let Some((name, _)) = oldest.filter(|_| !limits.hold(total, count)) else {
            return names;
        };
        names.push(name.clone());
        entries.remove(names.last().unwrap());
    }
}

#[test]
fn the_choice_is_the_one_of_earlier_versions() {
    // A linear congruential generator, so that every run sees the same caches.
    let mut state = 1u32;
    let mut random = |below: u32| {
        state = state.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
        u64::from((state >> 16) % below)
    };
    let mut deleted = 0;
    for _ in 0..500 {
        let mut cache = Inventory::default();
        for name in 0..random(12) {
            // Few different times, so that names have to decide often.
            let (bytes, used) = (random(50), time(random(4)));
            cache.insert(name.to_string(), bytes, used).unwrap();
        }
        let limits = limits(
            (random(3) > 0).then(|| 50 + random(200)),
            (random(3) > 0).then(|| 1 + random(10) as usize),
        );
        let name = random(14).to_string();
        let incoming = (random(2) > 0).then(|| (name.as_str(), random(51)));
        let (names, enough) = cache.excess(limits, incoming, |_| false).unwrap();
        assert!(enough);
        assert_eq!(names, one_by_one(&cache, limits, incoming));
        deleted += names.len();
    }
    assert!(deleted > 500, "{deleted}");
}

#[test]
fn a_replaced_entry_is_counted_once_and_a_use_changes_the_order() {
    let mut cache = inventory(&[("a", 10, 1), ("b", 20, 2)]);
    cache.insert("a".into(), 5, time(1)).unwrap();
    assert_eq!((cache.bytes(), cache.entries().len()), (25, 2));
    cache.used("a", time(3));
    cache.used("unknown", time(3));
    assert_eq!(cache.entries().len(), 2);
    let (names, _) = cache.excess(limits(None, 1), None, |_| false).unwrap();
    assert_eq!(names, ["b"]);
    let full = cache.insert("c".into(), u64::MAX, time(4));
    assert!(matches!(full, Err(FileError::TooLong)));
    let incoming = cache.excess(limits(1, None), Some(("c", u64::MAX)), |_| false);
    assert!(matches!(incoming, Err(FileError::TooLong)));
    assert_eq!((cache.bytes(), cache.entries().len()), (25, 2));
}

#[test]
fn a_scan_counts_entries_only_and_reads_their_last_use_from_the_marker() {
    let root = tempfile::tempdir().unwrap();
    let a = entry(root.path(), 'a', 3, 7);
    fs::create_dir(a.join("data")).unwrap();
    fs::write(a.join("data/file"), b"12345").unwrap();
    let unmarked = entry(root.path(), 'B', 1, 9);
    fs::rename(unmarked.join(MARKER), unmarked.join("other")).unwrap();
    fs::write(root.path().join("0".repeat(64)), b"file").unwrap();
    for foreign in [".lock", "note.txt", &"c".repeat(63), &"g".repeat(64)] {
        fs::write(root.path().join(foreign), b"foreign").unwrap();
    }
    let cache = scan(root.path());
    let expected = [
        ("0".repeat(64), (4, time(0))),
        ("B".repeat(64), (1, time(0))),
        ("a".repeat(64), (8, time(7))),
    ];
    assert!(cache
        .entries()
        .iter()
        .eq(expected.iter().map(|(k, v)| (k, v))));
    assert_eq!(cache.bytes(), 13);
}

#[test]
fn deletions_follow_the_inventory_and_stop_with_the_flag() {
    let root = tempfile::tempdir().unwrap();
    for (digit, used) in [('a', 3), ('b', 1), ('c', 2)] {
        entry(root.path(), digit, 10, used);
    }
    fs::write(
        root.path().join("0".repeat(64)),
        b"a file has a name like this",
    )
    .unwrap();
    let exists = |digit: &str| root.path().join(digit.repeat(64)).exists();
    let stop = AtomicBool::new(true);
    let mut cache = scan(root.path());
    let keep = |name: &str| name.starts_with('c');
    let stopped = cache.make_room(root.path(), limits(None, 1), None, keep, &stop);
    assert!(matches!(stopped, Err(FileError::Cancelled)));
    let scanned = Inventory::scan(root.path(), MARKER, &stop);
    assert!(matches!(scanned, Err(FileError::Cancelled)));
    assert!(["0", "a", "b", "c"].iter().all(|digit| exists(digit)));

    stop.store(false, Ordering::Relaxed);
    let enough = cache.make_room(root.path(), limits(20, None), None, keep, &stop);
    assert!(enough.unwrap());
    assert!(!exists("0") && !exists("b") && exists("a") && exists("c"));
    assert_eq!((cache.bytes(), cache.entries().len()), (20, 2));
    let enough = cache.make_room(root.path(), limits(9, None), None, keep, &stop);
    assert!(!enough.unwrap());
    assert!(!exists("a") && exists("c"));
    assert_eq!(cache.entries(), scan(root.path()).entries());
    // Somebody else deleted the entry: that is an error, not a success.
    fs::remove_dir_all(root.path().join("c".repeat(64))).unwrap();
    let gone = cache.make_room(root.path(), limits(9, None), None, |_| false, &stop);
    assert!(matches!(gone, Err(FileError::Io(_))));
}

#[cfg(unix)]
#[test]
fn links_are_counted_and_deleted_but_never_followed() {
    use std::os::unix::fs::symlink;
    let parent = tempfile::tempdir().unwrap();
    let (root, outside) = (parent.path().join("cache"), parent.path().join("outside"));
    fs::create_dir(&root).unwrap();
    fs::create_dir(&outside).unwrap();
    fs::write(outside.join("keep"), vec![0; 100_000]).unwrap();
    symlink(&outside, entry(&root, 'a', 1, 1).join("link")).unwrap();
    symlink(&outside, root.join("b".repeat(64))).unwrap();
    let stop = AtomicBool::new(false);
    let mut cache = scan(&root);
    let link = fs::symlink_metadata(root.join("b".repeat(64)))
        .unwrap()
        .len();
    assert_eq!(cache.bytes(), 1 + 2 * link);
    assert_eq!(cache.bytes(), tree_size(&root, &stop).unwrap());
    cache
        .make_room(&root, limits(1, None), None, |_| false, &stop)
        .unwrap();
    assert_eq!(fs::read_dir(&root).unwrap().count(), 0);
    assert!(outside.join("keep").exists());
}
