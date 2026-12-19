//! For tests only (the store-checks feature): the test store's selector, the two store files,
//! and readers of the last commit that work on either store.
use super::backend::{Backend, StoreKind, held};
#[cfg(test)]
use super::{Stored, backend::Marker};
use super::{file, read_any, sqlite};
use serde_json::Value;
use std::{
    collections::BTreeMap,
    ffi::OsStr,
    os::unix::fs::MetadataExt,
    path::{Path, PathBuf},
};

/// Register the Rust test receiver before the shell is shared.
pub fn own_launch_receiver(shell: &mut crate::Shell, receive: fn(&str)) {
    shell.receivers.own_launch = Some(receive);
    shell.context.own_launch_receiver = true;
}

/// Cross the same restart boundary as the serving controller after a crash.
pub fn boot(shell: &crate::Shell) -> crate::Result<()> {
    shell.boot()
}

/// The file store's file.
pub const FILE_STORE: &str = file::NAME;
/// The SQLite store's file.
pub const SQLITE_STORE: &str = sqlite::NAME;

/// `CONDUITD_TEST_STORE`: `file` or `sqlite`; unset, `sqlite`, the store the switch takes.
pub(crate) fn selector(value: Option<&OsStr>) -> crate::Result<StoreKind> {
    match value.map(OsStr::to_str) {
        None => Ok(StoreKind::Sqlite),
        Some(Some("file")) => Ok(StoreKind::File),
        Some(Some("sqlite")) => Ok(StoreKind::Sqlite),
        Some(_) => Err(format!(
            "CONDUITD_TEST_STORE: found {:?}; expected file or sqlite, or unset for sqlite (store-checks); nothing was opened or changed",
            value.unwrap_or_default()
        )),
    }
}

/// The test store's kind for a directory that holds none.
pub fn kind() -> StoreKind {
    selector(std::env::var_os("CONDUITD_TEST_STORE").as_deref()).unwrap_or_else(|e| panic!("{e}"))
}

#[cfg(test)]
pub(crate) fn selected() -> (Backend, Marker) {
    let backend = kind().into();
    (backend, Marker::of(backend))
}

/// A store of the selector's kind, as a controller opens one in a directory that holds none.
#[cfg(test)]
pub(crate) fn open_store(directory: &Path) -> crate::Result<super::Store> {
    let (backend, marker) = selected();
    super::Store::open(directory, backend, marker)
}

fn held_kind(directory: &Path) -> Backend {
    held(directory)
        .unwrap_or_else(|e| panic!("{e}"))
        .unwrap_or_else(|| panic!("{} holds no store", directory.display()))
}

/// The file of the store the directory holds, for its mode.
pub fn store_file(directory: &Path) -> PathBuf {
    directory.join(match held_kind(directory) {
        Backend::File => FILE_STORE,
        Backend::Sqlite => SQLITE_STORE,
    })
}

/// Every file the store keeps bytes in: the file store's file; or `state.db` and, where
/// present, SQLite's `-wal` and `-shm` beside it.
pub fn store_files(directory: &Path) -> Vec<PathBuf> {
    let path = store_file(directory);
    let mut files = vec![path.clone()];
    if held_kind(directory) == Backend::Sqlite {
        for suffix in ["-wal", "-shm"] {
            let mut name = path.clone().into_os_string();
            name.push(suffix);
            let sidecar = PathBuf::from(name);
            if sidecar.exists() {
                files.push(sidecar);
            }
        }
    }
    files
}

/// The last commit's document bytes and `output_times`, as the store holds them.
pub(crate) fn last_commit(directory: &Path) -> (Vec<u8>, BTreeMap<String, String>) {
    let committed = read_any(directory)
        .unwrap_or_else(|e| panic!("{e}"))
        .unwrap_or_else(|| panic!("{} holds no store", directory.display()));
    (committed.document, committed.output_times)
}

/// The last commit's document, untyped.
pub fn committed_document(directory: &Path) -> Value {
    super::read_committed_document(directory).unwrap_or_else(|e| panic!("{e}"))
}

/// Model a gap predating this test store. Keep every existing record intact.
pub fn seed_record_gap(directory: &Path) {
    let backend = held_kind(directory);
    let store =
        super::Store::open(directory, backend, super::backend::Marker::of(backend)).unwrap();
    let mut stored = store.read().unwrap();
    let source = &stored.state.records[0]["source"];
    stored.state.record_gaps.push(serde_json::json!({
        "cause":"purged", "before":"2000-01-01T00:00:00Z",
        "records":[{"source":source, "id":"00000000-0000-4000-8000-000000000099"}]
    }));
    store
        .write_state(&stored.state, &stored.output_times)
        .unwrap();
}

/// The last commit, typed, with kept archives restored.
#[cfg(test)]
pub(crate) fn committed(directory: &Path) -> Stored {
    super::read_committed(directory).unwrap_or_else(|e| panic!("{e}"))
}

