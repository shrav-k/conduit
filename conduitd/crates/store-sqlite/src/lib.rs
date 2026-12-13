//! One byte-exact JSON object and one string map, committed together.
//! The caller holds the writer lease for the store's directory.

mod document;
mod order;
#[cfg(test)]
mod tests;

use document::{Row, Split};
use rusqlite::{Connection, OpenFlags, OptionalExtension, config::DbConfig, params};
use std::{
    collections::BTreeMap,
    fmt,
    fs::{self, File, OpenOptions},
    os::unix::fs::{FileTypeExt, OpenOptionsExt, PermissionsExt},
    path::{Path, PathBuf},
};

pub type StringMap = BTreeMap<String, String>;
pub type Marker = Vec<(String, String)>;
pub type Result<T> = std::result::Result<T, Error>;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Error {
    pub message: String,
}
impl Error {
    fn new(message: impl Into<String>) -> Self {
        Self {
            message: message.into(),
        }
    }
}
impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.message)
    }
}
impl std::error::Error for Error {}
fn failed(step: &str, error: impl fmt::Display) -> Error {
    Error::new(format!("{step}: {error}"))
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Outcome {
    NotLanded,
    Landed,
    CannotTell,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CommitError {
    pub outcome: Outcome,
    pub message: String,
}
impl CommitError {
    fn new(outcome: Outcome, error: impl fmt::Display) -> Self {
        Self {
            outcome,
            message: error.to_string(),
        }
    }
}
impl fmt::Display for CommitError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{:?}: {}", self.outcome, self.message)
    }
}
impl std::error::Error for CommitError {}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Committed {
    pub document: Vec<u8>,
    pub output_times: StringMap,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Written {
    pub written_bytes: u64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReadOnly {
    pub committed: Committed,
    pub marker: Marker,
}

#[cfg(any(test, feature = "test-hooks"))]
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Fault {
    BeforeCommit,
    AtCommit,
    AfterCommit,
    Pause(PathBuf),
    /// Taken only at a creating commit's explicit checkpoint.
    CreationCheckpoint(CheckpointFault),
}
#[cfg(any(test, feature = "test-hooks"))]
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CheckpointFault {
    Full,
    Busy,
    Incomplete,
}
#[cfg(not(any(test, feature = "test-hooks")))]
enum Fault {}

#[derive(Default, Clone, Copy)]
struct Stats {
    rows: u64,
    bytes: u64,
}
impl Stats {
    fn add(&mut self, bytes: u64) {
        self.rows += 1;
        self.bytes += bytes;
    }
}

#[cfg(any(test, feature = "test-hooks"))]
#[derive(Default)]
struct Hooks {
    rows: u64,
    frames: Option<std::sync::Arc<std::sync::atomic::AtomicUsize>>,
}

#[derive(Clone)]
struct Baseline {
    split: Split,
    strings: StringMap,
}

pub struct Store {
    dir: PathBuf,
    creating_marker: Marker,
    connection: Option<Connection>,
    baseline: Option<Baseline>,
    rewrite: bool,
    unknown: Option<String>,
    #[cfg(any(test, feature = "test-hooks"))]
    hooks: Hooks,
}

impl Store {
    /// Open an existing directory. A missing database is created only by a commit.
    /// The caller must hold its writer lease for this handle's entire lifetime.
    pub fn open(dir: impl AsRef<Path>, marker: Marker) -> Result<Self> {
        let dir = dir.as_ref().to_path_buf();
        match fs::metadata(&dir) {
            Ok(m) if m.is_dir() => (),
            Ok(m) => {
                return Err(Error::new(format!(
                    "store directory rule: found {}; an existing directory is required, and open never creates it",
                    file_kind(m.file_type())
                )));
            }
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                return Err(Error::new(
                    "store directory rule: found no directory; an existing directory is required, and open never creates it",
                ));
            }
            Err(e) => {
                return Err(failed(
                    "store directory rule: checking the directory failed; open never creates it",
                    e,
                ));
            }
        }
        let mut store = Self {
            dir,
            creating_marker: marker,
            connection: None,
            baseline: None,
            rewrite: false,
            unknown: None,
            #[cfg(any(test, feature = "test-hooks"))]
            hooks: Hooks::default(),
        };
        store.connect()?;
        Ok(store)
    }

    fn ready(&self) -> Result<()> {
        if let Some(error) = &self.unknown {
            return Err(Error::new(format!(
                "settle rule: earlier COMMIT failed ({error}); drop this handle and open again before any call"
            )));
        }
        Ok(())
    }

    fn connect(&mut self) -> Result<()> {
        self.ready()?;
        if self.connection.is_none() && check_file(&self.dir.join("state.db"))? {
            let mut conn = writer(&self.dir.join("state.db"), false)?;
            self.baseline = Some(snapshot(&mut conn)?.0);
            #[cfg(any(test, feature = "test-hooks"))]
            install_frames(&mut conn, &self.hooks)?;
            self.connection = Some(conn);
        }
        Ok(())
    }

    /// Read the committed tables, including when an in-memory baseline is available.
    pub fn read(&mut self) -> Result<Option<Committed>> {
        let result = (|| {
            self.connect()?;
            let Some(conn) = &mut self.connection else {
                return Ok(None);
            };
            let (baseline, _) = snapshot(conn)?;
            let committed = Committed {
                document: baseline.split.rebuild()?,
                output_times: baseline.strings.clone(),
            };
            self.baseline = Some(baseline);
            Ok(Some(committed))
        })();
        if result.is_err() {
            self.baseline = None;
        }
        result
    }

    /// Return stored pairs in their original order; a missing store has no pairs.
    pub fn marker(&mut self) -> Result<Marker> {
        let result = (|| {
            self.connect()?;
            let Some(conn) = &mut self.connection else {
                return Ok(Vec::new());
            };
            let (baseline, marker) = snapshot(conn)?;
            self.baseline = Some(baseline);
            Ok(marker)
        })();
        if result.is_err() {
            self.baseline = None;
        }
        result
    }

    pub fn commit(
        &mut self,
        document: &[u8],
        output_times: &StringMap,
    ) -> std::result::Result<Written, CommitError> {
        self.commit_inner(document, output_times, &mut None)
    }

    fn commit_inner(
        &mut self,
        document: &[u8],
        strings: &StringMap,
        fault: &mut Option<Fault>,
    ) -> std::result::Result<Written, CommitError> {
        let result = self.write(document, strings, fault);
        if let Err(error) = &result {
            self.baseline = None;
            #[cfg(any(test, feature = "test-hooks"))]
            {
                self.hooks.rows = 0;
            }
            if error.outcome == Outcome::CannotTell && self.unknown.is_none() {
                self.unknown = Some(error.message.clone());
            }
        }
        result
    }

    fn write(
        &mut self,
        document: &[u8],
        strings: &StringMap,
        fault: &mut Option<Fault>,
    ) -> std::result::Result<Written, CommitError> {
        self.ready()
            .map_err(|e| CommitError::new(Outcome::CannotTell, e))?;
        self.connect().map_err(not_landed)?;
        #[cfg(any(test, feature = "test-hooks"))]
        {
            self.hooks.rows = 0;
            if let Some(frames) = &self.hooks.frames {
                frames.store(0, std::sync::atomic::Ordering::Relaxed);
            }
        }
        if self.baseline.is_none()
            && let Some(conn) = &mut self.connection
        {
            self.baseline = Some(snapshot(conn).map_err(not_landed)?.0);
        }
        let split = Split::from_document(document, self.baseline.as_ref().map(|b| &b.split))
            .map_err(not_landed)?;
        let next = Baseline {
            split,
            strings: strings.clone(),
        };
        if self.connection.is_none() {
            return self.create(next, fault);
        }
        let actions = changes(self.baseline.as_ref().unwrap(), &next, self.rewrite);
        if actions.is_empty() {
            return Ok(Written { written_bytes: 0 });
        }
        let conn = self.connection.as_mut().unwrap();
        let (stats, after) = transact(conn, &actions, None, fault)?;
        #[cfg(any(test, feature = "test-hooks"))]
        {
            self.hooks.rows = stats.rows;
        }
        self.baseline = Some(next);
        self.rewrite = false;
        if after {
            return Err(CommitError::new(
                Outcome::Landed,
                "after-COMMIT test fault: COMMIT returned OK",
            ));
        }
        Ok(Written {
            written_bytes: stats.bytes,
        })
    }

    fn create(
        &mut self,
        next: Baseline,
        fault: &mut Option<Fault>,
    ) -> std::result::Result<Written, CommitError> {
        let path = self.dir.join(".state.db.new");
        let mut published = false;
        let result = (|| -> Result<(Stats, bool)> {
            clear_temporary(&self.dir)?;
            OpenOptions::new()
                .write(true)
                .create_new(true)
                .mode(0o600)
                .open(&path)
                .map_err(|e| failed("creation rule: creating .state.db.new failed", e))?;
            let mut conn = writer(&path, true)?;
            #[cfg(any(test, feature = "test-hooks"))]
            install_frames(&mut conn, &self.hooks)?;
            let empty = Baseline {
                split: Split::default(),
                strings: StringMap::new(),
            };
            let actions = changes(&empty, &next, true);
            let (stats, after) = transact(&mut conn, &actions, Some(&self.creating_marker), fault)
                .map_err(|e| Error::new(e.message))?;
            creation_checkpoint(&conn, fault)?;
            conn.close()
                .map_err(|(_, e)| failed("creation rule: closing .state.db.new failed", e))?;
            check_creation_wal(&self.dir)?;
            fs::rename(&path, self.dir.join("state.db")).map_err(|e| {
                failed(
                    "creation rule: renaming .state.db.new to state.db failed",
                    e,
                )
            })?;
            published = true;
            File::open(&self.dir)
                .map_err(|e| {
                    failed(
                        "creation rule: opening the directory for its flush failed",
                        e,
                    )
                })?
                .sync_all()
                .map_err(|e| {
                    failed(
                        "creation rule: flushing the directory after rename failed",
                        e,
                    )
                })?;
            if after {
                return Err(Error::new(
                    "after-COMMIT test fault: creation was renamed and its directory flushed",
                ));
            }
            self.connect()
                .map_err(|e| failed("creation rule: reopening the published state.db failed", e))?;
            Ok((stats, after))
        })();
        match result {
            Ok((stats, _)) => {
                self.baseline = Some(next);
                self.rewrite = false;
                #[cfg(any(test, feature = "test-hooks"))]
                {
                    self.hooks.rows = stats.rows;
                }
                Ok(Written {
                    written_bytes: stats.bytes,
                })
            }
            Err(error) => {
                let mut message = format!(
                    "creation rule: {}; {}",
                    if published {
                        "state.db was published"
                    } else {
                        "no state.db was published"
                    },
                    error.message
                );
                if !published && let Err(cleanup) = clear_temporary(&self.dir) {
                    message.push_str(&format!("; temporary-file cleanup failed: {cleanup}"));
                }
                Err(CommitError::new(
                    if published {
                        Outcome::Landed
                    } else {
                        Outcome::NotLanded
                    },
                    message,
                ))
            }
        }
    }

    #[cfg(any(test, feature = "test-hooks"))]
    pub fn commit_with_fault(
        &mut self,
        document: &[u8],
        output_times: &StringMap,
        fault: &mut Option<Fault>,
    ) -> std::result::Result<Written, CommitError> {
        self.commit_inner(document, output_times, fault)
    }

    /// Force every document and string-map row to be written by the next commit.
    #[cfg(any(test, feature = "test-hooks"))]
    pub fn forget_baseline(&mut self) -> Result<()> {
        self.ready()?;
        self.baseline = None;
        self.rewrite = true;
        Ok(())
    }

    /// Rows written by the last commit call, excluding its counter (0 if it failed or changed nothing).
    #[cfg(any(test, feature = "test-hooks"))]
    pub fn last_row_count(&self) -> Result<u64> {
        self.ready()?;
        Ok(self.hooks.rows)
    }

    /// Disable automatic checkpoints and count appended frames on this handle.
    #[cfg(any(test, feature = "test-hooks"))]
    pub fn count_wal_frames(&mut self) -> Result<()> {
        self.ready()?;
        self.hooks.frames = Some(Default::default());
        if let Some(conn) = &mut self.connection {
            install_frames(conn, &self.hooks)?;
        }
        Ok(())
    }

    #[cfg(any(test, feature = "test-hooks"))]
    pub fn last_wal_frames(&self) -> Result<usize> {
        self.ready()?;
        Ok(self
            .hooks
            .frames
            .as_ref()
            .map_or(0, |n| n.load(std::sync::atomic::Ordering::Relaxed)))
    }
}

/// Read one snapshot without a writer lease. SQLite may create its two sidecars.
pub fn read_only(dir: impl AsRef<Path>) -> Result<Option<ReadOnly>> {
    let path = dir.as_ref().join("state.db");
    if !check_file(&path)? {
        return Ok(None);
    }
    let mut conn = reader(&path)?;
    let (baseline, marker) = snapshot(&mut conn)?;
    Ok(Some(ReadOnly {
        committed: Committed {
            document: baseline.split.rebuild()?,
            output_times: baseline.strings,
        },
        marker,
    }))
}

fn not_landed(error: impl fmt::Display) -> CommitError {
    CommitError::new(Outcome::NotLanded, error)
}

fn connection_settings(conn: &Connection) -> Result<()> {
    for (setting, value) in [
        ("synchronous", "FULL"),
        ("fullfsync", "ON"),
        ("checkpoint_fullfsync", "ON"),
    ] {
        conn.pragma_update(None, setting, value).map_err(|e| {
            failed(
                &format!("store setting rule: setting {setting} to {value} failed"),
                e,
            )
        })?;
    }
    Ok(())
}

fn reader(path: &Path) -> Result<Connection> {
    let conn = Connection::open_with_flags(
        path,
        OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NOFOLLOW,
    )
    .map_err(|e| {
        failed(
            "store file rule: opening state.db read-only with NOFOLLOW failed",
            e,
        )
    })?;
    conn.set_db_config(DbConfig::SQLITE_DBCONFIG_NO_CKPT_ON_CLOSE, true)
        .map_err(|e| {
            failed(
                "store setting rule: disabling the read-only close checkpoint failed",
                e,
            )
        })?;
    connection_settings(&conn)?;
    Ok(conn)
}

fn file_kind(kind: fs::FileType) -> &'static str {
    if kind.is_file() {
        "a regular file"
    } else if kind.is_dir() {
        "a directory"
    } else if kind.is_symlink() {
        "a symbolic link"
    } else if kind.is_fifo() {
        "a FIFO"
    } else if kind.is_socket() {
        "a socket"
    } else if kind.is_block_device() {
        "a block device"
    } else if kind.is_char_device() {
        "a character device"
    } else {
        "an unknown file type"
    }
}

