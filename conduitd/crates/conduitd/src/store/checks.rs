//! For tests only (the store-checks feature): the store selector, store files,
//! readers of the last commit and private socket roots.
//!
//! Enabling store checks must never expose a launch receiver to another crate.
//! ```compile_fail,E0432
//! use conduitd::store_checks::own_launch_receiver;
//! ```
use super::backend::{Backend, StoreKind, held};
use super::{CleanupDirectory, CleanupEntry};
#[cfg(test)]
use super::{Stored, backend::Marker};
use super::{file, read_any, sqlite};
use serde_json::Value;
use std::{
    collections::BTreeMap,
    ffi::{CString, OsStr},
    fs, io,
    os::unix::fs::MetadataExt,
    os::unix::net::SocketAddr,
    path::{Path, PathBuf},
    sync::{Arc, Mutex},
};

/// Register the Rust test receiver before the shell is shared.
#[cfg(test)]
pub(crate) fn own_launch_receiver(shell: &mut crate::Shell, receive: fn(&str)) {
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

/// One private, short socket root per test process. PID namespaces can
/// share a temporary directory, so never reclaim a name found at startup.
pub fn socket_root() -> PathBuf {
    static ROOT: Mutex<Option<SocketRoot>> = Mutex::new(None);
    extern "C" fn remove_root() {
        if let Ok(root) = ROOT.try_lock()
            && let Some(root) = root.as_ref()
        {
            let _ = root.remove();
        }
    }
    let mut root = ROOT.lock().unwrap();
    if root.is_none() {
        // SAFETY: registers a function that takes no arguments and does not unwind.
        assert_eq!(unsafe { libc::atexit(remove_root) }, 0);
    }
    // A fork inherits both the cached root and the exit handler.
    if root.as_ref().is_none_or(|r| r.pid != std::process::id()) {
        *root =
            Some(SocketRoot::create(&std::env::temp_dir()).expect("create private socket root"));
    }
    root.as_ref().unwrap().path.clone()
}

struct SocketRoot {
    path: PathBuf,
    pid: u32,
    entry: CleanupEntry,
    marker: fs::File,
}

// Include tempfile's default child and the longest client address (the
// missing store in tests/context.rs). SocketAddr reserves the platform's NUL.
fn socket_address(root: &Path) -> io::Result<SocketAddr> {
    SocketAddr::from_pathname(root.join(".tmpXXXXXX/not-a-store/client.sock"))
}

fn socket_parent(temporary: &Path, name: &str) -> PathBuf {
    temporary
        .canonicalize()
        .ok()
        .filter(|base| base.is_dir() && socket_address(&base.join(name)).is_ok())
        .filter(|base| !cfg!(target_os = "macos") || trusted_ancestors(base))
        .unwrap_or_else(private_temporary)
}

// The Darwin listener checks the whole path (IFC-061), including TMPDIR.
fn trusted_ancestors(base: &Path) -> bool {
    let owner = rustix::process::geteuid().as_raw();
    base.ancestors().all(|path| {
        fs::symlink_metadata(path).is_ok_and(|m| {
            m.is_dir() && m.mode() & 0o022 == 0 && (m.uid() == 0 || m.uid() == owner)
        })
    })
}

impl SocketRoot {
    fn create(temporary: &Path) -> io::Result<Self> {
        use base64::{Engine, engine::general_purpose::URL_SAFE_NO_PAD};

        loop {
            // One prefix byte and seven random characters leave room for the store.
            let mut random = [0; 5];
            getrandom::fill(&mut random).map_err(|e| io::Error::other(e.to_string()))?;
            let name = format!("c{}", URL_SAFE_NO_PAD.encode(random));
            let base = socket_parent(temporary, &name);
            let path = base.join(&name);
            socket_address(&path)?;
            let parent = CleanupDirectory::open(&base)?;
            let name = CString::new(name)?;
            // Exactly 0700 even under a setgid temporary directory.
            let Some(created) = super::exact_directory_at(&parent.file, &name, 0o700)? else {
                continue;
            };
            let entry = CleanupEntry::capture(parent, &name)?.ok_or_else(super::changed_entry)?;
            let dir = entry.directory.as_ref().ok_or_else(super::changed_entry)?;
            if !dir
                .identity
                .same_inode(CleanupDirectory::file_identity(&created)?)
            {
                return Err(super::changed_entry());
            }
            let marker = dir.open_at(c".owner", libc::O_WRONLY | libc::O_CREAT | libc::O_EXCL)?;
            return Ok(Self {
                path,
                pid: std::process::id(),
                entry,
                marker,
            });
        }
    }

    fn remove(&self) -> io::Result<()> {
        let dir = self
            .entry
            .directory
            .as_ref()
            .ok_or_else(super::changed_entry)?;
        dir.verify()?;
        // Keep the original marker open so its inode cannot be reused. Check
        // before changing even a single permission below the root.
        let marker = self.marker.metadata()?;
        if self.pid != std::process::id()
            || marker.nlink() != 1
            || marker.len() != 0
            || !CleanupDirectory::file_identity(&self.marker)?.same_inode(dir.stat(c".owner")?)
        {
            return Err(super::changed_entry());
        }
        writable(dir)?;
        self.entry.remove()
    }
}

// TempDir can leave read-only program folders. Use the store's pinned
// descriptors for permission changes as well as removal, never following links.
fn writable(dir: &Arc<CleanupDirectory>) -> io::Result<()> {
    use std::os::unix::fs::PermissionsExt;
    dir.verify()?;
    dir.file
        .set_permissions(fs::Permissions::from_mode(0o700))?;
    for name in dir.names()? {
        let entry = dir.stat(&name)?;
        if entry.is_directory() {
            writable(&dir.child(&name, entry)?)?;
        }
    }
    Ok(())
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

#[cfg(test)]
mod socket_tests {
    use super::*;
    use std::os::unix::{fs::PermissionsExt, net::UnixListener};

    #[test]
    fn same_pid_roots_coexist_and_clean_up_independently() {
        let parent = std::env::temp_dir();
        // Separate initializations with this very same PID model two namespaces.
        let first = SocketRoot::create(&parent).unwrap();
        let kept = first.path.join("program");
        fs::create_dir(&kept).unwrap();
        fs::write(kept.join("file"), b"first").unwrap();
        fs::set_permissions(&kept, fs::Permissions::from_mode(0o500)).unwrap();
        let second = SocketRoot::create(&parent).unwrap();
        assert_eq!(first.pid, second.pid);
        assert_ne!(first.path, second.path);
        assert_eq!(fs::read(kept.join("file")).unwrap(), b"first");
        assert_eq!(fs::metadata(&first.path).unwrap().mode() & 0o777, 0o700);
        first.remove().unwrap();
        assert!(!first.path.exists());
        assert!(second.path.join(".owner").is_file());
        second.remove().unwrap();
        assert!(!second.path.exists());
    }

    #[test]
    fn foreign_root_survives_cleanup() {
        let root = SocketRoot::create(&std::env::temp_dir()).unwrap();
        let marker = root.path.join(".owner");
        let saved = root.path.join("saved");
        let live = root.path.join("live");
        fs::write(&live, b"foreign").unwrap();
        fs::write(&marker, b"foreign owner").unwrap();
        let _ = root.remove();
        assert!(live.exists(), "cleanup deleted a foreign root");
        fs::write(&marker, b"").unwrap();
        fs::hard_link(&marker, &saved).unwrap();
        let _ = root.remove();
        assert!(live.exists());
        fs::remove_file(&saved).unwrap();
        fs::rename(&marker, &saved).unwrap();
        fs::File::create_new(&marker).unwrap();
        let _ = root.remove();
        assert!(live.exists(), "cleanup deleted a foreign root");
        fs::remove_file(&marker).unwrap();
        let _ = root.remove();
        assert_eq!(fs::read(&live).unwrap(), b"foreign");
        std::os::unix::fs::symlink(&saved, &marker).unwrap();
        let _ = root.remove();
        assert!(marker.is_symlink());
        fs::rename(&saved, &marker).unwrap();
        root.remove().unwrap();
    }

    #[test]
    fn inherited_handler_and_replaced_directory_leave_the_root_alone() {
        let mut root = SocketRoot::create(&std::env::temp_dir()).unwrap();
        root.pid = root.pid.wrapping_add(1);
        let _ = root.remove();
        assert!(root.path.exists());
        root.pid = std::process::id();
        let other = SocketRoot::create(&std::env::temp_dir()).unwrap();
        let moved = other.path.join("moved");
        fs::rename(&root.path, &moved).unwrap();
        fs::create_dir(&root.path).unwrap();
        let _ = root.remove();
        assert!(root.path.is_dir());
        assert!(moved.join(".owner").is_file());
        fs::remove_dir(&root.path).unwrap();
        fs::rename(moved, &root.path).unwrap();
        root.remove().unwrap();
        other.remove().unwrap();
    }

    #[test]
    fn socket_paths_fit_with_short_and_overlong_temporary_directories() {
        let limit = if cfg!(target_os = "linux") { 107 } else { 103 };
        let root = socket_root();
        assert_eq!(socket_root(), root);
        let name = root.file_name().unwrap().to_str().unwrap();
        let short = Path::new("/");
        assert_eq!(socket_parent(short, name), short);
        let long = tempfile::Builder::new()
            .prefix(&"x".repeat(limit))
            .tempdir()
            .unwrap();
        let fallback = socket_parent(long.path(), name);
        assert_eq!(fallback, private_temporary());
        assert!(socket_address(&fallback.join(name)).is_ok());

        let child = tempfile::tempdir_in(&root).unwrap();
        for suffix in [
            "s",
            "bootstrap",
            "p4294967295",
            "client.sock",
            "store/client.sock",
            "cat-1/client.sock",
            "not-a-store/client.sock",
        ] {
            let socket = child.path().join(suffix);
            assert!(socket.as_os_str().len() <= limit, "{suffix}");
            fs::create_dir_all(socket.parent().unwrap()).unwrap();
            UnixListener::bind(&socket).unwrap();
        }
    }

    #[test]
    fn socket_budget_counts_bytes_up_to_the_last_usable_byte() {
        let limit = if cfg!(target_os = "linux") { 107 } else { 103 };
        let remaining = limit - "/.tmp123456/not-a-store/client.sock".len();
        let at_limit = Path::new("/").join("x".repeat(remaining - 1));
        assert!(socket_address(&at_limit).is_ok());
        let too_long = Path::new("/").join(format!("{}é", "x".repeat(remaining - 2)));
        assert!(socket_address(&too_long).is_err());
    }
}

// Linux gives a directory made inside a setgid directory the setgid bit; macOS does
// not, and Darwin's listener refuses a group-writable socket ancestor (IFC-061).
#[cfg(test)]
mod setgid_parent {
    use super::*;
    use std::os::unix::fs::PermissionsExt;

    const SHARED: u32 = if cfg!(target_os = "linux") {
        0o2770
    } else {
        0o2750
    };

    fn mode(path: &Path) -> u32 {
        fs::symlink_metadata(path).unwrap().mode() & 0o7777
    }

    #[test]
    fn socket_root_is_exactly_0700_under_a_setgid_parent() {
        let base = socket_parent(&std::env::temp_dir(), ".tmpXXXXXX/cXXXXXXX");
        let temp = tempfile::tempdir_in(base).unwrap();
        fs::set_permissions(temp.path(), fs::Permissions::from_mode(SHARED)).unwrap();
        assert_eq!(mode(temp.path()), SHARED);
        let root = SocketRoot::create(temp.path()).unwrap();
        assert_eq!(root.path.parent(), Some(temp.path()));
        assert_eq!(mode(&root.path), 0o700, "{:?}", root.path);
        root.remove().unwrap();
        assert!(!root.path.exists());
        assert_eq!(mode(temp.path()), SHARED);
    }
}
