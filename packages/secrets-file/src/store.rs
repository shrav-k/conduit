//! All names below are relative to the descriptor passed at exec.
use crate::MAX_VALUE_BYTES;
use rustix::fs::{AtFlags, Mode, OFlags, openat, renameat, statat, unlinkat};
use std::{
    fs::File,
    io::{Read, Write},
    os::unix::fs::MetadataExt,
};
use zeroize::Zeroizing;
type Checked<T> = Result<T, &'static str>;
const FLAGS: OFlags = OFlags::NOFOLLOW
    .union(OFlags::NONBLOCK)
    .union(OFlags::CLOEXEC);
const DETACHED: &str = "SEC-006: file was replaced during open";
const UNSAFE: &str = "SEC-006: file permissions, ownership, links or ACL are unsafe";
const LARGE: &str = "SEC-006: secret file exceeds the size bound";
const WRITE: &str =
    "SEC-006: replacement could not be prepared. Check the directory and file permissions";
const LOCK_GONE: &str = "SEC-006: replacement could not be prepared: creating the lock file failed with ENOENT on every bounded retry. Check that the private directory still exists";
/// Lock-file create attempts, and the pause before the first retry (doubled each time).
const LOCK_ATTEMPTS: u32 = 6;
const LOCK_PAUSE: std::time::Duration = std::time::Duration::from_millis(1);

pub(crate) fn valid(entry: &str) -> bool {
    (1..=127).contains(&entry.len())
        && entry.as_bytes()[0].is_ascii_alphanumeric()
        && entry
            .bytes()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || matches!(c, b'_' | b'-'))
}

pub(crate) fn directory(dir: &File) -> Checked<()> {
    let m = dir.metadata().map_err(|_| UNSAFE)?;
    if !m.is_dir()
        || m.uid() != rustix::process::geteuid().as_raw()
        || m.mode() & 0o7777 != 0o700
        || !private_acl(dir)
    {
        return Err(UNSAFE);
    }
    Ok(())
}

// Check the open object. Refuse extended ACLs, including inherited defaults.
#[cfg(target_os = "linux")]
fn private_acl(file: &std::fs::File) -> bool {
    use std::os::fd::AsRawFd;
    [c"system.posix_acl_access", c"system.posix_acl_default"]
        .iter()
        .all(|name| {
            // SAFETY: a zero-size query writes no bytes.
            (unsafe { libc::fgetxattr(file.as_raw_fd(), name.as_ptr(), std::ptr::null_mut(), 0) })
                == -1
                && matches!(
                    std::io::Error::last_os_error().raw_os_error(),
                    Some(libc::ENODATA | libc::ENOTSUP)
                )
        })
}

#[cfg(target_os = "macos")]
fn private_acl(file: &std::fs::File) -> bool {
    use std::{ffi::c_void, os::fd::AsRawFd};
    unsafe extern "C" {
        fn acl_get_fd_np(fd: i32, kind: i32) -> *mut c_void;
        fn acl_get_entry(acl: *mut c_void, index: i32, entry: *mut *mut c_void) -> i32;
        fn acl_free(acl: *mut c_void) -> i32;
    }
    // SAFETY: the descriptor stays open. Release the returned ACL exactly once.
    unsafe {
        let acl = acl_get_fd_np(file.as_raw_fd(), 0x100); // ACL_TYPE_EXTENDED
        if acl.is_null() {
            return std::io::Error::last_os_error().raw_os_error() == Some(libc::ENOENT);
        }
        let mut entry = std::ptr::null_mut();
        let empty = acl_get_entry(acl, 0, &mut entry) == -1
            && std::io::Error::last_os_error().raw_os_error() == Some(libc::EINVAL);
        acl_free(acl);
        empty
    }
}

#[cfg(not(any(target_os = "linux", target_os = "macos")))]
fn private_acl(_: &std::fs::File) -> bool {
    false
}

fn verify(file: &File) -> Checked<std::fs::Metadata> {
    verify_for(file, rustix::process::geteuid().as_raw())
}

fn verify_for(file: &File, service: u32) -> Checked<std::fs::Metadata> {
    let m = file.metadata().map_err(|_| UNSAFE)?;
    if !m.is_file() {
        return Err("SEC-006: not a regular file");
    }
    if m.nlink() == 0 {
        return Err(DETACHED);
    }
    if m.nlink() != 1
        || m.uid() != service
        || m.mode() & 0o7077 != 0
        || m.mode() & 0o400 == 0
        || !private_acl(file)
    {
        return Err(UNSAFE);
    }
    Ok(m)
}

