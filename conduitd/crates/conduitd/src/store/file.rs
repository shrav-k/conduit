//! Until the switch, new State fields enter with defaults; the format changes only on a
//! declared breaking change. This rule across builds ends at the v0 tag (D-36).
use super::backend::{
    CommitError, Committed, Marker, ReadError, ReadResult, StateBackend, StateWriter, Written,
    state_bytes,
};
use super::{atomic_write_inner, private_read};
use crate::Result;
use serde::{Deserialize, Serialize};
use serde_json::value::RawValue;
use sha2::{Digest, Sha256};
use std::{
    collections::BTreeMap,
    path::{Path, PathBuf},
};

pub(super) const NAME: &str = "state.json";
// Version 8 adds the held login Resource, Conduit and revision to version 7's Instance history.
pub(super) const FORMAT: &str = "conduit-store-file/8";

pub(super) fn exists(directory: &Path) -> bool {
    directory.join(NAME).is_file()
}

pub(super) struct FileBackend {
    directory: PathBuf,
    marker: Marker,
    digest: Option<[u8; 32]>,
}

// A read-only refusal check: it creates no directory, lock or backend handle.
pub(super) fn read_committed(directory: &Path, marker: &Marker) -> ReadResult<Option<Committed>> {
    let path = directory.join(NAME);
    if !path
        .try_exists()
        .map_err(|e| ReadError::Unreadable(e.to_string()))?
    {
        return Ok(None);
    }
    let bytes = private_read(&path).map_err(ReadError::Unreadable)?;
    let damaged = |error: serde_json::Error| {
        ReadError::Unreadable(format!(
            "{} cannot be decoded: {error} (D-36); preserve the store and restore its committed file from a backup; nothing was opened or changed",
            path.display()
        ))
    };
    #[derive(Deserialize)]
    struct Header {
        version: Option<serde_json::Value>,
        format: Option<serde_json::Value>,
        epoch: Option<serde_json::Value>,
    }
    let mut reader = serde_json::Deserializer::from_slice(&bytes);
    reader.disable_recursion_limit();
    let header = Header::deserialize(&mut reader).map_err(damaged)?;
    reader.end().map_err(damaged)?;
    if header.format.as_ref().and_then(serde_json::Value::as_str) != Some(marker.format.as_str())
        || header.epoch.as_ref().and_then(serde_json::Value::as_u64) != Some(marker.epoch)
    {
        let found = if let Some(version) = header.version {
            format!("version: {version}")
        } else {
            format!(
                "format: {}, epoch: {}",
                header.format.unwrap_or_default(),
                header.epoch.unwrap_or_default()
            )
        };
        return Err(ReadError::Incompatible(format!(
            "{} is not a store this conduitd reads (found {found}; expected format `{}` and epoch {}). Nothing was opened or changed. No older store is converted (D-07); use conduitd controller init in a new empty directory.",
            path.display(),
            marker.format,
            marker.epoch
        )));
    }
    #[derive(Deserialize)]
    #[serde(deny_unknown_fields)]
    struct Wrapper {
        format: String,
        epoch: u64,
        state: Box<RawValue>,
        output_times: BTreeMap<String, String>,
    }
    let mut reader = serde_json::Deserializer::from_slice(&bytes);
    reader.disable_recursion_limit();
    let wrapper = Wrapper::deserialize(&mut reader).map_err(damaged)?;
    reader.end().map_err(damaged)?;
    // The header and complete wrapper come from the same bytes.
    debug_assert_eq!(wrapper.format, marker.format);
    debug_assert_eq!(wrapper.epoch, marker.epoch);
    Ok(Some(Committed {
        marker: Marker {
            format: wrapper.format,
            epoch: wrapper.epoch,
        },
        document: wrapper.state.get().as_bytes().to_vec(),
        output_times: wrapper.output_times,
    }))
}

impl FileBackend {
    pub fn open(directory: &Path, marker: Marker) -> Result<Self> {
        let mut backend = Self {
            directory: directory.into(),
            marker,
            digest: None,
        };
        // Store has created the private directory and holds its lease before this opens.
        if let Some(committed) = backend.read()? {
            backend.marker = committed.marker().clone();
        }
        Ok(backend)
    }
}

impl StateBackend for FileBackend {
    fn marker(&self) -> &Marker {
        &self.marker
    }
}
impl StateWriter for FileBackend {
    fn read(&mut self) -> Result<Option<Committed>> {
        self.digest = None;
        read_committed(&self.directory, &self.marker).map_err(Into::into)
    }

    fn commit(
        &mut self,
        document: &[u8],
        output_times: &BTreeMap<String, String>,
        // Every write replaces the whole file by rename, so an erasing commit is the ordinary one.
        _erase: bool,
        #[cfg(test)] faults: &mut super::backend::Faults<'_>,
    ) -> std::result::Result<Written, CommitError> {
        #[derive(Serialize)]
        struct Wrapper<'a> {
            format: &'a str,
            epoch: u64,
            state: &'a RawValue,
            output_times: &'a BTreeMap<String, String>,
        }
        let encode_error = |error: serde_json::Error| CommitError::not_landed(error.to_string());
        let state: &RawValue = serde_json::from_slice(document).map_err(encode_error)?;
        let bytes = serde_json::to_vec(&Wrapper {
            format: &self.marker.format,
            epoch: self.marker.epoch,
            state,
            output_times,
        })
        .map_err(encode_error)?;
        let state_bytes = state_bytes(document, output_times);
        let digest: [u8; 32] = Sha256::digest(&bytes).into();
        if self.digest == Some(digest) {
            return Ok(Written {
                state_bytes,
                written_bytes: 0,
            });
        }
        self.digest = None;
        #[cfg(test)]
        let fault = faults.take();
        #[cfg(test)]
        assert!(
            fault != Some(super::WriteFault::AtCommit),
            "AtCommit is the SQLite store's at-COMMIT test fault; the file store has no such point"
        );
        atomic_write_inner(
            &self.directory,
            NAME,
            &bytes,
            #[cfg(test)]
            fault,
        )?;
        self.digest = Some(digest);
        Ok(Written {
            state_bytes,
            written_bytes: bytes.len(),
        })
    }

    #[cfg(test)]
    fn forget_baseline(&mut self) {
        self.digest = None;
    }

    #[cfg(feature = "store-checks")]
    fn read_back(&mut self) -> Result<Option<Committed>> {
        // Not `read`, which forgets the digest, so the next unchanged commit would write.
        read_committed(&self.directory, &self.marker).map_err(Into::into)
    }
}