fn check_file(path: &Path) -> Result<bool> {
    match fs::symlink_metadata(path) {
        Ok(m) => {
            if !m.file_type().is_file() {
                return Err(Error::new(format!(
                    "store file rule: state.db must be a regular file; found {}",
                    file_kind(m.file_type())
                )));
            }
            let mode = m.permissions().mode() & 0o7777;
            if mode != 0o600 {
                return Err(Error::new(format!(
                    "store mode rule: state.db has mode {mode:04o}, expected 0600"
                )));
            }
            Ok(true)
        }
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(false),
        Err(e) => Err(failed(
            "store file rule: checking state.db with lstat failed",
            e,
        )),
    }
}

fn writer(path: &Path, creating: bool) -> Result<Connection> {
    let conn = Connection::open_with_flags(
        path,
        OpenFlags::SQLITE_OPEN_READ_WRITE | OpenFlags::SQLITE_OPEN_NOFOLLOW,
    )
    .map_err(|e| {
        failed(
            if creating {
                "creation rule: opening .state.db.new with NOFOLLOW failed"
            } else {
                "store file rule: opening state.db read-write with NOFOLLOW failed"
            },
            e,
        )
    })?;
    if !creating {
        validate_meta(&conn)?;
    }
    if creating {
        for (setting, value) in [("auto_vacuum", "INCREMENTAL"), ("journal_mode", "WAL")] {
            conn.pragma_update(None, setting, value).map_err(|e| {
                failed(
                    &format!("creation rule: setting {setting} to {value} failed"),
                    e,
                )
            })?;
        }
    }
    connection_settings(&conn)?;
    for (setting, expected) in [
        ("journal_mode", "wal"),
        ("auto_vacuum", "2"),
        ("synchronous", "2"),
        ("fullfsync", "1"),
        ("checkpoint_fullfsync", "1"),
    ] {
        let actual: String = conn
            .query_row(
                &format!("SELECT CAST({setting} AS TEXT) FROM pragma_{setting}"),
                [],
                |r| r.get(0),
            )
            .map_err(|e| failed(&format!("store setting rule: reading {setting} failed"), e))?;
        if actual != expected {
            return Err(Error::new(format!(
                "store setting rule: {setting} is {actual}, expected {expected}"
            )));
        }
    }
    Ok(conn)
}