/// `stateBytes` of the last commit: the document and `output_times`, without the marker.
pub fn stored_bytes(directory: &Path) -> u64 {
    let (document, output_times) = last_commit(directory);
    super::backend::state_bytes(&document, &output_times) as u64
}

/// The marker the store holds: its format and epoch.
pub fn marker(directory: &Path) -> (String, u64) {
    let path = store_file(directory);
    match held_kind(directory) {
        Backend::File => {
            let wrapper: Value = serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
            (
                wrapper["format"].as_str().unwrap().to_owned(),
                wrapper["epoch"].as_u64().unwrap(),
            )
        }
        Backend::Sqlite => {
            // The crate refuses a state.db of any other format.
            let read = conduit_store_sqlite::read_only(directory).unwrap().unwrap();
            let epoch = read.marker.iter().find(|(key, _)| key == "epoch").unwrap();
            (sqlite::FORMAT.to_owned(), epoch.1.parse().unwrap())
        }
    }
}

/// What a commit would change: the last commit, and the store file's bytes (and the file
/// store's inode and time; SQLite's `-wal` bytes, absent read as empty).
#[derive(Debug, PartialEq)]
pub struct Mark {
    last: (Vec<u8>, BTreeMap<String, String>),
    files: Vec<Vec<u8>>,
    identity: Option<(u64, u64, i64, i64)>,
}

pub fn mark(directory: &Path) -> Mark {
    let last = last_commit(directory);
    let path = store_file(directory);
    let read = |path: &Path| std::fs::read(path).unwrap_or_default();
    let (files, identity) = match held_kind(directory) {
        Backend::File => {
            let metadata = std::fs::metadata(&path).unwrap();
            (
                vec![read(&path)],
                Some((
                    metadata.dev(),
                    metadata.ino(),
                    metadata.mtime(),
                    metadata.mtime_nsec(),
                )),
            )
        }
        Backend::Sqlite => (
            vec![read(&path), read(&directory.join("state.db-wal"))],
            None,
        ),
    };
    Mark {
        last,
        files,
        identity,
    }
}

/// Nothing was committed since `before`.
pub fn unchanged(directory: &Path, before: &Mark) -> bool {
    mark(directory) == *before
}

/// A commit was written since `before`.
pub fn changed(directory: &Path, before: &Mark) -> bool {
    !unchanged(directory, before)
}

/// Private socket tests need a bounded absolute path with no symlink
/// ancestors, regardless of the length of the build's temporary directory
/// (sun_path holds 104 bytes on macOS). TMPDIR never chooses it. Each test
/// process gets its own owner-only root under the user's private temporary
/// directory. The root is removed when the process exits, including the
/// read-only program folders that `TempDir` cannot remove.
pub fn socket_root() -> PathBuf {
    use std::os::unix::fs::PermissionsExt;
    static ROOT: std::sync::OnceLock<PathBuf> = std::sync::OnceLock::new();
    extern "C" fn remove_root() {
        if let Some(root) = ROOT.get() {
            remove_tree(root);
        }
    }
    ROOT.get_or_init(|| {
        let root = private_temporary().join(format!("cdt-{}", std::process::id()));
        // No live process shares this ID, so an existing root is stale.
        remove_tree(&root);
        std::fs::create_dir(&root).unwrap();
        std::fs::set_permissions(&root, std::fs::Permissions::from_mode(0o700)).unwrap();
        // SAFETY: registers a function that takes no arguments and does not unwind.
        assert_eq!(unsafe { libc::atexit(remove_root) }, 0);
        root
    })
    .clone()
}

// Restore owner write access below `root`, then remove it. Errors are ignored:
// this runs at exit, and a later process with the same ID removes leftovers.
fn remove_tree(root: &Path) {
    use std::os::unix::fs::PermissionsExt;
    fn writable(path: &Path) {
        let Ok(metadata) = std::fs::symlink_metadata(path) else {
            return;
        };
        if metadata.is_dir() {
            let _ = std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o700));
            if let Ok(entries) = std::fs::read_dir(path) {
                for entry in entries.flatten() {
                    writable(&entry.path());
                }
            }
        }
    }
    writable(root);
    let _ = std::fs::remove_dir_all(root);
}

fn private_temporary() -> PathBuf {
    #[cfg(target_os = "macos")]
    {
        // The listener rejects writable ancestors, including /private/tmp.
        // Darwin's private user directory is independent of TMPDIR.
        use std::os::unix::ffi::OsStrExt;
        let mut bytes = [0u8; libc::PATH_MAX as usize];
        // SAFETY: the output buffer has exactly the supplied writable size.
        let n = unsafe {
            libc::confstr(
                libc::_CS_DARWIN_USER_TEMP_DIR,
                bytes.as_mut_ptr().cast(),
                bytes.len(),
            )
        };
        assert!((2..=bytes.len()).contains(&n));
        Path::new(OsStr::from_bytes(&bytes[..n - 1]))
            .canonicalize()
            .unwrap()
    }
    #[cfg(not(target_os = "macos"))]
    PathBuf::from("/tmp")
}
