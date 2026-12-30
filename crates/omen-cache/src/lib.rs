//! Keeps results of the engine in a private SQLite file, as ADR 0008 describes.
//!
//! The store is a [`Store`]: nothing it does can fail a run. A problem that
//! concerns the whole file is a [`Refused`] when opening it, and any later one
//! is a miss. Everything new is written in one transaction by
//! [`SqliteStore::finish`], after the run has its answer.
//!
//! The checksums find accidental damage. They cannot tell a forgery by someone
//! who may write the owner's files.

mod place;

use omen_vm::{Kind, Store};
use rusqlite::limits::Limit;
use rusqlite::{Connection, ErrorCode, OpenFlags, OptionalExtension, TransactionBehavior, params};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, PoisonError};
use std::time::Duration;

const DOMAIN: &[u8] = b"omen/cache/1";
/// `OMEN`.
const APPLICATION: i64 = 0x4f4d_454e;
const VERSION: i64 = 1;
const FILE: &str = "store.sqlite";
/// Largest manifest and payload together.
const ROW: usize = 16 << 20;
/// Most bytes that one run holds until it writes them.
const PENDING: usize = 256 << 20;
/// Entry bytes kept by default.
pub const CAP: u64 = 512 << 20;
/// A use is written down once the last one is this many runs old.
const COARSE: i64 = 16;
/// Files that may stand next to a store that belongs to something else.
const SIBLINGS: u32 = 4;

/// `recency` stands apart so that using an entry never rewrites it.
const SCHEMA: &str = "
CREATE TABLE generation (
    id INTEGER PRIMARY KEY CHECK (id = 1),
    seq INTEGER NOT NULL CHECK (seq >= 0)
);
INSERT INTO generation VALUES (1, 0);
CREATE TABLE entry (
    key BLOB PRIMARY KEY CHECK (length(key) = 32),
    kind INTEGER NOT NULL CHECK (kind BETWEEN 1 AND 4),
    checksum BLOB NOT NULL CHECK (length(checksum) = 32),
    manifest BLOB NOT NULL,
    payload BLOB NOT NULL
);
CREATE TABLE recency (
    key BLOB PRIMARY KEY REFERENCES entry(key) ON DELETE CASCADE,
    bytes INTEGER NOT NULL CHECK (bytes >= 0),
    used INTEGER NOT NULL
) WITHOUT ROWID;
CREATE INDEX eviction ON recency(used, key, bytes);
";

/// Why there is no store. The run goes on without one.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Refused(pub String);

impl std::fmt::Display for Refused {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

type Open<T> = Result<T, Refused>;

fn refused(what: impl Into<String>) -> Refused {
    Refused(what.into())
}

/// What a store did in one run.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Stats {
    /// Modules, fits and row chunks found.
    pub hits: [u64; 3],
    pub misses: [u64; 3],
    /// Entries written.
    pub saved: u64,
    /// Entries that failed their checks.
    pub damaged: u64,
    /// Entries removed to make room.
    pub evicted: u64,
}

impl std::fmt::Display for Stats {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let names = ["modules", "fits", "rows"].iter().zip(self.hits.iter().zip(&self.misses));
        for (name, (hits, misses)) in names {
            write!(f, "{name} {hits} hit {misses} missed, ")?;
        }
        write!(f, "{} saved, {} damaged, {} evicted", self.saved, self.damaged, self.evicted)
    }
}

struct New {
    kind: Kind,
    manifest: Vec<u8>,
    payload: Vec<u8>,
}

struct State {
    /// `None` once the file turned out to be damaged.
    db: Option<Connection>,
    /// Runs that wrote before this one opened.
    seq: i64,
    new: BTreeMap<[u8; 32], New>,
    /// Bytes in `new`.
    pending: usize,
    used: Vec<[u8; 32]>,
    damaged: Vec<[u8; 32]>,
    stats: Stats,
}

pub struct SqliteStore {
    path: PathBuf,
    build: [u8; 32],
    cap: u64,
    state: Mutex<State>,
}

