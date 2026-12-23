//! MCH-036. The fence belongs to the computer, independently of the store.
//! Lock the directory because atomic replacement changes the epoch file's inode.
use crate::{Result, store};
use sha2::{Digest, Sha256};
use std::{
    fs::{self, File},
    os::unix::fs::MetadataExt,
    path::{Path, PathBuf},
};

#[derive(Debug)]
pub(crate) struct Fence {
    directory: PathBuf,
    highest: u64,
}

const PRIVATE: &str = "The current user must own both role directories (0700) and the regular epoch file (0600, one link).";

fn display(path: &Path) -> String {
    crate::user_config::escape_line_breaks(&path.to_string_lossy())
}

fn digest(domain: &str) -> String {
    format!("{:x}", Sha256::digest(domain.as_bytes()))
}

impl Fence {
    pub fn new(config: &Path, domain: &str) -> Result<Self> {
        if !conduit_controller::valid_trust_domain(domain) {
            return Err(
                "Invalid machine role trust domain (FST-007). Restore a consistent store.".into(),
            );
        }
        Ok(Self {
            directory: config.join("machine-role").join(digest(domain)),
            highest: 0,
        })
    }

    pub fn location_error(domain: Option<&str>, error: &str) -> String {
        // There is no absolute base to print. Identify the file below it.
        let hash = domain.map(digest).unwrap_or_else(|| "<domain-hash>".into());
        format!(
            "Cannot locate machine role epoch evidence machine-role/{hash}/epoch (MCH-036). {error}. Use the original private configuration directory and retry. {PRIVATE}"
        )
    }

    pub fn description(&self) -> String {
        format!(
            "Machine role epoch evidence at {} (MCH-036). {PRIVATE}",
            display(&self.directory.join("epoch"))
        )
    }

    fn failure(&self, check: impl std::fmt::Display) -> String {
        format!(
            "{check}. {} Restore the private evidence before retrying.",
            self.description()
        )
    }