fn clear_temporary(dir: &Path) -> Result<()> {
    let mut errors = Vec::new();
    for name in [".state.db.new", ".state.db.new-wal", ".state.db.new-shm"] {
        match fs::remove_file(dir.join(name)) {
            Ok(()) => (),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => (),
            Err(e) => errors.push(format!("creation rule: removing {name} failed: {e}")),
        }
    }
    if errors.is_empty() {
        Ok(())
    } else {
        Err(Error::new(errors.join("; ")))
    }
}

fn checkpoint_row(conn: &Connection) -> rusqlite::Result<(i64, i64, i64)> {
    conn.query_row("PRAGMA wal_checkpoint(TRUNCATE)", [], |r| {
        Ok((r.get(0)?, r.get(1)?, r.get(2)?))
    })
}

fn checkpoint_complete((busy, log, checkpointed): (i64, i64, i64), rule: &str) -> Result<()> {
    if busy != 0 || log < 0 || checkpointed != log {
        return Err(Error::new(format!(
            "{rule}: TRUNCATE checkpoint incomplete (busy={busy}, log={log}, checkpointed={checkpointed}); require busy=0 and the whole WAL checkpointed"
        )));
    }
    Ok(())
}

fn creation_checkpoint(conn: &Connection, fault: &mut Option<Fault>) -> Result<()> {
    #[cfg(any(test, feature = "test-hooks"))]
    let result = if matches!(fault, Some(Fault::CreationCheckpoint(_))) {
        // Leave real committed frames in the WAL: close must not silently rescue this test.
        conn.set_db_config(DbConfig::SQLITE_DBCONFIG_NO_CKPT_ON_CLOSE, true)
            .map_err(|e| failed("creation rule: arming the checkpoint test fault failed", e))?;
        let Some(Fault::CreationCheckpoint(failure)) = fault.take() else {
            unreachable!()
        };
        match failure {
            CheckpointFault::Full => Err(rusqlite::Error::SqliteFailure(
                rusqlite::ffi::Error::new(rusqlite::ffi::SQLITE_FULL),
                Some("injected SQLITE_FULL during the creating checkpoint".into()),
            )),
            CheckpointFault::Busy => Ok((1, 2, 1)),
            CheckpointFault::Incomplete => Ok((0, 2, 1)),
        }
    } else {
        checkpoint_row(conn)
    };
    #[cfg(not(any(test, feature = "test-hooks")))]
    let result = {
        let _ = fault;
        checkpoint_row(conn)
    };
    let row = result.map_err(|e| {
        failed(
            "creation rule: TRUNCATE checkpoint of .state.db.new failed",
            e,
        )
    })?;
    checkpoint_complete(row, "creation rule")
}