/// `~/.cache/omen`.
///
/// # Errors
/// Says so when there is no home directory.
pub fn default_dir() -> Open<PathBuf> {
    let home = std::env::var_os("HOME").filter(|home| !home.is_empty());
    let home = home.ok_or_else(|| refused("there is no home directory"))?;
    Ok(PathBuf::from(home).join(".cache").join("omen"))
}

/// `BLAKE3("omen/cache/1" || enc(tag) || enc(parts)...)`, each with its length.
fn digest(tag: &str, parts: &[&[u8]]) -> [u8; 32] {
    let mut hash = blake3::Hasher::new();
    hash.update(DOMAIN);
    for part in std::iter::once(&tag.as_bytes()).chain(parts) {
        hash.update(&(part.len() as u64).to_le_bytes());
        hash.update(part);
    }
    hash.finalize().into()
}

fn checksum(key: &[u8], kind: Kind, manifest: &[u8], payload: &[u8]) -> [u8; 32] {
    digest("payload", &[key, &[kind as u8], manifest, payload])
}

impl SqliteStore {
    /// Opens or makes the store in a directory that only its owner can enter.
    ///
    /// # Errors
    /// Says why this directory or its files cannot be trusted or used.
    pub fn open(dir: &Path) -> Open<SqliteStore> {
        SqliteStore::open_with(dir, CAP)
    }

