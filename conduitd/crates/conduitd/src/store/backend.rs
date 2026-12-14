//! The committed document and its retention times cross this boundary together.
use super::{file, sqlite};
use crate::Result;
use std::{collections::BTreeMap, path::Path};

pub(crate) struct Committed {
    pub(super) marker: Marker,
    pub document: Vec<u8>,
    pub output_times: BTreeMap<String, String>,
}

/// A serving snapshot can stand in for an unreadable disk, but an incompatible
/// store must be refused even when another writer holds the lease.
pub(super) enum ReadError {
    Incompatible(String),
    Unreadable(String),
}

impl From<ReadError> for String {
    fn from(error: ReadError) -> Self {
        match error {
            ReadError::Incompatible(message) | ReadError::Unreadable(message) => message,
        }
    }
}

pub(super) type ReadResult<T> = std::result::Result<T, ReadError>;

pub(crate) struct Written {
    pub state_bytes: usize,
    pub written_bytes: usize,
}

/// `stateBytes`, the same number on either store: the document and `output_times` as compact
/// JSON, without the marker or the file store's wrapper.
pub(crate) fn state_bytes(document: &[u8], output_times: &BTreeMap<String, String>) -> usize {
    document.len() + serde_json::to_vec(output_times).map_or(0, |bytes| bytes.len())
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Outcome {
    /// A read returns the previous commit.
    NotLanded,
    /// A read returns the new commit, but its durability is not confirmed.
    MayHaveLanded,
    /// SQLite reported an error from COMMIT itself: only its recovery, at the next open,
    /// settles what landed (D-04).
    Unknown,
}

#[derive(Debug)]
pub(crate) struct CommitError {
    pub outcome: Outcome,
    pub message: String,
}
impl CommitError {
    pub fn not_landed(message: impl Into<String>) -> Self {
        Self {
            outcome: Outcome::NotLanded,
            message: message.into(),
        }
    }
    pub fn may_have_landed(&self) -> bool {
        self.outcome == Outcome::MayHaveLanded
    }
}

#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Marker {
    pub format: String,
    pub epoch: u64,
}
impl Marker {
    /// Each kind's own format, at epoch 1.
    pub fn of(backend: Backend) -> Self {
        Self {
            format: match backend {
                Backend::File => file::FORMAT,
                Backend::Sqlite => sqlite::FORMAT,
            }
            .into(),
            epoch: 1,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Backend {
    File,
    Sqlite,
}

/// The kind of store: `store:` in conduitd.yaml, and `Config::store`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum StoreKind {
    File,
    Sqlite,
}
impl StoreKind {
    /// The word `store:` takes.
    pub fn name(self) -> &'static str {
        match self {
            Self::File => "file",
            Self::Sqlite => "sqlite",
        }
    }
}
impl From<StoreKind> for Backend {
    fn from(kind: StoreKind) -> Self {
        match kind {
            StoreKind::File => Self::File,
            StoreKind::Sqlite => Self::Sqlite,
        }
    }
}
impl From<Backend> for StoreKind {
    fn from(backend: Backend) -> Self {
        match backend {
            Backend::File => Self::File,
            Backend::Sqlite => Self::Sqlite,
        }
    }
}

#[cfg(test)]
pub(crate) struct Faults<'a> {
    pub fault: &'a std::cell::RefCell<Option<super::WriteFault>>,
    pub faults: &'a std::cell::RefCell<std::collections::VecDeque<super::WriteFault>>,
    pub writes: &'a std::cell::Cell<usize>,
}
#[cfg(test)]
impl Faults<'_> {
    /// The file store: count the write, then take the armed fault or the queue's front.
    pub fn take(&mut self) -> Option<super::WriteFault> {
        self.writes.set(self.writes.get() + 1);
        self.fault
            .borrow_mut()
            .take()
            .or_else(|| self.faults.borrow_mut().pop_front())
    }
    /// The SQLite store, which decides at its own write point: the armed fault, uncounted, and
    /// whether it came from the queue.
    pub fn arm(&mut self) -> Option<(super::WriteFault, bool)> {
        if let Some(fault) = self.fault.borrow_mut().take() {
            return Some((fault, false));
        }
        self.faults
            .borrow_mut()
            .pop_front()
            .map(|fault| (fault, true))
    }
    /// A taken fault or a write counts as one write, as `take` does; an untaken fault goes back.
    pub fn settle(&mut self, armed: Option<(super::WriteFault, bool)>, taken: bool, wrote: bool) {
        if let Some((fault, queued)) = armed
            && !taken
        {
            if queued {
                self.faults.borrow_mut().push_front(fault);
            } else {
                *self.fault.borrow_mut() = Some(fault);
            }
        }
        if taken || wrote {
            self.writes.set(self.writes.get() + 1);
        }
    }
}

