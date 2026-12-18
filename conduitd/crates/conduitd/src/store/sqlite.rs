//! The SQLite store: `conduit-store-sqlite` behind the store's one interface (D-36). The crate
//! keeps the document and `output_times`; the marker pairs are this module's.
use super::backend::{
    CommitError, Committed, Marker, Outcome, ReadError, ReadResult, StateBackend, StateWriter,
    Written, state_bytes,
};
use crate::Result;
use conduit_store_sqlite as sqlite;
use std::{
    collections::BTreeMap,
    io::ErrorKind,
    os::unix::fs::MetadataExt,
    path::{Path, PathBuf},
};

pub(super) const NAME: &str = "state.db";
pub(super) const FORMAT: &str = "conduit-store-sqlite/1";

/// Present as any kind of entry, so a link or a directory in its place is refused by name.
pub(super) fn exists(directory: &Path) -> bool {
    std::fs::symlink_metadata(directory.join(NAME)).is_ok()
}

// Version 6 adds client and recovery state to version 5’s placement and launch evidence.
// Version 7 adds durable Instance history, runtime pins and teardown evidence.
// Version 8 adds the held login Resource, Conduit and revision.
// The SQLite layout and epoch are unchanged.
const DOCUMENT_VERSION: &str = "8";

fn pairs(marker: &Marker) -> sqlite::Marker {
    vec![
        ("epoch".into(), marker.epoch.to_string()),
        ("controllerDocumentVersion".into(), DOCUMENT_VERSION.into()),
    ]
}

const LEFT: &str = "state.db is unchanged; a read of a stopped store may leave state.db-wal and state.db-shm beside it, which the next writer's open and close remove";

fn foreign(path: &Path, found: &sqlite::Marker, marker: &Marker) -> String {
    let found = if found.is_empty() {
        "no marker".to_string()
    } else {
        found
            .iter()
            .map(|(key, value)| format!("{key}: {value}"))
            .collect::<Vec<_>>()
            .join(", ")
    };
    format!(
        "{} is not a store this conduitd reads (found {found}; expected format `{}` with epoch {} and controllerDocumentVersion: {DOCUMENT_VERSION}). Nothing was opened; {LEFT}. No older store is converted (D-07); use conduitd controller init in a new empty directory.",
        path.display(),
        marker.format,
        marker.epoch
    )
}

fn unreadable(path: &Path, error: &sqlite::Error) -> String {
    let message = &error.message;
    let repair = if message.starts_with("store mode rule:") {
        "set state.db to mode 0600 and try again"
    } else if message.starts_with("store file rule: state.db must be a regular file") {
        "move that entry aside and put the regular database file at state.db"
    } else if message.starts_with("store file rule:") || message.starts_with("store access rule:") {
        "check access to the store directory, state.db and its sidecars, release conflicting locks and try again"
    } else {
        "preserve the store and restore it from a backup"
    };
    format!(
        "{} cannot be read: {error} (D-36); {repair}; nothing was opened; {LEFT}",
        path.display()
    )
}

fn validated_marker(path: &Path, found: &sqlite::Marker, expected: &Marker) -> ReadResult<Marker> {
    let incompatible = || ReadError::Incompatible(foreign(path, found, expected));
    if *found != pairs(expected) {
        return Err(incompatible());
    }
    let epoch = found
        .iter()
        .find(|(key, _)| key == "epoch")
        .and_then(|(_, value)| value.parse().ok())
        .ok_or_else(incompatible)?;
    Ok(Marker {
        format: FORMAT.into(),
        epoch,
    })
}

// SQLite opens the published name after renaming its temporary database. An orphan
// WAL or rollback journal at that name could then replace the new image at the very first checkpoint.
fn check_creation_sidecars(path: &Path) -> Result<()> {
    for (name, kind) in [
        ("state.db-wal", "WAL"),
        ("state.db-journal", "rollback journal"),
    ] {
        let sidecar = path.with_file_name(name);
        let reason = match sidecar.symlink_metadata() {
            Err(error) if error.kind() == ErrorKind::NotFound => continue,
            Err(error) => format!("cannot be inspected safely ({error})"),
            Ok(meta) if !meta.is_file() || meta.nlink() != 1 => {
                "is not a regular file with a single link".to_string()
            }
            Ok(meta) if meta.len() == 0 => continue,
            Ok(meta) => format!("contains {} bytes without a matching database", meta.len()),
        };
        return Err(format!(
            "SQLite creation refused (D-36): {} {reason}; an orphan {kind} could replace the first committed state. A new state.db was not published; preserve the directory and its sidecars for recovery, and run conduitd controller init in a different empty directory.",
            sidecar.display()
        ));
    }
    Ok(())
}

// An empty main file can let a WAL supply even the marker. Check before
// SQLite sees it, both during read-only preflight and under the writer lock.
fn check_empty_database(path: &Path) -> Result<()> {
    if path
        .symlink_metadata()
        .is_ok_and(|m| m.is_file() && m.len() == 0)
    {
        check_creation_sidecars(path)?;
    }
    Ok(())
}

