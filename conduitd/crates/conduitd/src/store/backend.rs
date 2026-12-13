//! The committed document and its retention times cross this boundary together.
use super::file;
use crate::Result;
use std::{collections::BTreeMap, path::Path};

pub(crate) struct Committed {
    pub document: Vec<u8>,
    pub output_times: BTreeMap<String, String>,
}

pub(crate) struct Written {
    pub state_bytes: usize,
    pub written_bytes: usize,
}

#[derive(Debug)]
pub(crate) struct CommitError {
    /// A read returns the new commit, but its durability is not confirmed.
    pub may_have_landed: bool,
    pub message: String,
}

#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Marker {
    pub format: String,
    pub epoch: u64,
}
impl Default for Marker {
    fn default() -> Self {
        Self {
            format: "conduit-store-file/1".into(),
            epoch: 1,
        }
    }
}

#[derive(Clone, Copy)]
pub(crate) enum Backend {
    File,
    Sqlite,
}

#[cfg(test)]
pub(crate) struct Faults<'a> {
    pub fault: &'a std::cell::RefCell<Option<super::WriteFault>>,
    pub faults: &'a std::cell::RefCell<std::collections::VecDeque<super::WriteFault>>,
    pub writes: &'a std::cell::Cell<usize>,
}
#[cfg(test)]
impl Faults<'_> {
    pub fn take(&mut self) -> Option<super::WriteFault> {
        self.writes.set(self.writes.get() + 1);
        self.fault
            .borrow_mut()
            .take()
            .or_else(|| self.faults.borrow_mut().pop_front())
    }
}

pub(crate) trait StateBackend: Send {
    fn read(&mut self) -> Result<Option<Committed>>;
    fn commit(
        &mut self,
        document: &[u8],
        output_times: &BTreeMap<String, String>,
        #[cfg(test)] faults: &mut Faults<'_>,
    ) -> std::result::Result<Written, CommitError>;
    fn marker(&self) -> &Marker;
    #[cfg(test)]
    fn forget_baseline(&mut self);
}

/// Validate without creating a backend handle or changing the store directory.
pub(crate) fn preflight(dir: &Path, backend: Backend, marker: &Marker) -> Result<()> {
    match backend {
        Backend::File => file::read_committed(dir, marker).map(|_| ()),
        Backend::Sqlite => Err(
            "this conduitd has no SQLite store yet; set `store: file` (D-36); nothing changed"
                .into(),
        ),
    }
}

pub(crate) fn open(dir: &Path, backend: Backend, marker: Marker) -> Result<Box<dyn StateBackend>> {
    match backend {
        Backend::File => Ok(Box::new(file::FileBackend::open(dir, marker)?)),
        Backend::Sqlite => Err(
            "this conduitd has no SQLite store yet; set `store: file` (D-36); nothing changed"
                .into(),
        ),
    }
}
