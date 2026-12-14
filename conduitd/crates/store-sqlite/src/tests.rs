use super::*;
use std::{
    process::{Command, Stdio},
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};
use tempfile::{TempDir, tempdir};

fn fixture() -> (TempDir, Store) {
    let dir = tempdir().unwrap();
    let store = Store::open(dir.path(), vec![("test".into(), "one".into())]).unwrap();
    (dir, store)
}

fn put(store: &mut Store, bytes: &[u8]) -> Written {
    store.commit(bytes, &StringMap::new()).unwrap()
}
fn read(store: &mut Store) -> Vec<u8> {
    store.read().unwrap().unwrap().document
}
fn counter(store: &Store) -> i64 {
    store
        .connection
        .as_ref()
        .unwrap()
        .query_row(
            "SELECT CAST(value AS INTEGER) FROM meta WHERE key='counter'",
            [],
            |r| r.get(0),
        )
        .unwrap()
}
fn array(values: &[String]) -> Vec<u8> {
    format!("{{\"items\":[{}]}}", values.join(",")).into_bytes()
}
fn sql_rows(store: &Store) -> Vec<(String, String, Option<String>, Vec<u8>)> {
    store
        .connection
        .as_ref()
        .unwrap()
        .prepare("SELECT field,key,ord,body FROM entries ORDER BY field,key")
        .unwrap()
        .query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)))
        .unwrap()
        .collect::<rusqlite::Result<_>>()
        .unwrap()
}
fn files(dir: &Path) -> Vec<String> {
    let mut names: Vec<_> = fs::read_dir(dir)
        .unwrap()
        .map(|e| e.unwrap().file_name().into_string().unwrap())
        .collect();
    names.sort();
    names
}