fn check_creation_wal(dir: &Path) -> Result<()> {
    match fs::symlink_metadata(dir.join(".state.db.new-wal")) {
        Ok(m) if m.is_file() && m.len() == 0 => Ok(()),
        Ok(m) => Err(Error::new(format!(
            "creation rule: .state.db.new-wal remains after close ({}; {} bytes); it must be absent or an empty regular file before rename",
            file_kind(m.file_type()),
            m.len()
        ))),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(e) => Err(failed(
            "creation rule: checking .state.db.new-wal after close failed",
            e,
        )),
    }
}

fn validate_meta(conn: &Connection) -> Result<()> {
    for (key, expected) in [("format", "conduit-store-sqlite/1"), ("layout", "1")] {
        let found: Option<String> = conn
            .query_row("SELECT value FROM meta WHERE key=?1", [key], |r| r.get(0))
            .optional()
            .map_err(|e| {
                if matches!(&e, rusqlite::Error::SqliteFailure(_, Some(message)) if message == "no such table: meta") {
                    failed(&format!("not a Conduit store: store meta rule requires table meta and row {key}"), e)
                } else {
                    failed("store meta rule: reading meta failed", e)
                }
            })?;
        let found = found.ok_or_else(|| {
            Error::new(format!(
                "not a Conduit store: store meta rule requires row {key}"
            ))
        })?;
        if found != expected {
            return Err(Error::new(format!(
                "store meta rule: {key} is {found:?}, expected {expected:?}"
            )));
        }
    }
    Ok(())
}