/// Read without the writer lock, for the refusal check and the readers; never writes `state.db`.
pub(super) fn read_committed(directory: &Path, marker: &Marker) -> ReadResult<Option<Committed>> {
    let path = directory.join(NAME);
    check_empty_database(&path).map_err(ReadError::Unreadable)?;
    let Some(read) = sqlite::read_only(directory)
        .map_err(|error| ReadError::Unreadable(unreadable(&path, &error)))?
    else {
        return Ok(None);
    };
    Ok(Some(Committed {
        marker: validated_marker(&path, &read.marker, marker)?,
        document: read.committed.document,
        output_times: read.committed.output_times,
    }))
}

pub(super) struct SqliteBackend {
    store: sqlite::Store,
    path: PathBuf,
    marker: Marker,
    creating: bool,
}

impl SqliteBackend {
    /// Under the writer lock. With no `state.db`, the first commit creates the store whole.
    pub fn open(directory: &Path, marker: Marker) -> Result<Self> {
        let path = directory.join(NAME);
        check_empty_database(&path)?;
        let mut store = sqlite::Store::open(directory, pairs(&marker)).map_err(|e| {
            // The writer's open checkpoint: the store is sound, so no backup is called for.
            if e.message.starts_with("erasure rule:") {
                format!("{}: {e} (D-36)", path.display())
            } else {
                unreadable(&path, &e)
            }
        })?;
        let found = store.marker().map_err(|e| unreadable(&path, &e))?;
        // An empty marker is valid only before the first commit creates the database.
        let creating = found.is_empty() && !exists(directory);
        let marker = if creating {
            marker
        } else {
            validated_marker(&path, &found, &marker)?
        };
        Ok(Self {
            store,
            path,
            marker,
            creating,
        })
    }

    #[cfg(test)]
    fn fault(&self, fault: super::WriteFault) -> sqlite::Fault {
        use super::WriteFault;
        match fault {
            WriteFault::Write | WriteFault::FileSync | WriteFault::Rename => {
                sqlite::Fault::BeforeCommit
            }
            WriteFault::DirectorySync => sqlite::Fault::AfterCommit,
            WriteFault::PauseBeforeRename => {
                sqlite::Fault::Pause(self.path.with_file_name("write-ready"))
            }
            WriteFault::AtCommit => sqlite::Fault::AtCommit,
        }
    }
}

fn outcome(error: sqlite::CommitError) -> CommitError {
    CommitError {
        outcome: match error.outcome {
            sqlite::Outcome::NotLanded => Outcome::NotLanded,
            sqlite::Outcome::Landed => Outcome::MayHaveLanded,
            sqlite::Outcome::CannotTell => Outcome::Unknown,
        },
        message: error.message,
    }
}

impl StateBackend for SqliteBackend {
    fn marker(&self) -> &Marker {
        &self.marker
    }
}
impl StateWriter for SqliteBackend {
    fn read(&mut self) -> Result<Option<Committed>> {
        if self.creating {
            check_empty_database(&self.path)?;
        }
        let committed = self
            .store
            .read()
            .map_err(|e| format!("{}: {e}", self.path.display()))?;
        // Authoritative readback also settles a possibly landed creation.
        self.creating = committed.is_none();
        Ok(committed.map(|committed| Committed {
            marker: self.marker().clone(),
            document: committed.document,
            output_times: committed.output_times,
        }))
    }

    fn commit(
        &mut self,
        document: &[u8],
        output_times: &BTreeMap<String, String>,
        erase: bool,
        #[cfg(test)] faults: &mut super::backend::Faults<'_>,
    ) -> std::result::Result<Written, CommitError> {
        if self.creating {
            check_creation_sidecars(&self.path).map_err(CommitError::not_landed)?;
        }
        // An erasing commit's failure after COMMIT is the crate's Landed, naming its erasure
        // rule, and maps to may-have-landed as the per-commit checkpoint's does.
        // The crate takes a fault only at its write point; one left untaken goes back.
        #[cfg(test)]
        let result = {
            let armed = faults.arm();
            let mut fault = armed.map(|(fault, _)| self.fault(fault));
            let result = if erase {
                self.store
                    .erasing_commit_with_fault(document, output_times, &mut fault)
            } else {
                self.store
                    .commit_with_fault(document, output_times, &mut fault)
            };
            let taken = armed.is_some() && fault.is_none();
            faults.settle(
                armed,
                taken,
                result.as_ref().is_ok_and(|w| w.written_bytes > 0),
            );
            result.map_err(|mut error| {
                if let Some((fault, _)) = armed.filter(|_| taken) {
                    error.message =
                        format!("injected state write failure: {fault:?}; {}", error.message);
                }
                error
            })
        };
        #[cfg(not(test))]
        let result = if erase {
            self.store.erasing_commit(document, output_times)
        } else {
            self.store.commit(document, output_times)
        };
        let written = result.map_err(outcome)?;
        self.creating = false;
        Ok(Written {
            state_bytes: state_bytes(document, output_times),
            written_bytes: usize::try_from(written.written_bytes).unwrap_or(usize::MAX),
        })
    }

    #[cfg(test)]
    fn forget_baseline(&mut self) {
        // Refused only after an unknown outcome, when the store takes no further commit.
        let _ = self.store.forget_baseline();
    }

    #[cfg(feature = "store-checks")]
    fn read_back(&mut self) -> Result<Option<Committed>> {
        // The crate's read replaces its baseline with the same rows, so no-change commits
        // still write nothing.
        self.read()
    }
}