#[test]
fn a1_appends_write_only_new_rows() {
    let (_dir, mut store) = fixture();
    put(&mut store, br#"{"items":[1,2],"tags":["a","c"]}"#);
    let original = sql_rows(&store);
    let writes = Arc::new(Mutex::new(Vec::new()));
    let seen = writes.clone();
    store
        .connection
        .as_mut()
        .unwrap()
        .update_hook(Some(move |action, _: &str, table: &str, _: i64| {
            if table != "meta" {
                seen.lock().unwrap().push((action, table.to_owned()));
            }
        }))
        .unwrap();
    put(&mut store, br#"{"items":[1,2,3],"tags":["a","c"]}"#);
    assert_eq!(store.last_row_count().unwrap(), 1);
    assert_eq!(
        *writes.lock().unwrap(),
        [(rusqlite::hooks::Action::SQLITE_INSERT, "entries".into())]
    );
    for row in &original {
        assert!(sql_rows(&store).contains(row));
    }
    writes.lock().unwrap().clear();
    put(&mut store, br#"{"items":[1,2,3,4],"tags":["a","b","c"]}"#);
    assert_eq!(store.last_row_count().unwrap(), 2);
    assert_eq!(writes.lock().unwrap().len(), 2);
    let count = counter(&store);
    assert_eq!(
        put(&mut store, br#"{"items":[1,2,3,4],"tags":["a","b","c"]}"#).written_bytes,
        0
    );
    assert_eq!(counter(&store), count);
}

#[test]
fn a2_move_survives_reopen() {
    let (dir, mut store) = fixture();
    put(&mut store, br#"{"items":[1,2,3,4]}"#);
    put(&mut store, br#"{"items":[1,3,4,2]}"#);
    assert_eq!(store.last_row_count().unwrap(), 1);
    drop(store);
    let mut store = Store::open(dir.path(), vec![]).unwrap();
    assert_eq!(read(&mut store), br#"{"items":[1,3,4,2]}"#);
}

#[test]
fn a3_filter_and_tail_delete_only_dropped_rows() {
    let (_dir, mut store) = fixture();
    put(&mut store, br#"{"items":[0,1,2,3,4,5]}"#);
    let original = sql_rows(&store);
    put(&mut store, br#"{"items":[0,2,4]}"#);
    assert_eq!(store.last_row_count().unwrap(), 3);
    for row in sql_rows(&store) {
        assert!(original.contains(&row));
    }
    put(&mut store, br#"{"items":[0]}"#);
    assert_eq!(store.last_row_count().unwrap(), 2);
}

#[test]
fn a4_wal_frames_follow_the_change() {
    let (_dir, mut store) = fixture();
    put(&mut store, br#"{"items":[]}"#);
    put(&mut store, br#"{"items":[0]}"#);
    store.count_wal_frames().unwrap();
    put(&mut store, br#"{"items":[0,1]}"#);
    assert!(store.last_wal_frames().unwrap() > 0);
    let mut values: Vec<_> = (0..10_000)
        .map(|i| format!("{{\"i\":{i},\"text\":\"{}\"}}", "x".repeat(430)))
        .collect();
    put(&mut store, &array(&values));
    let bulk = store.last_wal_frames().unwrap();
    assert!(bulk > 1000, "bulk WAL frames: {bulk}");
    values.push("null".into());
    put(&mut store, &array(&values));
    let append = store.last_wal_frames().unwrap();
    assert!(
        append > 0 && append < 32 && append * 20 < bulk,
        "bulk={bulk}, append={append}"
    );
    assert_eq!(store.last_row_count().unwrap(), 1);
    eprintln!("a4 WAL frames: bulk={bulk}, append={append}");
}

struct Rng(u64);
impl Rng {
    fn next(&mut self, bound: usize) -> usize {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        self.0 as usize % bound
    }
}

#[test]
fn a5_random_sorted_inserts_do_not_renumber() {
    const SEED: u64 = 0x7a19_b4c2_530d_81e7;
    let (_dir, mut store) = fixture();
    let mut rng = Rng(SEED);
    let mut values: Vec<String> = (0..10_000).map(|i| format!("\"k{i:05}\"")).collect();
    put(&mut store, &array(&values));
    let mut max_len = 0;
    for i in 0..1000 {
        let value = format!("\"k{:05}-x{i:04}\"", rng.next(10_000));
        values.insert(values.binary_search(&value).unwrap_err(), value);
        put(&mut store, &array(&values));
        assert_eq!(store.last_row_count().unwrap(), 1, "seed={SEED}, step={i}");
        max_len = max_len.max(
            store
                .baseline
                .as_ref()
                .unwrap()
                .split
                .rows
                .values()
                .map(|r| r.ord.as_ref().unwrap().len())
                .max()
                .unwrap(),
        );
    }
    assert_eq!(read(&mut store), array(&values));
    eprintln!("a5 order-key lengths: max={max_len}; seed={SEED}");
}

#[test]
fn a5b_million_appends_and_moves_keep_short_keys() {
    let mut last = None::<String>;
    let mut max_len = 0;
    for _ in 0..1_000_000 {
        let next = order::between(last.as_deref(), None);
        assert!(last.as_ref().is_none_or(|s| s < &next));
        max_len = max_len.max(next.len());
        last = Some(next);
    }
    let mut moving: Vec<_> = (0..100)
        .map(|_| {
            let key = order::between(last.as_deref(), None);
            last = Some(key.clone());
            key
        })
        .collect();
    for i in 0..100_000 {
        let next = order::between(last.as_deref(), None);
        moving[i % 100] = next.clone();
        max_len = max_len.max(next.len());
        assert!(last.as_ref().unwrap() < &next);
        last = Some(next);
    }
    assert!(max_len < 16, "longest key: {max_len}");
    // Repeated prepends and inserts also exercise both sides of integer boundaries.
    let mut first = "a0".to_owned();
    for _ in 0..10_000 {
        let next = order::between(None, Some(&first));
        assert!(next < first);
        first = next;
    }
    let mut middle = "a1".to_owned();
    for _ in 0..1000 {
        let next = order::between(Some("a0"), Some(&middle));
        assert!("a0" < next.as_str() && next < middle);
        middle = next;
    }
    eprintln!("a5b append/move order-key lengths: max={max_len}");
}

fn mixed(values: &[String], labels: &BTreeMap<String, String>) -> Vec<u8> {
    let labels = labels
        .iter()
        .map(|(k, v)| format!("{}:{v}", serde_json::to_string(k).unwrap()))
        .collect::<Vec<_>>()
        .join(",");
    format!(
        "{{\"items\":[{}],\"labels\":{{{labels}}},\"flag\":true}}",
        values.join(",")
    )
    .into_bytes()
}

#[test]
fn a6_seeded_edits_round_trip_with_bounded_writes() {
    const SEED: u64 = 0x9c67_3154_ef02_a8d1;
    let (_dir, mut store) = fixture();
    let mut rng = Rng(SEED);
    let mut values = vec![r#"{"a":1,"b":2}"#.into()];
    let mut labels = BTreeMap::new();
    let mut strings = StringMap::new();
    store.commit(&mixed(&values, &labels), &strings).unwrap();
    // These two encodings have the same meaning; the element bytes remain opaque.
    values[0] = r#"{"b":2, "a":1}"#.into();
    store.commit(&mixed(&values, &labels), &strings).unwrap();
    assert_eq!(store.last_row_count().unwrap(), 2);
    assert_eq!(read(&mut store), mixed(&values, &labels));
    for i in 0..400 {
        let key = format!("k{}", rng.next(20));
        let budget = match rng.next(7) {
            0 => {
                let at = rng.next(values.len() + 1);
                values.insert(at, format!("{{\"n\":{i}}}"));
                1
            }
            1 if !values.is_empty() => {
                values.remove(rng.next(values.len()));
                1
            }
            2 if !values.is_empty() => {
                let item = values.remove(rng.next(values.len()));
                let at = rng.next(values.len() + 1);
                values.insert(at, item);
                1
            }
            3 if !values.is_empty() => {
                let at = rng.next(values.len());
                values[at] = format!("{{\"n\":{i},\"v\":0}}");
                2
            }
            4 => {
                labels.insert(key, format!("{{\"v\":{i}}}"));
                1
            }
            5 => {
                labels.remove(&key);
                1
            }
            _ => {
                strings.insert(key, format!("t{i}"));
                1
            }
        };
        let bytes = mixed(&values, &labels);
        store
            .commit(&bytes, &strings)
            .unwrap_or_else(|e| panic!("seed={SEED}, step={i}: {e}"));
        assert!(
            store.last_row_count().unwrap() <= budget,
            "seed={SEED}, step={i}"
        );
        assert_eq!(
            store.read().unwrap().unwrap(),
            Committed {
                document: bytes,
                output_times: strings.clone()
            },
            "seed={SEED}, step={i}"
        );
    }
    eprintln!("a6 seed={SEED}; 400 random edits");
}

#[test]
fn a7_shapes_duplicates_and_absence_round_trip() {
    let (_dir, mut store) = fixture();
    let cases: &[&[u8]] = &[
        br#"{"fresh":[1,"x"],"labels":{"a":2,"z":3},"flag":false}"#,
        br#"{"fresh":[],"labels":{},"flag":null}"#,
        br#"{}"#,
        br#"{"fresh":{"a":1}}"#,
        br#"{"fresh":[1,2,1,3,1]}"#,
        br#"{"fresh":[1,1,3,1,2]}"#,
        br#"{"fresh":{},"labels":{"b":2}}"#,
        br#"{"fresh":{},"labels":{}}"#,
        br#"{"fresh":{}}"#,
        br#"{"labels":{"b":2}}"#,
        br#"{"labels":42}"#,
    ];
    for bytes in cases {
        put(&mut store, bytes);
        assert_eq!(read(&mut store), *bytes);
        let expected = Split::from_document(bytes, None).unwrap().rows.len();
        assert_eq!(sql_rows(&store).len(), expected);
    }
}

fn duplicate_probe(before: &[u8], after: &[u8]) {
    let (dir, mut store) = fixture();
    put(&mut store, before);
    put(&mut store, after);
    assert_eq!(store.last_row_count().unwrap(), 2);
    assert_eq!(read(&mut store), after);
    drop(store);
    assert_eq!(read(&mut Store::open(dir.path(), vec![]).unwrap()), after);
}

#[test]
fn a7c_duplicate_delete_writes_two_rows() {
    duplicate_probe(br#"{"items":[1,2,1]}"#, br#"{"items":[2,1]}"#);
}

#[test]
fn a7c_duplicate_insert_writes_two_rows() {
    duplicate_probe(br#"{"items":[2,1]}"#, br#"{"items":[1,2,1]}"#);
}

#[test]
fn a7c_duplicate_move_writes_two_rows() {
    duplicate_probe(br#"{"items":[1,2,1,3]}"#, br#"{"items":[2,1,3,1]}"#);
}

#[test]
fn a7d_duplicate_write_bounds_cover_short_arrays() {
    let mut cases = 0;
    // Unaffected content identities form an increasing subsequence. Excluding k
    // affected identities therefore costs at most k extra order updates.
    for len in 0..=5 {
        for mut code in 0..3_usize.pow(len as u32) {
            let values: Vec<_> = (0..len)
                .map(|_| {
                    let value = (code % 3).to_string();
                    code /= 3;
                    value
                })
                .collect();
            let old = Baseline {
                split: Split::from_document(&array(&values), None).unwrap(),
                strings: StringMap::new(),
            };
            let mut check = |edited: &[String], bound: usize| {
                let bytes = array(edited);
                let new = Baseline {
                    split: Split::from_document(&bytes, Some(&old.split)).unwrap(),
                    strings: StringMap::new(),
                };
                let writes = changes(&old, &new, false).len();
                assert!(
                    writes <= bound,
                    "{values:?} -> {edited:?}: {writes} rows exceeds {bound}"
                );
                assert_eq!(new.split.rebuild().unwrap(), bytes);
                cases += 1;
            };
            for at in 0..=len {
                for value in ["0", "1", "2"] {
                    let later = values[at..].iter().filter(|v| v.as_str() == value).count();
                    let mut edited = values.clone();
                    edited.insert(at, value.into());
                    check(&edited, 1 + later);
                }
            }
            for from in 0..len {
                let later_old = values[from + 1..]
                    .iter()
                    .filter(|v| *v == &values[from])
                    .count();
                let mut edited = values.clone();
                edited.remove(from);
                check(&edited, 1 + later_old);
                for to in 0..len {
                    let crossed = if from < to {
                        &values[from + 1..=to]
                    } else {
                        &values[to..from]
                    };
                    let equal = crossed.iter().filter(|v| *v == &values[from]).count();
                    let mut edited = values.clone();
                    let moved = edited.remove(from);
                    edited.insert(to, moved);
                    check(&edited, 1 + equal);
                }
                for value in ["0", "1", "2"] {
                    let later_new = values[from + 1..]
                        .iter()
                        .filter(|v| v.as_str() == value)
                        .count();
                    let mut edited = values.clone();
                    edited[from] = value.into();
                    check(
                        &edited,
                        if values[from] == value {
                            0
                        } else {
                            2 + later_old + later_new
                        },
                    );
                }
            }
        }
    }
    eprintln!(
        "a7d duplicate write bounds: {cases} single edits over all ternary arrays of length 0 through 5"
    );
}

#[test]
fn a7b_non_rebuildable_documents_are_refused() {
    let (_dir, mut store) = fixture();
    let good = br#"{"items":[1],"labels":{"a":1,"b":2}}"#;
    put(&mut store, good);
    for bad in [
        br#"{ "items":[1]}"#.as_slice(),
        br#"{"items":[1, 2]}"#,
        br#"{"labels":{"b":2,"a":1}}"#,
        br#"{"labels":{"a":1,"a":1}}"#,
        br#"{"items":[],"items":[]}"#,
        br#"{"\u0061":1}"#,
    ] {
        let error = store.commit(bad, &StringMap::new()).unwrap_err();
        assert_eq!(error.outcome, Outcome::NotLanded);
        assert!(error.message.contains("offset"), "{error}");
        assert_eq!(read(&mut store), good);
    }
    assert_eq!(
        store.commit(b"[]", &StringMap::new()).unwrap_err().outcome,
        Outcome::NotLanded
    );
}

#[test]
fn a8_deep_raw_element_round_trips() {
    let (_dir, mut store) = fixture();
    let raw = format!("{}0{}", "[".repeat(140), "]".repeat(140));
    let bytes = array(&[raw]);
    put(&mut store, &bytes);
    assert_eq!(read(&mut store), bytes);
}

#[test]
fn a9_commit_outcomes_and_full_disk_settle() {
    let old = br#"{"items":[1]}"#;
    let new = br#"{"items":[2]}"#;
    for (fault, outcome, expected) in [
        (Fault::BeforeCommit, Outcome::NotLanded, old),
        (Fault::AtCommit, Outcome::CannotTell, old),
        (Fault::AfterCommit, Outcome::Landed, new),
    ] {
        let (dir, mut store) = fixture();
        put(&mut store, old);
        let count = counter(&store);
        let mut armed = Some(fault);
        assert_eq!(
            store
                .commit_with_fault(old, &StringMap::new(), &mut armed)
                .unwrap()
                .written_bytes,
            0
        );
        assert!(armed.is_some());
        assert_eq!(counter(&store), count);
        let error = store
            .commit_with_fault(new, &StringMap::new(), &mut armed)
            .unwrap_err();
        assert_eq!(error.outcome, outcome);
        assert!(armed.is_none());
        if outcome != Outcome::CannotTell {
            assert_eq!(store.last_row_count().unwrap(), 0);
        }
        if outcome == Outcome::CannotTell {
            assert!(error.message.contains("531"), "{error}");
            for e in [
                store.read().unwrap_err(),
                store.marker().unwrap_err(),
                store.forget_baseline().unwrap_err(),
                store.count_wal_frames().unwrap_err(),
                store.last_row_count().unwrap_err(),
                store.last_wal_frames().unwrap_err(),
            ] {
                assert!(e.message.contains("earlier COMMIT failed") && e.message.contains("531"));
            }
            assert_eq!(
                store.commit(old, &StringMap::new()).unwrap_err().outcome,
                Outcome::CannotTell
            );
            assert_eq!(
                store
                    .commit_with_fault(old, &StringMap::new(), &mut armed)
                    .unwrap_err()
                    .outcome,
                Outcome::CannotTell
            );
        } else {
            assert_eq!(read(&mut store), expected);
        }
        drop(store);
        let mut reopened = Store::open(dir.path(), vec![]).unwrap();
        assert_eq!(read(&mut reopened), expected);
        put(&mut reopened, br#"{"items":[3]}"#);
    }
    let (dir, mut store) = fixture();
    put(&mut store, old);
    let conn = store.connection.as_ref().unwrap();
    let pages: i64 = conn
        .query_row("PRAGMA page_count", [], |r| r.get(0))
        .unwrap();
    conn.pragma_update(None, "max_page_count", pages).unwrap();
    let big = array(&[format!("\"{}\"", "x".repeat(2_000_000))]);
    let error = store.commit(&big, &StringMap::new()).unwrap_err();
    assert_eq!(error.outcome, Outcome::NotLanded);
    assert!(error.message.contains("full"), "{error}");
    assert!(!error.message.contains("rollback"), "{error}");
    assert!(store.connection.as_ref().unwrap().is_autocommit());
    assert_eq!(read(&mut store), old);
    drop(store);
    assert_eq!(read(&mut Store::open(dir.path(), vec![]).unwrap()), old);
}

#[test]
fn a10_forgotten_baseline_rewrites_and_takes_fault() {
    let (_dir, mut store) = fixture();
    let bytes = br#"{"items":[1,2],"labels":{"a":true}}"#;
    let strings = StringMap::from([("x".into(), "y".into())]);
    store.commit(bytes, &strings).unwrap();
    let count = counter(&store);
    store.forget_baseline().unwrap();
    let mut fault = Some(Fault::BeforeCommit);
    assert_eq!(
        store
            .commit_with_fault(bytes, &strings, &mut fault)
            .unwrap_err()
            .outcome,
        Outcome::NotLanded
    );
    assert!(fault.is_none());
    assert_eq!(counter(&store), count);
    store.commit(bytes, &strings).unwrap();
    assert_eq!(store.last_row_count().unwrap(), 5); // Skeleton, three entries, one string.
    assert_eq!(counter(&store), count + 1);
    assert_eq!(store.commit(bytes, &strings).unwrap().written_bytes, 0);
}

fn kill_at_barrier(dir: &Path, test: &str) {
    let mut child = Command::new(std::env::current_exe().unwrap())
        .args(["--exact", test, "--nocapture"])
        .env_clear()
        .env("SQLITE_STORE_TEST_CHILD", dir)
        .env("TMPDIR", dir)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .unwrap();
    let until = Instant::now() + Duration::from_secs(15);
    while !dir.join("barrier").exists() {
        if let Some(status) = child.try_wait().unwrap() {
            panic!("child exited before the barrier: {status}");
        }
        if Instant::now() > until {
            child.kill().unwrap();
            child.wait().unwrap();
            panic!("child did not reach the transaction barrier");
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    child.kill().unwrap();
    assert!(!child.wait().unwrap().success());
}

#[test]
fn interrupted_commit_child() {
    let Some(dir) = std::env::var_os("SQLITE_STORE_TEST_CHILD") else {
        return;
    };
    let dir = PathBuf::from(dir);
    let mut store = Store::open(&dir, vec![]).unwrap();
    let _ = store.commit_with_fault(
        br#"{"items":[9]}"#,
        &StringMap::new(),
        &mut Some(Fault::Pause(dir.join("barrier"))),
    );
    panic!("pause hook returned instead of parking");
}

#[test]
fn a11_killed_transaction_keeps_previous_commit() {
    let (dir, mut store) = fixture();
    let bytes = br#"{"items":[1]}"#;
    put(&mut store, bytes);
    drop(store);
    kill_at_barrier(dir.path(), "tests::interrupted_commit_child");
    assert!(
        files(dir.path())
            .iter()
            .all(|n| ["barrier", "state.db", "state.db-wal", "state.db-shm"].contains(&n.as_str()))
    );
    let mut store = Store::open(dir.path(), vec![]).unwrap();
    assert_eq!(read(&mut store), bytes);
}

#[test]
fn a12_settings_and_modes_hold_after_every_open() {
    let (dir, mut store) = fixture();
    put(&mut store, br#"{"items":[1]}"#);
    for _ in 0..3 {
        let reader = reader(&dir.path().join("state.db")).unwrap();
        assert!(
            reader
                .db_config(DbConfig::SQLITE_DBCONFIG_NO_CKPT_ON_CLOSE)
                .unwrap()
        );
        for conn in [store.connection.as_ref().unwrap(), &reader] {
            for (setting, expected) in [
                ("journal_mode", "wal"),
                ("auto_vacuum", "2"),
                ("synchronous", "2"),
                ("fullfsync", "1"),
                ("checkpoint_fullfsync", "1"),
                ("secure_delete", "1"),
                ("locking_mode", "normal"),
            ] {
                let value: String = conn
                    .query_row(
                        &format!("SELECT CAST({setting} AS TEXT) FROM pragma_{setting}"),
                        [],
                        |r| r.get(0),
                    )
                    .unwrap();
                assert_eq!(value, expected, "{setting}");
            }
        }
        drop(reader);
        for name in ["state.db", "state.db-wal", "state.db-shm"] {
            assert_eq!(
                fs::symlink_metadata(dir.path().join(name))
                    .unwrap()
                    .permissions()
                    .mode()
                    & 0o7777,
                0o600
            );
        }
        drop(store);
        store = Store::open(dir.path(), vec![]).unwrap();
    }
    drop(store);
    let conn = Connection::open(dir.path().join("state.db")).unwrap();
    conn.pragma_update(None, "journal_mode", "DELETE").unwrap();
    drop(conn);
    let error = Store::open(dir.path(), vec![]).err().unwrap();
    assert!(error.message.contains("journal_mode") && error.message.contains("wal"));
}

#[test]
fn a13_read_only_preserves_database_bytes() {
    let (dir, mut store) = fixture();
    let bytes = br#"{"items":[1]}"#;
    put(&mut store, b"{}");
    put(&mut store, bytes);
    let path = dir.path().join("state.db");
    let before = fs::read(&path).unwrap();
    let names = files(dir.path());
    let value = read_only(dir.path()).unwrap().unwrap();
    assert_eq!(value.committed.document, bytes);
    assert_eq!(value.marker, [("test".into(), "one".into())]);
    assert_eq!(fs::read(&path).unwrap(), before);
    assert_eq!(files(dir.path()), names);
    drop(store);
    assert_eq!(files(dir.path()), ["state.db"]);
    let before = fs::read(&path).unwrap();
    assert_eq!(
        read_only(dir.path()).unwrap().unwrap().committed.document,
        bytes
    );
    assert_eq!(fs::read(&path).unwrap(), before);
    assert_eq!(
        files(dir.path()),
        ["state.db", "state.db-shm", "state.db-wal"]
    );
    for (name, len) in [("state.db-wal", 0), ("state.db-shm", 32768)] {
        let metadata = fs::metadata(dir.path().join(name)).unwrap();
        assert_eq!(metadata.len(), len);
        assert_eq!(metadata.permissions().mode() & 0o7777, 0o600);
    }
    drop(Store::open(dir.path(), vec![]).unwrap());
    assert_eq!(files(dir.path()), ["state.db"]);
}

#[test]
fn a14_creation_is_whole_and_refusals_name_rules() {
    let bytes = br#"{"items":[1],"labels":{"a":true}}"#;
    for (fault, outcome) in [
        (Fault::BeforeCommit, Outcome::NotLanded),
        (Fault::AtCommit, Outcome::NotLanded),
        (Fault::AfterCommit, Outcome::Landed),
        (
            Fault::CreationCheckpoint(CheckpointFault::Full),
            Outcome::NotLanded,
        ),
        (
            Fault::CreationCheckpoint(CheckpointFault::Busy),
            Outcome::NotLanded,
        ),
        (
            Fault::CreationCheckpoint(CheckpointFault::Incomplete),
            Outcome::NotLanded,
        ),
    ] {
        let (dir, mut store) = fixture();
        assert!(store.read().unwrap().is_none());
        assert!(store.marker().unwrap().is_empty());
        assert!(read_only(dir.path()).unwrap().is_none());
        assert!(files(dir.path()).is_empty());
        let checkpoint = matches!(fault, Fault::CreationCheckpoint(_));
        let mut fault = Some(fault);
        let error = store
            .commit_with_fault(bytes, &StringMap::new(), &mut fault)
            .unwrap_err();
        assert_eq!(error.outcome, outcome);
        assert!(fault.is_none());
        assert_eq!(store.last_row_count().unwrap(), 0);
        if outcome == Outcome::NotLanded {
            assert!(
                error
                    .message
                    .starts_with("creation rule: no state.db was published;"),
                "{error}"
            );
            assert!(files(dir.path()).is_empty());
        } else {
            assert_eq!(read(&mut store), bytes);
        }
        if checkpoint {
            assert!(error.message.contains("checkpoint"), "{error}");
            assert!(read_only(dir.path()).unwrap().is_none());
        }
        put(&mut store, bytes);
        let conn = store.connection.as_ref().unwrap();
        let tables: i64 = conn.query_row("SELECT count(*) FROM sqlite_master WHERE type='table' AND name IN ('meta','marker','skeleton','entries','strings')", [], |r| r.get(0)).unwrap();
        assert_eq!(tables, 5);
        assert_eq!(counter(&store), 1);
        assert_eq!(store.marker().unwrap(), [("test".into(), "one".into())]);
        drop(store);
        let mut reopened =
            Store::open(dir.path(), vec![("replacement".into(), "ignored".into())]).unwrap();
        assert_eq!(read(&mut reopened), bytes);
        put(&mut reopened, b"{}");
        assert_eq!(reopened.marker().unwrap(), [("test".into(), "one".into())]);
    }
    let dir = tempdir().unwrap();
    kill_at_barrier(dir.path(), "tests::interrupted_commit_child");
    assert!(!dir.path().join("state.db").exists());
    assert!(dir.path().join(".state.db.new").exists());
    assert!(dir.path().join(".state.db.new-wal").exists());
    let mut store = Store::open(dir.path(), vec![]).unwrap();
    put(&mut store, bytes);
    assert_eq!(read(&mut store), bytes);
    assert!(
        !files(dir.path())
            .iter()
            .any(|n| n.starts_with(".state.db.new"))
    );
    drop(store);
    for (key, value) in [("format", "different-format"), ("layout", "99")] {
        let (dir, mut store) = fixture();
        put(&mut store, bytes);
        drop(store);
        let conn = Connection::open(dir.path().join("state.db")).unwrap();
        conn.execute("UPDATE meta SET value=?2 WHERE key=?1", [key, value])
            .unwrap();
        drop(conn);
        for error in [
            Store::open(dir.path(), vec![]).err().unwrap(),
            read_only(dir.path()).unwrap_err(),
        ] {
            assert!(
                error.message.contains(key)
                    && error.message.contains(value)
                    && error.message.contains("expected")
            );
        }
    }
    for (damage, missing) in [
        ("DELETE FROM skeleton", "one skeleton row"),
        ("DROP TABLE entries", "table entries"),
        ("DROP TABLE strings", "table strings"),
        ("DROP TABLE marker", "table marker"),
    ] {
        let (dir, mut store) = fixture();
        put(&mut store, bytes);
        drop(store);
        let conn = Connection::open(dir.path().join("state.db")).unwrap();
        conn.execute_batch(damage).unwrap();
        drop(conn);
        for error in [
            Store::open(dir.path(), vec![]).err().unwrap(),
            read_only(dir.path()).unwrap_err(),
        ] {
            assert!(
                error.message.contains("store layout rule") && error.message.contains(missing),
                "{error}"
            );
        }
    }
    let (dir, mut store) = fixture();
    put(&mut store, bytes);
    drop(store);
    let conn = Connection::open(dir.path().join("state.db")).unwrap();
    conn.execute("UPDATE meta SET value=X'00' WHERE key='format'", [])
        .unwrap();
    let error = validate_meta(&conn).unwrap_err();
    assert!(
        error
            .message
            .starts_with("store meta rule: reading meta failed"),
        "{error}"
    );
    assert!(!error.message.contains("not a Conduit store"));
    conn.execute("DELETE FROM meta WHERE key='format'", [])
        .unwrap();
    assert!(
        validate_meta(&conn)
            .unwrap_err()
            .message
            .contains("not a Conduit store")
    );
    drop(conn);
    let wal_dir = tempdir().unwrap();
    check_creation_wal(wal_dir.path()).unwrap();
    fs::write(wal_dir.path().join(".state.db.new-wal"), b"").unwrap();
    check_creation_wal(wal_dir.path()).unwrap();
    fs::write(wal_dir.path().join(".state.db.new-wal"), b"leftover frames").unwrap();
    assert!(
        check_creation_wal(wal_dir.path())
            .unwrap_err()
            .message
            .contains("creation rule")
    );
    let mut mismatched = Split::from_document(bytes, None).unwrap();
    mismatched
        .rows
        .values_mut()
        .find(|row| row.ord.is_some())
        .unwrap()
        .ord = None;
    let error = mismatched.rebuild().unwrap_err();
    assert!(error.message.contains("row-shape rule") && error.message.contains("items"));
    let dir = tempdir().unwrap();
    let path = dir.path().join("state.db");
    OpenOptions::new()
        .create_new(true)
        .write(true)
        .mode(0o600)
        .open(&path)
        .unwrap();
    for error in [
        Store::open(dir.path(), vec![]).err().unwrap(),
        read_only(dir.path()).unwrap_err(),
    ] {
        assert!(error.message.contains("not a Conduit store"));
    }
    fs::remove_file(&path).unwrap();
    fs::write(dir.path().join("target"), b"").unwrap();
    std::os::unix::fs::symlink("target", &path).unwrap();
    for error in [
        Store::open(dir.path(), vec![]).err().unwrap(),
        read_only(dir.path()).unwrap_err(),
    ] {
        assert!(error.message.contains("regular file"));
        assert!(error.message.contains("symbolic link"));
    }
    fs::remove_file(&path).unwrap();
    fs::write(&path, b"").unwrap();
    fs::set_permissions(&path, fs::Permissions::from_mode(0o644)).unwrap();
    for error in [
        Store::open(dir.path(), vec![]).err().unwrap(),
        read_only(dir.path()).unwrap_err(),
    ] {
        assert!(error.message.contains("0600") && error.message.contains("0644"));
    }
    let missing = Store::open(dir.path().join("missing"), vec![])
        .err()
        .unwrap();
    assert!(
        missing.message.contains("found no directory")
            && missing.message.contains("open never creates it")
    );
    assert!(!dir.path().join("missing").exists());
    let wrong_dir = Store::open(&path, vec![]).err().unwrap();
    assert!(
        wrong_dir.message.contains("found a regular file")
            && wrong_dir.message.contains("open never creates it")
    );
    fs::remove_file(&path).unwrap();
    fs::create_dir(&path).unwrap();
    for error in [
        Store::open(dir.path(), vec![]).err().unwrap(),
        read_only(dir.path()).unwrap_err(),
    ] {
        assert!(
            error.message.contains("found a directory") && !error.message.contains("symbolic link")
        );
    }
}

const PROBE: &str = "erasure-probe-value-QZ";

/// The names of the files in the store folder whose bytes hold `value`.
fn files_holding(dir: &Path, value: &str) -> Vec<String> {
    files(dir)
        .into_iter()
        .filter(|name| {
            fs::read(dir.join(name))
                .unwrap()
                .windows(value.len())
                .any(|window| window == value.as_bytes())
        })
        .collect()
}

#[test]
fn a15_a_removed_value_leaves_no_bytes_in_the_store_files() {
    let (dir, mut store) = fixture();
    put(&mut store, br#"{"items":[1]}"#);
    let big = format!("{PROBE}{}", "y".repeat(20_000));
    let holding = format!(
        r#"{{"big":["{big}"],"items":[1,"{PROBE}"],"labels":{{"a":"{PROBE}","b":true}},"note":"{PROBE}"}}"#
    );
    let strings = StringMap::from([
        (format!("{PROBE}-key"), "value".into()),
        ("key".into(), PROBE.into()),
    ]);
    store.commit(holding.as_bytes(), &strings).unwrap();
    // The scan finds the value while it is committed.
    assert_eq!(files_holding(dir.path(), PROBE), ["state.db"]);
    let removed = br#"{"big":[],"items":[1],"labels":{"b":true}}"#;
    store.commit(removed, &StringMap::new()).unwrap();
    assert_eq!(read(&mut store), removed);
    assert_eq!(
        fs::metadata(dir.path().join("state.db-wal")).unwrap().len(),
        0
    );
    assert!(
        files_holding(dir.path(), PROBE).is_empty(),
        "{:?}",
        files(dir.path())
    );
    drop(store);
    assert!(files_holding(dir.path(), PROBE).is_empty());
}

#[test]
fn a16_an_overwritten_value_leaves_no_bytes_in_the_store_files() {
    let (dir, mut store) = fixture();
    let document = |value: &str| {
        format!(
            r#"{{"big":["{value}{}"],"items":[1,"{value}"],"labels":{{"a":"{value}"}},"note":"{value}"}}"#,
            "y".repeat(20_000)
        )
    };
    let strings = |value: &str| StringMap::from([("key".into(), value.into())]);
    // The same length (overwritten in place), then a longer value (a cell moved).
    let same = "erasure-probe-value-RW";
    let longer = "erasure-probe-value-ST-longer";
    store
        .commit(document(PROBE).as_bytes(), &strings(PROBE))
        .unwrap();
    assert_eq!(files_holding(dir.path(), PROBE), ["state.db"]);
    for (old, new) in [(PROBE, same), (same, longer)] {
        store
            .commit(document(new).as_bytes(), &strings(new))
            .unwrap();
        assert_eq!(read(&mut store), document(new).as_bytes());
        assert_eq!(
            fs::metadata(dir.path().join("state.db-wal")).unwrap().len(),
            0
        );
        assert!(
            files_holding(dir.path(), old).is_empty(),
            "{old}: {:?}",
            files(dir.path())
        );
    }
    drop(store);
    for old in [PROBE, same] {
        assert!(files_holding(dir.path(), old).is_empty());
    }
}

#[test]
fn a17_a_checkpoint_a_reader_blocks_is_an_error_naming_the_erasure_rule() {
    let (dir, mut store) = fixture();
    let holding = format!(r#"{{"items":[1,"{PROBE}"]}}"#);
    put(&mut store, holding.as_bytes());
    store
        .connection
        .as_ref()
        .unwrap()
        .busy_timeout(Duration::from_millis(50))
        .unwrap();
    let reader = reader(&dir.path().join("state.db")).unwrap();
    let snapshot = reader.unchecked_transaction().unwrap();
    let rows: i64 = snapshot
        .query_row("SELECT count(*) FROM entries", [], |r| r.get(0))
        .unwrap();
    assert_eq!(rows, 2);
    let removed = br#"{"items":[1]}"#;
    let error = store.commit(removed, &StringMap::new()).unwrap_err();
    assert_eq!(error.outcome, Outcome::Landed);
    assert!(
        error
            .message
            .starts_with("erasure rule: COMMIT returned OK")
            && error.message.contains("busy=1"),
        "{error}"
    );
    assert!(fs::metadata(dir.path().join("state.db-wal")).unwrap().len() > 0);
    drop(snapshot);
    drop(reader);
    assert_eq!(read(&mut store), removed);
    put(&mut store, br#"{"items":[2]}"#);
    assert!(files_holding(dir.path(), PROBE).is_empty());
}

/// Every tag written as `{tag}{id:07}x`, by its id, with the names of the store files holding it.
fn tags_present(dir: &Path, tag: &[u8]) -> BTreeMap<u64, Vec<String>> {
    let mut found: BTreeMap<u64, Vec<String>> = BTreeMap::new();
    for name in files(dir) {
        let bytes = fs::read(dir.join(&name)).unwrap();
        let n = tag.len();
        let mut i = 0;
        while i + n + 8 <= bytes.len() {
            if &bytes[i..i + n] == tag
                && bytes[i + n..i + n + 7].iter().all(u8::is_ascii_digit)
                && bytes[i + n + 7] == b'x'
            {
                let id = std::str::from_utf8(&bytes[i + n..i + n + 7])
                    .unwrap()
                    .parse()
                    .unwrap();
                found.entry(id).or_default().push(name.clone());
                i += n + 8;
            } else {
                i += 1;
            }
        }
    }
    found
}

fn rebalancing_document(items: &[(u64, usize)], labels: &BTreeMap<String, u64>) -> Vec<u8> {
    let items: Vec<_> = items
        .iter()
        .map(|(id, pad)| format!("\"rmv{id:07}x{}\"", "p".repeat(*pad)))
        .collect();
    let labels: Vec<_> = labels
        .iter()
        .map(|(key, id)| format!("\"{key}\":\"val{id:07}x\""))
        .collect();
    format!(
        "{{\"items\":[{}],\"labels\":{{{}}}}}",
        items.join(","),
        labels.join(",")
    )
    .into_bytes()
}

/// Seeded random edits, one ordinary commit a round and an erasing commit for the last: array
/// elements of 10 to 1,509 padding bytes inserted, removed and overwritten, and object members
/// added and removed, so SQLite splits, merges and rebalances pages. SQLite's rebalance can leave
/// an old copy of a moved cell in a page's unused gap, which `secure_delete` does not zero; after
/// the erasing commit no store file may hold a removed or overwritten tag.
fn rebalancing_leaves_no_removed_tag(seed: u64, rounds: usize) {
    let started = Instant::now();
    let (dir, mut store) = fixture();
    let mut rng = Rng(seed);
    let mut next = 0u64;
    let mut items: Vec<(u64, usize)> = Vec::new();
    let mut labels: BTreeMap<String, u64> = BTreeMap::new();
    let mut removed: [(&[u8], std::collections::BTreeSet<u64>); 3] = [
        (b"rmv", <_>::default()),
        (b"key", <_>::default()),
        (b"val", <_>::default()),
    ];
    for round in 0..rounds {
        for _ in 0..(1 + rng.next(12)) {
            match rng.next(10) {
                0..=4 => {
                    next += 1;
                    let at = rng.next(items.len() + 1);
                    items.insert(at, (next, 10 + rng.next(1500)));
                }
                5..=6 if !items.is_empty() => {
                    let (id, _) = items.remove(rng.next(items.len()));
                    removed[0].1.insert(id);
                }
                7 if !items.is_empty() => {
                    let at = rng.next(items.len());
                    removed[0].1.insert(items[at].0);
                    next += 1;
                    items[at] = (next, 10 + rng.next(1500));
                }
                8 => {
                    next += 1;
                    labels.insert(format!("key{next:07}x"), next);
                }
                _ if !labels.is_empty() => {
                    let key = labels.keys().nth(rng.next(labels.len())).unwrap().clone();
                    let id = labels.remove(&key).unwrap();
                    removed[1].1.insert(key[3..10].parse().unwrap());
                    removed[2].1.insert(id);
                }
                _ => {}
            }
        }
        let document = rebalancing_document(&items, &labels);
        let result = if round + 1 < rounds {
            store.commit(&document, &StringMap::new())
        } else {
            store.erasing_commit(&document, &StringMap::new())
        };
        result.unwrap_or_else(|e| panic!("seed={seed:#x}, round={round}: {e}"));
    }
    let document = rebalancing_document(&items, &labels);
    assert_eq!(read(&mut store), document);
    assert_eq!(
        fs::metadata(dir.path().join("state.db-wal")).unwrap().len(),
        0
    );
    let leaks = || {
        let mut leaks = Vec::new();
        for (tag, ids) in &removed {
            for (id, names) in tags_present(dir.path(), tag) {
                if ids.contains(&id) {
                    let tag = std::str::from_utf8(tag).unwrap();
                    leaks.push(format!("{tag}{id:07}x in {names:?}"));
                }
            }
        }
        leaks
    };
    let open = leaks();
    drop(store);
    let closed = leaks();
    let total: usize = removed.iter().map(|(_, ids)| ids.len()).sum();
    assert!(
        open.is_empty() && closed.is_empty(),
        "seed={seed:#x}, rounds={rounds}: of {total} removed tags, the store's files hold {open:?} with the writer open and {closed:?} after it closed"
    );
    // The scan sees what the store holds: every live element and member value is there.
    let live = tags_present(dir.path(), b"rmv");
    assert!(items.iter().all(|(id, _)| live.contains_key(id)));
    let values = tags_present(dir.path(), b"val");
    assert!(labels.values().all(|id| values.contains_key(id)));
    // The rebuilt store opens with every setting the writer checks.
    let mut store = Store::open(dir.path(), vec![]).unwrap();
    assert_eq!(read(&mut store), document);
    eprintln!(
        "seed={seed:#x}: {rounds} rounds, {total} removed tags, {} live elements, {:.1?}",
        items.len(),
        started.elapsed()
    );
}

#[test]
fn a18_an_erasing_commit_leaves_no_rebalanced_copy_250_rounds() {
    // Without VACUUM, 250 rounds leave a removed element in state.db; 120 to 150 rounds, a
    // removed member's key and value.
    rebalancing_leaves_no_removed_tag(0x3c6e_f372_fe94_f82b, 250);
}

#[test]
fn a18_an_erasing_commit_leaves_no_rebalanced_copy_500_rounds() {
    // Without VACUUM, 500 rounds leave three removed elements in state.db, 1,500 rounds two.
    rebalancing_leaves_no_removed_tag(0x9e37_79b9_7f4a_7c15, 500);
}

#[test]
fn a19_an_erasing_commit_a_reader_blocks_is_an_error_naming_the_erasure_rule() {
    let (dir, mut store) = fixture();
    let holding = format!(r#"{{"items":[1,"{PROBE}"]}}"#);
    put(&mut store, holding.as_bytes());
    store
        .connection
        .as_ref()
        .unwrap()
        .busy_timeout(Duration::from_millis(50))
        .unwrap();
    let reader = reader(&dir.path().join("state.db")).unwrap();
    let snapshot = reader.unchecked_transaction().unwrap();
    let rows: i64 = snapshot
        .query_row("SELECT count(*) FROM entries", [], |r| r.get(0))
        .unwrap();
    assert_eq!(rows, 2);
    let removed = br#"{"items":[1]}"#;
    let error = store
        .erasing_commit(removed, &StringMap::new())
        .unwrap_err();
    // VACUUM runs beside the reader; the checkpoint after it cannot pass the reader's snapshot.
    assert_eq!(error.outcome, Outcome::Landed);
    assert!(
        error
            .message
            .starts_with("erasure rule: the commit is in the store")
            && error.message.contains("after the erasing commit's VACUUM")
            && error.message.contains("busy=1")
            && error.message.contains("until the next erasing commit"),
        "{error}"
    );
    drop(snapshot);
    drop(reader);
    assert_eq!(read(&mut store), removed);
    // An erasing commit that changes nothing still erases, and raises no counter.
    let count = counter(&store);
    assert_eq!(
        store
            .erasing_commit(removed, &StringMap::new())
            .unwrap()
            .written_bytes,
        0
    );
    assert_eq!(counter(&store), count);
    assert_eq!(
        fs::metadata(dir.path().join("state.db-wal")).unwrap().len(),
        0
    );
    assert!(files_holding(dir.path(), PROBE).is_empty());
}

#[test]
fn a19_a_failed_vacuum_names_the_erasure_rule_and_the_commit_landed() {
    use rusqlite::hooks::{AuthAction, AuthContext, Authorization};

    let (dir, mut store) = fixture();
    let holding = format!(r#"{{"items":[1,"{PROBE}"]}}"#);
    store
        .erasing_commit(holding.as_bytes(), &StringMap::new())
        .unwrap();
    // VACUUM attaches its rebuilt database internally. Deny that step, while allowing the
    // removing transaction to land, to exercise a VACUUM failure rather than a busy checkpoint.
    store
        .connection
        .as_mut()
        .unwrap()
        .authorizer(Some(|context: AuthContext<'_>| {
            if matches!(context.action, AuthAction::Attach { .. }) {
                Authorization::Deny
            } else {
                Authorization::Allow
            }
        }))
        .unwrap();
    let removed = br#"{"items":[1]}"#;
    let error = store
        .erasing_commit(removed, &StringMap::new())
        .unwrap_err();
    assert_eq!(error.outcome, Outcome::Landed);
    assert!(
        error.message.starts_with("erasure rule:")
            && error.message.contains("the erasing commit's VACUUM failed"),
        "{error}"
    );
    assert_eq!(read(&mut store), removed);
    // The failed VACUUM must not skip the writing commit's checkpoint.
    assert_eq!(
        fs::metadata(dir.path().join("state.db-wal")).unwrap().len(),
        0
    );
    assert!(files_holding(dir.path(), PROBE).is_empty());
    assert!(erasure_owed(store.connection.as_ref().unwrap()).unwrap());
    // Deny both operations. The second failure must not hide the original one.
    store
        .connection
        .as_mut()
        .unwrap()
        .authorizer(Some(|context: AuthContext<'_>| {
            if matches!(
                context.action,
                AuthAction::Attach { .. }
                    | AuthAction::Pragma {
                        pragma_name: "wal_checkpoint",
                        ..
                    }
            ) {
                Authorization::Deny
            } else {
                Authorization::Allow
            }
        }))
        .unwrap();
    let both = store
        .erasing_commit(removed, &StringMap::new())
        .unwrap_err();
    assert_eq!(both.outcome, Outcome::Landed);
    assert!(
        both.message.contains("VACUUM failed") && both.message.contains("TRUNCATE checkpoint"),
        "{both}"
    );
    assert!(erasure_owed(store.connection.as_ref().unwrap()).unwrap());
    store
        .connection
        .as_mut()
        .unwrap()
        .authorizer(None::<fn(AuthContext<'_>) -> Authorization>)
        .unwrap();
    assert_eq!(
        store
            .erasing_commit(removed, &StringMap::new())
            .unwrap()
            .written_bytes,
        0
    );
    assert!(files_holding(dir.path(), PROBE).is_empty());
    assert!(!erasure_owed(store.connection.as_ref().unwrap()).unwrap());
    assert_eq!(
        fs::metadata(dir.path().join("state.db-wal")).unwrap().len(),
        0
    );
}

#[test]
fn interrupted_erasure_child() {
    let Some(dir) = std::env::var_os("SQLITE_STORE_TEST_CHILD") else {
        return;
    };
    let dir = PathBuf::from(dir);
    let mut store = Store::open(&dir, vec![]).unwrap();
    store.hooks.pause_before_vacuum = Some(dir.join("barrier"));
    store
        .erasing_commit(br#"{"items":[]}"#, &StringMap::new())
        .unwrap();
    panic!("the erasing commit returned without pausing");
}

#[test]
fn a21_writer_finishes_erasure_after_a_crash_between_commit_and_vacuum() {
    let (dir, mut store) = fixture();
    let holding = format!(r#"{{"items":["{PROBE}{}"]}}"#, "p".repeat(100_000));
    put(&mut store, holding.as_bytes());
    drop(store);
    kill_at_barrier(dir.path(), "tests::interrupted_erasure_child");
    let path = dir.path().join("state.db");
    let free_pages = |conn: &Connection| -> i64 {
        conn.query_row("PRAGMA freelist_count", [], |row| row.get(0))
            .unwrap()
    };
    // Read-only inspection must leave recovery to the writer. The deletion and the marker
    // landed together. A checkpoint alone would still leave these freed overflow pages.
    assert_eq!(
        read_only(dir.path()).unwrap().unwrap().committed.document,
        br#"{"items":[]}"#
    );
    let before = reader(&path).unwrap();
    assert!(erasure_owed(&before).unwrap());
    assert!(free_pages(&before) > 0);
    drop(before);
    assert!(files_holding(dir.path(), PROBE).contains(&"state.db".to_string()));
    let mut reopened = Store::open(dir.path(), vec![]).unwrap();
    let conn = reopened.connection.as_ref().unwrap();
    assert!(!erasure_owed(conn).unwrap());
    assert_eq!(free_pages(conn), 0);
    assert_eq!(
        fs::metadata(dir.path().join("state.db-wal")).unwrap().len(),
        0
    );
    assert!(files_holding(dir.path(), PROBE).is_empty());
    assert_eq!(read(&mut reopened), br#"{"items":[]}"#);
    drop(reopened);
    let after = reader(&path).unwrap();
    assert!(!erasure_owed(&after).unwrap());
    assert!(files_holding(dir.path(), PROBE).is_empty());
}

#[test]
fn a20_the_writer_open_empties_the_wal_or_refuses_naming_the_erasure_rule() {
    let (dir, mut store) = fixture();
    put(&mut store, br#"{"items":[1]}"#);
    drop(store);
    let path = dir.path().join("state.db");
    let wal = dir.path().join("state.db-wal");
    // A crash between COMMIT and its checkpoint leaves committed frames in state.db-wal.
    let left = |value: &str| {
        let conn = Connection::open(&path).unwrap();
        conn.set_db_config(DbConfig::SQLITE_DBCONFIG_NO_CKPT_ON_CLOSE, true)
            .unwrap();
        conn.execute("INSERT INTO strings VALUES('left',?1)", [value])
            .unwrap();
    };
    left("in the wal");
    assert!(fs::metadata(&wal).unwrap().len() > 0);
    let mut store = Store::open(dir.path(), vec![]).unwrap();
    assert_eq!(fs::metadata(&wal).unwrap().len(), 0);
    assert_eq!(
        store.read().unwrap().unwrap().output_times,
        StringMap::from([("left".into(), "in the wal".into())])
    );
    drop(store);
    // A reader holding a snapshot older than those frames blocks the checkpoint past the busy
    // timeout: the open is refused, naming the rule.
    let reader = reader(&path).unwrap();
    let snapshot = reader.unchecked_transaction().unwrap();
    let rows: i64 = snapshot
        .query_row("SELECT count(*) FROM strings", [], |r| r.get(0))
        .unwrap();
    assert_eq!(rows, 1);
    let conn = Connection::open(&path).unwrap();
    conn.execute("DELETE FROM strings", []).unwrap();
    let opening = writer(&path, false).unwrap();
    opening.busy_timeout(Duration::from_millis(50)).unwrap();
    let error = open_checkpoint(&opening).unwrap_err();
    assert!(
        error
            .message
            .starts_with("erasure rule: the TRUNCATE checkpoint when the writer opened")
            && error.message.contains("busy=1")
            && error.message.contains("the writer did not open"),
        "{error}"
    );
    drop(snapshot);
    drop(reader);
    open_checkpoint(&opening).unwrap();
    assert_eq!(fs::metadata(&wal).unwrap().len(), 0);
}
