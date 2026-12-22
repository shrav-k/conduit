//! A writer lock, committed document, cache and files beside the state.
pub(crate) mod backend;
#[cfg(feature = "store-checks")]
pub mod checks;
mod file;
mod sqlite;
use crate::Result;
use crate::boundary::archive_metadata::unpack;
pub(crate) use backend::CommitError;
use backend::{Backend, Committed, Marker, Outcome, StateBackend, StateWriter, StoreKind, Written};
use conduit_controller::{
    State,
    archives::Member,
    packages::{Snapshot, bytes_digest},
};
use fs2::FileExt;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::ffi::{CStr, CString};
use std::fs::{self, File, OpenOptions};
use std::io::Write;
use std::os::fd::{AsRawFd, FromRawFd, IntoRawFd};
use std::os::unix::fs::{FileTypeExt, MetadataExt, OpenOptionsExt, PermissionsExt};
use std::path::{Path, PathBuf};
use std::{
    cell::RefCell,
    collections::{BTreeMap, BTreeSet},
    sync::Arc,
};
use uuid::Uuid;

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Stored {
    pub format: String,
    pub epoch: u64,
    pub state: State,
    // Kept apart from records so purge cannot change the output retention age.
    pub output_times: BTreeMap<String, String>,
}
impl Default for Stored {
    fn default() -> Self {
        Self {
            format: Marker::of(Backend::File).format,
            epoch: 1,
            state: State::default(),
            output_times: BTreeMap::new(),
        }
    }
}

fn archive_hex(digest: &str) -> Result<&str> {
    digest
        .strip_prefix("sha256:")
        .filter(|hex| {
            hex.len() == 64
                && hex
                    .bytes()
                    .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
        })
        .ok_or_else(|| "invalid kept archive digest".into())
}

fn is_archive_directory(metadata: &fs::Metadata) -> bool {
    metadata.is_dir() && metadata.permissions().mode() & 0o7777 == 0o700
}

fn archive_file_kind(ty: fs::FileType) -> &'static str {
    if ty.is_dir() {
        "directory"
    } else if ty.is_symlink() {
        "symbolic link"
    } else if ty.is_fifo() {
        "FIFO"
    } else if ty.is_socket() {
        "socket"
    } else if ty.is_block_device() {
        "block device"
    } else if ty.is_char_device() {
        "character device"
    } else if ty.is_file() {
        "regular file"
    } else {
        "file of another kind"
    }
}

fn read_archive(
    directory: &Path,
    package: &Snapshot,
    size: u64,
) -> Result<BTreeMap<String, Member>> {
    let archives = directory.join("packages");
    let path = archives.join(archive_hex(&package.digest)?);
    let error = |message: &str| {
        format!(
            "INST-004: package {} {} archive {}: {message}. Restore a consistent store.",
            package.address, package.version, package.digest
        )
    };
    let metadata = |path: &Path| {
        fs::symlink_metadata(path).map_err(|e| {
            if e.kind() == std::io::ErrorKind::NotFound {
                error("absent")
            } else {
                error(&e.to_string())
            }
        })
    };
    if !is_archive_directory(&metadata(&archives)?) {
        return Err(error("packages must be a real directory with mode 0700"));
    }
    let meta = metadata(&path)?;
    if !meta.is_file() {
        let kind = archive_file_kind(meta.file_type());
        return Err(error(&format!("found {kind}, expected a regular file")));
    }
    let mode = meta.permissions().mode() & 0o7777;
    if mode != 0o600 {
        return Err(error(&format!("found mode {mode:04o}, expected 0600")));
    }
    if meta.len() != size {
        return Err(error(&format!(
            "found size {}, expected {size}",
            meta.len()
        )));
    }
    let bytes = fs::read(&path).map_err(|e| error(&e.to_string()))?;
    if bytes.len() as u64 != size {
        return Err(error(&format!(
            "found size {}, expected {size}",
            bytes.len()
        )));
    }
    let found = bytes_digest(&bytes);
    if found != package.digest {
        return Err(error(&format!(
            "found digest {found}, expected {}",
            package.digest
        )));
    }
    unpack(&bytes).map_err(|(rule, message)| error(&format!("{rule}: {message}")))
}

fn members_difference<'a>(
    actual: &'a BTreeMap<String, Member>,
    expected: &'a BTreeMap<String, Member>,
) -> Option<&'a str> {
    actual
        .keys()
        .chain(expected.keys())
        .filter(|path| actual.get(*path) != expected.get(*path))
        .min()
        .map(String::as_str)
}

// DL2/DL7: omission is by digest, so every entry must agree before any is omitted.
fn digest_difference<'a>(
    state: &'a State,
    digest: &str,
    files: &'a BTreeMap<String, Member>,
) -> Option<&'a str> {
    state
        .installed_packages
        .iter()
        .filter(|entry| entry.package.digest == digest)
        .find_map(|entry| members_difference(&entry.files, files))
}

// A current document already has the Machine and epoch fields. A
// missing stamp is corrupt. Never synthesize one while reading a store.
fn check_epoch(state: &State, epoch: u64) -> Result<()> {
    // The flag and the Pool are independent facts from disk. Never trust
    // the flag to skip a status that role preflight could use.
    let mut has_core = false;
    for pool in state.core_pools() {
        has_core = true;
        let status = pool
            .get("status")
            .ok_or("Stored core Pool lacks status (FST-007). Restore a consistent store.")?;
        if status["epoch"].as_u64() != Some(epoch) {
            let actual = status["epoch"]
                .as_u64()
                .map_or_else(|| "missing or invalid".to_owned(), |e| e.to_string());
            return Err(format!(
                "core status epoch {actual} disagrees with store epoch {epoch} (FST-007). Restore a consistent store."
            ));
        }
    }
    if has_core != state.started {
        let reason = if has_core {
            "Store has a core Pool but started is false"
        } else {
            "Started store lacks a core Pool"
        };
        return Err(format!("{reason} (FST-007). Restore a consistent store."));
    }
    for v in &state.invocations {
        for entry in std::iter::successors(Some(v), |v| v.get("previous")) {
            if let Some(wait) = entry.get("provider_wait")
                && wait["intent"]["epoch"]
                    .as_u64()
                    .is_none_or(|n| n == 0 || n > epoch)
            {
                return Err("missing or invalid persisted instruction epoch (MCH-036). Restore a consistent store.".into());
            }
        }
    }
    Ok(())
}

fn decode(
    directory: &Path,
    committed: Option<Committed>,
) -> Result<(Stored, BTreeMap<String, u64>)> {
    let Some(committed) = committed else {
        return Ok((Stored::default(), BTreeMap::new()));
    };
    let marker = committed.marker().clone();
    let bytes = committed.document;
    // A valid document can already be 128 levels deep before State adds its
    // own wrappers and held contexts. The loader governs authored document depth.
    let mut deserializer = serde_json::Deserializer::from_slice(&bytes);
    deserializer.disable_recursion_limit();
    let mut header = serde_json::Value::deserialize(&mut deserializer)
        .map_err(|_| "invalid store".to_string())?;
    deserializer
        .end()
        .map_err(|_| "invalid store".to_string())?;
    // Omission denotes a kept archive; restore its members before decoding State.
    let mut external = Vec::new();
    if let Some(packages) = header
        .pointer_mut("/installed_packages")
        .and_then(serde_json::Value::as_array_mut)
    {
        for (index, entry) in packages.iter_mut().enumerate() {
            if let Some(fields) = entry.as_object_mut()
                && !fields.contains_key("files")
            {
                fields.insert("files".into(), serde_json::json!({}));
                let size=fields.remove("archiveSize").and_then(|n|n.as_u64()).filter(|n|*n>0)
                    .ok_or("INST-004: the kept archive lacks a committed size. Restore a consistent store.")?;
                external.push((index, size));
            }
        }
    }
    if header.get("trust").is_none() {
        return Err("ACC-037: missing authority document. Restore a consistent store.".into());
    }
    if header.get("instances").is_none() {
        return Err("INST-012: missing Instance history. Restore a consistent store or initialize a fresh store.".into());
    }
    let mut stored = Stored {
        format: marker.format,
        epoch: marker.epoch,
        state: serde_json::from_value(header).map_err(|_| "invalid store state".to_string())?,
        output_times: committed.output_times,
    };
    check_epoch(&stored.state, marker.epoch)?;
    crate::client_api::validate(&stored.state)?;
    conduit_controller::instances::validate(&stored.state)?;
    conduit_controller::admission::validate_store(&stored.state)?;
    conduit_controller::grants::validate_store(&stored.state)?;
    conduit_controller::login_resource::validate_store(&stored.state)?;
    let mut kept = BTreeMap::new();
    for (index, size) in external {
        let entry = &mut stored.state.installed_packages[index];
        entry.files = read_archive(directory, &entry.package, size)?;
        kept.insert(entry.package.digest.clone(), size);
    }
    kept.retain(|digest, _| {
        let files = &stored
            .state
            .installed_packages
            .iter()
            .find(|entry| &entry.package.digest == digest)
            .unwrap()
            .files;
        digest_difference(&stored.state, digest, files).is_none()
    });
    Ok((stored, kept))
}

/// The store a directory opens: the named kind, or the one its files hold; with neither, the
/// file store, or under store-checks the test store's selector.
pub(crate) fn chosen(directory: &Path, named: Option<StoreKind>) -> Result<(Backend, Marker)> {
    let held = backend::held(directory)?;
    let backend = match (named, held) {
        (Some(kind), _) => kind.into(),
        (None, Some(backend)) => backend,
        #[cfg(feature = "store-checks")]
        (None, None) => {
            checks::selector(std::env::var_os("CONDUITD_TEST_STORE").as_deref())?.into()
        }
        #[cfg(not(feature = "store-checks"))]
        (None, None) => Backend::File,
    };
    Ok((backend, Marker::of(backend)))
}

/// `conduitd run`'s check, before anything opens: the named kind, never the other or two (D-36).
pub(crate) fn refuse_other_kind(directory: &Path, named: StoreKind, file: &Path) -> Result<()> {
    match backend::held(directory)? {
        Some(found) if found != named.into() => Err(backend::other_kind(
            directory,
            found,
            &file.display().to_string(),
        )),
        _ => Ok(()),
    }
}

pub(crate) fn exists(directory: &Path) -> bool {
    file::exists(directory) || sqlite::exists(directory)
}

// The readers around the store read either kind without the writer lock, and never write state.db.
fn read_any(directory: &Path) -> Result<Option<Committed>> {
    let Some(backend) = backend::held(directory)? else {
        return Ok(None);
    };
    let marker = Marker::of(backend);
    let committed = match backend {
        Backend::File => file::read_committed(directory, &marker)?,
        Backend::Sqlite => sqlite::read_committed(directory, &marker)?,
    };
    Ok(committed)
}

/// Whether the directory holds a store of either kind.
pub fn initialized(directory: &Path) -> bool {
    exists(directory)
}

/// The last commit's document, untyped, as the controller committed it.
pub(crate) fn read_committed_document(directory: &Path) -> Result<Value> {
    let committed = read_any(directory)?.ok_or_else(|| {
        format!(
            "{} holds no store; run conduitd controller init",
            directory.display()
        )
    })?;
    let mut decoder = serde_json::Deserializer::from_slice(&committed.document);
    decoder.disable_recursion_limit();
    Value::deserialize(&mut decoder).map_err(|_| "invalid store".to_string())
}

/// The last commit, typed, with kept archives restored; a directory with none reads as empty.
pub(crate) fn read_committed(directory: &Path) -> Result<Stored> {
    decode(directory, read_any(directory)?).map(|(stored, _)| stored)
}

/// Make the directory `name` in `parent` at exactly `mode`, the one way conduitd creates a
/// directory. Linux gives a directory made inside a setgid directory the setgid bit whatever
/// mode mkdir asks for; macOS does not. So the new entry is opened without following links,
/// checked to be a directory the running user owns and the inode mkdirat made, and set to
/// exactly `mode` on that descriptor, clearing inherited set-ID and sticky bits before anything
/// uses or checks it.
/// `Ok(Some)` holds the new directory. `Ok(None)` means the name already existed: it is left
/// as found, for the caller's own checks.
pub(crate) fn exact_directory_at(
    parent: &File,
    name: &CStr,
    mode: u32,
) -> std::io::Result<Option<File>> {
    exact_directory_after(parent, name, mode, || {})
}

// The hook lets tests give a just-created directory the bits Linux would have inherited.
fn exact_directory_after(
    parent: &File,
    name: &CStr,
    mode: u32,
    after_create: impl FnOnce(),
) -> std::io::Result<Option<File>> {
    use std::os::unix::fs::MetadataExt;
    let mode_t = mode as libc::mode_t;
    // SAFETY: name is one NUL-terminated entry relative to a live directory descriptor.
    if unsafe { libc::mkdirat(parent.as_raw_fd(), name.as_ptr(), mode_t) } != 0 {
        let error = std::io::Error::last_os_error();
        return match error.kind() {
            std::io::ErrorKind::AlreadyExists => Ok(None),
            _ => Err(error),
        };
    }
    // The inode mkdirat just made, read by name at once, so the descriptor below can be tied to it.
    let made = {
        let mut stat = std::mem::MaybeUninit::<libc::stat>::uninit();
        // SAFETY: as above; fstatat initializes stat on success.
        if unsafe {
            libc::fstatat(
                parent.as_raw_fd(),
                name.as_ptr(),
                stat.as_mut_ptr(),
                libc::AT_SYMLINK_NOFOLLOW,
            )
        } != 0
        {
            let error = std::io::Error::last_os_error();
            return Err(std::io::Error::new(
                error.kind(),
                format!("cannot read the new directory without following links ({error})"),
            ));
        }
        EntryIdentity::from_stat(unsafe { stat.assume_init() })
    };
    after_create();
    // SAFETY: as above; ownership of a successful descriptor passes to File.
    let fd = unsafe {
        libc::openat(
            parent.as_raw_fd(),
            name.as_ptr(),
            libc::O_RDONLY | libc::O_DIRECTORY | libc::O_NOFOLLOW | libc::O_CLOEXEC,
        )
    };
    if fd < 0 {
        let error = std::io::Error::last_os_error();
        return Err(std::io::Error::new(
            error.kind(),
            format!("cannot open the new directory without following links ({error})"),
        ));
    }
    let directory = unsafe { File::from_raw_fd(fd) };
    let found = directory.metadata()?;
    // SAFETY: geteuid takes no arguments and cannot fail.
    let user = unsafe { libc::geteuid() };
    if !found.is_dir() || found.uid() != user {
        return Err(std::io::Error::other(format!(
            "the new entry is a {} owned by UID {}, expected a directory owned by UID {user}",
            archive_file_kind(found.file_type()),
            found.uid()
        )));
    }
    // Only the inode mkdirat made has its mode set: a directory renamed into the name since,
    // even one the running user owns, is refused unchanged. The new directory may already hold
    // entries, since another conduitd creator that found it may be filling it. The identity is
    // read by name right after mkdirat, so a rename inside that short window is not caught.
    let opened = CleanupDirectory::file_identity(&directory)?;
    if !opened.same_inode(made) {
        return Err(std::io::Error::other(
            "the new directory was replaced by another inode before its mode was set; refused, \
             so conduitd changes the mode only of the directory it just created",
        ));
    }
    // SAFETY: the descriptor is live; fchmod sets every permission bit, special bits included.
    if unsafe { libc::fchmod(directory.as_raw_fd(), mode_t) } != 0 {
        let error = std::io::Error::last_os_error();
        return Err(std::io::Error::new(
            error.kind(),
            format!(
                "cannot set the new directory from mode {:04o} to {mode:04o} ({error})",
                found.mode() & 0o7777
            ),
        ));
    }
    let set = directory.metadata()?.mode() & 0o7777;
    if set != mode {
        return Err(std::io::Error::other(format!(
            "the new directory has mode {set:04o} after setting {mode:04o}"
        )));
    }
    Ok(Some(directory))
}

/// `exact_directory_at` by path: the parent is opened as found and synced after a creation.
/// Returns whether the directory was created now.
pub(crate) fn exact_directory(path: &Path, mode: u32) -> std::io::Result<bool> {
    use std::os::unix::ffi::OsStrExt;
    let (Some(parent), Some(name)) = (path.parent(), path.file_name()) else {
        // The root, or a path ending in `..`, names an entry that already exists.
        return fs::symlink_metadata(path).map(|_| false);
    };
    let parent = if parent.as_os_str().is_empty() {
        Path::new(".")
    } else {
        parent
    };
    let name = CString::new(name.as_bytes())
        .map_err(|_| std::io::Error::new(std::io::ErrorKind::InvalidInput, "NUL in a path"))?;
    let directory = OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_DIRECTORY | libc::O_CLOEXEC)
        .open(parent)?;
    let created = exact_directory_at(&directory, &name, mode)?.is_some();
    if created {
        directory.sync_all()?;
    }
    Ok(created)
}

/// `exact_directory` for `path` and each missing ancestor, every one created at `mode`.
pub(crate) fn exact_directory_all(path: &Path, mode: u32) -> std::io::Result<()> {
    match exact_directory(path, mode) {
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
            match path.parent() {
                Some(parent) if !parent.as_os_str().is_empty() => {
                    exact_directory_all(parent, mode)?
                }
                _ => return Err(error),
            }
            exact_directory(path, mode).map(drop)
        }
        result => result.map(drop),
    }
}

fn create_store_directory(path: &Path) -> Result<fs::Metadata> {
    exact_directory(path, 0o700).map_err(|e| {
        format!(
            "cannot create store directory {} with mode 0700: {e}",
            path.display()
        )
    })?;
    fs::symlink_metadata(path).map_err(|e| e.to_string())
}

