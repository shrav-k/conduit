//! Append-only metadata. A reservation, publication, binding intent and
//! committed ID are distinct exclusive names. A torn transition cannot turn
//! a candidate into an active key, overwrite a receipt or free a slot.
use super::*;
use rustix::fs::{self, Mode, OFlags, RenameFlags};
use rustix::io::Errno;
use std::{
    fs::File,
    io::{Read, Write},
    os::unix::fs::MetadataExt,
    path::Component,
};

const READ: OFlags = OFlags::RDONLY
    .union(OFlags::NOFOLLOW)
    .union(OFlags::CLOEXEC)
    .union(OFlags::NONBLOCK);
const DIR: OFlags = READ.union(OFlags::DIRECTORY);
// Linux can traverse a searchable ancestor without permission to list it.
// The installation still needs an ordinary descriptor for flock and sync.
#[cfg(target_os = "linux")]
const ANCESTOR: OFlags = OFlags::PATH
    .union(OFlags::DIRECTORY)
    .union(OFlags::NOFOLLOW)
    .union(OFlags::CLOEXEC);
#[cfg(not(target_os = "linux"))]
const ANCESTOR: OFlags = DIR;

fn overflow_uid() -> Option<u32> {
    cfg!(target_os = "linux").then(|| {
        std::fs::read_to_string("/proc/sys/kernel/overflowuid")
            .ok()
            .and_then(|s| s.trim().parse().ok())
            .unwrap_or(65534)
    })
}

// Linux reports the same overflow UID for all owners unmapped in the
// caller's user namespace. Even a match to the effective UID proves nothing.
fn overflow_reason(owner: u32, user: u32, overflow: Option<u32>) -> Option<String> {
    if overflow == Some(user) {
        Some(format!(
            "Current UID {user} is the overflow UID. An unmapped process in a user namespace cannot verify ownership. Run the controller with its UID mapped or outside the user namespace."
        ))
    } else if overflow == Some(owner) {
        Some(format!(
            "Owner UID {owner} is untrusted. This is the overflow UID, which can hide an unmapped owner in this user namespace. Run the controller where the path's owner is mapped or choose an installation path owned by the current user."
        ))
    } else {
        None
    }
}

