//! The run ledger: one JSON file in the provider's home, `CONDUIT_HOME`.
//! Provider retirement and an independent stop ledger are covered in the README.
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
        ledger.read()?;
        Ok(ledger)
    }

    fn read(&self) -> std::result::Result<Vec<RunRecord>, String> {
        let unreadable =
            || format!("the docker provider cannot read its ledger {LEDGER_FILE} in CONDUIT_HOME");
        match fs::read(self.home.join(LEDGER_FILE)) {
            Ok(bytes) => serde_json::from_slice(&bytes).map_err(|_| {
                // Diagnose the previous format without accepting or rewriting it.
                if serde_json::from_slice::<Vec<serde_json::Value>>(&bytes).is_ok_and(|rows| {
                    rows.iter().any(|row| row["context"].is_object()
                        && row["context"].get("runtime_identity").is_none())
                }) {
                    format!("{LEDGER_FILE} lacks runtime_identity (MCH-026). Keep the ledger and reconcile all stops with the previous provider on the original runtime before upgrading.")
                } else {
                    unreadable()
                }
            }),
            Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(Vec::new()),
            Err(_) => Err(unreadable()),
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

    /// Upserts by provider, Machine, object and Instance ID; acknowledged once the rename is synced.
    async fn save(&self, record: &RunRecord) -> Result<()> {
        let _lock = self.lock.lock().map_err(|_| Unavailable)?;
        let mut records = self.read().map_err(|_| Unavailable)?;
        if record.context.runtime_identity.is_empty()
            || records.iter().any(|kept| {
                (kept.context.instance == record.context.instance && !kept.same_run(record))
                    || (kept.context.machine_id == record.context.machine_id
                        && kept.context.runtime_identity != record.context.runtime_identity)
            })
        {
            return Err(Unavailable);
        }
        records.retain(|kept| !kept.same_run(record));
        records.push(record.clone());
        self.write(&records).map_err(|_| Unavailable)
    }
}