fn is_private_directory(metadata: &fs::Metadata) -> bool {
    metadata.is_dir() && metadata.permissions().mode() & 0o777 == 0o700
}

// A directory found rather than created keeps the check it always had.
pub(crate) fn private_directory(path: &Path) -> Result<()> {
    let metadata = create_store_directory(path)?;
    if !is_private_directory(&metadata) {
        return Err(format!(
            "store directories must be real directories with mode 0700; found {} {} with mode {:04o}",
            archive_file_kind(metadata.file_type()),
            path.display(),
            metadata.permissions().mode() & 0o7777
        ));
    }
    Ok(())
}

pub(crate) fn private_read(path: &Path) -> Result<Vec<u8>> {
    let metadata = fs::symlink_metadata(path).map_err(|e| e.to_string())?;
    if !metadata.is_file() || metadata.permissions().mode() & 0o777 != 0o600 {
        return Err("store files must be regular files with mode 0600".into());
    }
    fs::read(path).map_err(|e| e.to_string())
}

#[derive(Clone, Copy)]
struct EntryIdentity {
    device: libc::dev_t,
    inode: libc::ino_t,
    mode: libc::mode_t,
}
impl EntryIdentity {
    fn from_stat(stat: libc::stat) -> Self {
        Self {
            device: stat.st_dev,
            inode: stat.st_ino,
            mode: stat.st_mode,
        }
    }
    fn same_inode(self, other: Self) -> bool {
        self.device == other.device && self.inode == other.inode
    }
    fn is_directory(self) -> bool {
        self.mode & libc::S_IFMT == libc::S_IFDIR
    }
    fn is_file_or_link(self) -> bool {
        matches!(self.mode & libc::S_IFMT, libc::S_IFREG | libc::S_IFLNK)
    }
}

fn changed_entry() -> std::io::Error {
    std::io::Error::other("entry changed during cleanup")
}

// Descriptors pin the opened store and its directories. Parent/name identities
// let cleanup refuse moved or replaced entries, including another run's entry.
// Every descent uses openat(O_NOFOLLOW); every deletion uses unlinkat. No cleanup
// pathname is resolved again, and no file contents are read.
pub(crate) struct CleanupDirectory {
    file: File,
    identity: EntryIdentity,
    parent: Option<(Arc<CleanupDirectory>, CString)>,
}
impl CleanupDirectory {
    fn open(path: &Path) -> std::io::Result<Arc<Self>> {
        let file = OpenOptions::new()
            .read(true)
            .custom_flags(libc::O_DIRECTORY | libc::O_NOFOLLOW | libc::O_CLOEXEC)
            .open(path)?;
        let identity = Self::file_identity(&file)?;
        Ok(Arc::new(Self {
            file,
            identity,
            parent: None,
        }))
    }
    fn file_identity(file: &File) -> std::io::Result<EntryIdentity> {
        let mut stat = std::mem::MaybeUninit::<libc::stat>::uninit();
        // SAFETY: fstat initializes stat on success and borrows a live descriptor.
        if unsafe { libc::fstat(file.as_raw_fd(), stat.as_mut_ptr()) } != 0 {
            return Err(std::io::Error::last_os_error());
        }
        Ok(EntryIdentity::from_stat(unsafe { stat.assume_init() }))
    }
    fn stat(&self, name: &CStr) -> std::io::Result<EntryIdentity> {
        self.stat_entry(name).map(EntryIdentity::from_stat)
    }
    fn stat_entry(&self, name: &CStr) -> std::io::Result<libc::stat> {
        let mut stat = std::mem::MaybeUninit::<libc::stat>::uninit();
        // SAFETY: name is one NUL-terminated directory entry, never a path.
        if unsafe {
            libc::fstatat(
                self.file.as_raw_fd(),
                name.as_ptr(),
                stat.as_mut_ptr(),
                libc::AT_SYMLINK_NOFOLLOW,
            )
        } != 0
        {
            return Err(std::io::Error::last_os_error());
        }
        Ok(unsafe { stat.assume_init() })
    }
    fn open_at(&self, name: &CStr, flags: libc::c_int) -> std::io::Result<File> {
        // SAFETY: name is a single component, and ownership of a successful fd
        // passes to File. O_NOFOLLOW applies even if a name changes during open.
        let fd = unsafe {
            libc::openat(
                self.file.as_raw_fd(),
                name.as_ptr(),
                flags | libc::O_NOFOLLOW | libc::O_CLOEXEC,
                0o600,
            )
        };
        if fd < 0 {
            return Err(std::io::Error::last_os_error());
        }
        Ok(unsafe { File::from_raw_fd(fd) })
    }
    fn verify(&self) -> std::io::Result<()> {
        if let Some((parent, name)) = &self.parent {
            parent.verify()?;
            if !self.identity.same_inode(parent.stat(name)?) {
                return Err(changed_entry());
            }
        }
        Ok(())
    }
    fn child(self: &Arc<Self>, name: &CStr, expected: EntryIdentity) -> std::io::Result<Arc<Self>> {
        self.child_with_access(name, expected, libc::O_RDONLY)
    }
    fn child_with_access(
        self: &Arc<Self>,
        name: &CStr,
        expected: EntryIdentity,
        access: libc::c_int,
    ) -> std::io::Result<Arc<Self>> {
        self.verify()?;
        let file = self.open_at(name, access | libc::O_DIRECTORY)?;
        let identity = Self::file_identity(&file)?;
        if !identity.same_inode(expected) {
            return Err(changed_entry());
        }
        Ok(Arc::new(Self {
            file,
            identity,
            parent: Some((self.clone(), name.to_owned())),
        }))
    }
    // Check the opened descriptor before enumerating it. st_dev alone
    // cannot distinguish a bind mount from its source filesystem.
    fn require_same_mount(&self, parent: &Self) -> std::io::Result<()> {
        if self.identity.device != parent.identity.device
            || mount_id(&self.file)? != mount_id(&parent.file)?
        {
            return Err(changed_entry());
        }
        Ok(())
    }

    fn names(&self) -> std::io::Result<Vec<CString>> {
        self.verify()?;
        // On Darwin, even opening "." can cross a mount placed over the
        // directory since verification. List a duplicate of the checked file.
        #[cfg(target_os = "macos")]
        let file = self.file.try_clone()?;
        #[cfg(not(target_os = "macos"))]
        let file = self.open_at(c".", libc::O_RDONLY | libc::O_DIRECTORY)?;
        let fd = file.into_raw_fd();
        // SAFETY: fdopendir takes ownership only on success.
        let stream = unsafe { libc::fdopendir(fd) };
        if stream.is_null() {
            let error = std::io::Error::last_os_error();
            unsafe {
                libc::close(fd);
            }
            return Err(error);
        }
        struct DirectoryStream(*mut libc::DIR);
        impl Drop for DirectoryStream {
            fn drop(&mut self) {
                unsafe {
                    libc::closedir(self.0);
                }
            }
        }
        let stream = DirectoryStream(stream);
        // SAFETY: fdopendir succeeded. A duplicate shares the checked
        // descriptor's offset. The caller owns this traversal.
        #[cfg(target_os = "macos")]
        unsafe {
            libc::rewinddir(stream.0);
        }
        let mut names = Vec::new();
        loop {
            // readdir reports both EOF and failure with null; errno distinguishes them.
            #[cfg(target_vendor = "apple")]
            let errno = unsafe { libc::__error() };
            #[cfg(not(target_vendor = "apple"))]
            let errno = unsafe { libc::__errno_location() };
            unsafe {
                *errno = 0;
            }
            let entry = unsafe { libc::readdir(stream.0) };
            if entry.is_null() {
                let error = unsafe { *errno };
                if error != 0 {
                    return Err(std::io::Error::from_raw_os_error(error));
                }
                return Ok(names);
            }
            // SAFETY: readdir's name remains valid until the next call; copy it now.
            let name = unsafe { CStr::from_ptr((*entry).d_name.as_ptr()) };
            if name != c"." && name != c".." {
                names.push(name.to_owned());
            }
        }
    }
    pub(crate) fn entry(
        self: &Arc<Self>,
        category: &str,
        name: &std::ffi::OsStr,
    ) -> std::io::Result<Option<CleanupEntry>> {
        use std::os::unix::ffi::OsStrExt;
        let name = CString::new(name.as_bytes()).map_err(|_| changed_entry())?;
        if name.to_bytes().contains(&b'/') || name == c"." || name == c".." {
            return Err(changed_entry());
        }
        let category = CString::new(category).map_err(|_| changed_entry())?;
        if category.to_bytes().contains(&b'/') || category == c"." || category == c".." {
            return Err(changed_entry());
        }
        let parent = self.child(&category, self.stat(&category)?)?;
        CleanupEntry::capture(parent, &name)
    }
}

#[cfg(target_os = "linux")]
fn mount_id(file: &File) -> std::io::Result<u64> {
    let mut stat = std::mem::MaybeUninit::<libc::statx>::uninit();
    // SAFETY: AT_EMPTY_PATH queries the live descriptor. Only read the
    // initialized result on success and require the requested field.
    if unsafe {
        libc::statx(
            file.as_raw_fd(),
            c"".as_ptr(),
            libc::AT_EMPTY_PATH,
            libc::STATX_MNT_ID | libc::STATX_INO,
            stat.as_mut_ptr(),
        )
    } != 0
    {
        return Err(std::io::Error::last_os_error());
    }
    let stat = unsafe { stat.assume_init() };
    if stat.stx_mask & libc::STATX_MNT_ID == 0 {
        return Err(changed_entry());
    }
    #[cfg(test)]
    if SIMULATED_MOUNT.get() == Some(stat.stx_ino) {
        return Ok(stat.stx_mnt_id.wrapping_add(1));
    }
    Ok(stat.stx_mnt_id)
}

#[cfg(target_os = "macos")]
fn mount_id(file: &File) -> std::io::Result<Vec<libc::c_char>> {
    let mut stat = std::mem::MaybeUninit::<libc::statfs>::uninit();
    // SAFETY: fstatfs fills the result for this live descriptor on success.
    if unsafe { libc::fstatfs(file.as_raw_fd(), stat.as_mut_ptr()) } != 0 {
        return Err(std::io::Error::last_os_error());
    }
    let name = unsafe { stat.assume_init() }.f_mntonname;
    // Refuse an absent or possibly truncated mount path.
    let end = name
        .iter()
        .position(|&b| b == 0)
        .ok_or_else(changed_entry)?;
    if end == 0 || end == name.len() - 1 {
        return Err(changed_entry());
    }
    #[cfg(test)]
    if SIMULATED_MOUNT.get() == Some(file.metadata()?.ino()) {
        return Ok(vec![]);
    }
    Ok(name[..end].to_vec())
}

// A sealed directory cannot be opened before its mode changes. A name with a
// filesystem mounted on it stats as that filesystem's root, and Darwin gives
// every mount its own device, so the by-name device check is its mount check.
#[cfg(target_os = "macos")]
fn same_mount_by_name(found: EntryIdentity, parent: &CleanupDirectory) -> bool {
    #[cfg(test)]
    if SIMULATED_MOUNT.get() == Some(found.inode) {
        return false;
    }
    found.device == parent.identity.device
}

#[cfg(not(any(target_os = "linux", target_os = "macos")))]
fn mount_id(_: &File) -> std::io::Result<()> {
    Err(changed_entry())
}

#[derive(Default)]
struct RemovalProgress {
    partial: bool,
    owner_access_restored: bool,
    // A closed cause code for the controller, never a message.
    cause: Option<&'static str>,
}

// Linux before 6.6 lacks fchmodat2, and some seccomp filters refuse it.
#[cfg(target_os = "linux")]
#[derive(Debug)]
struct OwnerAccessUnavailable(std::io::Error);
#[cfg(target_os = "linux")]
impl std::fmt::Display for OwnerAccessUnavailable {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(
            f,
            "restoring owner access to an unreadable directory needs fchmodat2 (Linux 6.6 or later) or a mounted /proc: {}",
            self.0
        )
    }
}
#[cfg(target_os = "linux")]
impl std::error::Error for OwnerAccessUnavailable {}

#[cfg(target_os = "linux")]
fn fchmodat2(file: &File, mode: u32) -> std::io::Result<()> {
    #[cfg(test)]
    if let Some(errno) = SIMULATED_FCHMODAT2.get() {
        return Err(std::io::Error::from_raw_os_error(errno));
    }
    // SAFETY: empty C string and live descriptor. AT_EMPTY_PATH changes
    // only the held inode, even after a name swap.
    if unsafe {
        libc::syscall(
            linux_raw_sys::general::__NR_fchmodat2 as libc::c_long,
            file.as_raw_fd(),
            c"".as_ptr(),
            mode,
            libc::AT_EMPTY_PATH,
        )
    } != 0
    {
        return Err(std::io::Error::last_os_error());
    }
    Ok(())
}

// Whether the held inode is immutable or append-only, which makes the kernel
// refuse any mode change with EPERM whatever the facility.
#[cfg(target_os = "linux")]
fn mode_locked(file: &File) -> std::io::Result<bool> {
    #[cfg(test)]
    if SIMULATED_LOCKED.get() {
        return Ok(true);
    }
    let mut stat = std::mem::MaybeUninit::<libc::statx>::uninit();
    // SAFETY: as in mount_id. Attributes come back with any mask.
    if unsafe {
        libc::statx(
            file.as_raw_fd(),
            c"".as_ptr(),
            libc::AT_EMPTY_PATH,
            0,
            stat.as_mut_ptr(),
        )
    } != 0
    {
        return Err(std::io::Error::last_os_error());
    }
    let stat = unsafe { stat.assume_init() };
    let locked = (libc::STATX_ATTR_IMMUTABLE | libc::STATX_ATTR_APPEND) as u64;
    Ok(stat.stx_attributes & stat.stx_attributes_mask & locked != 0)
}

// fchmod cannot use an O_PATH descriptor. Without fchmodat2, change the same
// pinned inode through its procfs descriptor link, as the C library does.
// The link names the held descriptor, so a name swap cannot redirect it.
// A facility counts as missing only when fchmodat2 is absent or filtered and
// there is no procfs, or when the descriptor link does not resolve. EPERM from
// an immutable or append-only inode, and any refusal of the procfs change
// itself, are returned as the kernel gave them.
#[cfg(target_os = "linux")]
#[allow(clippy::unnecessary_cast)]
fn chmod_pinned(file: &File, mode: u32, proc: &Path) -> std::io::Result<()> {
    let refused = match fchmodat2(file, mode) {
        Err(error) if matches!(error.raw_os_error(), Some(libc::ENOSYS | libc::EPERM)) => error,
        other => return other,
    };
    let unavailable = |error: std::io::Error| std::io::Error::other(OwnerAccessUnavailable(error));
    let procfs = rustix::fs::statfs(proc).is_ok_and(|stat| stat.f_type as i64 == 0x9fa0);
    if !procfs {
        // A failed attribute read cannot show the facility is missing.
        let missing = refused.raw_os_error() == Some(libc::ENOSYS)
            || mode_locked(file).is_ok_and(|locked| !locked);
        return Err(if missing {
            unavailable(refused)
        } else {
            refused
        });
    }
    let link = proc.join("self/fd").join(file.as_raw_fd().to_string());
    fs::set_permissions(link, fs::Permissions::from_mode(mode)).map_err(|error| {
        if error.kind() == std::io::ErrorKind::NotFound {
            unavailable(error)
        } else {
            error
        }
    })
}

