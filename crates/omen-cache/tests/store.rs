//! What the store promises: private files, no damage passed on, and no failure.
#![cfg(unix)]

use omen_cache::{SqliteStore, Stats};
use omen_vm::{Kind, Store};
use rusqlite::Connection;
use std::fs::{self, Permissions};
use std::os::unix::fs::{PermissionsExt, symlink};
use std::path::{Path, PathBuf};

/// An empty directory of this test. The store makes `s` inside it.
fn place(name: &str) -> PathBuf {
    let dir = Path::new(env!("CARGO_TARGET_TMPDIR")).join("store").join(name);
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).unwrap();
    dir
}

fn mode(path: &Path) -> u32 {
    fs::symlink_metadata(path).unwrap().permissions().mode() & 0o777
}

fn put(dir: &Path, entries: &[(&[u8], &[u8])]) -> Stats {
    let store = SqliteStore::open(dir).unwrap();
    for (manifest, payload) in entries {
        store.save(Kind::Rows, manifest.to_vec(), payload.to_vec());
    }
    store.finish()
}

fn get(dir: &Path, manifest: &[u8]) -> (Option<Vec<u8>>, Stats) {
    let store = SqliteStore::open(dir).unwrap();
    let found = store.load(Kind::Rows, manifest);
    (found, store.finish())
}

#[test]
fn keeps_what_it_is_given_under_its_whole_manifest() {
    let dir = place("keeps").join("a/s");
    assert_eq!(put(&dir, &[(b"one", b"1"), (b"two", b""), (b"one", b"other")]).saved, 2);
    assert_eq!(get(&dir, b"one").0.as_deref(), Some(b"1".as_slice()));
    assert_eq!(get(&dir, b"two").0.as_deref(), Some(b"".as_slice()));
    let (none, stats) = get(&dir, b"three");
    assert_eq!((none, stats.misses, stats.damaged), (None, [0, 0, 1], 0));
    // A key that is there keeps what it has.
    assert_eq!(put(&dir, &[(b"one", b"2")]).saved, 0);
    assert_eq!(get(&dir, b"one").0.as_deref(), Some(b"1".as_slice()));
    let store = SqliteStore::open(&dir).unwrap();
    assert_eq!(store.load(Kind::Fit, b"one"), None, "another kind is another object");
    assert_ne!(store.build(), [0; 32]);
}

#[test]
fn only_the_owner_may_enter() {
    let base = place("owner");
    let dir = base.join("s");
    put(&dir, &[(b"one", b"1")]);
    assert_eq!((mode(&dir), mode(&dir.join("store.sqlite"))), (0o700, 0o600));
    let open = SqliteStore::open(&dir).unwrap();
    open.save(Kind::Rows, b"two".to_vec(), vec![1; 4096]);
    for entry in fs::read_dir(&dir).unwrap() {
        let path = entry.unwrap().path();
        assert_eq!(mode(&path), 0o600, "{}", path.display());
    }
    drop(open);

    let refuse = |dir: &Path, what: &str| {
        let why = SqliteStore::open(dir).err().unwrap_or_else(|| panic!("opened: {what}")).0;
        assert!(why.contains(what), "{why}");
    };
    symlink(&dir, base.join("link")).unwrap();
    refuse(&base.join("link"), "is not a directory");
    fs::set_permissions(&dir, Permissions::from_mode(0o755)).unwrap();
    refuse(&dir, "chmod 700");
    fs::set_permissions(&dir, Permissions::from_mode(0o700)).unwrap();
    let file = dir.join("store.sqlite");
    fs::set_permissions(&file, Permissions::from_mode(0o644)).unwrap();
    refuse(&dir, "chmod 600");
    fs::set_permissions(&file, Permissions::from_mode(0o600)).unwrap();
    fs::hard_link(&file, base.join("second")).unwrap();
    refuse(&dir, "is not a plain file");
    fs::remove_file(base.join("second")).unwrap();
    fs::rename(&file, base.join("moved")).unwrap();
    symlink(base.join("moved"), &file).unwrap();
    refuse(&dir, "is not a plain file");
    refuse(&base.join("moved"), "is not a directory");
}

