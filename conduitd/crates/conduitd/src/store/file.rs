//! Until the switch, new State fields enter with defaults; the format changes only on a
//! declared breaking change. This rule across builds ends at the v0 tag (D-36).
use super::backend::{CommitError, Committed, Marker, StateBackend, Written};
use super::{atomic_write_inner, private_read};
use crate::Result;
use serde::{Deserialize, Serialize};
use serde_json::value::RawValue;
use sha2::{Digest, Sha256};
use std::{
    collections::BTreeMap,
    path::{Path, PathBuf},
};

pub(super) fn exists(directory: &Path) -> bool {
    directory.join("state.json").is_file()
}

pub(super) struct FileBackend {
    directory: PathBuf,
    marker: Marker,
    digest: Option<[u8; 32]>,
}

impl FileBackend {
    pub fn open(directory: &Path, marker: Marker) -> Result<Self> {
        let mut backend = Self {
            directory: directory.into(),
            marker,
            digest: None,
        };
        // Refuse a foreign wrapper before creating a directory or writer lock. The read
        // under the lease still obtains the authoritative committed document.
        backend.read()?;
        Ok(backend)
    }
}

impl StateBackend for FileBackend {
    fn read(&mut self) -> Result<Option<Committed>> {
        self.digest = None;
        let path = self.directory.join("state.json");
        if !path.try_exists().map_err(|e| e.to_string())? {
            return Ok(None);
        }
        let bytes = private_read(&path)?;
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
        let wrapper = Wrapper::deserialize(&mut reader)
            .ok()
            .filter(|_| reader.end().is_ok());
        if let Some(wrapper) = wrapper
            && wrapper.format == self.marker.format
            && wrapper.epoch == self.marker.epoch
        {
            return Ok(Some(Committed {
                document: wrapper.state.get().as_bytes().to_vec(),
                output_times: wrapper.output_times,
            }));
        }
        #[derive(Deserialize, Default)]
        struct Header {
            version: Option<serde_json::Value>,
            format: Option<serde_json::Value>,
            epoch: Option<serde_json::Value>,
        }
        let header: Header = serde_json::from_slice(&bytes).unwrap_or_default();
        let found = if let Some(version) = header.version {
            format!("version: {version}")
        } else {
            format!(
                "format: {}, epoch: {}",
                header.format.unwrap_or_default(),
                header.epoch.unwrap_or_default()
            )
        };
        Err(format!(
            "{} is not a store this conduitd reads (found {found}; expected format `{}` and epoch {}). Nothing was opened or changed. No older store is converted (D-07); make a new one with conduitd controller init.",
            path.display(),
            self.marker.format,
            self.marker.epoch
        ))
    }

    fn commit(
        &mut self,
        document: &[u8],
        output_times: &BTreeMap<String, String>,
        #[cfg(test)] faults: &mut super::backend::Faults<'_>,
    ) -> std::result::Result<Written, CommitError> {
        #[derive(Serialize)]
        struct Wrapper<'a> {
            format: &'a str,
            epoch: u64,
            state: &'a RawValue,
            output_times: &'a BTreeMap<String, String>,
        }
        let encode_error = |error: serde_json::Error| CommitError {
            may_have_landed: false,
            message: error.to_string(),
        };
        let state: &RawValue = serde_json::from_slice(document).map_err(encode_error)?;
        let bytes = serde_json::to_vec(&Wrapper {
            format: &self.marker.format,
            epoch: self.marker.epoch,
            state,
            output_times,
        })
        .map_err(encode_error)?;
        let digest: [u8; 32] = Sha256::digest(&bytes).into();
        if self.digest == Some(digest) {
            return Ok(Written {
                state_bytes: bytes.len(),
                written_bytes: 0,
            });
        }
        self.digest = None;
        atomic_write_inner(
            &self.directory,
            "state.json",
            &bytes,
            #[cfg(test)]
            faults.take(),
        )?;
        self.digest = Some(digest);
        Ok(Written {
            state_bytes: bytes.len(),
            written_bytes: bytes.len(),
        })
    }

    fn marker(&self) -> &Marker {
        &self.marker
    }
    #[cfg(test)]
    fn forget_baseline(&mut self) {
        self.digest = None;
    }
}