pub(crate) struct CleanupEntry {
    parent: Arc<CleanupDirectory>,
    name: CString,
    identity: EntryIdentity,
    directory: Option<Arc<CleanupDirectory>>,
    // Darwin authorizes read access even for an event-only open, so a
    // directory without owner read is held by its verified parent and
    // name until signed removal restores access (see unseal).
    sealed: bool,
}
impl CleanupEntry {
    fn capture(parent: Arc<CleanupDirectory>, name: &CStr) -> std::io::Result<Option<Self>> {
        Self::capture_for(parent, name, false)
    }
    fn capture_for(
        parent: Arc<CleanupDirectory>,
        name: &CStr,
        strict: bool,
    ) -> std::io::Result<Option<Self>> {
        parent.verify()?;
        let identity = match parent.stat(name) {
            Ok(identity) => identity,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(None),
            Err(error) => return Err(error),
        };
        // Pin an unreadable directory without changing it before the
        // claim, ownership, generation and mount checks.
        let unreadable = strict && identity.is_directory() && identity.mode & 0o400 == 0;
        #[cfg(target_os = "macos")]
        let sealed = unreadable;
        #[cfg(not(target_os = "macos"))]
        let sealed = false;
        let directory = if !identity.is_directory() || sealed {
            None
        } else if unreadable {
            #[cfg(target_os = "linux")]
            {
                Some(parent.child_with_access(name, identity, libc::O_PATH)?)
            }
            #[cfg(not(target_os = "linux"))]
            {
                return Err(changed_entry());
            }
        } else {
            Some(parent.child_with_access(name, identity, libc::O_RDONLY)?)
        };
        Ok(Some(Self {
            parent,
            name: name.to_owned(),
            identity,
            directory,
            sealed,
        }))
    }
    // Called only on a verified same-mount directory after signed handoff.
    // A successful change counts as an effect at once.
    fn restore_owner_access(
        &self,
        directory: &CleanupDirectory,
        progress: &mut RemovalProgress,
    ) -> std::io::Result<()> {
        let metadata = directory.file.metadata()?;
        if metadata.uid() != rustix::process::geteuid().as_raw() {
            return Err(changed_entry());
        }
        let mode = metadata.mode() & 0o7777;
        if mode & 0o700 == 0o700 {
            return Ok(());
        }
        #[cfg(target_os = "linux")]
        if self.identity.mode & 0o400 == 0 {
            let proc: std::path::PathBuf = {
                #[cfg(test)]
                {
                    SIMULATED_PROC
                        .with_borrow(Clone::clone)
                        .unwrap_or_else(|| "/proc".into())
                }
                #[cfg(not(test))]
                {
                    "/proc".into()
                }
            };
            if let Err(error) = chmod_pinned(&directory.file, mode | 0o700, &proc) {
                if error
                    .get_ref()
                    .is_some_and(|e| e.is::<OwnerAccessUnavailable>())
                {
                    progress.cause = Some(conduit_controller::cleanup::OWNER_ACCESS_UNAVAILABLE);
                }
                return Err(error);
            }
            progress.owner_access_restored = true;
            progress.partial = true;
            return Ok(());
        }
        directory
            .file
            .set_permissions(fs::Permissions::from_mode(mode | 0o700))?;
        progress.owner_access_restored = true;
        progress.partial = true;
        Ok(())
    }
    // Darwin only: restore owner access to a sealed directory by name on its
    // held, verified parent, never following a link. Device, inode, type
    // and owner are checked by name before and after the change; then the
    // directory is opened readable with its inode and mount checked again
    // before anything inside it is listed.
    #[cfg(target_os = "macos")]
    fn unseal(&self, progress: &mut RemovalProgress) -> std::io::Result<Arc<CleanupDirectory>> {
        let euid = rustix::process::geteuid().as_raw();
        let check = || -> std::io::Result<libc::mode_t> {
            self.parent.verify()?;
            let stat = self.parent.stat_entry(&self.name)?;
            let found = EntryIdentity::from_stat(stat);
            if !found.is_directory()
                || !found.same_inode(self.identity)
                || !same_mount_by_name(found, &self.parent)
                || stat.st_uid != euid
            {
                return Err(changed_entry());
            }
            Ok(stat.st_mode & 0o7777)
        };
        let mode = check()?;
        if mode & 0o700 != 0o700 {
            // SAFETY: one NUL-terminated name relative to the held parent.
            // AT_SYMLINK_NOFOLLOW never follows a link swapped in since the check.
            if unsafe {
                libc::fchmodat(
                    self.parent.file.as_raw_fd(),
                    self.name.as_ptr(),
                    mode | 0o700,
                    libc::AT_SYMLINK_NOFOLLOW,
                )
            } != 0
            {
                return Err(std::io::Error::last_os_error());
            }
            progress.owner_access_restored = true;
            progress.partial = true;
            check()?;
        }
        let readable = self.parent.child(&self.name, self.identity)?;
        readable.require_same_mount(&self.parent)?;
        Ok(readable)
    }

    pub(crate) fn remove(&self) -> std::io::Result<()> {
        self.remove_after_open(|| {}, None)
    }
    #[cfg(test)]
    pub(crate) fn remove_after_check_for_test(&self, hook: impl FnOnce()) -> std::io::Result<()> {
        self.remove_after_open(hook, None)
    }
    // The hook also lets tests deterministically replace ancestors after capture.
    fn remove_after_open(
        &self,
        after_open: impl FnOnce(),
        mut progress: Option<&mut RemovalProgress>,
    ) -> std::io::Result<()> {
        let strict = progress.is_some();
        let remove = || {
            self.parent.verify()?;
            if !self.identity.same_inode(self.parent.stat(&self.name)?) {
                return Err(changed_entry());
            }
            if strict && self.identity.device != self.parent.identity.device {
                return Err(changed_entry());
            }
            if strict && let Some(directory) = &self.directory {
                directory.require_same_mount(&self.parent)?;
            }
            after_open();
            #[cfg(target_os = "macos")]
            let directory = match progress.as_deref_mut() {
                Some(progress) if self.sealed => Some(self.unseal(progress)?),
                _ => self.directory.clone(),
            };
            #[cfg(not(target_os = "macos"))]
            let directory = self.directory.clone();
            if let Some(directory) = &directory {
                directory.verify()?;
                if !self.sealed
                    && let Some(progress) = progress.as_deref_mut()
                {
                    self.restore_owner_access(directory, progress)?;
                }
                for name in directory.names()? {
                    if let Some(entry) = Self::capture_for(directory.clone(), &name, strict)? {
                        entry.remove_after_open((|| {}) as fn(), progress.as_deref_mut())?;
                    }
                }
            }
            self.parent.verify()?;
            if !self.identity.same_inode(self.parent.stat(&self.name)?) {
                return Err(changed_entry());
            }
            let flags = if self.identity.is_directory() {
                libc::AT_REMOVEDIR
            } else {
                0
            };
            // SAFETY: deletion is relative to the held parent, never through a path
            // or a symlink. Recheck device/inode before unlinking the original name.
            if unsafe { libc::unlinkat(self.parent.file.as_raw_fd(), self.name.as_ptr(), flags) }
                != 0
            {
                return Err(std::io::Error::last_os_error());
            }
            if let Some(progress) = progress {
                progress.partial = true;
            }
            Ok(())
        };
        match remove() {
            Err(error) if strict => Err(error),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(()),
            result => result,
        }
    }
}

// Once per open, under the writer lock, after accepting state and before recovery.
// No run of this store lives then: the writer lock admits one shell, and lifetime guards
// kill its process groups when the controller dies. Runner::new never sweeps.
// Only canonical hyphenated lower-case UUID names in the five run directories,
// plus .write-<uuid> files/links in the store itself, client-tokens and run-groups,
// are eligible. "store" below denotes the held store directory itself. Descriptor
// traversal never follows links or reads file contents.
fn sweep_leftovers(directory: &Arc<CleanupDirectory>, include_units: bool) {
    let uuid_name = |name: &str| Uuid::parse_str(name).is_ok_and(|id| id.to_string() == name);
    for category in [
        "store",
        "runs",
        "work",
        "run-groups",
        "http-bridges",
        "programs",
        "client-tokens",
    ] {
        let writes = matches!(category, "store" | "client-tokens" | "run-groups");
        if !include_units && !writes {
            continue;
        }
        let sweep = || -> std::io::Result<()> {
            let root = if category == "store" {
                directory.clone()
            } else {
                let name = CString::new(category).unwrap();
                directory.child(&name, directory.stat(&name)?)?
            };
            for name in root.names()? {
                let Ok(filename) = name.to_str() else {
                    continue;
                };
                let run = include_units
                    && matches!(
                        category,
                        "runs" | "work" | "run-groups" | "http-bridges" | "programs"
                    )
                    && uuid_name(filename);
                let temporary = writes && filename.strip_prefix(".write-").is_some_and(uuid_name);
                if !run && !temporary {
                    continue;
                }
                let result = CleanupEntry::capture(root.clone(), &name).and_then(|entry| {
                    if let Some(entry) = entry
                        && (run || entry.identity.is_file_or_link())
                    {
                        entry.remove()?;
                    }
                    Ok(())
                });
                if let Err(error) = result {
                    eprintln!("cleanup {category}: {error}");
                }
            }
            Ok(())
        };
        if let Err(error) = sweep()
            && error.kind() != std::io::ErrorKind::NotFound
        {
            eprintln!("cleanup {category}: {error}");
        }
    }
}

// DL2: faults are scoped to one Store's state-file write, never credential writes.
#[cfg(test)]
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum WriteFault {
    Write,
    FileSync,
    Rename,
    DirectorySync,
    PauseBeforeRename,
    /// SQLite's COMMIT itself fails, so its outcome cannot be told; the file store has none.
    AtCommit,
}

pub(crate) fn atomic_write(directory: &Path, name: &str, bytes: &[u8]) -> Result<()> {
    // DL2/DL13: credential and endpoint writes never receive a test-store fault.
    atomic_write_inner(
        directory,
        name,
        bytes,
        #[cfg(test)]
        None,
    )
    .map_err(|error| error.message)
}

pub(crate) fn append_commit_measures(directory: &Path, bytes: &[u8]) -> std::io::Result<()> {
    let mut file = OpenOptions::new()
        .append(true)
        .create(true)
        .mode(0o600)
        .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
        .open(directory.join("commit-measures.jsonl"))?;
    let metadata = file.metadata()?;
    if !metadata.is_file() || metadata.permissions().mode() & 0o777 != 0o600 {
        return Err(std::io::Error::other(
            "commit-measures.jsonl is not a regular file with mode 0600",
        ));
    }
    file.write_all(bytes)
}

fn atomic_write_inner(
    directory: &Path,
    name: &str,
    bytes: &[u8],
    #[cfg(test)] fault: Option<WriteFault>,
) -> std::result::Result<(), CommitError> {
    // DL2: all four persistence stages precede publication of the new memory snapshot.
    #[cfg(test)]
    let check = |stage| {
        if fault == Some(stage) {
            Err(format!("injected state write failure: {stage:?}"))
        } else {
            Ok(())
        }
    };
    let temporary = directory.join(format!(".write-{}", Uuid::new_v4()));
    let mut may_have_landed = false;
    let result: Result<()> = (|| {
        let mut file = OpenOptions::new()
            .write(true)
            .create_new(true)
            .mode(0o600)
            .open(&temporary)
            .map_err(|e| e.to_string())?;
        #[cfg(test)]
        check(WriteFault::Write)?;
        file.write_all(bytes).map_err(|e| e.to_string())?;
        #[cfg(test)]
        check(WriteFault::FileSync)?;
        file.sync_all().map_err(|e| e.to_string())?;
        #[cfg(test)]
        if fault == Some(WriteFault::PauseBeforeRename) {
            fs::write(directory.join("write-ready"), b"ready").unwrap();
            loop {
                std::thread::park();
            }
        }
        #[cfg(test)]
        check(WriteFault::Rename)?;
        fs::rename(&temporary, directory.join(name)).map_err(|e| e.to_string())?;
        may_have_landed = true;
        #[cfg(test)]
        check(WriteFault::DirectorySync)?;
        File::open(directory)
            .and_then(|f| f.sync_all())
            .map_err(|e| e.to_string())
    })();
    if result.is_err() {
        let _ = fs::remove_file(temporary);
    }
    result.map_err(|message| CommitError {
        outcome: if may_have_landed {
            Outcome::MayHaveLanded
        } else {
            Outcome::NotLanded
        },
        message,
    })
}

pub(crate) struct Memory {
    pub state: Arc<State>,
    pub output_times: BTreeMap<String, String>,
}
pub(crate) struct Store {
    pub(crate) open_micros: u64,
    pub(crate) guest_reader: Option<Arc<dyn crate::client_api::GuestReader>>,
    pub(crate) confirmations: crate::client_api::Pending,
    pub(crate) handoffs: crate::client_api::Handoffs,
    pub(crate) pages: crate::client_api::Pages,
    pub(crate) turns: crate::client_api::Turns,
    pub(crate) readers: BTreeMap<String, std::sync::Weak<tokio::sync::Semaphore>>,
    #[cfg(test)]
    pub(crate) feed_rechecks: Arc<std::sync::atomic::AtomicUsize>,
    pub(crate) publications: tokio::sync::watch::Sender<()>,
    pub directory: PathBuf,
    pub(crate) cleanup: Arc<CleanupDirectory>,
    // DL2: accessed only under Shell's writer mutex while this Store holds its writer lock.
    cached: RefCell<Option<Memory>>,
    // A committed default State and an absent document decode to the same State.
    // Taking the cache for a transition does not change which one we read.
    committed_bytes: std::cell::Cell<Option<u64>>,
    backend: RefCell<Box<dyn StateWriter>>,
    // Fields drop in declaration order: the backend must close before releasing the writer lock.
    _lease: File,
    kept_archives: RefCell<BTreeMap<String, u64>>,
    // D-04: after a commit whose outcome is unknown, every later call is refused with this text.
    unknown: RefCell<Option<String>>,
    // Ruling 139: the never-kept values the last commit holds, and whether an erasing commit
    // that may have landed did not finish, so the next commit erases again.
    never_kept: RefCell<BTreeSet<String>>,
    erasure_owed: std::cell::Cell<bool>,
    // Paired store tests provide the same journal evidence to both writers.
    #[cfg(test)]
    pub(crate) parity_seal: Option<conduit_controller::feed::Seal>,
    #[cfg(test)]
    pub erasing_commits: std::cell::Cell<usize>,
    #[cfg(test)]
    pub state_write_calls: std::cell::Cell<usize>,
    #[cfg(test)]
    pub fault: RefCell<Option<WriteFault>>,
    #[cfg(test)]
    pub faults: RefCell<std::collections::VecDeque<WriteFault>>,
}
impl Store {
    // CLT-001/CLT-002: only a newly created entry in the pinned private directory receives bytes.
    pub(crate) fn write_admitted_client(&self, id: &str, bytes: &[u8]) -> Result<CleanupEntry> {
        if Uuid::parse_str(id).is_err() {
            return Err("invalid admitted client ID".into());
        }
        private_directory(&self.directory.join("clients"))?;
        let directory = self
            .cleanup
            .child(
                c"clients",
                self.cleanup.stat(c"clients").map_err(|e| e.to_string())?,
            )
            .map_err(|e| e.to_string())?;
        directory.verify().map_err(|e| e.to_string())?;
        let name = CString::new(format!("{id}.jwt")).map_err(|_| "invalid client filename")?;
        let mut file = directory
            .open_at(&name, libc::O_WRONLY | libc::O_CREAT | libc::O_EXCL)
            .map_err(|e| e.to_string())?;
        let entry = CleanupEntry {
            parent: directory.clone(),
            name,
            identity: CleanupDirectory::file_identity(&file).map_err(|e| e.to_string())?,
            directory: None,
            sealed: false,
        };
        let result = (|| -> std::io::Result<()> {
            file.set_permissions(fs::Permissions::from_mode(0o600))?;
            file.write_all(bytes)?;
            file.sync_all()?;
            directory.verify()?;
            directory.file.sync_all()
        })();
        if let Err(error) = result {
            let _ = entry.remove();
            return Err(error.to_string());
        }
        Ok(entry)
    }

    pub(crate) fn admitted_client_files(state: &State) -> BTreeSet<String> {
        state
            .objects
            .iter()
            .filter(|o| o["kind"] == "Interface" && o.get("spec").is_none())
            .flat_map(|o| o["_clients"].as_array().into_iter().flatten())
            .filter_map(|client| client["id"].as_str())
            .map(|id| format!("{id}.jwt"))
            .collect()
    }

    // CLT-003: reconcile files only against committed Interface membership.
    pub(crate) fn clean_admitted_clients(&self, state: &State) -> Result<()> {
        private_directory(&self.directory.join("clients"))?;
        let directory = self
            .cleanup
            .child(
                c"clients",
                self.cleanup.stat(c"clients").map_err(|e| e.to_string())?,
            )
            .map_err(|e| e.to_string())?;
        let admitted = Self::admitted_client_files(state);
        for name in directory.names().map_err(|e| e.to_string())? {
            if !name.to_str().is_ok_and(|name| admitted.contains(name))
                && let Some(entry) =
                    CleanupEntry::capture(directory.clone(), &name).map_err(|e| e.to_string())?
            {
                entry.remove().map_err(|e| e.to_string())?;
            }
        }
        directory.file.sync_all().map_err(|e| e.to_string())
    }

    #[cfg(test)]
    pub fn clear_state_digest(&self) {
        self.backend.borrow_mut().forget_baseline();
    }

    pub(crate) fn sweep_run_leftovers(&self) {
        sweep_leftovers(&self.cleanup, true);
    }

    #[cfg(test)]
    pub(crate) fn sweep_for_test(&self) {
        sweep_leftovers(&self.cleanup, true);
    }

    /// Under the writer lock, just before stepping. Inspect directory entries only.
    pub fn observe_resource_data(&self, state: &mut State) {
        Self::observe_resource_data_at(&self.directory, state);
        // Only a committed transition can add durable ownership. A preview
        // or cold recovery must leave the last committed objects intact.
        for o in &mut state.objects {
            if o["id"].as_str().is_some_and(|id| {
                state.resource_data.get(id) == Some(&conduit_controller::ResourceData::Retained)
            }) {
                o["_resource_home"] = json!("present");
                if o["state"] != "retired"
                    && o.get("_resource_generation").is_none()
                    && let Some(pin) = state
                        .resource_storage
                        .get(o["id"].as_str().unwrap())
                        .filter(|x| x.as_str() != "absent")
                {
                    o["_resource_generation"] = json!(pin);
                }
            }
        }
    }