fn snapshot(conn: &mut Connection) -> Result<(Baseline, Marker)> {
    let tx = conn
        .transaction()
        .map_err(|e| failed("store layout rule: beginning the read snapshot failed", e))?;
    validate_meta(&tx)?;
    let mut split = Split {
        skeleton: tx.query_row("SELECT body FROM skeleton WHERE id=1", [], |r| r.get(0))
            .map_err(|e| failed("store layout rule: layout 1 requires one skeleton row with id 1; reading it failed", e))?,
        ..Split::default()
    };
    {
        let mut stmt = tx
            .prepare("SELECT field,key,ord,body FROM entries ORDER BY field,key")
            .map_err(|e| layout_error("entries", "preparing the read", e))?;
        let rows = stmt
            .query_map([], |r| {
                Ok((
                    (r.get::<_, String>(0)?, r.get::<_, String>(1)?),
                    Row::new(r.get(2)?, r.get(3)?),
                ))
            })
            .map_err(|e| layout_error("entries", "starting the read", e))?;
        for row in rows {
            let (key, row) =
                row.map_err(|e| layout_error("entries", "reading field, key, ord and body", e))?;
            split.rows.insert(key, row);
        }
    }
    let strings = tx
        .prepare("SELECT key,value FROM strings ORDER BY key")
        .map_err(|e| layout_error("strings", "preparing the read", e))?
        .query_map([], |r| Ok((r.get(0)?, r.get(1)?)))
        .map_err(|e| layout_error("strings", "starting the read", e))?
        .collect::<rusqlite::Result<StringMap>>()
        .map_err(|e| layout_error("strings", "reading key and value", e))?;
    let marker = tx
        .prepare("SELECT key,value FROM marker ORDER BY position")
        .map_err(|e| layout_error("marker", "preparing the read", e))?
        .query_map([], |r| Ok((r.get(0)?, r.get(1)?)))
        .map_err(|e| layout_error("marker", "starting the read", e))?
        .collect::<rusqlite::Result<Marker>>()
        .map_err(|e| layout_error("marker", "reading key and value in position order", e))?;
    split.rebuild()?;
    tx.commit()
        .map_err(|e| failed("store layout rule: ending the read snapshot failed", e))?;
    Ok((Baseline { split, strings }, marker))
}