    fn read(&self) -> Result<u64> {
        let file = self.directory.join("epoch");
        for (path, mode) in [
            (self.directory.parent().unwrap(), 0o700),
            (self.directory.as_path(), 0o700),
            (file.as_path(), 0o600),
        ] {
            let meta = match fs::symlink_metadata(path) {
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                    if self.highest == 0 {
                        return Ok(0);
                    }
                    return Err(self.failure(format!(
                        "{} disappeared after accepting epoch {}",
                        display(path),
                        self.highest
                    )));
                }
                other => other
                    .map_err(|e| self.failure(format!("Cannot inspect {} ({e})", display(path))))?,
            };
            if mode == 0o700 && !meta.is_dir() {
                return Err(self.failure(format!("{} is not a real directory", display(path))));
            }
            if mode == 0o600 && !meta.is_file() {
                return Err(self.failure("The epoch file is not a regular file"));
            }
            // SAFETY: geteuid takes no arguments and cannot fail.
            if meta.uid() != unsafe { libc::geteuid() } {
                return Err(self.failure(format!(
                    "{} is not owned by the current user",
                    display(path)
                )));
            }
            let actual = meta.mode() & 0o7777;
            if actual != mode {
                return Err(self.failure(format!(
                    "{} has mode {actual:04o}, expected {mode:04o}",
                    display(path)
                )));
            }
            if meta.is_file() {
                if meta.nlink() != 1 {
                    return Err(self.failure(format!(
                        "The epoch file has {} links, expected one",
                        meta.nlink()
                    )));
                }
                if meta.len() > 20 {
                    return Err(self.failure("The epoch file exceeds 20 bytes"));
                }
            }
        }
        let bytes = store::private_read(&file)
            .map_err(|e| self.failure(format!("Cannot read the epoch file ({e})")))?;
        let epoch = std::str::from_utf8(&bytes)
            .ok()
            .and_then(|s| s.parse::<u64>().ok())
            .filter(|n| *n > 0 && n.to_string().as_bytes() == bytes)
            .ok_or_else(|| self.failure("Expected a positive 64-bit decimal epoch without leading zeros or extra characters"))?;
        if epoch < self.highest {
            return Err(self.failure(format!(
                "File epoch {epoch} is below previously accepted epoch {}",
                self.highest
            )));
        }
        Ok(epoch)
    }

    pub fn preflight(&self, epoch: u64) -> Result<()> {
        let highest = self.read()?;
        if epoch < highest {
            return Err(format!(
                "Store epoch {epoch} is below the highest accepted epoch {highest}. An older store copy cannot direct this role. {} Use the current store.",
                self.description()
            ));
        }
        if epoch > highest {
            let ancestor = self
                .directory
                .ancestors()
                .find(|p| p.exists())
                .ok_or_else(|| self.failure("Cannot find an existing parent directory"))?;
            let path = std::ffi::CString::new(ancestor.as_os_str().as_encoded_bytes())
                .map_err(|_| self.failure("The directory path contains a null byte"))?;
            // SAFETY: path is NUL terminated. The actual write below is authoritative.
            if !ancestor.is_dir()
                || unsafe { libc::access(path.as_ptr(), libc::W_OK | libc::X_OK) } != 0
            {
                return Err(self.failure(format!("Cannot create private epoch evidence. Restore directory write and search access to {}", display(ancestor))));
            }
        }
        Ok(())
    }

    pub fn accept(&mut self, epoch: u64) -> Result<()> {
        if self.observe(epoch)? > epoch {
            self.preflight(epoch)?;
        }
        Ok(())
    }

    // Return the high-water mark even on a lower offer so the caller can
    // distinguish and record that refusal without holding the directory lock.
    pub fn observe(&mut self, epoch: u64) -> Result<u64> {
        if epoch == 0 {
            return Err(format!(
                "Invalid zero epoch. {} Restore a consistent store.",
                self.description()
            ));
        }
        let parent = self.directory.parent().unwrap();
        if self.highest == 0 {
            self.read()?;
            store::exact_directory_all(parent.parent().unwrap(), 0o700).map_err(|e| {
                self.failure(format!(
                    "Cannot create the configuration directory with mode 0700 ({e})"
                ))
            })?;
            for path in [parent, self.directory.as_path()] {
                store::private_directory(path)
                    .map_err(|e| self.failure(format!("Cannot prepare {} ({e})", display(path))))?;
            }
        }
        let lock = File::open(&self.directory)
            .map_err(|e| self.failure(format!("Cannot open the epoch directory ({e})")))?;
        fs2::FileExt::lock_exclusive(&lock)
            .map_err(|e| self.failure(format!("Cannot lock the epoch directory ({e})")))?;
        let highest = self.read()?;
        if highest < epoch {
            store::atomic_write(&self.directory, "epoch", epoch.to_string().as_bytes()).map_err(
                |e| {
                    self.failure(format!(
                        "Cannot persist epoch {epoch} ({e}). Restore write access"
                    ))
                },
            )?;
        }
        self.highest = highest.max(epoch);
        Ok(self.highest)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn evidence_diagnostics_identify_the_failed_check() {
        use std::os::unix::fs::PermissionsExt;
        let temp = tempfile::tempdir().unwrap();
        let mut fence = Fence::new(&temp.path().join("config\nline"), "one.example").unwrap();
        fence.accept(3).unwrap();
        let dir = &fence.directory;
        let file = dir.join("epoch");
        let check = |reason: &str| {
            let error = fence.preflight(3).unwrap_err();
            assert_eq!(error.lines().count(), 1);
            for required in [
                reason,
                &display(&file),
                "MCH-036",
                "current user",
                "0700",
                "0600",
                "Restore",
            ] {
                assert!(error.contains(required), "missing {required}");
            }
        };
        fs::set_permissions(dir, fs::Permissions::from_mode(0o755)).unwrap();
        check("mode 0755, expected 0700");
        fs::set_permissions(dir, fs::Permissions::from_mode(0o700)).unwrap();
        fs::set_permissions(&file, fs::Permissions::from_mode(0o644)).unwrap();
        check("mode 0644, expected 0600");
        fs::set_permissions(&file, fs::Permissions::from_mode(0o600)).unwrap();
        let alias = dir.join("alias");
        fs::hard_link(&file, &alias).unwrap();
        check("2 links");
        fs::remove_file(alias).unwrap();
        fs::write(&file, [b'9'; 21]).unwrap();
        check("exceeds 20 bytes");
        fs::write(&file, "03").unwrap();
        check("positive 64-bit decimal");
        fs::write(&file, "1").unwrap();
        check("epoch 1 is below previously accepted epoch 3");
        fs::remove_file(&file).unwrap();
        check("disappeared");
        fs::create_dir(&file).unwrap();
        check("not a regular file");
    }

    #[test]
    fn simultaneous_advances_restart_and_independent_domains() {
        let temp = tempfile::tempdir().unwrap();
        let fence = || Fence::new(temp.path(), "one.example").unwrap();
        std::thread::scope(|scope| {
            for n in 1..=12 {
                let mut copy = fence();
                scope.spawn(move || assert!(copy.observe(n).unwrap() >= n));
            }
        });
        assert_eq!(fence().observe(3).unwrap(), 12);
        assert!(fence().preflight(1).is_err());
        assert_eq!(
            Fence::new(temp.path(), "two.example")
                .unwrap()
                .observe(1)
                .unwrap(),
            1
        );
        let file = fence().directory.join("epoch");
        for invalid in ["", "0", " 3", "01", "1\n", "18446744073709551616"] {
            fs::write(&file, invalid).unwrap();
            assert!(fence().observe(3).is_err());
            assert_eq!(fs::read_to_string(&file).unwrap(), invalid);
        }
        fs::write(temp.path().join("blocked"), "").unwrap();
        assert!(
            Fence::new(&temp.path().join("blocked"), "one.example")
                .unwrap()
                .observe(1)
                .is_err()
        );
    }

    // Linux gives each new directory a setgid parent's bit; macOS never does.
    #[test]
    fn epoch_directories_under_a_setgid_parent_are_exactly_0700() {
        use std::os::unix::fs::PermissionsExt;
        let temp = tempfile::tempdir().unwrap();
        fs::set_permissions(temp.path(), fs::Permissions::from_mode(0o2770)).unwrap();
        let mode = |path: &Path| fs::symlink_metadata(path).unwrap().mode() & 0o7777;
        assert_eq!(mode(temp.path()), 0o2770);
        let config = temp.path().join("nested/config");
        let mut fence = Fence::new(&config, "one.example").unwrap();
        fence.accept(1).unwrap();
        fence.preflight(1).unwrap();
        let role = config.join("machine-role");
        for dir in [
            temp.path().join("nested"),
            config,
            role,
            fence.directory.clone(),
        ] {
            assert_eq!(mode(&dir), 0o700, "{dir:?}");
        }
        assert_eq!(mode(&fence.directory.join("epoch")), 0o600);
        assert_eq!(mode(temp.path()), 0o2770);
    }
}