    pub(crate) fn observe_resource_data_at(directory: &std::path::Path, state: &mut State) {
        use conduit_controller::ResourceData::{Retained, Unknown};
        let root = directory.join("objects");
        let available = fs::symlink_metadata(&root).is_ok_and(|m| is_private_directory(&m));
        let local = state.objects.iter().find(|m| {
            m["kind"] == "Machine" && m["first_start"] == true && m.get("spec").is_none()
        });
        state.resource_data.clear();
        state.resource_storage.clear();
        for o in &state.objects {
            if o["kind"] != "Resource" || o.get("spec").is_some() {
                continue;
            }
            let Some(id) = o["id"].as_str() else { continue };
            // A local lookup says nothing about storage on another Machine or at a provider.
            let local_only = o["runtime"].is_null()
                && o.get("machine").is_none_or(|m| {
                    local.is_some_and(|machine| machine["id"] == *m.get("id").unwrap_or(m))
                });
            let data = if available && Uuid::parse_str(id).is_ok_and(|v| v.to_string() == id) {
                match fs::symlink_metadata(root.join(id)) {
                    Ok(m) if m.is_dir() => {
                        if let Some(pin) = generation(&m) {
                            state.resource_storage.insert(id.into(), pin);
                        }
                        Retained
                    }
                    Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                        state.resource_storage.insert(id.into(), "absent".into());
                        if local_only
                            || state.invocations.iter().any(|v| {
                                v["purgeTombstone"]["resourceId"] == id
                                    && v["state"] == "succeeded"
                                    && v["erasure"]["revision"] == o["revision"]
                            })
                        {
                            continue;
                        }
                        Unknown
                    }
                    _ => Unknown,
                }
            } else {
                Unknown
            };
            state.resource_data.insert(id.to_owned(), data);
        }
    }

    pub fn clean_state_directories(&self, state: &State) -> Result<()> {
        let root = self.directory.join("objects");
        private_directory(&root)?;
        // Never infer ownership from an absent object. Retry only committed temporary home removals.
        let removed: BTreeSet<_> = state
            .invocations
            .iter()
            .filter_map(|v| v["removed_temporary_home"].as_str())
            .collect();
        if removed.is_empty() {
            return Ok(());
        }
        for entry in fs::read_dir(&root).map_err(|e| e.to_string())? {
            let entry = entry.map_err(|e| e.to_string())?;
            let name = entry.file_name();
            let Some(id) = name.to_str() else { continue };
            if removed.contains(id)
                && Uuid::parse_str(id).is_ok()
                && !state.objects.iter().any(|o| o["id"] == id)
                && entry.file_type().is_ok_and(|kind| kind.is_dir())
            {
                // A failed deletion retries against this same ID on reopen
                // or a later commit. Never follow a link to another home.
                let _ = fs::remove_dir_all(entry.path());
            }
        }
        Ok(())
    }

    pub fn open(directory: &Path, backend: Backend, marker: Marker) -> Result<Self> {
        let opening = std::time::Instant::now();
        // DL2: parse once at open, before keys/recovery, and hand that state to readers.
        let directory = std::path::absolute(directory).map_err(|e| e.to_string())?;
        backend::preflight(&directory, backend, &marker).map_err(|error| {
            // An existing controller still serves its committed snapshot if the disk
            // becomes unreadable. Preserve the writer lock refusal that lets clients reach it,
            // without creating a writer lock for a store whose wrapper is refused.
            if matches!(error, backend::ReadError::Unreadable(_))
                && let Ok(cleanup) = CleanupDirectory::open(&directory)
                && let Ok(lease) = cleanup.open_at(c"writer.lock", libc::O_RDWR)
                && lease.try_lock_exclusive().is_err()
            {
                "store already has an active shell".to_string()
            } else {
                String::from(error)
            }
        })?;
        private_directory(&directory)?;
        let cleanup = CleanupDirectory::open(&directory).map_err(|e| e.to_string())?;
        let lease = cleanup
            .open_at(c"writer.lock", libc::O_RDWR | libc::O_CREAT)
            .map_err(|e| e.to_string())?;
        let metadata = lease.metadata().map_err(|e| e.to_string())?;
        if !metadata.is_file() || metadata.permissions().mode() & 0o777 != 0o600 {
            return Err("store files must be regular files with mode 0600".into());
        }
        lease
            .try_lock_exclusive()
            .map_err(|_| "store already has an active shell".to_string())?;
        lease.sync_all().map_err(|e| e.to_string())?;
        cleanup.file.sync_all().map_err(|e| e.to_string())?;
        let backend = backend::open(&directory, backend, marker)?;
        let store = Self {
            open_micros: crate::micros(opening.elapsed()),
            guest_reader: None,
            confirmations: Default::default(),
            handoffs: Default::default(),
            pages: Default::default(),
            turns: Default::default(),
            readers: Default::default(),
            #[cfg(test)]
            feed_rechecks: Arc::default(),
            publications: tokio::sync::watch::channel(()).0,
            directory,
            cleanup,
            _lease: lease,
            cached: RefCell::new(None),
            committed_bytes: std::cell::Cell::new(None),
            backend: RefCell::new(backend),
            kept_archives: RefCell::new(BTreeMap::new()),
            unknown: RefCell::new(None),
            never_kept: RefCell::new(BTreeSet::new()),
            erasure_owed: std::cell::Cell::new(false),
            #[cfg(test)]
            parity_seal: None,
            #[cfg(test)]
            erasing_commits: std::cell::Cell::new(0),
            #[cfg(test)]
            state_write_calls: std::cell::Cell::new(0),
            #[cfg(test)]
            fault: RefCell::new(None),
            #[cfg(test)]
            faults: RefCell::new(std::collections::VecDeque::new()),
        };
        // Reject an unknown/corrupt format before touching keys or recovering.
        store.load()?;
        // The writer lease excludes a live atomic write. Process evidence
        // has a separate lifetime and must survive until boot commits.
        sweep_leftovers(&store.cleanup, false);
        Ok(store)
    }
    pub fn epoch(&self) -> u64 {
        self.backend.borrow().marker().epoch
    }

    pub fn read(&self) -> Result<Stored> {
        let mut backend = self.backend.borrow_mut();
        let committed = backend.read()?;
        // Measure the accepted backend image before restoring separately kept archives.
        let size = committed
            .as_ref()
            .map(|image| backend::state_bytes(&image.document, &image.output_times) as u64);
        let (stored, kept) = decode(&self.directory, committed)?;
        self.committed_bytes.set(size);
        self.kept_archives.replace(kept);
        self.never_kept.replace(never_kept(&stored.state));
        Ok(stored)
    }

    pub fn keep_archive(&self, state: &State, digest: &str, bytes: &[u8]) -> Result<()> {
        if bytes_digest(bytes) != digest {
            return Err("kept archive digest differs".into());
        }
        let files = unpack(bytes).map_err(|(rule, message)| format!("{rule}: {message}"))?;
        let archives = self.directory.join("packages");
        let hex = archive_hex(digest)?;
        let metadata = create_store_directory(&archives)?;
        if !is_archive_directory(&metadata) {
            return Err(format!(
                "packages must be a real directory with mode 0700; found a {} with mode {:04o}",
                archive_file_kind(metadata.file_type()),
                metadata.permissions().mode() & 0o7777
            ));
        }
        atomic_write(&archives, hex, bytes)?;
        if digest_difference(state, digest, &files).is_none() {
            self.kept_archives
                .borrow_mut()
                .insert(digest.into(), bytes.len() as u64);
        } else {
            self.kept_archives.borrow_mut().remove(digest);
        }
        Ok(())
    }

    pub(crate) fn archive_descriptor(&self, digest: &str) -> Result<Value> {
        let directory = self.directory.join("packages");
        let path = directory.join(archive_hex(digest)?);
        let error = |cause: &str| format!("INST-004: archive {digest}: {cause}");
        let size = self
            .kept_archives
            .borrow()
            .get(digest)
            .copied()
            .ok_or_else(|| error("no kept archive"))?;
        let metadata = |path: &Path| {
            fs::symlink_metadata(path).map_err(|e| {
                if e.kind() == std::io::ErrorKind::NotFound {
                    error("absent")
                } else {
                    error(&e.to_string())
                }
            })
        };
        let parent = metadata(&directory)?;
        if !parent.is_dir() {
            return Err(error(&format!(
                "packages is a {}",
                archive_file_kind(parent.file_type())
            )));
        }
        let file = metadata(&path)?;
        if !file.is_file() {
            return Err(error(&format!(
                "found {}, expected a regular file",
                archive_file_kind(file.file_type())
            )));
        }
        if file.len() != size {
            return Err(error(&format!(
                "found size {}, expected {size}",
                file.len()
            )));
        }
        let url = url::Url::from_file_path(&path).map_err(|_| error("cannot form file URL"))?;
        Ok(json!({"digest":digest,"size":file.len(),"urls":[url.as_str()]}))
    }
    fn load(&self) -> Result<()> {
        if let Some(refusal) = self.unknown.borrow().as_ref() {
            return Err(refusal.clone());
        }
        // DL2: a missing cache means open or a failed/consumed commit; disk is authoritative.
        if self.cached.borrow().is_none() {
            let stored = self.read()?;
            self.remember(Memory {
                state: Arc::new(stored.state),
                output_times: stored.output_times,
            });
        }
        Ok(())
    }
    pub fn has_commit(&self) -> Result<bool> {
        // A failed write may have landed. Reload before deciding, including on retry.
        self.load()?;
        Ok(self.committed_bytes.get().is_some())
    }
    // Only the writer can use this, after taking memory and completing prewrites.
    pub fn committed_bytes(&self) -> Option<u64> {
        self.committed_bytes.get()
    }
    pub fn snapshot(&self) -> Result<Arc<State>> {
        // DL2/DL13: share the last commit, or the in-memory default before first start.
        self.load()?;
        Ok(Arc::clone(&self.cached.borrow().as_ref().unwrap().state))
    }
    pub fn take(&self) -> Result<Memory> {
        // DL2/DL6: leave no cached State behind if a step or write returns an error.
        self.load()?;
        Ok(self.cached.borrow_mut().take().unwrap())
    }
    pub fn remember(&self, memory: Memory) {
        // DL2: only open/reload or a fully durable commit may install a snapshot.
        *self.cached.borrow_mut() = Some(memory);
        self.publications.send_replace(());
    }
    /// The shared encode: the State document, without the members of packages kept by digest.
    pub(crate) fn encode(&self, state: &State) -> Result<Vec<u8>> {
        // DL2: omit only members whose digest has a verified kept archive.
        #[derive(Serialize)]
        struct PackageRef<'a> {
            #[serde(rename = "archiveSize", skip_serializing_if = "Option::is_none")]
            archive_size: Option<u64>,
            package: &'a Snapshot,
            #[serde(skip_serializing_if = "BTreeMap::is_empty")]
            programs: &'a BTreeMap<String, conduit_controller::archives::Program>,
            #[serde(skip_serializing_if = "Option::is_none")]
            files: Option<&'a BTreeMap<String, Member>>,
        }
        let kept = self.kept_archives.borrow();
        let packages: Vec<_> = state
            .installed_packages
            .iter()
            .map(|entry| PackageRef {
                package: &entry.package,
                programs: &entry.programs,
                archive_size: kept.get(&entry.package.digest).copied(),
                files: (!kept.contains_key(&entry.package.digest)).then_some(&entry.files),
            })
            .collect();
        serde_json::to_vec(&state.with_installed_packages(&packages)).map_err(|e| e.to_string())
    }
    // The one document write for both writers, including recovery and settlement.
    pub fn commit_state(
        &self,
        trial: &mut conduit_controller::Transition,
        output_times: &BTreeMap<String, String>,
    ) -> std::result::Result<Written, CommitError> {
        let state = &mut trial.state;
        #[cfg(test)]
        let mut parity_position = self.parity_seal.as_ref().map(|seal| {
            if state.started {
                state.cursor_seal.get_or_insert_with(|| seal.clone());
            }
            // A reopen continues above all IDs allocated before it. One
            // shared event can advance several heads, so gaps are expected.
            state
                .journals
                .values()
                .map(|j| u128::from(j.head))
                .sum::<u128>()
        });
        if state.cursor_seal.is_none() && state.started {
            let mut secret = [0; 32];
            getrandom::fill(&mut secret).map_err(|_| {
                CommitError::not_landed("IFC-076: cannot initialize cursor protection")
            })?;
            state.cursor_seal = Some(conduit_controller::feed::Seal(secret));
        }
        conduit_controller::feed::finalize(
            state,
            std::mem::take(&mut trial.feed),
            self.epoch(),
            || {
                #[cfg(test)]
                if let Some(position) = &mut parity_position {
                    *position += 1;
                    return Uuid::from_u128(*position).to_string();
                }
                uuid::Uuid::new_v4().to_string()
            },
        )
        .map_err(CommitError::not_landed)?;
        self.write_document(state, output_times)
    }
    #[cfg(any(test, feature = "store-checks"))]
    pub(crate) fn write_state(
        &self,
        state: &State,
        output_times: &BTreeMap<String, String>,
    ) -> std::result::Result<Written, CommitError> {
        self.write_document(state, output_times)
    }
    fn write_document(
        &self,
        state: &State,
        output_times: &BTreeMap<String, String>,
    ) -> std::result::Result<Written, CommitError> {
        if let Some(refusal) = self.unknown.borrow().as_ref() {
            return Err(CommitError {
                outcome: Outcome::Unknown,
                message: refusal.clone(),
            });
        }
        self.cached.borrow_mut().take();
        // Any error leaves the cache empty. Read back before accepting another input.
        self.committed_bytes.set(None);
        let bytes = self.encode(state).map_err(CommitError::not_landed)?;
        // Ruling 139: a commit that drops or replaces a never-kept value the last commit held is
        // an erasing commit, as is the next one after an erasing commit that may have landed.
        let held = never_kept(state);
        let erase = self.erasure_owed.get() || !self.never_kept.borrow().is_subset(&held);
        #[cfg(test)]
        if erase {
            self.erasing_commits.set(self.erasing_commits.get() + 1);
        }
        let written = self
            .backend
            .borrow_mut()
            .commit(
                &bytes,
                output_times,
                erase,
                #[cfg(test)]
                &mut backend::Faults {
                    fault: &self.fault,
                    faults: &self.faults,
                    writes: &self.state_write_calls,
                },
            )
            .map_err(|mut error| {
                // Not landed: the last commit still holds the values, so the next commit erases.
                if erase && error.outcome != Outcome::NotLanded {
                    self.erasure_owed.set(true);
                }
                if error.outcome == Outcome::Unknown {
                    // D-04: no reply, no record fault, no further commit; the next open settles it.
                    error.message = format!(
                        "store commit outcome unknown: SQLite reported an error from COMMIT ({}) (D-04, D-36); this controller takes no further input and stops; open the store again (conduitd run, or the next conduit command), and SQLite's recovery settles what landed",
                        error.message
                    );
                    self.unknown.replace(Some(error.message.clone()));
                }
                error
            })?;
        self.committed_bytes.set(Some(written.state_bytes as u64));
        self.never_kept.replace(held);
        self.erasure_owed.set(false);
        // An unchanged commit still promises the same bytes and output times on disk.
        #[cfg(feature = "store-checks")]
        {
            let read = self.backend.borrow_mut().read_back();
            assert!(
                matches!(&read, Ok(Some(back)) if back.document == bytes && &back.output_times == output_times),
                "store-checks: the commit read back from {} differs from the commit written",
                self.directory.display()
            );
        }
        Ok(written)
    }
    #[cfg(test)]
    pub fn write(&self, stored: &Stored) -> Result<()> {
        // DL2: fixture writes also invalidate memory, so their next reader reloads the file.
        self.write_state(&stored.state, &stored.output_times)
            .map(|_| ())
            .map_err(|error| error.message)
    }
}

/// The values State holds that a rule says are never kept once their use ends: a commit that
/// drops or replaces one is an erasing commit (ruling 139). There is one such value: a sign-in
/// hook's `requestState`, which the controller holds on its sign-in-hook.v1 part
/// (`hook_input.request_state`) while the sign-in waits for its retry, and keeps nowhere once
/// the part ends (PND-013, PND-014). The controller drops it in `requests::finish` when the part
/// ends: through `sign_in::end_hook_wait` when its sign-in.v1 succeeds, fails, ends unknown or is
/// cancelled, and through `requests::recover` after a restart. Comparing the two States finds a
/// commit that drops or replaces it any other way too.
fn never_kept(state: &State) -> BTreeSet<String> {
    state
        .invocations
        .iter()
        .filter_map(|invocation| invocation["hook_input"]["request_state"].as_str())
        .map(str::to_owned)
        .collect()
}

fn generation(m: &fs::Metadata) -> Option<String> {
    // Missing owner bits can be restored on a verified home during
    // signed erasure. Group or other access still disqualifies it.
    if !m.is_dir() || m.mode() & 0o077 != 0 || m.uid() != rustix::process::geteuid().as_raw() {
        return None;
    }
    let born = m
        .created()
        .ok()?
        .duration_since(std::time::UNIX_EPOCH)
        .ok()?;
    Some(format!("{}:{}:{}", m.dev(), m.ino(), born.as_nanos()))
}

// The same generation, read by name for a sealed Darwin home (fstatat).
#[cfg(target_os = "macos")]
fn stat_generation(s: &libc::stat) -> Option<String> {
    if s.st_mode & libc::S_IFMT != libc::S_IFDIR
        || s.st_mode & 0o077 != 0
        || s.st_uid != rustix::process::geteuid().as_raw()
    {
        return None;
    }
    let born = std::time::Duration::new(
        u64::try_from(s.st_birthtime).ok()?,
        u32::try_from(s.st_birthtime_nsec).ok()?,
    );
    Some(format!(
        "{}:{}:{}",
        s.st_dev as u64,
        s.st_ino,
        born.as_nanos()
    ))
}

// One atomically replaced row per Resource. An intent without a terminal
// result is the original open format. Keep displaced IDs in the same write
// that transfers ownership, so an interrupted transfer never has two owners.
#[derive(Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct ErasureRow {
    binding: Value,
    invocation: String,
    #[serde(default, skip_serializing_if = "BTreeSet::is_empty")]
    superseded: BTreeSet<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    receipt: Option<Value>,
    #[serde(skip_serializing_if = "Option::is_none")]
    failed: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    partial_effect: Option<bool>,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    owner_access_restored: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    erasure_cause: Option<String>,
}

impl ErasureRow {
    fn read(path: &Path, binding: &Value) -> Result<Self> {
        Self::parse(&private_read(path)?, binding)
    }

    fn parse(bytes: &[u8], binding: &Value) -> Result<Self> {
        let invalid = "OPS-007: invalid erasure ledger";
        let row: Self = serde_json::from_slice(bytes).map_err(|_| invalid)?;
        let valid = match (&row.receipt, row.failed, row.partial_effect) {
            (None, None, None) => row.erasure_cause.is_none(),
            (None, Some(true), Some(_)) => row
                .erasure_cause
                .as_deref()
                .is_none_or(|cause| cause == conduit_controller::cleanup::OWNER_ACCESS_UNAVAILABLE),
            (Some(receipt), None, None) => {
                row.erasure_cause.is_none()
                    && conduit_controller::cleanup::matches_receipt(
                        &row.binding,
                        &json!(row.invocation),
                        receipt,
                    )
            }
            _ => false,
        };
        if !valid
            || row.invocation.is_empty()
            || row.superseded.contains(&row.invocation)
            || !conduit_controller::cleanup::same_storage(&row.binding, binding)
        {
            return Err(invalid.into());
        }
        Ok(row)
    }