fn exact_name(dir: &File, name: &str) -> Checked<()> {
    // Also reject an existing spelling alias on case-insensitive filesystems.
    let mut names = rustix::fs::Dir::read_from(dir).map_err(|_| UNSAFE)?;
    if names.any(|e| e.is_ok_and(|e| e.file_name().to_bytes() == name.as_bytes())) {
        Ok(())
    } else {
        Err(UNSAFE)
    }
}

fn open(dir: &File, name: &str) -> Checked<Option<File>> {
    use rustix::io::Errno;
    match openat(dir, name, FLAGS | OFlags::RDONLY, Mode::empty()) {
        Ok(fd) => {
            exact_name(dir, name)?;
            let file = File::from(fd);
            verify(&file)?;
            Ok(Some(file))
        }
        Err(Errno::NOENT) => Ok(None),
        Err(Errno::LOOP) => Err("SEC-006: secret file is a symbolic link"),
        Err(_) => Err("SEC-006: secret file is unreadable"),
    }
}

pub(crate) fn read(dir: &File, name: &str) -> Checked<String> {
    if !valid(name) {
        return Err(UNSAFE);
    }
    // An atomic replacement can detach the old inode between open and fstat.
    let file = open(dir, name)
        .or_else(|e| {
            if e == DETACHED {
                open(dir, name)
            } else {
                Err(e)
            }
        })?
        .ok_or("SEC-006: secret file is missing")?;
    let size = file.metadata().map_err(|_| UNSAFE)?.len();
    read_bytes(file, size)
}

fn read_bytes(file: File, size: u64) -> Checked<String> {
    if size > MAX_VALUE_BYTES as u64 {
        return Err(LARGE);
    }
    let mut bytes = Zeroizing::new(Vec::with_capacity(MAX_VALUE_BYTES + 1));
    file.take((MAX_VALUE_BYTES + 1) as u64)
        .read_to_end(&mut bytes)
        .map_err(|_| "SEC-006: secret file is unreadable")?;
    if bytes.len() > MAX_VALUE_BYTES {
        return Err(LARGE);
    }
    std::str::from_utf8(&bytes)
        .map(str::to_owned)
        .map_err(|_| "SEC-006: secret file is not valid UTF-8")
}

fn named(dir: &File, name: &str, file: &File) -> Checked<()> {
    let m = verify(file)?;
    let s = statat(dir, name, AtFlags::SYMLINK_NOFOLLOW).map_err(|_| UNSAFE)?;
    #[allow(clippy::unnecessary_cast)] // dev_t differs between Darwin and Linux.
    if (m.dev(), m.ino()) != (s.st_dev as u64, s.st_ino as u64) {
        return Err(UNSAFE);
    }
    Ok(())
}

// macOS can answer an O_CREAT open with ENOENT while another process creates the same
// name. Retry only that error, a bounded number of times; any other error fails at once.
fn create_lock(
    mut create: impl FnMut() -> rustix::io::Result<rustix::fd::OwnedFd>,
) -> Checked<File> {
    use rustix::io::Errno;
    let mut pause = LOCK_PAUSE;
    for _ in 1..LOCK_ATTEMPTS {
        match create() {
            Err(Errno::NOENT) => {
                std::thread::sleep(pause);
                pause *= 2;
            }
            other => return other.map(File::from).map_err(|_| WRITE),
        }
    }
    create().map(File::from).map_err(|e| match e {
        Errno::NOENT => LOCK_GONE,
        _ => WRITE,
    })
}