// A read-only snapshot and a writer both expose the validated marker.
// Only the writer owns the lock and can commit.
pub(crate) trait StateBackend: Send {
    fn marker(&self) -> &Marker;
}

impl StateBackend for Committed {
    fn marker(&self) -> &Marker {
        &self.marker
    }
}

pub(crate) trait StateWriter: StateBackend {
    fn read(&mut self) -> Result<Option<Committed>>;
    /// `erase`: an erasing commit, after which no store file keeps a value that this or an
    /// earlier commit removed or overwrote (ruling 139). The file store rewrites its file whole on
    /// every commit, so there it is the ordinary commit.
    fn commit(
        &mut self,
        document: &[u8],
        output_times: &BTreeMap<String, String>,
        erase: bool,
        #[cfg(test)] faults: &mut Faults<'_>,
    ) -> std::result::Result<Written, CommitError>;
    #[cfg(test)]
    fn forget_baseline(&mut self);
    /// The last commit read again from disk, leaving the no-change baseline as it was.
    #[cfg(feature = "store-checks")]
    fn read_back(&mut self) -> Result<Option<Committed>>;
}

/// Which store the directory holds, by its files alone; never one of two (D-36).
pub(crate) fn held(dir: &Path) -> Result<Option<Backend>> {
    match (file::exists(dir), sqlite::exists(dir)) {
        (true, true) => Err(format!(
            "store refused: {} holds two stores ({} and {}); conduitd never chooses between stores (D-36). Nothing was opened or changed. Move one away.",
            dir.display(),
            file::NAME,
            sqlite::NAME
        )),
        (true, false) => Ok(Some(Backend::File)),
        (false, true) => Ok(Some(Backend::Sqlite)),
        (false, false) => Ok(None),
    }
}

/// The store of one kind where the other was named; `said_by` names who named it.
pub(crate) fn other_kind(dir: &Path, found: Backend, said_by: &str) -> String {
    let (held, named) = match found {
        Backend::File => (format!("a file store ({})", file::NAME), StoreKind::Sqlite),
        Backend::Sqlite => (
            format!("a SQLite store ({})", sqlite::NAME),
            StoreKind::File,
        ),
    };
    format!(
        "store refused: {} holds {held}, but {said_by} says store: {} (D-36). Nothing was opened or changed. To keep this store, set store: {}; a store changes kind only by conduitd export and import, which come with the network stage.",
        dir.display(),
        named.name(),
        StoreKind::from(found).name()
    )
}

/// Validate without opening a writer. A stopped SQLite store can acquire
/// state.db-wal and state.db-shm beside its unchanged state.db.
pub(super) fn preflight(dir: &Path, backend: Backend, marker: &Marker) -> ReadResult<()> {
    if let Some(found) = held(dir).map_err(ReadError::Incompatible)?
        && found != backend
    {
        return Err(ReadError::Incompatible(other_kind(
            dir,
            found,
            "the controller's configuration",
        )));
    }
    match backend {
        Backend::File => file::read_committed(dir, marker).map(|_| ()),
        Backend::Sqlite => sqlite::read_committed(dir, marker).map(|_| ()),
    }
}

pub(crate) fn open(dir: &Path, backend: Backend, marker: Marker) -> Result<Box<dyn StateWriter>> {
    Ok(match backend {
        Backend::File => Box::new(file::FileBackend::open(dir, marker)?),
        Backend::Sqlite => Box::new(sqlite::SqliteBackend::open(dir, marker)?),
    })
}