fn unsafe_directory(path: &Path, reason: impl Into<String>) -> Error {
    Error::UnsafeDirectory {
        path: path.into(),
        reason: reason.into(),
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Directory {
    Ancestor,
    Private,
    #[cfg(any(test, all(target_os = "macos", target_arch = "aarch64")))]
    Bin,
}

pub(super) fn check_directory(
    path: &Path,
    owner: u32,
    user: u32,
    mode: u32,
    kind: Directory,
    overflow: Option<u32>,
) -> Result<()> {
    if let Some(reason) = overflow_reason(owner, user, overflow) {
        return Err(unsafe_directory(path, reason));
    }
    let mode = mode & 0o7777;
    if kind == Directory::Private {
        if owner != user {
            return Err(unsafe_directory(
                path,
                format!(
                    "Owner UID {owner} differs from the current user. Use a directory owned by UID {user}."
                ),
            ));
        }
        if mode != 0o700 {
            return Err(unsafe_directory(
                path,
                format!("Mode is {mode:04o}. Restore mode 0700."),
            ));
        }
    } else {
        if owner != 0 && owner != user {
            return Err(unsafe_directory(
                path,
                format!(
                    "Owner UID {owner} is untrusted. Use a directory owned by root or UID {user}."
                ),
            ));
        }
        let sticky_root = kind == Directory::Ancestor && owner == 0 && mode & 0o1000 != 0;
        if mode & 0o022 != 0 && !sticky_root {
            return Err(unsafe_directory(
                path,
                format!(
                    "Mode {mode:04o} permits group or world writes. Remove those write permissions."
                ),
            ));
        }
    }
    Ok(())
}

fn verify_directory(dir: &File, path: &Path, kind: Directory) -> Result<()> {
    let m = dir.metadata().map_err(|e| {
        unsafe_directory(
            path,
            format!("Cannot read directory metadata ({e}). Check access."),
        )
    })?;
    check_directory(
        path,
        m.uid(),
        rustix::process::geteuid().as_raw(),
        m.mode(),
        kind,
        overflow_uid(),
    )
}

fn directory_open_error(parent: &File, name: &std::ffi::OsStr, path: &Path, error: Errno) -> Error {
    // O_DIRECTORY with O_NOFOLLOW can report ENOTDIR for a symlink.
    // Inspect the name only to explain a refusal, never to authorize access.
    if error == Errno::LOOP
        || (error == Errno::NOTDIR
            && fs::statat(parent, name, fs::AtFlags::SYMLINK_NOFOLLOW)
                .is_ok_and(|s| fs::FileType::from_raw_mode(s.st_mode) == fs::FileType::Symlink))
    {
        unsafe_directory(path, "Symlinks are forbidden. Use the real directory.")
    } else {
        unsafe_directory(
            path,
            format!("Cannot open as a directory ({error}). Check the path and access permissions."),
        )
    }
}

pub(super) fn unsafe_file(path: &Path, reason: impl Into<String>) -> Error {
    Error::UnsafeFile {
        path: path.into(),
        reason: reason.into(),
    }
}

fn file_open_error(path: &Path, error: Errno) -> Error {
    if error == Errno::LOOP {
        unsafe_file(path, "Symlinks are forbidden. Use the original file.")
    } else {
        unsafe_file(
            path,
            format!("Cannot open the file ({error}). Check the path and permissions."),
        )
    }
}

fn checked_file(file: File, path: &Path, private: bool) -> Result<File> {
    let m = file.metadata().map_err(|e| {
        unsafe_file(
            path,
            format!("Cannot read file attributes ({e}). Check access."),
        )
    })?;
    let user = rustix::process::geteuid().as_raw();
    let owner = m.uid();
    let mode = m.mode() & 0o7777;
    let reason = if let Some(reason) = overflow_reason(owner, user, overflow_uid()) {
        reason
    } else if !m.is_file() {
        "Expected a regular file. Restore the original file.".into()
    } else if m.nlink() != 1 {
        format!(
            "Expected one hard link, found {}. Check the original file.",
            m.nlink()
        )
    } else if private && owner != user {
        format!(
            "Owner UID {owner} differs from the current user. Use metadata owned by UID {user}."
        )
    } else if private && mode != 0o600 {
        format!("Metadata mode is {mode:04o}. Restore mode 0600.")
    } else if private {
        return Ok(file);
    } else if owner != 0 && owner != user {
        format!("Owner UID {owner} is untrusted. Restore the signer owned by root or UID {user}.")
    } else {
        check_signer_mode(path, mode)?;
        if m.len() <= 16 * 1024 * 1024 {
            return Ok(file);
        }
        "Signer exceeds 16 MiB. Restore the pinned executable.".into()
    };
    Err(unsafe_file(path, reason))
}

pub(super) fn check_signer_mode(path: &Path, mode: u32) -> Result<()> {
    let reason = if mode & 0o7000 != 0 {
        format!("Signer mode {mode:04o} has special bits set. Remove those bits.")
    } else if mode & 0o022 != 0 {
        format!(
            "Signer mode {mode:04o} permits group or world writes. Remove those write permissions."
        )
    } else if mode & 0o100 == 0 {
        format!(
            "Signer mode {mode:04o} lacks owner execute permission. Restore the pinned executable."
        )
    } else {
        return Ok(());
    };
    Err(unsafe_file(path, reason))
}

pub(crate) struct Store {
    path: PathBuf,
    pub(super) root: File,
    #[cfg(all(target_os = "macos", target_arch = "aarch64"))]
    pub slots: File,
}

impl Drop for Store {
    fn drop(&mut self) {
        // Release at the end of the exchange even if a concurrent spawn
        // briefly holds a duplicate before closing descriptors on exec.
        let _ = fs2::FileExt::unlock(&self.root);
    }
}

#[derive(Serialize, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
struct Binding {
    candidate: Stored,
    key_id: String,
    class: String,
}

fn name(prefix: &str, reference: &str) -> Result<String> {
    if !id(reference) {
        return Err(Error::Binding);
    }
    Ok(format!(
        "{prefix}-{}",
        challenge::hash(reference.as_bytes())
    ))
}
fn sync(file: &File) -> Result<()> {
    #[cfg(target_os = "macos")]
    return fs::fcntl_fullfsync(file).map_err(|_| Error::Uncertain);
    #[cfg(not(target_os = "macos"))]
    file.sync_all().map_err(|_| Error::Uncertain)
}

impl Store {
    pub(crate) fn private_directory(path: &Path) -> Result<File> {
        Self::private_directory_from(Path::new("/"), path)
    }

    #[cfg(test)]
    pub(crate) fn fixture_directory(base: &Path, path: &Path) -> Result<File> {
        Self::private_directory_from(base, base)?;
        Self::private_directory_from(base, path)
    }

    fn private_directory_from(base: &Path, path: &Path) -> Result<File> {
        let relative = path
            .strip_prefix(base)
            .map_err(|_| unsafe_directory(path, "Use an absolute installation path."))?;
        let mut location = base.to_owned();
        let mut parts = relative.components().peekable();
        let flags = |last| if last { DIR } else { ANCESTOR };
        let mut root = File::from(
            fs::open(base, flags(parts.peek().is_none()), Mode::empty()).map_err(|e| {
                unsafe_directory(
                    base,
                    format!("Cannot open the root directory ({e}). Check access."),
                )
            })?,
        );
        while let Some(part) = parts.next() {
            verify_directory(&root, &location, Directory::Ancestor)?;
            location.push(part);
            let Component::Normal(name) = part else {
                return Err(unsafe_directory(
                    &location,
                    "Parent traversal is forbidden. Use the direct installation path.",
                ));
            };
            root = fs::openat(&root, name, flags(parts.peek().is_none()), Mode::empty())
                .map_err(|e| directory_open_error(&root, name, &location, e))?
                .into();
        }
        verify_directory(&root, &location, Directory::Private)?;
        Ok(root)
    }

    pub(super) fn open(path: &Path) -> Result<Self> {
        Self::open_from(Path::new("/"), path)
    }

    pub(super) fn open_from(base: &Path, path: &Path) -> Result<Self> {
        let root = Self::private_directory_from(base, path)?;
        // A fresh open description per call, held through signature verification.
        fs2::FileExt::try_lock_exclusive(&root).map_err(|_| Error::Busy)?;
        let slots_path = path.join("slots");
        let slots = fs::openat(&root, "slots", DIR, Mode::empty())
            .map_err(|e| directory_open_error(&root, "slots".as_ref(), &slots_path, e))?
            .into();
        verify_directory(&slots, &slots_path, Directory::Private)?;
        Ok(Self {
            path: path.to_owned(),
            root,
            #[cfg(all(target_os = "macos", target_arch = "aarch64"))]
            slots,
        })
    }

    #[cfg(any(test, all(target_os = "macos", target_arch = "aarch64")))]
    pub(super) fn executable(&self) -> Result<(PathBuf, File)> {
        let path = self.path.join("bin");
        let bin = fs::openat(&self.root, "bin", ANCESTOR, Mode::empty()).map_err(|e| {
            if e == Errno::NOENT {
                Error::MissingSigner(path.clone())
            } else {
                directory_open_error(&self.root, "bin".as_ref(), &path, e)
            }
        })?;
        let bin = File::from(bin);
        verify_directory(&bin, &path, Directory::Bin)?;
        let path = path.join("signer-mac");
        let file = fs::openat(&bin, "signer-mac", READ, Mode::empty()).map_err(|e| {
            if e == Errno::NOENT {
                Error::MissingSigner(path.clone())
            } else {
                file_open_error(&path, e)
            }
        })?;
        let file = checked_file(file.into(), &path, false)?;
        Ok((path, file))
    }

    fn write(&self, name: &str, value: &impl Serialize) -> Result<()> {
        Self::publish_metadata(&self.root, &self.path, name, value)
    }

    pub(crate) fn publish_metadata(
        root: &File,
        directory: &Path,
        name: &str,
        value: &impl Serialize,
    ) -> Result<()> {
        let data = challenge::canonical(value)?;
        Self::write_exclusive(root, directory, name, |mut file| {
            file.write_all(&data).map_err(|_| Error::Uncertain)?;
            sync(&file)
        })
    }

    pub(super) fn write_exclusive(
        root: &File,
        directory: &Path,
        name: &str,
        write: impl FnOnce(File) -> Result<()>,
    ) -> Result<()> {
        let temp = format!(".pending-{}", signer::random()?);
        let fd = fs::openat(
            root,
            &temp,
            OFlags::WRONLY | OFlags::CREATE | OFlags::EXCL | OFlags::NOFOLLOW | OFlags::CLOEXEC,
            Mode::RUSR | Mode::WUSR,
        )
        .map_err(|_| Error::Uncertain)?;
        let publish = || {
            write(checked_file(fd.into(), &directory.join(&temp), true)?)?;
            fs::renameat_with(root, &temp, root, name, RenameFlags::NOREPLACE).map_err(|e| {
                if e == Errno::EXIST {
                    Error::Exists
                } else {
                    Error::Uncertain
                }
            })
        };
        if let Err(e) = publish() {
            fs::unlinkat(root, &temp, fs::AtFlags::empty()).map_err(|_| Error::Uncertain)?;
            return Err(e);
        }
        sync(root)
    }

    fn load<T: serde::de::DeserializeOwned>(&self, name: &str) -> Result<T> {
        Self::read_metadata(&self.root, &self.path, name)
    }

    pub(crate) fn read_metadata<T: serde::de::DeserializeOwned>(
        root: &File,
        directory: &Path,
        name: &str,
    ) -> Result<T> {
        let path = directory.join(name);
        let fd = fs::openat(root, name, READ, Mode::empty()).map_err(|e| {
            if e == Errno::NOENT {
                Error::Missing
            } else {
                file_open_error(&path, e)
            }
        })?;
        let file = checked_file(fd.into(), &path, true)?;
        let mut bytes = Vec::new();
        file.take(16385).read_to_end(&mut bytes).map_err(|e| {
            unsafe_file(&path, format!("Cannot read metadata ({e}). Check access."))
        })?;
        if bytes.len() > 16384 {
            return Err(unsafe_file(
                &path,
                "Metadata exceeds 16 KiB. Check the original installation.",
            ));
        }
        // A decoder error can contain protected metadata. Report only the cause.
        serde_json::from_slice(&bytes).map_err(|_| {
            unsafe_file(
                &path,
                "Invalid metadata format. Check the original installation.",
            )
        })
    }

    pub(super) fn prepare(who: &Identity, pending: &str) -> Result<Stored> {
        if !id(pending) {
            return Err(Error::Binding);
        }
        Ok(Stored {
            identity: who.clone(),
            pending: pending.into(),
            slot: signer::random()?,
            kind: "device-p256".into(),
            public_key: String::new(),
        })
    }
    #[cfg(any(test, all(target_os = "macos", target_arch = "aarch64")))]
    pub(super) fn reserve(&self, c: &Stored) -> Result<()> {
        self.write(&name("reserved", &c.pending)?, c)
    }
    pub(super) fn publish(&self, c: &Stored) -> Result<()> {
        self.write(&name("candidate", &c.pending)?, c)
    }
    fn candidate(&self, who: &Identity, pending: &str) -> Result<Stored> {
        let reservation = name("reserved", pending)?;
        let mut r: Stored = self.load(&reservation)?;
        let c: Stored = self.load(&name("candidate", pending)?).map_err(|e| {
            if e == Error::Missing {
                Error::Uncertain
            } else {
                e
            }
        })?;
        if !r.public_key.is_empty() {
            return Err(unsafe_file(
                &self.path.join(reservation),
                "A reservation already contains a public key. Reconcile the original candidate.",
            ));
        }
        r.public_key.clone_from(&c.public_key);
        if c != r
            || c.pending != pending
            || &c.identity != who
            || c.kind != "device-p256"
            || c.slot.len() != 32
            || !c
                .slot
                .bytes()
                .all(|b| b.is_ascii_digit() || matches!(b, b'a'..=b'f'))
            || signer::point(&c.public_key).is_err()
        {
            return Err(Error::Binding);
        }
        Ok(c)
    }

    pub(super) fn pending(&self, who: &Identity, pending: &str) -> Result<Stored> {
        let c = self.candidate(who, pending)?;
        match self.load::<Binding>(&name("bound", pending)?) {
            Err(Error::Missing) => Ok(c),
            Ok(_) => Err(Error::Exists),
            Err(e) => Err(e),
        }
    }

    pub(super) fn bind(&self, r: Receipt<'_>) -> Result<()> {
        let c = self.candidate(r.identity, r.pending)?;
        if c.public_key != r.public_key || c.kind != r.kind || r.class != "hardware-claimed" {
            return Err(Error::Binding);
        }
        let target = name("active", r.key_id)?;
        match self.load::<Binding>(&target) {
            Err(Error::Missing) => {}
            Ok(_) => return Err(Error::Exists),
            Err(e) => return Err(e),
        }
        let binding = Binding {
            candidate: c,
            key_id: r.key_id.into(),
            class: r.class.into(),
        };
        // After interruption between these writes, only the identical committed
        // receipt can complete the intent. Never repeat enrollment or overwrite.
        let intent = name("bound", r.pending)?;
        match self.load::<Binding>(&intent) {
            Err(Error::Missing) => self.write(&intent, &binding)?,
            Ok(previous) if previous == binding => {}
            Ok(_) => return Err(Error::Exists),
            Err(e) => return Err(e),
        }
        self.write(&target, &binding)
    }
    pub(super) fn active(&self, who: &Identity, key_id: &str) -> Result<Stored> {
        let binding: Binding = self.load(&name("active", key_id)?)?;
        let c = &binding.candidate;
        let intent: Binding = self.load(&name("bound", &c.pending)?)?;
        if binding != intent
            || binding.key_id != key_id
            || binding.class != "hardware-claimed"
            || self.candidate(who, &c.pending)? != *c
        {
            return Err(Error::Binding);
        }
        Ok(binding.candidate)
    }
}