#[test]
fn a_file_that_is_not_a_store_stays_as_it_is() {
    type Make<'m> = &'m dyn Fn(&Path);
    let strange: [(&str, Make<'_>); 4] = [
        ("noise", &|file| fs::write(file, vec![b'x'; 5000]).unwrap()),
        ("program", &|file| {
            Connection::open(file).unwrap().execute_batch("CREATE TABLE theirs (x)").unwrap();
        }),
        ("version", &|file| {
            let db = Connection::open(file).unwrap();
            db.execute_batch("PRAGMA application_id = 1330464078; PRAGMA user_version = 2")
                .unwrap();
        }),
        ("layout", &|file| {
            let db = Connection::open(file).unwrap();
            db.execute_batch(
                "PRAGMA application_id = 1330464078; PRAGMA user_version = 1;
                 CREATE TABLE entry (key, kind)",
            )
            .unwrap();
        }),
    ];
    for (name, make) in strange {
        let dir = place(name).join("s");
        fs::create_dir(&dir).unwrap();
        fs::set_permissions(&dir, Permissions::from_mode(0o700)).unwrap();
        let file = dir.join("store.sqlite");
        make(&file);
        fs::set_permissions(&file, Permissions::from_mode(0o600)).unwrap();
        let before = fs::read(&file).unwrap();
        assert_eq!(put(&dir, &[(b"one", b"1")]).saved, 1, "{name}");
        assert_eq!(get(&dir, b"one").0.as_deref(), Some(b"1".as_slice()), "{name}");
        assert_eq!(fs::read(&file).unwrap(), before, "{name}");
        assert!(dir.join("store.v1.1.sqlite").is_file(), "{name}");
    }
}

#[test]
fn a_damaged_entry_is_a_miss_and_then_replaced() {
    for change in [
        "UPDATE entry SET payload = x'00'",
        "UPDATE entry SET payload = 7",
        "UPDATE entry SET manifest = x'00'",
        "UPDATE entry SET kind = 2",
        "UPDATE entry SET checksum = zeroblob(32)",
    ] {
        let dir = place("damaged").join("s");
        put(&dir, &[(b"one", b"1")]);
        Connection::open(dir.join("store.sqlite")).unwrap().execute_batch(change).unwrap();
        let (found, stats) = get(&dir, b"one");
        assert_eq!((found, stats.damaged, stats.hits), (None, 1, [0; 3]), "{change}");
        assert_eq!(put(&dir, &[(b"one", b"1")]).saved, 1, "{change}");
        assert_eq!(get(&dir, b"one").0.as_deref(), Some(b"1".as_slice()), "{change}");
    }
}

/// Overwrites every page after the first. Whatever SQLite makes of it, nothing
/// wrong comes out and nothing fails.
#[test]
fn damaged_pages_are_misses() {
    let dir = place("pages").join("s");
    let entries: Vec<(Vec<u8>, Vec<u8>)> =
        (0..40u8).map(|n| (vec![n; 40], vec![n; 9000])).collect();
    let all: Vec<(&[u8], &[u8])> =
        entries.iter().map(|(m, p)| (m.as_slice(), p.as_slice())).collect();
    put(&dir, &all);
    let file = dir.join("store.sqlite");
    let good = fs::read(&file).unwrap();
    for page in 1..good.len() / 8192 {
        let mut bad = good.clone();
        bad[page * 8192..(page + 1) * 8192].iter_mut().step_by(7).for_each(|b| *b ^= 0xa5);
        fs::write(&file, &bad).unwrap();
        let Ok(store) = SqliteStore::open(&dir) else { continue };
        for (manifest, payload) in &all {
            let found = store.load(Kind::Rows, manifest);
            assert!(found.is_none_or(|found| found == *payload), "page {page}");
        }
        store.save(Kind::Rows, b"new".to_vec(), b"new".to_vec());
        store.finish();
    }
}

#[test]
fn the_least_recently_used_leave_first() {
    let dir = place("full").join("s");
    let add = |name: u8| {
        let store = SqliteStore::open_with(&dir, 10_000).unwrap();
        store.save(Kind::Rows, vec![name], vec![name; 999]);
        store.finish().evicted
    };
    assert_eq!((0..10).map(add).sum::<u64>(), 0);
    // Uses are written down coarsely, so let enough runs pass first.
    for name in 100..116 {
        put(&dir, &[(&[name], b"")]);
    }
    assert!(get(&dir, &[0]).0.is_some());
    assert_eq!(add(10), 3, "down to nine tenths");
    let left: Vec<bool> = (0..11).map(|name| get(&dir, &[name]).0.is_some()).collect();
    assert_eq!(left, [true, false, false, false, true, true, true, true, true, true, true]);
}

#[test]
fn another_writer_costs_only_what_was_new() {
    let dir = place("busy").join("s");
    put(&dir, &[(b"one", b"1")]);
    let other = Connection::open(dir.join("store.sqlite")).unwrap();
    other.execute_batch("BEGIN IMMEDIATE").unwrap();
    let store = SqliteStore::open(&dir).unwrap();
    assert!(store.load(Kind::Rows, b"one").is_some());
    store.save(Kind::Rows, b"two".to_vec(), b"2".to_vec());
    assert_eq!(store.finish().saved, 0);
    other.execute_batch("ROLLBACK").unwrap();
    assert_eq!(get(&dir, b"two").0, None);
    assert!(get(&dir, b"one").0.is_some());
}

#[test]
fn many_can_start_one_store_together() {
    let dir = place("race").join("s");
    std::thread::scope(|scope| {
        for name in 0..8u8 {
            let dir = &dir;
            scope.spawn(move || {
                let store = SqliteStore::open(dir).unwrap();
                store.save(Kind::Rows, vec![name], vec![name]);
                store.finish()
            });
        }
    });
    assert!(!dir.join("store.v1.1.sqlite").exists(), "all of them used one file");
    assert!((0..8).any(|name| get(&dir, &[name]).0 == Some(vec![name])));
}

#[test]
fn large_objects_are_left_out() {
    let dir = place("large").join("s");
    let large = vec![0; 16 << 20];
    assert_eq!(put(&dir, &[(b"one", &large), (b"two", &large[..1 << 20])]).saved, 1);
    assert!(get(&dir, b"two").0.is_some());
}
