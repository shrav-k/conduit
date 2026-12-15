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

fn checked(file: File, mode: u32, owner_only: bool) -> Result<File> {
    let m = file.metadata().map_err(|_| Error::Unsafe)?;
    let uid = rustix::process::geteuid().as_raw();
    if (m.uid() != uid && (owner_only || m.uid() != 0))
        || (owner_only && m.mode() & 0o7777 != mode)
        || m.mode() & (if m.is_dir() { 0o022 } else { 0o7022 }) != 0
        || (!m.is_dir() && (!m.is_file() || m.nlink() != 1))
    {
        return Err(Error::Unsafe);
    }
    Ok(file)
}

fn dir(parent: &File, name: &std::ffi::OsStr, private: bool) -> Result<File> {
    let sub = fs::openat(parent, name, DIR, Mode::empty()).map_err(|_| Error::Unsafe)?;
    checked(sub.into(), 0o700, private)
}

pub(super) struct Store {
    root: File,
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
    pub(super) fn private_directory(path: &Path) -> Result<File> {
        if !path.is_absolute() {
            return Err(Error::UnsafeDirectory(path.into()));
        }
        let mut location = PathBuf::from("/");
        let mut root =
            File::open(&location).map_err(|_| Error::UnsafeDirectory(location.clone()))?;
        for part in path.components().skip(1) {
            location.push(part);
            let Component::Normal(n) = part else {
                return Err(Error::UnsafeDirectory(location));
            };
            root = dir(&root, n, false).map_err(|_| Error::UnsafeDirectory(location.clone()))?;
        }
        checked(root, 0o700, true).map_err(|_| Error::UnsafeDirectory(location))
    }

    pub fn open(path: &Path) -> Result<Self> {
        let root = Self::private_directory(path)?;
        // A fresh open description per call, held through signature verification.
        fs2::FileExt::try_lock_exclusive(&root).map_err(|_| Error::Busy)?;
        #[cfg(all(target_os = "macos", target_arch = "aarch64"))]
        let slots = dir(&root, "slots".as_ref(), true)
            .map_err(|_| Error::UnsafeDirectory(path.join("slots")))?;
        Ok(Self {
            root,
            #[cfg(all(target_os = "macos", target_arch = "aarch64"))]
            slots,
        })
    }

    #[cfg(all(target_os = "macos", target_arch = "aarch64"))]
    pub fn executable(&self) -> Result<File> {
        let reason = |e| {
            if e == Errno::NOENT {
                Error::MissingSigner
            } else {
                Error::Unsafe
            }
        };
        let bin = fs::openat(&self.root, "bin", DIR, Mode::empty()).map_err(|e| {
            if e == Errno::NOENT {
                Error::MissingSigner
            } else {
                Error::UnsafeDirectory("bin".into())
            }
        })?;
        let bin =
            checked(bin.into(), 0, false).map_err(|_| Error::UnsafeDirectory("bin".into()))?;
        let file = fs::openat(&bin, "signer-mac", READ, Mode::empty()).map_err(reason)?;
        let file = checked(file.into(), 0, false)?;
        let meta = file.metadata().map_err(|_| Error::Unsafe)?;
        if !meta.is_file() || meta.mode() & 0o100 == 0 || meta.len() > 16 * 1024 * 1024 {
            return Err(Error::Unsafe);
        }
        Ok(file)
    }

    fn write(&self, name: &str, value: &impl Serialize) -> Result<()> {
        let data = challenge::canonical(value)?;
        self.write_exclusive(name, |mut file| {
            file.write_all(&data).map_err(|_| Error::Uncertain)?;
            sync(&file)
        })
    }

    pub(super) fn write_exclusive(
        &self,
        name: &str,
        write: impl FnOnce(File) -> Result<()>,
    ) -> Result<()> {
        let temp = format!(".pending-{}", signer::random()?);
        let fd = fs::openat(
            &self.root,
            &temp,
            OFlags::WRONLY | OFlags::CREATE | OFlags::EXCL | OFlags::NOFOLLOW | OFlags::CLOEXEC,
            Mode::RUSR | Mode::WUSR,
        )
        .map_err(|_| Error::Uncertain)?;
        let publish = || {
            write(checked(fd.into(), 0o600, true)?)?;
            fs::renameat_with(&self.root, &temp, &self.root, name, RenameFlags::NOREPLACE).map_err(
                |e| {
                    if e == Errno::EXIST {
                        Error::Exists
                    } else {
                        Error::Uncertain
                    }
                },
            )
        };
        if let Err(e) = publish() {
            fs::unlinkat(&self.root, &temp, fs::AtFlags::empty()).map_err(|_| Error::Uncertain)?;
            return Err(e);
        }
        sync(&self.root)
    }

    fn load<T: serde::de::DeserializeOwned>(&self, name: &str) -> Result<T> {
        let fd = fs::openat(&self.root, name, READ, Mode::empty()).map_err(|e| {
            if e == Errno::NOENT {
                Error::Missing
            } else {
                Error::Unsafe
            }
        })?;
        let file = checked(fd.into(), 0o600, true)?;
        let mut bytes = Vec::new();
        file.take(16385)
            .read_to_end(&mut bytes)
            .map_err(|_| Error::Unsafe)?;
        if bytes.len() > 16384 {
            return Err(Error::Unsafe);
        }
        serde_json::from_slice(&bytes).map_err(|_| Error::Unsafe)
    }

    pub fn prepare(who: &Identity, pending: &str) -> Result<Stored> {
        if !id(pending) {
            return Err(Error::Binding);
        }
        Ok(Stored {
            identity: who.clone(),
            pending: pending.into(),
            slot: signer::random()?,
            kind: "device-key".into(),
            public_key: String::new(),
        })
    }
    #[cfg(any(test, all(target_os = "macos", target_arch = "aarch64")))]
    pub fn reserve(&self, c: &Stored) -> Result<()> {
        self.write(&name("reserved", &c.pending)?, c)
    }
    pub fn publish(&self, c: &Stored) -> Result<()> {
        self.write(&name("candidate", &c.pending)?, c)
    }
    fn candidate(&self, who: &Identity, pending: &str) -> Result<Stored> {
        let mut r: Stored = self.load(&name("reserved", pending)?)?;
        let c: Stored = self.load(&name("candidate", pending)?).map_err(|e| {
            if e == Error::Missing {
                Error::Uncertain
            } else {
                e
            }
        })?;
        if !r.public_key.is_empty() {
            return Err(Error::Unsafe);
        }
        r.public_key.clone_from(&c.public_key);
        if c != r
            || c.pending != pending
            || &c.identity != who
            || c.kind != "device-key"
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

    pub fn pending(&self, who: &Identity, pending: &str) -> Result<Stored> {
        let c = self.candidate(who, pending)?;
        match self.load::<Binding>(&name("bound", pending)?) {
            Err(Error::Missing) => Ok(c),
            Ok(_) => Err(Error::Exists),
            Err(e) => Err(e),
        }
    }

    pub fn bind(&self, r: Receipt<'_>) -> Result<()> {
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
    pub fn active(&self, who: &Identity, key_id: &str) -> Result<Stored> {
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