    fn result(&self, prefix: &str) -> Result<Value> {
        let mut result = if let Some(proof) = &self.receipt {
            json!({"content":[],"structuredContent":proof,"_meta":{format!("{prefix}outcome"):"succeeded"}})
        } else if let Some(partial) = self.partial_effect {
            json!({"content":[], "isError":true, "_meta":{
                format!("{prefix}outcome"):"failed", format!("{prefix}partialEffect"):partial
            }})
        } else {
            return Err("OPS-007: open erasure has no result".into());
        };
        if self.owner_access_restored {
            result["_meta"][format!("{prefix}ownerAccessRestored")] = json!(true);
        }
        if let Some(cause) = &self.erasure_cause {
            result["_meta"][format!("{prefix}erasureCause")] = json!(cause);
        }
        Ok(result)
    }

    // Storage present again after this row's receipt. The earlier removal
    // stands, so report it explicitly with the receipt (IFC-055).
    fn after_receipt(&self, prefix: &str) -> Result<Value> {
        let receipt = self
            .receipt
            .as_ref()
            .ok_or("OPS-007: erasure has no receipt")?;
        Ok(json!({"content":[], "isError":true, "_meta":{
            format!("{prefix}outcome"):"failed", format!("{prefix}partialEffect"):true,
            format!("{prefix}priorErasureReceipt"):receipt
        }}))
    }

    fn write(&self, ledger: &Path, name: &str) -> Result<()> {
        atomic_write(
            ledger,
            name,
            &serde_json::to_vec(self).map_err(|e| e.to_string())?,
        )
    }
}

pub(crate) fn erase(
    directory: &Path,
    intent: &Value,
    prefix: &str,
    claim: impl FnOnce() -> Result<()>,
    #[cfg(test)] fault: Option<&str>,
) -> Result<Value> {
    let b = &intent["binding"];
    let id = b["resourceId"]
        .as_str()
        .ok_or("LIF-035: missing Resource")?;
    if !Uuid::parse_str(id).is_ok_and(|v| v.to_string() == id) {
        return Err("LIF-035: invalid Resource".into());
    }
    let invocation = intent["invocation"]
        .as_str()
        .filter(|v| !v.is_empty())
        .ok_or("OPS-007: missing invocation")?;
    let ledger = directory.join("erasures");
    private_directory(&ledger)?;
    let fail = |e: std::io::Error| e.to_string();
    File::open(directory)
        .and_then(|f| f.sync_all())
        .map_err(fail)?;
    // Serialize through the entire effect, including handoff and publication.
    // The lock survives row replacement and is released on process death.
    let lock = OpenOptions::new()
        .write(true)
        .create(true)
        .truncate(false)
        .custom_flags(libc::O_NOFOLLOW)
        .mode(0o600)
        .open(ledger.join(format!("lock-{id}")))
        .map_err(fail)?;
    lock.lock_exclusive().map_err(fail)?;
    let store = CleanupDirectory::open(directory).map_err(fail)?;
    let root = store
        .child(c"objects", store.stat(c"objects").map_err(fail)?)
        .map_err(fail)?;
    root.require_same_mount(&store).map_err(fail)?;
    if !is_private_directory(&root.file.metadata().map_err(fail)?) {
        return Err("LIF-035: invalid storage".into());
    }
    let name = CString::new(id).unwrap();
    let entry = CleanupEntry::capture_for(root.clone(), &name, true).map_err(fail)?;
    let path = ledger.join(id);
    let mut row = ErasureRow {
        binding: b.clone(),
        invocation: invocation.into(),
        superseded: BTreeSet::new(),
        receipt: None,
        failed: None,
        partial_effect: None,
        owner_access_restored: false,
        erasure_cause: None,
    };
    let mut destination = id.to_string();
    let mut completed = None;
    let mut progress = RemovalProgress::default();
    let mut retained = None;
    let mut receipt = conduit_controller::cleanup::receipt(b, &intent["invocation"]);
    if path.try_exists().map_err(fail)? {
        let bytes = private_read(&path)?;
        let old = ErasureRow::parse(&bytes, b)?;
        if old.superseded.contains(invocation) {
            return Err("OPS-012: superseded erasure invocation".into());
        }
        if old.receipt.is_some() {
            if entry.is_some() {
                // A definite refusal before removal that leaves no new fence.
                claim()?;
                return old.after_receipt(prefix);
            }
            if old.invocation == invocation {
                completed = Some(old);
            } else {
                // Preserve the first completed receipt on a fresh verification.
                destination = format!("absence-{}", bytes_digest(invocation.as_bytes()));
                let proof_path = ledger.join(&destination);
                if proof_path.try_exists().map_err(fail)? {
                    let verified = ErasureRow::read(&proof_path, b)?;
                    if verified.invocation != invocation {
                        return Err("OPS-007: mismatched absence receipt".into());
                    }
                    if verified.receipt.is_some() {
                        completed = Some(verified);
                    }
                }
                receipt["verifiedAbsence"] = json!(true);
            }
        } else {
            if old.invocation == invocation && old.partial_effect.is_some() {
                claim()?;
                return old.result(prefix);
            }
            // The intent is written before the first chmod or unlink, and
            // progress is not, so an open row means removal may have begun.
            // No invocation, including this one repeating, can establish how
            // far it got. A recorded partial failure is also still relevant.
            progress.partial = old.partial_effect.unwrap_or(true);
            if old.invocation != invocation {
                // Keep a definite failure per invocation for inspection
                // before this takeover replaces the Resource row.
                if old.failed == Some(true) {
                    retained = Some((
                        format!(
                            "failed-invocation-{}",
                            bytes_digest(old.invocation.as_bytes())
                        ),
                        bytes,
                    ));
                }
                row.superseded.insert(old.invocation.clone());
            }
            row.superseded.extend(old.superseded);
            if entry.is_none() {
                receipt["verifiedAbsence"] = json!(true);
            }
        }
    } else if entry.is_none() {
        return Err("LIF-035: no matching erasure intent".into());
    }
    if let Some(previous) = &completed
        && conduit_controller::cleanup::input(&previous.binding)
            != conduit_controller::cleanup::input(b)
    {
        return Err("LIF-035: receipt input changed".into());
    }
    if let Some(entry) = entry {
        let owned = || -> Result<()> {
            let storage = if let Some(home) = &entry.directory {
                home.verify().map_err(fail)?;
                home.require_same_mount(&root).map_err(fail)?;
                generation(&home.file.metadata().map_err(fail)?)
            } else if entry.sealed {
                // Darwin, no owner read: the same checks by name on the held
                // root. The mount is checked again on the readable handle
                // before anything inside the home is listed.
                #[cfg(target_os = "macos")]
                {
                    root.verify().map_err(fail)?;
                    let stat = root.stat_entry(&name).map_err(fail)?;
                    let found = EntryIdentity::from_stat(stat);
                    if !found.same_inode(entry.identity) || !same_mount_by_name(found, &root) {
                        return Err("LIF-035: storage changed".into());
                    }
                    stat_generation(&stat)
                }
                #[cfg(not(target_os = "macos"))]
                {
                    None
                }
            } else {
                return Err("LIF-035: invalid home".into());
            }
            .ok_or("LIF-035: invalid home ownership or mode")?;
            if b["storage"] != storage {
                return Err("LIF-035: storage changed".into());
            }
            Ok(())
        };
        if owned().is_err() {
            claim()?;
            row.partial_effect = Some(progress.partial);
            return row.result(prefix);
        }
        claim()?;
        if let Some((archive, bytes)) = &retained {
            atomic_write(&ledger, archive, bytes)?;
        }
        row.write(&ledger, id)?;
        #[cfg(test)]
        if fault == Some("erase-intent") {
            return Err("interrupted before removal".into());
        }
        #[cfg(test)]
        if fault == Some("erase-mount") {
            let home = entry.directory.as_ref().unwrap();
            let names = home.names().unwrap();
            assert_eq!(names.len(), 2);
            SIMULATED_MOUNT.set(Some(home.stat(names.last().unwrap()).unwrap().inode));
        }
        let removed = owned().and_then(|()| {
            entry
                .remove_after_open(|| {}, Some(&mut progress))
                .map_err(fail)
        });
        #[cfg(test)]
        SIMULATED_MOUNT.set(None);
        row.owner_access_restored = progress.owner_access_restored;
        if removed.is_err() {
            row.failed = Some(true);
            row.partial_effect = Some(progress.partial);
            row.erasure_cause = progress.cause.map(str::to_owned);
            row.write(&ledger, id)?;
            return row.result(prefix);
        }
        root.verify().map_err(fail)?;
        root.file.sync_all().map_err(fail)?;
        #[cfg(test)]
        if fault == Some("erase-removed") {
            return Err("interrupted before receipt".into());
        }
    } else {
        claim()?;
        if completed.is_none() {
            row.write(&ledger, &destination)?;
        }
        root.verify().map_err(fail)?;
        if CleanupEntry::capture(root.clone(), &name)
            .map_err(fail)?
            .is_some()
        {
            return Err("LIF-035: storage reappeared".into());
        }
        root.file.sync_all().map_err(fail)?;
        if let Some(previous) = completed {
            return previous.result(prefix);
        }
    }
    row.receipt = Some(receipt);
    row.write(&ledger, &destination)?;
    row.result(prefix)
}

#[cfg(test)]
thread_local! {
    static SIMULATED_MOUNT: std::cell::Cell<Option<libc::ino_t>> = const { std::cell::Cell::new(None) };
}