#[derive(Debug, PartialEq)]
pub(crate) enum Replacement {
    Done,
    Failed(&'static str),
    Unknown,
}
#[derive(Clone, Copy, PartialEq, Debug)]
pub(crate) enum Stage {
    Write,
    FileSync,
    Rename,
    DirectorySync,
}

pub(crate) fn replace(
    dir: &File,
    entry: &str,
    value: &str,
    step: impl Fn(Stage) -> std::io::Result<()>,
) -> Replacement {
    use Replacement::*;
    if !valid(entry) || value.len() > MAX_VALUE_BYTES {
        return Failed("SEC-006: invalid entry or value exceeds the size bound");
    }
    let lock_name = format!(".{entry}.lock");
    let tmp = format!(".{entry}.tmp");
    let prepare = || -> Checked<_> {
        let lock = create_lock(|| {
            openat(
                dir,
                &lock_name,
                FLAGS | OFlags::RDWR | OFlags::CREATE,
                Mode::RUSR | Mode::WUSR,
            )
        })?;
        verify(&lock)?;
        exact_name(dir, &lock_name)?;
        lock.lock().map_err(|_| WRITE)?;
        named(dir, &lock_name, &lock)?;
        let previous = open(dir, entry)?;
        if let Some(old) = open(dir, &tmp)? {
            if verify(&old)?.mode() & 0o7777 != 0o600 {
                return Err(UNSAFE);
            }
            named(dir, &tmp, &old)?;
            unlinkat(dir, &tmp, AtFlags::empty()).map_err(|_| WRITE)?;
        }
        let file = File::from(
            openat(
                dir,
                &tmp,
                FLAGS | OFlags::WRONLY | OFlags::CREATE | OFlags::EXCL,
                Mode::RUSR | Mode::WUSR,
            )
            .map_err(|_| WRITE)?,
        );
        Ok((lock, previous, file))
    };
    let (_lock, previous, mut file) = match prepare() {
        Ok(files) => files,
        Err(e) => return Failed(e),
    };
    let mut write = || -> Checked<()> {
        if verify(&file)?.mode() & 0o7777 != 0o600 {
            return Err(UNSAFE);
        }
        step(Stage::Write)
            .and_then(|_| file.write_all(value.as_bytes()))
            .map_err(|_| WRITE)?;
        step(Stage::FileSync)
            .and_then(|_| file.sync_all())
            .map_err(|_| WRITE)?;
        step(Stage::Rename).map_err(|_| WRITE)?;
        directory(dir)?;
        named(dir, &tmp, &file)?;
        match previous.as_ref() {
            Some(old) => named(dir, entry, old)?,
            None if open(dir, entry)?.is_some() => return Err(UNSAFE),
            None => (),
        }
        Ok(())
    };
    if let Err(e) = write() {
        if named(dir, &tmp, &file).is_ok() {
            let _ = unlinkat(dir, &tmp, AtFlags::empty());
        }
        return Failed(e);
    }
    if renameat(dir, &tmp, dir, entry).is_err() {
        // Never remove a name whose identity we can no longer prove.
        if named(dir, &tmp, &file).is_ok() {
            let _ = unlinkat(dir, &tmp, AtFlags::empty());
        }
        return Unknown;
    }
    if step(Stage::DirectorySync)
        .and_then(|_| dir.sync_all())
        .is_err()
    {
        return Unknown;
    }
    Done
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{
        fs,
        os::unix::fs::{PermissionsExt, symlink},
    };

    fn fixture() -> (tempfile::TempDir, File) {
        let d = tempfile::tempdir().unwrap();
        fs::set_permissions(d.path(), fs::Permissions::from_mode(0o700)).unwrap();
        let dir = File::open(d.path()).unwrap();
        assert_eq!(
            replace(&dir, "entry", "before", |_| Ok(())),
            Replacement::Done
        );
        (d, dir)
    }

    #[test]
    fn failures_before_and_after_rename_and_leftovers() {
        let (d, dir) = fixture();
        let tmp = d.path().join(".entry.tmp");
        for fault in [
            Stage::Write,
            Stage::FileSync,
            Stage::Rename,
            Stage::DirectorySync,
        ] {
            fs::write(&tmp, "interrupted").unwrap();
            fs::set_permissions(&tmp, fs::Permissions::from_mode(0o600)).unwrap();
            let result = replace(&dir, "entry", "after", |stage| {
                if fault == stage {
                    Err(std::io::Error::from_raw_os_error(libc::EROFS))
                } else {
                    Ok(())
                }
            });
            if fault == Stage::DirectorySync {
                assert_eq!(result, Replacement::Unknown);
                assert_eq!(read(&dir, "entry").unwrap(), "after");
            } else {
                assert!(matches!(result, Replacement::Failed(_)));
                assert_eq!(read(&dir, "entry").unwrap(), "before");
            }
            assert!(!tmp.exists());
        }
        symlink("entry", &tmp).unwrap();
        assert!(matches!(
            replace(&dir, "entry", "wrong", |_| Ok(())),
            Replacement::Failed(_)
        ));
        assert!(tmp.is_symlink());
        assert_eq!(read(&dir, "entry").unwrap(), "after");
    }

    #[test]
    fn target_and_temporary_substitution_do_not_clobber_other_names() {
        for name in ["entry", ".entry.tmp"] {
            let (d, dir) = fixture();
            let victim = d.path().join(name);
            let result = replace(&dir, "entry", "new", |stage| {
                if stage == Stage::Rename {
                    fs::rename(&victim, d.path().join("saved"))?;
                    symlink("saved", &victim)?;
                }
                Ok(())
            });
            assert!(matches!(result, Replacement::Failed(_)));
            assert!(victim.is_symlink());
            assert_eq!(
                fs::read(
                    d.path()
                        .join(if name == "entry" { "saved" } else { "entry" })
                )
                .unwrap(),
                b"before"
            );
        }
    }

    #[test]
    fn growth_after_stat_and_mode_changes_fail_closed() {
        let (d, dir) = fixture();
        let file = open(&dir, "entry").unwrap().unwrap();
        assert!(verify_for(&file, file.metadata().unwrap().uid() ^ 1).is_err());
        let len = file.metadata().unwrap().len();
        fs::write(d.path().join("entry"), vec![0; MAX_VALUE_BYTES + 1]).unwrap();
        assert_eq!(read_bytes(file, len), Err(LARGE));
        fs::set_permissions(d.path(), fs::Permissions::from_mode(0o750)).unwrap();
        assert!(directory(&dir).is_err());
    }

    #[test]
    fn reader_and_two_writers_see_only_complete_values() {
        let (_d, dir) = fixture();
        let values = ["a".repeat(MAX_VALUE_BYTES), "λ".repeat(MAX_VALUE_BYTES / 2)];
        std::thread::scope(|scope| {
            for value in &values {
                scope.spawn(|| {
                    for _ in 0..20 {
                        assert_eq!(replace(&dir, "entry", value, |_| Ok(())), Replacement::Done);
                    }
                });
            }
            for _ in 0..100 {
                let got = read(&dir, "entry").unwrap();
                assert!(got == "before" || values.contains(&got));
            }
        });
    }

    #[test]
    fn lock_create_retries_only_enoent_and_only_up_to_the_bound() {
        use rustix::io::Errno;
        let (_d, dir) = fixture();
        let real = || openat(&dir, ".entry.lock", FLAGS | OFlags::RDWR, Mode::empty());
        // A sequence of errors, then the real open; returns the result and the call count.
        let run = |errors: &[Errno]| {
            let mut calls = 0;
            let result = create_lock(|| {
                calls += 1;
                errors.get(calls - 1).map_or_else(real, |e| Err(*e))
            });
            (result.map(|_| ()), calls)
        };
        let last = LOCK_ATTEMPTS as usize;
        let enoent = vec![Errno::NOENT; last];
        assert_eq!(run(&enoent[..last - 1]), (Ok(()), last));
        assert_eq!(run(&enoent), (Err(LOCK_GONE), last));
        for other in [Errno::LOOP, Errno::ACCESS, Errno::NOSPC, Errno::ISDIR] {
            assert_eq!(run(&[other]), (Err(WRITE), 1));
            assert_eq!(run(&[Errno::NOENT, other]), (Err(WRITE), 2));
        }
    }

    #[test]
    fn a_removed_directory_and_a_linked_lock_fail_closed() {
        let d = tempfile::tempdir().unwrap();
        let gone = d.path().join("gone");
        fs::create_dir(&gone).unwrap();
        let dir = File::open(&gone).unwrap();
        fs::remove_dir(&gone).unwrap();
        assert_eq!(
            replace(&dir, "entry", "value", |_| Ok(())),
            Replacement::Failed(LOCK_GONE)
        );
        let (d, dir) = fixture();
        let lock = d.path().join(".entry.lock");
        fs::remove_file(&lock).unwrap();
        symlink("entry", &lock).unwrap();
        assert_eq!(
            replace(&dir, "entry", "after", |_| Ok(())),
            Replacement::Failed(WRITE)
        );
        assert!(lock.is_symlink());
        assert_eq!(read(&dir, "entry").unwrap(), "before");
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn a_default_acl_and_a_masked_file_acl_are_refused() {
        use std::os::fd::AsRawFd;
        let (_d, dir) = fixture();
        let file = open(&dir, "entry").unwrap().unwrap();
        // Linux POSIX ACL xattr v2. A named user with a zero mask leaves
        // the group mode bits clear, so checking mode alone would pass.
        let mut acl = 2u32.to_le_bytes().to_vec();
        for (tag, bits, who) in [
            (1u16, 6u16, u32::MAX),
            // Use a mapped UID even in a single-user test namespace.
            (2, 4, rustix::process::geteuid().as_raw()),
            (4, 0, u32::MAX),
            (16, 0, u32::MAX),
            (32, 0, u32::MAX),
        ] {
            acl.extend(tag.to_le_bytes());
            acl.extend(bits.to_le_bytes());
            acl.extend(who.to_le_bytes());
        }
        for (fd, name) in [
            (&file, c"system.posix_acl_access"),
            (&dir, c"system.posix_acl_default"),
        ] {
            // SAFETY: the descriptor and ACL remain live throughout the call.
            let status = unsafe {
                libc::fsetxattr(
                    fd.as_raw_fd(),
                    name.as_ptr(),
                    acl.as_ptr().cast(),
                    acl.len(),
                    0,
                )
            };
            assert_eq!(status, 0);
            assert!(!private_acl(fd));
        }
        assert!(verify(&file).is_err());
        assert!(directory(&dir).is_err());
        assert!(matches!(
            replace(&dir, "entry", "bad", |_| Ok(())),
            Replacement::Failed(_)
        ));
    }
}