    /// [`SqliteStore::open`] with room for `cap` bytes of entries.
    ///
    /// # Errors
    /// As [`SqliteStore::open`].
    pub fn open_with(dir: &Path, cap: u64) -> Open<SqliteStore> {
        let build = blake3::Hash::from_hex(env!("OMEN_BUILD"))
            .map_err(|_| refused("this build has no digest of its sources"))?;
        let dir = place::directory(dir)?;
        let mut first = None;
        for number in 0..=SIBLINGS {
            let name = match number {
                0 => FILE.to_string(),
                n => format!("store.v{VERSION}.{n}.sqlite"),
            };
            let path = dir.join(name);
            place::file(&path)?;
            match connect(&path) {
                Ok((db, seq)) => {
                    let state = State {
                        db: Some(db),
                        seq,
                        new: BTreeMap::new(),
                        pending: 0,
                        used: Vec::new(),
                        damaged: Vec::new(),
                        stats: Stats::default(),
                    };
                    let state = Mutex::new(state);
                    return Ok(SqliteStore { path, build: build.into(), cap, state });
                }
                // Another program's file, or a broken one, stays as it is.
                Err(Closed::Foreign(why)) => first = first.or(Some(why)),
                Err(Closed::Busy(why)) => return Err(refused(why)),
            }
        }
        Err(refused(first.unwrap_or_default()))
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    pub fn stats(&self) -> Stats {
        self.lock().stats
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Writes everything new. If another run is writing, this one keeps nothing.
    pub fn finish(self) -> Stats {
        let mut state = self.lock();
        let State { db, new, used, damaged, stats, .. } = &mut *state;
        if new.is_empty() && used.is_empty() && damaged.is_empty() {
            return *stats;
        }
        if let Some(db) = db.as_mut()
            && let Ok((saved, evicted)) = publish(db, new, used, damaged, self.cap)
        {
            (stats.saved, stats.evicted) = (saved, evicted);
        }
        *stats
    }
}

fn publish(
    db: &mut Connection,
    new: &BTreeMap<[u8; 32], New>,
    used: &[[u8; 32]],
    damaged: &[[u8; 32]],
    cap: u64,
) -> rusqlite::Result<(u64, u64)> {
    db.busy_timeout(Duration::from_millis(250))?;
    let work = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
    work.execute("UPDATE generation SET seq = seq + 1", [])?;
    let seq: i64 = work.query_row("SELECT seq FROM generation", [], |row| row.get(0))?;
    let (mut saved, mut evicted) = (0, 0);
    {
        let mut remove = work.prepare("DELETE FROM entry WHERE key = ?1")?;
        for key in damaged {
            remove.execute([key.as_slice()])?;
        }
        let mut insert = work.prepare("INSERT OR IGNORE INTO entry VALUES (?1, ?2, ?3, ?4, ?5)")?;
        let mut note = work.prepare("INSERT OR IGNORE INTO recency VALUES (?1, ?2, ?3)")?;
        for (key, New { kind, manifest, payload }) in new {
            let sum = checksum(key, *kind, manifest, payload);
            // A key that is already there keeps what it has.
            let added = insert.execute(params![
                key.as_slice(),
                *kind as i64,
                sum.as_slice(),
                manifest,
                payload
            ])?;
            if added == 1 {
                let bytes = (manifest.len() + payload.len()) as i64;
                note.execute(params![key.as_slice(), bytes, seq])?;
                saved += 1;
            }
        }
        let mut touch = work.prepare("UPDATE recency SET used = ?2 WHERE key = ?1")?;
        for key in used {
            touch.execute(params![key.as_slice(), seq])?;
        }
        let total = "SELECT coalesce(sum(bytes), 0) FROM recency";
        let mut total = work.query_row(total, [], |row| row.get::<_, i64>(0))? as u64;
        if total > cap {
            let mut oldest = work.prepare("SELECT key, bytes FROM recency ORDER BY used, key")?;
            let mut rows = oldest.query([])?;
            let mut victims = Vec::new();
            while total > cap / 10 * 9
                && let Some(row) = rows.next()?
            {
                victims.push(row.get::<_, Vec<u8>>(0)?);
                total = total.saturating_sub(row.get::<_, i64>(1)? as u64);
            }
            drop(rows);
            for key in victims {
                remove.execute([key])?;
                evicted += 1;
            }
        }
    }
    work.commit()?;
    if evicted > 0 {
        db.execute_batch("PRAGMA incremental_vacuum")?;
    }
    Ok((saved, evicted))
}

/// Why a file did not open.
enum Closed {
    /// Not ours, another version, or damaged.
    Foreign(String),
    Busy(String),
}

impl From<rusqlite::Error> for Closed {
    fn from(error: rusqlite::Error) -> Closed {
        match error.sqlite_error_code() {
            Some(
                ErrorCode::DatabaseBusy
                | ErrorCode::DatabaseLocked
                | ErrorCode::DiskFull
                | ErrorCode::ReadOnly
                | ErrorCode::CannotOpen
                | ErrorCode::PermissionDenied
                | ErrorCode::SystemIoFailure,
            ) => Closed::Busy(error.to_string()),
            _ => Closed::Foreign(error.to_string()),
        }
    }
}

/// Looks before it changes anything, and only fills an empty file.
fn connect(path: &Path) -> Result<(Connection, i64), Closed> {
    // No URI names, and no links anywhere on the way.
    let flags = OpenFlags::SQLITE_OPEN_READ_WRITE
        | OpenFlags::SQLITE_OPEN_NO_MUTEX
        | OpenFlags::SQLITE_OPEN_NOFOLLOW;
    let mut db = Connection::open_with_flags(path, flags)?;
    db.set_limit(Limit::SQLITE_LIMIT_LENGTH, ROW as i32 + 4096)?;
    db.set_limit(Limit::SQLITE_LIMIT_ATTACHED, 0)?;
    db.busy_timeout(Duration::from_millis(1000))?;
    db.execute_batch("PRAGMA trusted_schema = OFF; PRAGMA foreign_keys = ON;")?;
    if blank(&db)? {
        // Both must come before the first page.
        db.execute_batch("PRAGMA page_size = 8192; PRAGMA auto_vacuum = INCREMENTAL;")?;
        let work = db.transaction_with_behavior(TransactionBehavior::Exclusive)?;
        // Another run may have been first.
        if blank(&work)? {
            work.execute_batch(SCHEMA)?;
            work.pragma_update(None, "application_id", APPLICATION)?;
            work.pragma_update(None, "user_version", VERSION)?;
        }
        work.commit()?;
    }
    let (application, version) = identity(&db)?;
    if (application, version) != (APPLICATION, VERSION) {
        return Err(Closed::Foreign("the file belongs to another program or version".into()));
    }
    if schema(&db)? != expected()? {
        return Err(Closed::Foreign("the store has another layout".into()));
    }
    db.pragma_update_and_check(None, "journal_mode", "WAL", |_| Ok(()))?;
    db.execute_batch("PRAGMA synchronous = NORMAL; PRAGMA journal_size_limit = 67108864;")?;
    let seq = db.query_row("SELECT seq FROM generation WHERE id = 1", [], |row| row.get(0))?;
    Ok((db, seq))
}

fn identity(db: &Connection) -> rusqlite::Result<(i64, i64)> {
    let read = |name| db.pragma_query_value(None, name, |row| row.get(0));
    Ok((read("application_id")?, read("user_version")?))
}

fn blank(db: &Connection) -> rusqlite::Result<bool> {
    Ok(identity(db)? == (0, 0) && schema(db)?.is_empty())
}

fn schema(db: &Connection) -> rusqlite::Result<Vec<String>> {
    let mut read =
        db.prepare("SELECT sql FROM sqlite_schema WHERE sql IS NOT NULL ORDER BY name")?;
    read.query_map([], |row| row.get(0))?.collect()
}

fn expected() -> rusqlite::Result<Vec<String>> {
    let db = Connection::open_in_memory()?;
    db.execute_batch(SCHEMA)?;
    schema(&db)
}

impl Store for SqliteStore {
    fn build(&self) -> [u8; 32] {
        self.build
    }

    fn load(&self, kind: Kind, manifest: &[u8]) -> Option<Vec<u8>> {
        let key = digest("entry", &[manifest]);
        let mut state = self.lock();
        if let Some(new) = state.new.get(&key) {
            return Some(new.payload.clone());
        }
        let found = state.read(&key, kind, manifest);
        let column = kind as usize - 1;
        match found {
            Some(_) => state.stats.hits[column] += 1,
            None => state.stats.misses[column] += 1,
        }
        found
    }

    fn save(&self, kind: Kind, manifest: Vec<u8>, payload: Vec<u8>) {
        let bytes = manifest.len() + payload.len();
        if bytes > ROW {
            return;
        }
        let key = digest("entry", &[&manifest]);
        let mut state = self.lock();
        if state.pending + bytes <= PENDING && !state.new.contains_key(&key) {
            state.pending += bytes;
            state.new.insert(key, New { kind, manifest, payload });
        }
    }
}

impl State {
    fn read(&mut self, key: &[u8; 32], kind: Kind, manifest: &[u8]) -> Option<Vec<u8>> {
        type Found = (i64, Vec<u8>, Vec<u8>, Vec<u8>, i64);
        let text = "SELECT kind, checksum, manifest, payload, used
                    FROM entry JOIN recency USING (key) WHERE key = ?1";
        let query = |db: &Connection| -> rusqlite::Result<Option<Found>> {
            let mut read = db.prepare_cached(text)?;
            read.query_row([key.as_slice()], |row| {
                Ok((row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?, row.get(4)?))
            })
            .optional()
        };
        let (own, sum, stored, payload, used) = match query(self.db.as_ref()?) {
            Ok(found) => found?,
            Err(error) => {
                use ErrorCode::{DatabaseCorrupt, NotADatabase};
                match error.sqlite_error_code() {
                    Some(DatabaseCorrupt | NotADatabase) => self.db = None,
                    // A value of the wrong type is damage to one row.
                    None => self.damaged.push(*key),
                    _ => {}
                }
                self.stats.damaged += 1;
                return None;
            }
        };
        if own != kind as i64 || stored != manifest || sum != checksum(key, kind, &stored, &payload)
        {
            self.damaged.push(*key);
            self.stats.damaged += 1;
            return None;
        }
        if used + COARSE <= self.seq {
            self.used.push(*key);
        }
        Some(payload)
    }
}
