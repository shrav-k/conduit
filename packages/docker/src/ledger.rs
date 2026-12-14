//! The run ledger: one JSON file in the provider's home, `CONDUIT_HOME`. The controller removes
//! that home with the provider, so owed stops do not outlive it (README, the non-conformances).
use async_trait::async_trait;
use runtime_provider_kit::{Result, RunRecord, StateStore, Unavailable};
use std::{
    fs, io,
    io::Write,
    path::{Path, PathBuf},
    sync::Mutex,
};

pub const LEDGER_FILE: &str = "docker-ledger.json";
const NEXT_FILE: &str = "docker-ledger.json.next";

pub struct Ledger {
    home: PathBuf,
    lock: Mutex<()>,
}

impl Ledger {
    /// Opens the ledger in `home`, refusing one that exists and cannot be read as a ledger.
    pub fn open(home: &Path) -> std::result::Result<Self, String> {
        let ledger = Self {
            home: home.to_owned(),
            lock: Mutex::new(()),
        };
        ledger.read().map_err(|_| {
            format!("the docker provider cannot read its ledger {LEDGER_FILE} in CONDUIT_HOME")
        })?;
        Ok(ledger)
    }

    fn read(&self) -> io::Result<Vec<RunRecord>> {
        match fs::read(self.home.join(LEDGER_FILE)) {
            Ok(bytes) => serde_json::from_slice(&bytes).map_err(io::Error::other),
            Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(Vec::new()),
            Err(error) => Err(error),
        }
    }

    // A temporary file, synced, renamed over the ledger, then the folder synced.
    fn write(&self, records: &[RunRecord]) -> io::Result<()> {
        let next = self.home.join(NEXT_FILE);
        let mut file = fs::File::create(&next)?;
        file.write_all(&serde_json::to_vec(records).map_err(io::Error::other)?)?;
        file.sync_all()?;
        drop(file);
        fs::rename(&next, self.home.join(LEDGER_FILE))?;
        fs::File::open(&self.home)?.sync_all()
    }
}

#[async_trait]
impl StateStore for Ledger {
    async fn load(&self) -> Result<Vec<RunRecord>> {
        let _lock = self.lock.lock().map_err(|_| Unavailable)?;
        self.read().map_err(|_| Unavailable)
    }

    /// Upserts by object ID and machine hostname; acknowledged once the rename is synced.
    async fn save(&self, record: &RunRecord) -> Result<()> {
        let _lock = self.lock.lock().map_err(|_| Unavailable)?;
        let mut records = self.read().map_err(|_| Unavailable)?;
        records.retain(|kept| !kept.same_run(record));
        records.push(record.clone());
        self.write(&records).map_err(|_| Unavailable)
    }
}