// Linux only: an errno fchmodat2 returns, a stand-in for /proc, and an
// immutable inode, which tests cannot set without CAP_LINUX_IMMUTABLE.
#[cfg(all(test, target_os = "linux"))]
thread_local! {
    static SIMULATED_FCHMODAT2: std::cell::Cell<Option<i32>> = const { std::cell::Cell::new(None) };
    static SIMULATED_PROC: std::cell::RefCell<Option<std::path::PathBuf>> = const { std::cell::RefCell::new(None) };
    static SIMULATED_LOCKED: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

#[cfg(test)]
mod backend_tests {
    #[cfg(target_os = "macos")]
    #[test]
    fn erasure_checks_real_mounted_on_names_and_rewinds_the_held_directory() {
        let root = CleanupDirectory::open(Path::new("/")).unwrap();
        let devices = CleanupDirectory::open(Path::new("/dev")).unwrap();
        let mounted_on = |d: &CleanupDirectory| {
            mount_id(&d.file)
                .unwrap()
                .into_iter()
                .map(|c| c as u8)
                .collect::<Vec<_>>()
        };
        assert_eq!(mounted_on(&root), b"/");
        assert_eq!(mounted_on(&devices), b"/dev");
        let dir = tempfile::tempdir().unwrap();
        fs::write(dir.path().join("child"), b"").unwrap();
        let held = CleanupDirectory::open(dir.path()).unwrap();
        for _ in 0..2 {
            assert_eq!(held.names().unwrap(), [c"child".to_owned()]);
        }
    }

    fn erasure_fixture() -> (tempfile::TempDir, std::path::PathBuf, Value) {
        let dir = tempfile::tempdir().unwrap();
        let id = Uuid::new_v4().to_string();
        let root = dir.path().join("objects");
        private_directory(&root).unwrap();
        let home = root.join(&id);
        private_directory(&home).unwrap();
        let storage = generation(&fs::metadata(&home).unwrap()).unwrap();
        let binding = json!({"resourceId":id,"storage":storage,"native":true,
            "machine":"host","provider":"host","providerRevision":"before","revision":"held"});
        (dir, home, binding)
    }

    fn attempt(
        dir: &tempfile::TempDir,
        binding: &Value,
        invocation: &str,
        fault: Option<&str>,
    ) -> Result<Value> {
        erase(
            dir.path(),
            &json!({"binding":binding,"invocation":invocation}),
            "test/",
            || Ok(()),
            fault,
        )
    }

    #[test]
    fn erasure_takeover_keeps_storage_and_owner_across_revision_drift() {
        let (dir, home, mut binding) = erasure_fixture();
        assert!(attempt(&dir, &binding, "old", Some("erase-intent")).is_err());
        let row = dir.path().join("erasures").join(home.file_name().unwrap());
        let original = fs::read(&row).unwrap();
        for field in ["resourceId", "storage", "provider", "machine", "native"] {
            let mut foreign = binding.clone();
            foreign[field] = json!("other");
            assert!(ErasureRow::read(&row, &foreign).is_err(), "{field}");
            assert!(home.exists());
            assert_eq!(fs::read(&row).unwrap(), original);
        }
        binding["providerRevision"] = json!("after");
        let result = attempt(&dir, &binding, "new", None).unwrap();
        assert_eq!(result["_meta"]["test/outcome"], "succeeded");
        assert!(!home.exists());
        assert!(
            attempt(&dir, &binding, "old", None)
                .unwrap_err()
                .contains("OPS-012")
        );
    }

    #[test]
    fn erasure_unreadable_nested_directory_never_chmods_the_link_target() {
        unreadable_nested(0o000);
    }

    #[test]
    fn erasure_unreadable_nested_search_only() {
        unreadable_nested(0o100);
    }

    #[test]
    fn erasure_unreadable_nested_write_and_search() {
        unreadable_nested(0o300);
    }

    fn unreadable_nested(mode: u32) {
        let (dir, home, binding) = erasure_fixture();
        let nested = home.join("cache/module");
        fs::create_dir_all(&nested).unwrap();
        fs::write(nested.join("file"), b"discard").unwrap();
        let outside = dir.path().join("neighbor");
        fs::create_dir(&outside).unwrap();
        fs::write(outside.join("file"), b"keep").unwrap();
        std::os::unix::fs::symlink(&outside, nested.join("link")).unwrap();
        fs::set_permissions(&outside, fs::Permissions::from_mode(0o500)).unwrap();
        fs::set_permissions(&nested, fs::Permissions::from_mode(mode)).unwrap();
        let result = attempt(&dir, &binding, "one", None).unwrap();
        assert_eq!(fs::metadata(&outside).unwrap().mode() & 0o777, 0o500);
        assert_eq!(fs::read(outside.join("file")).unwrap(), b"keep");
        fs::set_permissions(&outside, fs::Permissions::from_mode(0o700)).unwrap();
        assert_eq!(result["_meta"]["test/outcome"], "succeeded");
        assert!(!home.exists());
    }

    #[test]
    fn erasure_unreadable_home_preserves_generation() {
        unreadable_home(0o000);
    }

    #[test]
    fn erasure_unreadable_home_search_only() {
        unreadable_home(0o100);
    }

    #[test]
    fn erasure_unreadable_home_write_and_search() {
        unreadable_home(0o300);
    }

    fn unreadable_home(mode: u32) {
        let (dir, home, binding) = erasure_fixture();
        fs::write(home.join("file"), b"discard").unwrap();
        fs::set_permissions(&home, fs::Permissions::from_mode(mode)).unwrap();
        assert_eq!(
            generation(&fs::metadata(&home).unwrap()).as_deref(),
            binding["storage"].as_str()
        );
        let declined = erase(
            dir.path(),
            &json!({"binding":binding,"invocation":"one"}),
            "test/",
            || Err("no handoff".into()),
            None,
        );
        assert_eq!(declined.unwrap_err(), "no handoff");
        assert_eq!(fs::metadata(&home).unwrap().mode() & 0o777, mode);
        assert_eq!(
            attempt(&dir, &binding, "one", None).unwrap()["_meta"]["test/outcome"],
            "succeeded"
        );
        assert!(!home.exists());
    }

    #[test]
    fn erasure_interrupted_walk_carries_effect_on_repeat_and_reconciled_takeover() {
        let (dir, home, binding) = erasure_fixture();
        let file = home.join("first");
        let mount = home.join("remaining");
        fs::write(&file, b"discard").unwrap();
        fs::create_dir(&mount).unwrap();
        assert!(attempt(&dir, &binding, "one", Some("erase-intent")).is_err());
        // Simulate the crash after the first unlink but before the result write.
        fs::remove_file(&file).unwrap();
        let mut flags = Vec::new();
        for invocation in ["one", "one", "after-reconcile"] {
            SIMULATED_MOUNT.set(Some(fs::metadata(&mount).unwrap().ino() as libc::ino_t));
            let reply = attempt(&dir, &binding, invocation, None).unwrap();
            assert_eq!(reply["_meta"]["test/outcome"], "failed");
            assert!(mount.exists());
            flags.push(reply["_meta"]["test/partialEffect"].clone());
        }
        assert_eq!(json!(flags), json!([true, true, true]));
        assert_eq!(
            attempt(&dir, &binding, "last", None).unwrap()["_meta"]["test/outcome"],
            "succeeded"
        );
    }

    #[test]
    fn erasure_takeover_retains_failure_before_replacing_the_intent() {
        let (dir, home, binding) = erasure_fixture();
        let mount = home.join("attached");
        fs::create_dir(&mount).unwrap();
        SIMULATED_MOUNT.set(Some(fs::metadata(&mount).unwrap().ino() as libc::ino_t));
        let failed = attempt(&dir, &binding, "one", None).unwrap();
        assert_eq!(failed["_meta"]["test/partialEffect"], false);
        let ledger = dir.path().join("erasures");
        let original = private_read(&ledger.join(home.file_name().unwrap())).unwrap();
        assert!(attempt(&dir, &binding, "two", Some("erase-intent")).is_err());
        let history = ledger.join(format!("failed-invocation-{}", bytes_digest(b"one")));
        assert_eq!(private_read(&history).unwrap(), original);
        assert!(
            attempt(&dir, &binding, "one", None)
                .unwrap_err()
                .contains("OPS-012")
        );
        assert_eq!(
            attempt(&dir, &binding, "two", None).unwrap()["_meta"]["test/outcome"],
            "succeeded"
        );
        assert_eq!(private_read(&history).unwrap(), original);
    }

    #[test]
    fn erasure_reappeared_home_reports_prior_receipt_without_a_new_fence() {
        let (dir, home, binding) = erasure_fixture();
        let proof = attempt(&dir, &binding, "one", None).unwrap();
        let path = dir.path().join("erasures").join(home.file_name().unwrap());
        let original = private_read(&path).unwrap();
        private_directory(&home).unwrap();
        for invocation in ["one", "new"] {
            let refused = attempt(&dir, &binding, invocation, None).unwrap();
            assert_eq!(refused["_meta"]["test/outcome"], "failed");
            assert_eq!(
                refused["_meta"]["test/priorErasureReceipt"],
                proof["structuredContent"]
            );
            assert_eq!(refused["_meta"]["test/partialEffect"], true);
            assert_eq!(private_read(&path).unwrap(), original);
            assert!(home.exists());
        }
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn erasure_unreadable_directory_rechecks_the_name_before_chmod() {
        let (dir, home, _) = erasure_fixture();
        let parent = CleanupDirectory::open(&home).unwrap();
        let child = home.join("cache");
        let neighbor = dir.path().join("neighbor");
        fs::create_dir(&child).unwrap();
        fs::create_dir(&neighbor).unwrap();
        fs::set_permissions(&child, fs::Permissions::from_mode(0o000)).unwrap();
        fs::set_permissions(&neighbor, fs::Permissions::from_mode(0o500)).unwrap();
        let entry = CleanupEntry::capture_for(parent, c"cache", true)
            .unwrap()
            .unwrap();
        let mut progress = RemovalProgress::default();
        let original = home.join("original");
        let removed = entry.remove_after_open(
            || {
                fs::rename(&child, &original).unwrap();
                std::os::unix::fs::symlink(&neighbor, &child).unwrap();
            },
            Some(&mut progress),
        );
        assert!(removed.is_err());
        assert!(!progress.partial);
        assert_eq!(fs::metadata(&neighbor).unwrap().mode() & 0o777, 0o500);
        assert_eq!(fs::metadata(&original).unwrap().mode() & 0o777, 0);
        fs::set_permissions(&original, fs::Permissions::from_mode(0o700)).unwrap();
        fs::set_permissions(&neighbor, fs::Permissions::from_mode(0o700)).unwrap();
    }

    #[test]
    fn erasure_chmod_counts_before_mount_refusal() {
        let (dir, home, binding) = erasure_fixture();
        let parent = home.join("cache");
        let mount = parent.join("foreign");
        fs::create_dir_all(&mount).unwrap();
        fs::set_permissions(&mount, fs::Permissions::from_mode(0o000)).unwrap();
        fs::set_permissions(&parent, fs::Permissions::from_mode(0o500)).unwrap();
        SIMULATED_MOUNT.set(Some(fs::metadata(&mount).unwrap().ino() as libc::ino_t));
        let result = attempt(&dir, &binding, "one", None).unwrap();
        assert_eq!(result["_meta"]["test/outcome"], "failed");
        assert_eq!(fs::metadata(&parent).unwrap().mode() & 0o700, 0o700);
        assert_eq!(fs::metadata(&mount).unwrap().mode() & 0o777, 0);
        assert_eq!(result["_meta"]["test/partialEffect"], true);
    }

    #[test]
    fn erasure_takeover_carries_possible_effect_into_mount_refusal() {
        let (dir, home, binding) = erasure_fixture();
        assert!(attempt(&dir, &binding, "old", Some("erase-intent")).is_err());
        let mount = home.join("attached");
        fs::create_dir(&mount).unwrap();
        SIMULATED_MOUNT.set(Some(fs::metadata(&mount).unwrap().ino() as libc::ino_t));
        let result = attempt(&dir, &binding, "new", None).unwrap();
        assert_eq!(result["_meta"]["test/outcome"], "failed");
        assert_eq!(result["_meta"]["test/partialEffect"], true);
        assert!(mount.exists());
        assert_eq!(attempt(&dir, &binding, "new", None).unwrap(), result);
    }

    #[test]
    fn erasure_takeover_carries_possible_effect_into_ownership_refusal() {
        let (dir, home, binding) = erasure_fixture();
        assert!(attempt(&dir, &binding, "old", Some("erase-intent")).is_err());
        fs::set_permissions(&home, fs::Permissions::from_mode(0o755)).unwrap();
        let result = attempt(&dir, &binding, "new", None).unwrap();
        assert_eq!(result["_meta"]["test/outcome"], "failed");
        assert_eq!(result["_meta"]["test/partialEffect"], true);
        fs::set_permissions(&home, fs::Permissions::from_mode(0o700)).unwrap();
        assert_eq!(
            attempt(&dir, &binding, "last", None).unwrap()["_meta"]["test/outcome"],
            "succeeded"
        );
    }

    #[test]
    fn erasure_failed_repeat_replays_without_removing() {
        let (dir, home, binding) = erasure_fixture();
        let mount = home.join("attached");
        fs::create_dir(&mount).unwrap();
        SIMULATED_MOUNT.set(Some(fs::metadata(&mount).unwrap().ino() as libc::ino_t));
        let failed = attempt(&dir, &binding, "one", None).unwrap();
        assert_eq!(failed["_meta"]["test/outcome"], "failed");
        assert_eq!(failed["_meta"]["test/partialEffect"], false);
        assert_eq!(attempt(&dir, &binding, "one", None).unwrap(), failed);
        assert!(mount.exists());
        assert_eq!(
            attempt(&dir, &binding, "two", None).unwrap()["_meta"]["test/outcome"],
            "succeeded"
        );
    }

    #[test]
    fn erasure_reports_owner_access_on_success_and_replay() {
        let (dir, home, binding) = erasure_fixture();
        let nested = home.join("cache");
        fs::create_dir(&nested).unwrap();
        fs::set_permissions(&nested, fs::Permissions::from_mode(0o500)).unwrap();
        let done = attempt(&dir, &binding, "one", None).unwrap();
        assert_eq!(done["_meta"]["test/outcome"], "succeeded");
        assert_eq!(done["_meta"]["test/ownerAccessRestored"], true);
        assert_eq!(attempt(&dir, &binding, "one", None).unwrap(), done);
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn erasure_checks_statx_against_real_mount_boundaries() {
        // Ancestors of the test directory can include same-device bind
        // mounts. Compare the production descriptor check to procfs without
        // traversing or modifying any contents at a mount boundary.
        let check = |d: &CleanupDirectory| {
            let info =
                fs::read_to_string(format!("/proc/self/fdinfo/{}", d.file.as_raw_fd())).unwrap();
            let id = info
                .lines()
                .find_map(|l| l.strip_prefix("mnt_id:"))
                .unwrap()
                .trim()
                .parse::<u64>()
                .unwrap();
            assert_eq!(mount_id(&d.file).unwrap(), id);
            id
        };
        let dir = tempfile::tempdir().unwrap();
        let mut child = CleanupDirectory::open(dir.path()).unwrap();
        let mut binds = 0;
        for path in dir.path().ancestors().skip(1) {
            let parent = CleanupDirectory::open(path).unwrap();
            let same_mount = check(&child) == check(&parent);
            // A btrfs subvolume shares its mount with a different st_dev.
            // Production refuses either difference.
            let same_device = child.identity.device == parent.identity.device;
            assert_eq!(
                child.require_same_mount(&parent).is_ok(),
                same_mount && same_device
            );
            if !same_mount && same_device {
                binds += 1;
            }
            child = parent;
        }
        let proc = CleanupDirectory::open(Path::new("/proc")).unwrap();
        assert_ne!(check(&child), check(&proc));
        assert!(proc.require_same_mount(&child).is_err());
        eprintln!("Verified {binds} same-device boundaries and the proc mount");
    }

    #[test]
    fn erasure_excludes_a_superseded_invocation_after_two_interruptions() {
        let dir = tempfile::tempdir().unwrap();
        let id = Uuid::new_v4().to_string();
        let root = dir.path().join("objects");
        private_directory(&root).unwrap();
        let home = root.join(&id);
        private_directory(&home).unwrap();
        let mount = home.join("mount");
        fs::create_dir(&mount).unwrap();
        fs::write(mount.join("child"), b"keep").unwrap();
        let storage = generation(&fs::metadata(&home).unwrap()).unwrap();
        let call = |invocation: &str, fault: Option<&str>| {
            erase(
                dir.path(),
                &json!({"binding":{"resourceId":id,"storage":storage},"invocation":invocation}),
                "test/",
                || Ok(()),
                fault,
            )
        };
        assert!(call("old", Some("erase-intent")).is_err());
        assert!(call("current", Some("erase-intent")).is_err());
        assert!(call("old", None).unwrap_err().contains("OPS-012"));
        assert!(mount.join("child").exists());
        SIMULATED_MOUNT.set(Some(fs::metadata(&mount).unwrap().ino() as libc::ino_t));
        let refused = call("current", None).unwrap();
        assert_eq!(refused["_meta"]["test/outcome"], "failed");
        // Neither interrupted attempt proved how far the removal got.
        assert_eq!(refused["_meta"]["test/partialEffect"], true);
        assert!(mount.join("child").exists());
        let done = call("last", None).unwrap();
        assert_eq!(done["_meta"]["test/outcome"], "succeeded");
        assert_eq!(call("last", None).unwrap(), done);
        assert!(call("old", None).unwrap_err().contains("OPS-012"));
        assert!(!home.exists());
    }

    #[cfg(target_os = "linux")]
    fn pinned_unreadable(dir: &tempfile::TempDir) -> (std::path::PathBuf, File) {
        let path = dir.path().join("sealed");
        fs::create_dir(&path).unwrap();
        fs::set_permissions(&path, fs::Permissions::from_mode(0o000)).unwrap();
        let file = OpenOptions::new()
            .read(true)
            .custom_flags(libc::O_PATH | libc::O_DIRECTORY | libc::O_NOFOLLOW)
            .open(&path)
            .unwrap();
        (path, file)
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn owner_access_falls_back_to_the_proc_descriptor_link() {
        let dir = tempfile::tempdir().unwrap();
        for errno in [libc::ENOSYS, libc::EPERM] {
            let (path, file) = pinned_unreadable(&dir);
            // The name now holds another directory; the held inode changes.
            let moved = dir.path().join("moved");
            fs::rename(&path, &moved).unwrap();
            fs::create_dir(&path).unwrap();
            fs::set_permissions(&path, fs::Permissions::from_mode(0o500)).unwrap();
            SIMULATED_FCHMODAT2.set(Some(errno));
            let changed = chmod_pinned(&file, 0o700, Path::new("/proc"));
            SIMULATED_FCHMODAT2.set(None);
            changed.unwrap();
            assert_eq!(fs::metadata(&moved).unwrap().mode() & 0o777, 0o700);
            assert_eq!(fs::metadata(&path).unwrap().mode() & 0o777, 0o500);
            fs::set_permissions(&path, fs::Permissions::from_mode(0o700)).unwrap();
            fs::remove_dir(&path).unwrap();
            fs::remove_dir(&moved).unwrap();
        }
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn owner_access_names_the_missing_kernel_facility() {
        let dir = tempfile::tempdir().unwrap();
        let (path, file) = pinned_unreadable(&dir);
        let not_proc = tempfile::tempdir().unwrap();
        SIMULATED_FCHMODAT2.set(Some(libc::ENOSYS));
        let missing = chmod_pinned(&file, 0o700, not_proc.path()).unwrap_err();
        SIMULATED_FCHMODAT2.set(Some(libc::EACCES));
        let other = chmod_pinned(&file, 0o700, Path::new("/proc")).unwrap_err();
        SIMULATED_FCHMODAT2.set(None);
        assert!(
            missing
                .get_ref()
                .is_some_and(|e| e.is::<OwnerAccessUnavailable>())
        );
        assert!(missing.to_string().contains("fchmodat2"));
        assert!(missing.to_string().contains("/proc"));
        // Any other refusal is returned as it is, without a fallback.
        assert_eq!(other.raw_os_error(), Some(libc::EACCES));
        assert_eq!(fs::metadata(&path).unwrap().mode() & 0o777, 0);
        fs::set_permissions(&path, fs::Permissions::from_mode(0o700)).unwrap();
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn owner_access_names_a_permission_refusal_apart_from_a_missing_facility() {
        let unavailable = |error: &std::io::Error| {
            error
                .get_ref()
                .is_some_and(|e| e.is::<OwnerAccessUnavailable>())
        };
        let dir = tempfile::tempdir().unwrap();
        let (path, file) = pinned_unreadable(&dir);
        let not_proc = tempfile::tempdir().unwrap();
        // A filtered fchmodat2 on an ordinary inode, without procfs.
        SIMULATED_FCHMODAT2.set(Some(libc::EPERM));
        let filtered = chmod_pinned(&file, 0o700, not_proc.path()).unwrap_err();
        // The same EPERM from an immutable or append-only inode.
        SIMULATED_LOCKED.set(true);
        let locked = chmod_pinned(&file, 0o700, not_proc.path()).unwrap_err();
        SIMULATED_LOCKED.set(false);
        // A procfs mount whose descriptor link does not resolve.
        SIMULATED_FCHMODAT2.set(Some(libc::ENOSYS));
        let unresolved = chmod_pinned(&file, 0o700, Path::new("/proc/sys")).unwrap_err();
        SIMULATED_FCHMODAT2.set(None);
        assert!(unavailable(&filtered), "{filtered}");
        assert!(!unavailable(&locked), "{locked}");
        assert_eq!(locked.raw_os_error(), Some(libc::EPERM));
        assert!(unavailable(&unresolved), "{unresolved}");
        assert_eq!(
            unresolved
                .get_ref()
                .and_then(|e| e.downcast_ref::<OwnerAccessUnavailable>())
                .map(|e| e.0.kind()),
            Some(std::io::ErrorKind::NotFound)
        );
        assert_eq!(fs::metadata(&path).unwrap().mode() & 0o777, 0);
        fs::set_permissions(&path, fs::Permissions::from_mode(0o700)).unwrap();
        // The kernel's own refusal of the procfs change: an unprivileged
        // caller does not own the root directory. Unchanged mode, so a
        // privileged run changes nothing.
        let root = OpenOptions::new()
            .read(true)
            .custom_flags(libc::O_PATH | libc::O_DIRECTORY | libc::O_NOFOLLOW)
            .open("/")
            .unwrap();
        let mode = fs::metadata("/").unwrap().mode() & 0o7777;
        for errno in [libc::ENOSYS, libc::EPERM] {
            SIMULATED_FCHMODAT2.set(Some(errno));
            let refused = chmod_pinned(&root, mode, Path::new("/proc"));
            SIMULATED_FCHMODAT2.set(None);
            if rustix::process::geteuid().as_raw() == 0 {
                eprintln!("Skipped the procfs refusal: the test runs as root");
                continue;
            }
            let refused = refused.unwrap_err();
            assert!(!unavailable(&refused), "{refused}");
            // The kernel itself refuses with EROFS on a read-only root or EPERM for an unprivileged caller on a writable root.
            assert!(matches!(
                refused.raw_os_error(),
                Some(libc::EPERM | libc::EROFS)
            ));
        }
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn erasure_reports_a_locked_directory_without_the_facility_cause() {
        let (dir, home, binding) = erasure_fixture();
        let nested = home.join("cache");
        fs::create_dir(&nested).unwrap();
        fs::set_permissions(&nested, fs::Permissions::from_mode(0o000)).unwrap();
        let not_proc = tempfile::tempdir().unwrap();
        SIMULATED_FCHMODAT2.set(Some(libc::EPERM));
        SIMULATED_PROC.set(Some(not_proc.path().to_owned()));
        SIMULATED_LOCKED.set(true);
        let failed = attempt(&dir, &binding, "one", None);
        SIMULATED_LOCKED.set(false);
        SIMULATED_PROC.set(None);
        SIMULATED_FCHMODAT2.set(None);
        let failed = failed.unwrap();
        assert_eq!(failed["_meta"]["test/outcome"], "failed");
        assert!(failed["_meta"].get("test/erasureCause").is_none());
        assert_eq!(fs::metadata(&nested).unwrap().mode() & 0o777, 0);
        assert_eq!(attempt(&dir, &binding, "one", None).unwrap(), failed);
        let done = attempt(&dir, &binding, "two", None).unwrap();
        assert_eq!(done["_meta"]["test/outcome"], "succeeded");
        assert!(!home.exists());
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn erasure_reports_the_missing_owner_access_facility() {
        let (dir, home, binding) = erasure_fixture();
        let nested = home.join("cache");
        fs::create_dir(&nested).unwrap();
        fs::write(home.join("file"), b"discard").unwrap();
        fs::set_permissions(&nested, fs::Permissions::from_mode(0o000)).unwrap();
        let not_proc = tempfile::tempdir().unwrap();
        SIMULATED_FCHMODAT2.set(Some(libc::ENOSYS));
        SIMULATED_PROC.set(Some(not_proc.path().to_owned()));
        let failed = attempt(&dir, &binding, "one", None);
        SIMULATED_PROC.set(None);
        let failed = failed.unwrap();
        assert_eq!(failed["_meta"]["test/outcome"], "failed");
        assert_eq!(
            failed["_meta"]["test/erasureCause"],
            conduit_controller::cleanup::OWNER_ACCESS_UNAVAILABLE
        );
        assert_eq!(fs::metadata(&nested).unwrap().mode() & 0o777, 0);
        assert_eq!(attempt(&dir, &binding, "one", None).unwrap(), failed);
        // With procfs the same kernel restores access through the pinned inode.
        let done = attempt(&dir, &binding, "two", None);
        SIMULATED_FCHMODAT2.set(None);
        let done = done.unwrap();
        assert_eq!(done["_meta"]["test/outcome"], "succeeded");
        assert_eq!(done["_meta"]["test/ownerAccessRestored"], true);
        assert!(!home.exists());
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn sealed_home_generation_matches_the_metadata_generation() {
        let (dir, home, binding) = erasure_fixture();
        let root = CleanupDirectory::open(&dir.path().join("objects")).unwrap();
        let name = CString::new(home.file_name().unwrap().to_str().unwrap()).unwrap();
        for mode in [0o700, 0o000] {
            fs::set_permissions(&home, fs::Permissions::from_mode(mode)).unwrap();
            let stat = root.stat_entry(&name).unwrap();
            assert_eq!(
                stat_generation(&stat).as_deref(),
                binding["storage"].as_str()
            );
        }
        fs::set_permissions(&home, fs::Permissions::from_mode(0o750)).unwrap();
        assert!(stat_generation(&root.stat_entry(&name).unwrap()).is_none());
        fs::set_permissions(&home, fs::Permissions::from_mode(0o700)).unwrap();
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn erasure_distinguishes_the_proc_mount() {
        let root = CleanupDirectory::open(Path::new("/")).unwrap();
        let proc = CleanupDirectory::open(Path::new("/proc")).unwrap();
        assert_ne!(mount_id(&root.file).unwrap(), mount_id(&proc.file).unwrap());
    }

    #[test]
    fn strict_erasure_refuses_a_nested_same_device_mount() {
        let dir = tempfile::tempdir().unwrap();
        let mount = dir.path().join("home/attached");
        fs::create_dir_all(&mount).unwrap();
        fs::write(mount.join("foreign"), b"keep").unwrap();
        let root = CleanupDirectory::open(dir.path()).unwrap();
        let entry = CleanupEntry::capture(root, c"home").unwrap().unwrap();
        SIMULATED_MOUNT.set(Some(fs::metadata(&mount).unwrap().ino() as libc::ino_t));
        let result = entry.remove_after_open(|| {}, Some(&mut RemovalProgress::default()));
        SIMULATED_MOUNT.set(None);
        assert!(result.is_err(), "descended into a mounted directory");
        assert!(mount.join("foreign").exists());
    }

    use super::*;

    #[test]
    fn instance_history_survives_both_stores_and_rejects_a_broken_index() {
        let id = "019b1234-0000-7000-8000-000000000001";
        let mut state = State::default();
        state.allocated_ids.insert(id.into());
        state.allocated_ids.insert("decision".into());
        state.objects.push(json!({"kind":"Resource","name":"ledger","id":"object","machine":"machine","state":"ready","revision":"r1"}));
        state.objects.push(json!({"kind":"Machine","name":"local","id":"machine","first_start":true,"state":"ready"}));
        state.instances=serde_json::from_value(json!({"highWater":id,"rows":{(id):{
            "key":{"instance":id,"object":"object","machine":"machine","epoch":1,"provider":"machine","placement":"decision"},
            "label":"ledger@local","owner":"pool","revision":"r1","item":{"item":{"command":["test"]}},
            "grant":{"placement":"decision","target":"machine","permitted":true},"setup":"original","caller":"root","sender":"worker","invocation":"original","attempt":1,
            "local":true,"builtInRole":true,"startedAt":"2026-12-10T10:00:00Z","observedAt":"2026-12-10T10:00:01Z",
            "resource":true,"restart":true,"disconnected":false,"owed":false,
            "events":[{"event":"start","automatic":false,"retired":false},
                {"event":"observed","observation":{"state":"running"},"at":"2026-12-10T10:00:00Z"},
                {"event":"boot","at":"2026-12-10T10:00:01Z"}],
            "phase":"ended","ran":true,"end":{"endCause":"controller-restarted"}
        }}})).unwrap();
        for backend in [Backend::File, Backend::Sqlite] {
            let dir = tempfile::tempdir().unwrap();
            fs::set_permissions(dir.path(), fs::Permissions::from_mode(0o700)).unwrap();
            let open = || Store::open(dir.path(), backend, Marker::of(backend));
            open()
                .unwrap()
                .write_state(&state, &BTreeMap::new())
                .unwrap();
            let read = open().unwrap().read().unwrap();
            assert_eq!(state.instances, read.state.instances);
            assert_eq!(
                conduit_controller::instances::pending(&read.state),
                ["object"]
            );
            // A forged membership bit cannot authorize a restart. Replacing
            // the boot with an ordinary end makes the stored projection invalid.
            let mut forged = state.clone();
            let mut history = json!(forged.instances);
            history["rows"][id]["events"][2] = json!({"event":"observed",
                "at":"2026-12-10T10:00:01Z","observation":{"state":"ended","end":{"endCause":"lease-ended"}}});
            history["rows"][id]["end"]["endCause"] = json!("lease-ended");
            forged.instances = serde_json::from_value(history.clone()).unwrap();
            let other = tempfile::tempdir().unwrap();
            fs::set_permissions(other.path(), fs::Permissions::from_mode(0o700)).unwrap();
            let reopen = || Store::open(other.path(), backend, Marker::of(backend));
            reopen()
                .unwrap()
                .write_state(&forged, &BTreeMap::new())
                .unwrap();
            let error = reopen().err().unwrap();
            assert!(error.contains("event history"), "{error}");
            history["pending"] = json!({"object":id});
            assert!(
                serde_json::from_value::<conduit_controller::instances::History>(history).is_err()
            );
            let mut corrupt = state.clone();
            corrupt.allocated_ids.remove(id);
            open()
                .unwrap()
                .write_state(&corrupt, &BTreeMap::new())
                .unwrap();
            assert!(open().err().unwrap().contains("INST-012"));
        }
    }

    #[test]
    fn protocol_grants_survive_both_stores() {
        let op = "example.org/p#read.v1";
        let state = State {
            objects: vec![
                json!({"id":"path","name":"read","kind":"Conduit","protocol":"mcp","operations":[op],"operationLimits":{(op):{"when":"true","rate":{"calls":1,"per":"5m"}}},"state":"ready","open":true}),
                json!({"id":"web","kind":"Conduit","protocol":"http","operations":[]}),
                json!({"id":"hosts","kind":"Conduit","protocol":"http"}),
                json!({"id":"read","kind":"Conduit","operations":["github.com/shrav-k/conduit/core#get-secret.v1"]}),
            ],
            ..State::default()
        };
        for backend in [Backend::File, Backend::Sqlite] {
            let directory = tempfile::tempdir().unwrap();
            fs::set_permissions(directory.path(), fs::Permissions::from_mode(0o700)).unwrap();
            let open = || Store::open(directory.path(), backend, Marker::of(backend)).unwrap();
            let store = open();
            store.write_state(&state, &BTreeMap::new()).unwrap();
            drop(store);
            let loaded = open().read().unwrap();
            assert_eq!(loaded.state.objects, state.objects);
            assert!(conduit_controller::grants::includes(
                &loaded.state.objects[0],
                op
            ));
            for p in &loaded.state.objects[1..] {
                assert_eq!(
                    conduit_controller::grants::mcp_operations(p)
                        .unwrap()
                        .count(),
                    0
                );
            }
        }
    }

    #[test]
    fn restored_conduits_cannot_mix_templates_and_resolved_grants() {
        let mut failures = vec![];
        for backend in [Backend::File, Backend::Sqlite] {
            let reopen = |path: &Value| {
                let directory = tempfile::tempdir().unwrap();
                fs::set_permissions(directory.path(), fs::Permissions::from_mode(0o700)).unwrap();
                let open = || Store::open(directory.path(), backend, Marker::of(backend));
                let state = State {
                    objects: vec![path.clone()],
                    ..State::default()
                };
                open()
                    .unwrap()
                    .write_state(&state, &BTreeMap::new())
                    .unwrap();
                open().map(|_| ())
            };
            let template = json!({"kind":"Conduit","id":"template","name":"grant",
                "spec":{"protocol":"mcp","inputs":{"ops":{"schema":{},"to":["/operations"]}}}});
            reopen(&template).unwrap();
            for (fields, valid) in [
                (json!({"protocol":"http","operations":[]}), true),
                (json!({"protocol":"http","operations":{}}), false),
                (json!({"protocol":"mcp","operations":["#"]}), false),
                (json!({"capability":"old","operations":[]}), false),
            ] {
                let mut path = json!({"kind":"Conduit","id":"path","name":"channel","from":"grant",
                    "consumer":"test","target":"t","open":true,"state":"ready"});
                path.as_object_mut()
                    .unwrap()
                    .extend(fields.as_object().unwrap().clone());
                for spec in [
                    None,
                    Some(json!({})),
                    Some(Value::Null),
                    Some(template["spec"].clone()),
                ] {
                    let expected = if let Some(spec) = spec {
                        path["spec"] = spec;
                        Some("TPL-101")
                    } else if valid {
                        None
                    } else {
                        Some("CON-01")
                    };
                    let result = reopen(&path);
                    if !match expected {
                        Some(rule) => result.as_ref().is_err_and(|why| why.contains(rule)),
                        None => result.is_ok(),
                    } {
                        failures.push(format!(
                            "{backend:?} {path} expected {expected:?}, got {result:?}"
                        ));
                    }
                }
            }
        }
        assert!(failures.is_empty(), "{}", failures.join("\n"));
    }

    #[test]
    fn corrupt_current_grants_are_refused_on_both_backends() {
        for backend in [Backend::File, Backend::Sqlite] {
            for grant in [
                json!({"operations":["example.org/wrong#get-secret.v1"]}),
                json!({"protocol":"mcp","operations":["github.com/shrav-k/conduit/core#get-secret.v1"]}),
                json!({"protocol":"mcp","operations":["github.com/shrav-k/conduit/core#start-instance.v1"]}),
                json!({"protocol":"mcp","operations":["#"]}),
                json!({"protocol":"mcp","operations":["bad#read.v1"]}),
                json!({"protocol":"mcp","operations":["example.org/p#read"]}),
                json!({"protocol":"http","operationLimits":{"fetch":{"when":"false"}}}),
                json!({"protocol":"http","operations":{}}),
            ] {
                for tombstone in [false, true] {
                    let directory = tempfile::tempdir().unwrap();
                    fs::set_permissions(directory.path(), fs::Permissions::from_mode(0o700))
                        .unwrap();
                    let open = || Store::open(directory.path(), backend, Marker::of(backend));
                    let mut state = State::default();
                    let mut path = grant.clone();
                    path["id"] = json!("path");
                    if tombstone {
                        path["object"] = json!({"kind":"Conduit","id":"path","name":"old"});
                        state.tombstones.insert("path".into(), path);
                    } else {
                        path["kind"] = json!("Conduit");
                        state.objects.push(path);
                    }
                    open()
                        .unwrap()
                        .write_state(&state, &BTreeMap::new())
                        .unwrap();
                    let error = open().err().expect("malformed grant reopened");
                    assert!(
                        error.contains("CON-01"),
                        "{grant} tombstone={tombstone}: {error}"
                    );
                }
            }
        }
    }
    #[test]
    fn current_login_pointer_cannot_create_a_grant_on_either_store() {
        let state = State {
            objects: vec![
                json!({"kind":"Agent","id":"worker","login_resource_place":"/home",
                "config":{"home":{"id":"account-home"}}}),
            ],
            ..State::default()
        };
        for backend in [Backend::File, Backend::Sqlite] {
            let directory = tempfile::tempdir().unwrap();
            let dir = directory.path();
            fs::set_permissions(dir, fs::Permissions::from_mode(0o700)).unwrap();
            match backend {
                Backend::File => {
                    let stored = Stored {
                        state: state.clone(),
                        format: file::FORMAT.into(),
                        ..Stored::default()
                    };
                    atomic_write(dir, file::NAME, &serde_json::to_vec(&stored).unwrap()).unwrap();
                }
                Backend::Sqlite => {
                    let marker = vec![
                        ("epoch".into(), "1".into()),
                        ("controllerDocumentVersion".into(), "8".into()),
                    ];
                    conduit_store_sqlite::Store::open(dir, marker)
                        .unwrap()
                        .commit(&serde_json::to_vec(&state).unwrap(), &BTreeMap::new())
                        .unwrap();
                }
            }
            let path = checks::store_file(dir);
            let before = fs::read(&path).unwrap();
            let error = Store::open(dir, backend, Marker::of(backend))
                .err()
                .unwrap();
            assert!(error.contains("LGN-013"), "{error}");
            assert!(fs::read(path).unwrap() == before);
        }
    }

    #[test]
    fn an_old_store_is_refused_by_name() {
        for header in [
            json!({"version":1}),
            json!({"format":"foreign/1","epoch":1}),
            json!({"format":"conduit-store-file/1","epoch":1}),
            json!({"format":"conduit-store-file/2","epoch":1}),
            json!({"format":"conduit-store-file/3","epoch":1}),
            json!({"format":"conduit-store-file/4","epoch":1}),
            json!({"format":"conduit-store-file/5","epoch":1}),
            json!({"format":"conduit-store-file/6","epoch":1}),
            json!({"format":"conduit-store-file/7","epoch":1}),
            json!({"format":"conduit-store-file/8","epoch":2}),
        ] {
            let directory = tempfile::tempdir().unwrap();
            fs::set_permissions(directory.path(), fs::Permissions::from_mode(0o700)).unwrap();
            let mut wrapper = header;
            wrapper["state"] = json!(State::default());
            wrapper["output_times"] = json!({});
            let bytes = serde_json::to_vec(&wrapper).unwrap();
            atomic_write(directory.path(), "state.json", &bytes).unwrap();
            let error = Store::open(directory.path(), Backend::File, Marker::of(Backend::File))
                .err()
                .unwrap();
            assert!(error.contains(&directory.path().display().to_string()));
            assert!(error.contains("found") && error.contains("conduit-store-file/8"));
            assert!(error.contains("Nothing was opened or changed") && error.contains("D-07"));
            assert!(error.contains("conduitd controller init"));
            assert_eq!(
                fs::read(directory.path().join("state.json")).unwrap(),
                bytes
            );
            assert!(!directory.path().join("writer.lock").exists());
            let lease = OpenOptions::new()
                .create_new(true)
                .mode(0o600)
                .read(true)
                .write(true)
                .open(directory.path().join("writer.lock"))
                .unwrap();
            lease.try_lock_exclusive().unwrap();
            let held = Store::open(directory.path(), Backend::File, Marker::of(Backend::File))
                .err()
                .unwrap();
            assert_eq!(held, error);
            assert_eq!(
                fs::read(directory.path().join("state.json")).unwrap(),
                bytes
            );
        }
    }

    #[test]
    fn a_damaged_current_store_is_not_reported_as_foreign() {
        for bytes in [
            b"invalid JSON".to_vec(),
            br#"{"format":"conduit-store-file/8","epoch":1,"state":{},"output_times":[]}"#.to_vec(),
            br#"{"format":"conduit-store-file/8","epoch":1,"output_times":{}}"#.to_vec(),
        ] {
            let directory = tempfile::tempdir().unwrap();
            fs::set_permissions(directory.path(), fs::Permissions::from_mode(0o700)).unwrap();
            atomic_write(directory.path(), "state.json", &bytes).unwrap();
            let error = Store::open(directory.path(), Backend::File, Marker::of(Backend::File))
                .err()
                .unwrap();
            assert!(
                error.contains("cannot be decoded:") && error.contains("D-36"),
                "{error}"
            );
            assert!(error.contains("nothing was opened or changed") && error.contains("backup"));
            assert!(!error.contains("make a new") && !error.contains("No older store"));
            assert_eq!(
                fs::read(directory.path().join("state.json")).unwrap(),
                bytes
            );
            assert!(!directory.path().join("writer.lock").exists());
        }
    }

    #[test]
    fn the_backend_is_dropped_before_the_writer_lease() {
        use std::sync::atomic::{AtomicBool, Ordering};
        struct LeaseProbe {
            competing_lease: File,
            held: Arc<AtomicBool>,
            marker: Marker,
        }
        impl Drop for LeaseProbe {
            fn drop(&mut self) {
                self.held.store(
                    self.competing_lease.try_lock_exclusive().is_err(),
                    Ordering::SeqCst,
                );
            }
        }
        impl StateBackend for LeaseProbe {
            fn marker(&self) -> &Marker {
                &self.marker
            }
        }
        impl StateWriter for LeaseProbe {
            fn read(&mut self) -> Result<Option<Committed>> {
                unreachable!()
            }
            fn commit(
                &mut self,
                _: &[u8],
                _: &BTreeMap<String, String>,
                _: bool,
                _: &mut backend::Faults<'_>,
            ) -> std::result::Result<backend::Written, CommitError> {
                unreachable!()
            }

            fn forget_baseline(&mut self) {
                unreachable!()
            }
            #[cfg(feature = "store-checks")]
            fn read_back(&mut self) -> Result<Option<Committed>> {
                unreachable!()
            }
        }
        let parent = tempfile::tempdir().unwrap();
        let directory = parent.path().join("store");
        let store = Store::open(&directory, Backend::File, Marker::of(Backend::File)).unwrap();
        let lease = OpenOptions::new()
            .read(true)
            .write(true)
            .open(directory.join("writer.lock"))
            .unwrap();
        let held = Arc::new(AtomicBool::new(false));
        store.backend.replace(Box::new(LeaseProbe {
            competing_lease: lease,
            held: held.clone(),
            marker: Marker::of(Backend::File),
        }));
        drop(store);
        assert!(
            held.load(Ordering::SeqCst),
            "the lease must stay held while the backend closes"
        );
        let lease = OpenOptions::new()
            .read(true)
            .write(true)
            .open(directory.join("writer.lock"))
            .unwrap();
        lease
            .try_lock_exclusive()
            .expect("the lease is released after the backend closes");
    }

    #[test]
    fn the_marker_stays_across_commits() {
        let directory = tempfile::tempdir().unwrap();
        fs::set_permissions(directory.path(), fs::Permissions::from_mode(0o700)).unwrap();
        let store =
            Store::open(directory.path(), Backend::File, Marker::of(Backend::File)).unwrap();
        assert!(!exists(directory.path()));
        let state = State::default();
        store.write_state(&state, &BTreeMap::new()).unwrap();
        let times = BTreeMap::from([("invocation".into(), "2026-12-13T00:00:00Z".into())]);
        store.write_state(&state, &times).unwrap();
        let disk: Value =
            serde_json::from_slice(&fs::read(directory.path().join("state.json")).unwrap())
                .unwrap();
        assert_eq!(disk["format"], "conduit-store-file/8");
        assert_eq!(disk["epoch"], 1);
        assert!(disk.get("version").is_none());
        drop(store);
        let store =
            Store::open(directory.path(), Backend::File, Marker::of(Backend::File)).unwrap();
        assert_eq!(store.read().unwrap().output_times, times);
    }

    #[test]
    fn a_commit_that_drops_a_never_kept_value_is_an_erasing_commit() {
        let with = |states: &[&str]| {
            State {
            invocations: states
                .iter()
                .enumerate()
                .map(|(i, state)| {
                    json!({"id":format!("h{i}"),"hook_input":{"key":"sign-in","request_state":state}})
                })
                .chain([json!({"id":"other","state":"in-progress"})])
                .collect(),
            ..State::default()
        }
        };
        for backend in [Backend::File, Backend::Sqlite] {
            let directory = tempfile::tempdir().unwrap();
            fs::set_permissions(directory.path(), fs::Permissions::from_mode(0o700)).unwrap();
            let open = || Store::open(directory.path(), backend, Marker::of(backend)).unwrap();
            let store = open();
            let times = BTreeMap::new();
            let erasing = |store: &Store, state: &State| {
                let before = store.erasing_commits.get();
                store.write_state(state, &times).unwrap();
                store.erasing_commits.get() - before == 1
            };
            // Adding or keeping a value erases nothing; dropping or replacing one does.
            assert!(!erasing(&store, &State::default()));
            assert!(!erasing(&store, &with(&["hook-state-erase-1"])));
            assert!(!erasing(
                &store,
                &with(&["hook-state-erase-1", "hook-state-erase-2"])
            ));
            assert!(erasing(
                &store,
                &with(&["hook-state-erase-3", "hook-state-erase-2"])
            ));
            assert!(erasing(&store, &with(&["hook-state-erase-3"])));
            assert!(!erasing(&store, &with(&["hook-state-erase-3"])));
            // The value read at open counts as the last commit's.
            drop(store);
            let store = open();
            assert!(erasing(&store, &with(&[])));
            // An erasing commit that may have landed leaves the next commit erasing.
            assert!(!erasing(&store, &with(&["hook-state-erase-4"])));
            store.fault.replace(Some(WriteFault::DirectorySync));
            let Err(error) = store.write_state(&with(&[]), &times) else {
                panic!("the directory-sync fault was not taken");
            };
            assert!(error.may_have_landed(), "{}", error.message);
            assert_eq!(store.erasing_commits.get(), 2);
            assert!(store.read().is_ok());
            assert!(erasing(&store, &with(&[])));
            assert!(!erasing(&store, &with(&[])));
            if backend == Backend::Sqlite {
                let files: Vec<_> = fs::read_dir(directory.path())
                    .unwrap()
                    .map(|entry| entry.unwrap().path())
                    .filter(|path| path.is_file())
                    .collect();
                for file in files {
                    let bytes = fs::read(&file).unwrap();
                    assert!(
                        !bytes
                            .windows(b"hook-state-erase-".len())
                            .any(|window| window == b"hook-state-erase-"),
                        "{} holds a dropped request state",
                        file.display()
                    );
                }
            }
        }
    }

    #[test]
    fn only_the_backends_name_the_store_files_and_tests_pin_a_store_by_name() {
        // Test code that pins a store kind, by file and function: the file-only tests (each
        // writes a file store's bytes for a store that never existed as SQLite) and the tests
        // of the choice between stores.
        const PINS: &[(&str, &str)] = &[
            (
                "src/held_copy_tests.rs",
                "held_copy_compacted_when_a_store_opens",
            ),
            (
                "src/tests.rs",
                "store_rejects_versions_permissions_and_competing_owners",
            ),
            (
                "src/tests.rs",
                "sqlite_measures_match_the_file_store_and_write_little",
            ),
            (
                "src/tests.rs",
                "a_commit_whose_outcome_is_unknown_stops_the_controller",
            ),
            ("src/tests.rs", "the_selector_picks_the_test_store"),
            ("src/tests.rs", "unknown_deferred_setup"),
            (
                "src/tests.rs",
                "unchanged_commit_detects_wrong_output_times",
            ),
            ("src/tests.rs", "parity_pair"),
            ("src/tests.rs", "every_member"),
            (
                "tests/init_and_run.rs",
                "the_other_kind_of_store_is_refused_unchanged",
            ),
            (
                "tests/init_and_run.rs",
                "two_stores_in_one_directory_are_refused",
            ),
            ("tests/init_and_run.rs", "init_and_run_serve_a_sqlite_store"),
            ("tests/init_and_run.rs", "open_sqlite_for_creation"),
            (
                "tests/init_and_run.rs",
                "readers_leave_a_sqlite_store_unchanged",
            ),
            (
                "tests/init_and_run.rs",
                "damaged_sqlite_stores_are_refused_by_name",
            ),
            (
                "tests/init_and_run.rs",
                "sqlite_requires_the_machine_document_version",
            ),
            (
                "tests/init_and_run.rs",
                "old_file_marker_is_refused_even_with_a_writer",
            ),
            ("tests/init_and_run.rs", "run_refuses_before_opening"),
            ("tests/init_and_run.rs", "the_selector_picks_the_test_store"),
            (
                "tests/kept_archives.rs",
                "members_kept_in_state_json_before_order_278_still_load",
            ),
            ("tests/run_v2/mod.rs", "install_legacy"),
            (
                "tests/serve.rs",
                "records_fallback_uses_serving_snapshot_when_disk_is_unreadable",
            ),
        ];
        // The backends and the store-checks module name the files; tests take its constants.
        const NAMING: &[&str] = &[
            "src/store/file.rs",
            "src/store/sqlite.rs",
            "src/store/checks.rs",
        ];
        fn visit(directory: &Path, files: &mut Vec<PathBuf>) {
            for entry in fs::read_dir(directory).unwrap() {
                let path = entry.unwrap().path();
                if path.is_dir() {
                    visit(&path, files);
                } else if path.extension().is_some_and(|extension| extension == "rs") {
                    files.push(path);
                }
            }
        }
        let root = Path::new(env!("CARGO_MANIFEST_DIR"));
        let mut files = Vec::new();
        visit(&root.join("src"), &mut files);
        visit(&root.join("tests"), &mut files);
        let quoted = ["\"state.json\"", "\"state.db\""];
        let mut faults = Vec::new();
        for path in files {
            let relative = path
                .strip_prefix(root)
                .unwrap()
                .to_str()
                .unwrap()
                .to_owned();
            let name = path.file_name().unwrap().to_str().unwrap();
            let mut test =
                relative.starts_with("tests/") || name == "tests.rs" || name.ends_with("_tests.rs");
            let mut function = String::new();
            for (number, line) in fs::read_to_string(&path).unwrap().lines().enumerate() {
                if [
                    "mod tests {",
                    "mod backend_tests {",
                    "mod certificate_tests {",
                ]
                .iter()
                .any(|module| line.contains(module))
                {
                    test = true;
                }
                if let Some((_, rest)) = line.split_once("fn ")
                    && let Some((named, _)) = rest.split_once(['(', '<'])
                    && named.chars().all(|c| c.is_ascii_alphanumeric() || c == '_')
                {
                    function = named.to_owned();
                }
                let backend_tests = relative == "src/store.rs" && test;
                let at = || format!("{relative}:{} ({function})", number + 1);
                if quoted.iter().any(|literal| line.contains(literal))
                    && !NAMING.contains(&relative.as_str())
                    && !backend_tests
                {
                    faults.push(format!("{} names a store file", at()));
                }
                if test
                    && (line.contains("StoreKind::") || line.contains("Backend::"))
                    && !backend_tests
                    && !PINS.contains(&(relative.as_str(), function.as_str()))
                {
                    faults.push(format!(
                        "{} pins a store kind outside the listed tests",
                        at()
                    ));
                }
            }
        }
        assert!(faults.is_empty(), "{}", faults.join("\n"));
    }
}

#[test]
fn version_two_requires_status_epoch_and_waiting_instruction_stamp() {
    let mut state = State {
        started: true,
        objects: vec![json!({"kind":"Pool","name":"core","status":{"trustDomain":"old.example"}})],
        invocations: vec![json!({"provider_wait":{"intent":{"kind":"provider-call"}}})],
        records: vec![json!({"type":"old"})],
        ..Default::default()
    };
    assert!(check_epoch(&state, 1).unwrap_err().contains("FST-007"));
    let mut bare = state.clone();
    bare.objects[0].as_object_mut().unwrap().remove("status");
    assert!(check_epoch(&bare, 1).unwrap_err().contains("FST-007"));
    check_epoch(&State::default(), 1).unwrap();
    bare.started = false;
    assert!(check_epoch(&bare, 1).unwrap_err().contains("FST-007"));
    bare.objects[0]["status"] = json!({"epoch":1});
    assert!(check_epoch(&bare, 1).unwrap_err().contains("FST-007"));
    state.objects[0]["status"]["epoch"] = json!(1);
    // A valid first match must not hide a later conflicting core Pool.
    let mut conflicting = state.clone();
    let mut other = state.objects[0].clone();
    other["status"]["epoch"] = json!(2);
    conflicting.objects.push(other);
    assert!(
        check_epoch(&conflicting, 1)
            .unwrap_err()
            .contains("FST-007")
    );
    assert!(check_epoch(&state, 1).unwrap_err().contains("MCH-036"));
    state.invocations[0]["provider_wait"]["intent"]["epoch"] = json!(1);
    check_epoch(&state, 1).unwrap();
    assert!(state.records[0].get("epoch").is_none());
    for bad in [json!(0), json!(2), json!("1"), Value::Null] {
        let mut copy = state.clone();
        copy.objects[0]["status"]["epoch"] = bad;
        assert!(check_epoch(&copy, 1).is_err());
    }
    state.invocations[0]["provider_wait"]["intent"]
        .as_object_mut()
        .unwrap()
        .remove("epoch");
    assert!(check_epoch(&state, 1).is_err());
}

// Linux gives a directory made inside a setgid directory the setgid bit; macOS does not,
// so the first test sets the inherited bits itself between mkdir and the helper's fchmod.
#[cfg(test)]
mod exact_directory_tests {
    use super::*;
    use std::os::unix::fs::MetadataExt;

    const SHARED: u32 = 0o2770;

    fn mode(path: &Path) -> u32 {
        fs::symlink_metadata(path).unwrap().mode() & 0o7777
    }

    fn shared_parent() -> tempfile::TempDir {
        let temp = tempfile::tempdir().unwrap();
        fs::set_permissions(temp.path(), fs::Permissions::from_mode(SHARED)).unwrap();
        assert_eq!(mode(temp.path()), SHARED);
        temp
    }

    fn open(path: &Path) -> File {
        OpenOptions::new()
            .read(true)
            .custom_flags(libc::O_DIRECTORY)
            .open(path)
            .unwrap()
    }

    #[test]
    fn inherited_set_id_and_sticky_bits_are_cleared_on_a_new_directory() {
        let temp = tempfile::tempdir().unwrap();
        for inherited in [0o2700, 0o3700, 0o6700] {
            let path = temp.path().join(format!("new-{inherited:o}"));
            let name = CString::new(path.file_name().unwrap().as_encoded_bytes()).unwrap();
            let created = exact_directory_after(&open(temp.path()), &name, 0o700, || {
                fs::set_permissions(&path, fs::Permissions::from_mode(inherited)).unwrap();
                assert_eq!(mode(&path), inherited, "the stand-in for inheritance");
            })
            .unwrap()
            .expect("created now");
            assert_eq!(created.metadata().unwrap().mode() & 0o7777, 0o700);
            assert_eq!(mode(&path), 0o700, "{path:?}");
        }
    }

    // A group member renames the fresh entry away and one of the user's own directories into
    // its name between mkdirat and fchmod: the helper refuses and leaves that directory's mode.
    // A directory another creator fills meanwhile is the same inode and is still set.
    #[test]
    fn a_directory_swapped_in_before_fchmod_is_refused_unchanged() {
        let temp = shared_parent();
        for (case, filled) in [("swapped-full", true), ("swapped-empty", false)] {
            let path = temp.path().join(case);
            let own = temp.path().join(format!("{case}-project"));
            fs::create_dir(&own).unwrap();
            if filled {
                fs::write(own.join("notes"), b"kept").unwrap();
            }
            fs::set_permissions(&own, fs::Permissions::from_mode(SHARED)).unwrap();
            let name = CString::new(case).unwrap();
            let error = exact_directory_after(&open(temp.path()), &name, 0o700, || {
                fs::rename(&path, temp.path().join(format!("{case}-moved"))).unwrap();
                fs::rename(&own, &path).unwrap();
            })
            .unwrap_err();
            let message = error.to_string();
            assert!(
                message.contains("another inode") && message.contains("refused"),
                "{message}"
            );
            assert_eq!(
                mode(&path),
                SHARED,
                "{case}: the swapped-in directory keeps its mode"
            );
        }
        let path = temp.path().join("filled");
        let name = CString::new("filled").unwrap();
        let created = exact_directory_after(&open(temp.path()), &name, 0o700, || {
            fs::write(path.join("written"), b"x").unwrap();
        })
        .unwrap()
        .expect("created now");
        assert_eq!(created.metadata().unwrap().mode() & 0o7777, 0o700);
        assert_eq!(mode(&path), 0o700);
    }

    #[test]
    fn the_helper_sets_the_mode_it_intends_whatever_the_umask_allowed() {
        let temp = tempfile::tempdir().unwrap();
        let path = temp.path().join("group");
        let name = CString::new("group").unwrap();
        // mkdir applies the umask (usually 022, which removes group write); fchmod does not.
        let created = exact_directory_at(&open(temp.path()), &name, 0o770);
        assert!(created.unwrap().is_some());
        assert_eq!(mode(&path), 0o770);
    }

    #[test]
    fn an_existing_directory_is_left_exactly_as_found() {
        let temp = tempfile::tempdir().unwrap();
        let path = temp.path().join("found");
        fs::create_dir(&path).unwrap();
        fs::set_permissions(&path, fs::Permissions::from_mode(0o2700)).unwrap();
        assert!(!exact_directory(&path, 0o700).unwrap());
        assert_eq!(mode(&path), 0o2700);
        let link = temp.path().join("link");
        std::os::unix::fs::symlink(&path, &link).unwrap();
        assert!(!exact_directory(&link, 0o700).unwrap());
        assert!(fs::symlink_metadata(&link).unwrap().is_symlink());
        let error = private_directory(&link).unwrap_err();
        assert!(
            error.contains("symbolic link") && error.contains("0700"),
            "{error}"
        );
    }

    #[test]
    fn missing_ancestors_and_store_directories_under_a_setgid_parent_are_exactly_0700() {
        let temp = shared_parent();
        let nested = temp.path().join("a/b/c");
        exact_directory_all(&nested, 0o700).unwrap();
        for path in [temp.path().join("a"), temp.path().join("a/b"), nested] {
            assert_eq!(mode(&path), 0o700, "{path:?}");
        }
        let store = temp.path().join("store");
        private_directory(&store).unwrap();
        for name in [
            "clients",
            "objects",
            "client-tokens",
            "packages",
            "runs",
            "work",
            "programs",
            "run-groups",
            "http-bridges",
            "providers",
        ] {
            private_directory(&store.join(name)).unwrap();
            assert_eq!(mode(&store.join(name)), 0o700, "{name}");
        }
        assert_eq!(mode(&store), 0o700);
        assert_eq!(mode(temp.path()), SHARED);
    }

    #[test]
    fn files_written_under_a_setgid_parent_stay_0600() {
        let temp = shared_parent();
        atomic_write(temp.path(), "file", b"test").unwrap();
        let file = temp.path().join("file");
        assert!(fs::symlink_metadata(&file).unwrap().is_file());
        assert_eq!(mode(&file), 0o600);
    }

    #[test]
    fn new_private_directories_pass_confirmer_custody() {
        let temp = shared_parent();
        let install = temp.path().join("install");
        let slots = install.join("slots");
        for path in [&install, &slots] {
            private_directory(path).unwrap();
            assert_eq!(mode(path), 0o700, "{path:?}");
        }
        conduit_client::confirmer_key::check_custody_for_test(&install).unwrap();
        // A found directory with an inherited bit is refused, naming the mode.
        fs::set_permissions(&slots, fs::Permissions::from_mode(0o2700)).unwrap();
        let error = conduit_client::confirmer_key::check_custody_for_test(&install)
            .unwrap_err()
            .to_string();
        assert!(error.contains("2700") && error.contains("0700"), "{error}");
        assert_eq!(mode(&slots), 0o2700);
    }
}