fn layout_error(table: &str, step: &str, error: rusqlite::Error) -> Error {
    failed(
        &format!("store layout rule: layout 1 requires table {table}; {step} failed"),
        error,
    )
}

enum Change<'a> {
    Skeleton(&'a [u8]),
    Delete(&'a str, &'a str, &'a Row),
    Put(&'a str, &'a str, &'a Row),
    Move(&'a str, &'a str, &'a Row),
    StringDelete(&'a str, &'a str),
    StringPut(&'a str, &'a str),
}

fn changes<'a>(old: &'a Baseline, new: &'a Baseline, rewrite: bool) -> Vec<Change<'a>> {
    let mut changes = Vec::new();
    if rewrite || old.split.skeleton != new.split.skeleton {
        changes.push(Change::Skeleton(&new.split.skeleton));
    }
    for ((f, k), row) in &old.split.rows {
        if new
            .split
            .rows
            .get(&(f.clone(), k.clone()))
            .is_none_or(|r| r.ord.is_some() != row.ord.is_some())
        {
            changes.push(Change::Delete(f, k, row));
        }
    }
    for ((f, k), row) in &new.split.rows {
        let prior = old.split.rows.get(&(f.clone(), k.clone()));
        if rewrite
            || prior.is_none_or(|r| r.ord.is_some() != row.ord.is_some() || r.digest != row.digest)
        {
            changes.push(Change::Put(f, k, row));
        } else if prior.unwrap().ord != row.ord {
            changes.push(Change::Move(f, k, row));
        }
    }
    for (key, value) in &old.strings {
        if !new.strings.contains_key(key) {
            changes.push(Change::StringDelete(key, value));
        }
    }
    for (key, value) in &new.strings {
        if rewrite || old.strings.get(key) != Some(value) {
            changes.push(Change::StringPut(key, value));
        }
    }
    changes
}

fn transact(
    conn: &mut Connection,
    changes: &[Change<'_>],
    marker: Option<&Marker>,
    fault: &mut Option<Fault>,
) -> std::result::Result<(Stats, bool), CommitError> {
    conn.execute_batch("BEGIN IMMEDIATE").map_err(|e| {
        not_landed(failed(
            "settle rule: BEGIN IMMEDIATE failed before any row writes",
            e,
        ))
    })?;
    let mut stats = Stats::default();
    let staged = (|| -> Result<bool> {
        if let Some(marker) = marker {
            conn.execute_batch("CREATE TABLE meta(key TEXT PRIMARY KEY, value TEXT NOT NULL);
                CREATE TABLE marker(position INTEGER PRIMARY KEY, key TEXT NOT NULL, value TEXT NOT NULL);
                CREATE TABLE skeleton(id INTEGER PRIMARY KEY CHECK(id=1), body BLOB NOT NULL);
                CREATE TABLE entries(field TEXT NOT NULL, key TEXT NOT NULL, ord TEXT, body BLOB NOT NULL, PRIMARY KEY(field,key));
                CREATE INDEX entries_order ON entries(field,ord);
                CREATE TABLE strings(key TEXT PRIMARY KEY, value TEXT NOT NULL);
                INSERT INTO meta VALUES('format','conduit-store-sqlite/1'),('layout','1'),('counter','0');")
                .map_err(|e| failed("creation rule: creating the schema and initial meta rows failed", e))?;
            stats.add(("format".len() + "conduit-store-sqlite/1".len()) as u64);
            stats.add(("layout".len() + "1".len()) as u64);
            for (i, (key, value)) in marker.iter().enumerate() {
                conn.execute(
                    "INSERT INTO marker VALUES(?1,?2,?3)",
                    params![i as i64, key, value],
                )
                .map_err(|e| failed("creation rule: inserting a marker pair failed", e))?;
                stats.add((8 + key.len() + value.len()) as u64);
            }
        }
        for change in changes {
            let bytes = match change {
                Change::Skeleton(body) => {
                    conn.execute("INSERT INTO skeleton VALUES(1,?1) ON CONFLICT(id) DO UPDATE SET body=excluded.body", [body])
                        .map_err(|e| failed("settle rule: writing the skeleton before COMMIT failed", e))?;
                    8 + body.len() as u64
                }
                Change::Delete(f, k, row) => {
                    conn.execute(
                        "DELETE FROM entries WHERE field=?1 AND key=?2",
                        params![f, k],
                    )
                    .map_err(|e| {
                        failed("settle rule: deleting an entry before COMMIT failed", e)
                    })?;
                    row.bytes(f, k)
                }
                Change::Put(f, k, row) => {
                    conn.execute("INSERT INTO entries VALUES(?1,?2,?3,?4) ON CONFLICT(field,key) DO UPDATE SET ord=excluded.ord,body=excluded.body", params![f,k,row.ord,row.body])
                        .map_err(|e| failed("settle rule: writing an entry before COMMIT failed", e))?;
                    row.bytes(f, k)
                }
                Change::Move(f, k, row) => {
                    conn.execute(
                        "UPDATE entries SET ord=?3 WHERE field=?1 AND key=?2",
                        params![f, k, row.ord],
                    )
                    .map_err(|e| {
                        failed(
                            "settle rule: updating an entry's order before COMMIT failed",
                            e,
                        )
                    })?;
                    row.bytes(f, k)
                }
                Change::StringDelete(key, value) => {
                    conn.execute("DELETE FROM strings WHERE key=?1", [key])
                        .map_err(|e| {
                            failed(
                                "settle rule: deleting a string pair before COMMIT failed",
                                e,
                            )
                        })?;
                    (key.len() + value.len()) as u64
                }
                Change::StringPut(key, value) => {
                    conn.execute("INSERT INTO strings VALUES(?1,?2) ON CONFLICT(key) DO UPDATE SET value=excluded.value", params![key,value])
                        .map_err(|e| failed("settle rule: writing a string pair before COMMIT failed", e))?;
                    (key.len() + value.len()) as u64
                }
            };
            stats.add(bytes);
        }
        let counter: String = conn.query_row(
            "UPDATE meta SET value=CAST(value AS INTEGER)+1 WHERE key='counter' RETURNING value",
            [],
            |r| r.get(0),
        ).map_err(|e| failed("settle rule: incrementing the counter before COMMIT failed", e))?;
        stats.bytes += ("counter".len() + counter.len()) as u64;
        match fault.take() {
            None => Ok(false),
            #[cfg(any(test, feature = "test-hooks"))]
            Some(Fault::BeforeCommit) => Err(Error::new(
                "before-COMMIT test fault: transaction was not committed",
            )),
            #[cfg(any(test, feature = "test-hooks"))]
            Some(Fault::AtCommit) => {
                conn.commit_hook(Some(|| true)).map_err(|e| {
                    failed("settle rule: installing the at-COMMIT test fault failed", e)
                })?;
                Ok(false)
            }
            #[cfg(any(test, feature = "test-hooks"))]
            Some(Fault::AfterCommit) => Ok(true),
            #[cfg(any(test, feature = "test-hooks"))]
            Some(Fault::Pause(path)) => {
                fs::write(path, b"transaction open").map_err(|e| {
                    failed(
                        "settle rule: writing the pause barrier before COMMIT failed",
                        e,
                    )
                })?;
                loop {
                    std::thread::park();
                }
            }
            #[cfg(any(test, feature = "test-hooks"))]
            Some(checkpoint @ Fault::CreationCheckpoint(_)) => {
                *fault = Some(checkpoint);
                Ok(false)
            }
        }
    })();
    let after = match staged {
        Ok(after) => after,
        Err(error) => {
            let mut message = error.message;
            if !conn.is_autocommit()
                && let Err(rollback) = conn.execute_batch("ROLLBACK")
            {
                message.push_str(&format!("; rollback failed: {rollback}"));
            }
            return Err(not_landed(message));
        }
    };
    // Never infer an outcome from a COMMIT error code: recovery decides after reopening.
    conn.execute_batch("COMMIT").map_err(|e| {
        CommitError::new(
            Outcome::CannotTell,
            format!(
                "settle rule: COMMIT returned an error: {e}; SQLite extended code {}",
                e.sqlite_error().map_or(0, |e| e.extended_code)
            ),
        )
    })?;
    Ok((stats, after))
}

#[cfg(any(test, feature = "test-hooks"))]
fn install_frames(conn: &mut Connection, hooks: &Hooks) -> Result<()> {
    if let Some(frames) = &hooks.frames {
        // Start a new measurement at zero, even if this connection already wrote a WAL.
        let row = checkpoint_row(conn)
            .map_err(|e| failed("WAL measurement rule: resetting the WAL failed", e))?;
        checkpoint_complete(row, "WAL measurement rule")?;
        let frames = frames.clone();
        let mut previous = 0;
        conn.wal_hook(Some(move |_: &mut rusqlite::hooks::Wal, total: i32| {
            let total = total as usize;
            frames.store(
                total.saturating_sub(previous),
                std::sync::atomic::Ordering::Relaxed,
            );
            previous = total;
            Ok(())
        }))
        .map_err(|e| {
            failed(
                "WAL measurement rule: installing the frame-count hook failed",
                e,
            )
        })?;
    }
    Ok(())
}
