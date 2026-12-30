//! The providers over the database (TODO/001, step 7): the interfaces of
//! today, with the rows of `domain` turned into the types of today by its
//! adapters, from A's side.
//!
//! - One connection, shared by the providers behind a mutex: each call
//!   is one transaction, read or written all at once, never awaited in
//!   the middle.
//! - The ids of the matches are their UUIDs as text.
//! - Nothing is removed (D7): a removed team, match, set or event is
//!   marked deleted and no longer read. So are a player left out of a
//!   roster, a lineup no longer there, a file of a video, an image (which
//!   loses its content). A save writes only the rows that change: never a
//!   `DELETE`, nor a list removed and written again, but in the tables of
//!   this device (`match_summary`, `upload_queue`, `match_video_paths`).
//! - What the lists show of a match is cached (`summary`), updated in the
//!   transaction of each write.
//! - The video of a removed match stays, not read (`video`).
//! - A player removed from a team stays in it, deleted, for the matches
//!   that tell of them (roster, lineup, event): the others are no longer
//!   read, as the files leave them out.
//! - A removal is only the flag of what is removed: what it hides is told
//!   by who reads, and comes back with it. A removed team hides its
//!   training and the matches no other team plays (`rows::seen_sql`). Of
//!   the others, B sees those of a removed A as they are, without changing
//!   them; A has a removed B as a name: scouted both, B's touches count
//!   but aren't shown, and the sets can't change (`sets`). A removed
//!   competition or cycle is read as none, its links kept.
//! - D16: a person removed from the registry (`persons`) keeps only
//!   its id, out of every team, anonymous in the matches played.

pub mod archive;
pub mod archive_assets;
pub mod competitions;
pub mod dvw_import;
pub mod legacy_archive;
pub mod matches;
pub mod persons;
pub mod queue;
pub(crate) mod rows;
pub mod sets;
pub(crate) mod summary;
pub mod teams;
pub mod training;
pub mod training_agenda;
pub mod training_archive;
pub mod training_cycles;
pub mod training_totals;
pub mod upload;
pub mod venues;
pub mod video;
pub mod whole_archive;

use crate::{
    clock::UtcNow,
    domain::sql::Sql,
    errors::{AppError, IOError},
    ids::NewId,
};
use chrono::{DateTime, Utc};
use rusqlite::{Connection, ToSql, Transaction, TransactionBehavior};
use std::sync::{Arc, Mutex};
use uuid::Uuid;

/// The database the providers share, with what gives an id to the new rows
/// and the moment they're made.
#[derive(Clone)]
pub struct Database {
    connection: Arc<Mutex<Connection>>,
    new_id: NewId,
    now: UtcNow,
}

impl Database {
    /// `connection` opened by `db::open`: set up and migrated.
    pub fn new(connection: Connection, new_id: NewId, now: UtcNow) -> Self {
        #[cfg(test)]
        crate::tests::synced_rows_tests::forbid_deletes(&connection);
        Self {
            connection: Arc::new(Mutex::new(connection)),
            new_id,
            now,
        }
    }

    /// The id of a new row.
    pub(crate) fn new_id(&self) -> Uuid {
        (self.new_id)()
    }

    /// The moment a new row is made.
    pub(crate) fn now(&self) -> DateTime<Utc> {
        (self.now)()
    }

    /// The generator, for the functions that make more than a row.
    pub(crate) fn ids(&self) -> &NewId {
        &self.new_id
    }

    /// Reads in one transaction: what's read is consistent, also with
    /// another connection writing meanwhile.
    pub(crate) fn read<T>(
        &self,
        f: impl FnOnce(&Transaction) -> Result<T, AppError>,
    ) -> Result<T, AppError> {
        self.transaction(TransactionBehavior::Deferred, |tx| f(tx))
    }

    /// Writes in one transaction, all or nothing; `IMMEDIATE`: the write
    /// lock from the start, so it doesn't fail halfway on another writer.
    pub(crate) fn write<T>(
        &self,
        f: impl FnOnce(&Transaction) -> Result<T, AppError>,
    ) -> Result<T, AppError> {
        self.transaction(TransactionBehavior::Immediate, |tx| f(tx))
    }

    fn transaction<T>(
        &self,
        behavior: TransactionBehavior,
        f: impl FnOnce(&Transaction) -> Result<T, AppError>,
    ) -> Result<T, AppError> {
        let mut connection = self
            .connection
            .lock()
            .map_err(|_| AppError::IO(IOError::Msg("database lock poisoned".into())))?;
        let tx = connection
            .transaction_with_behavior(behavior)
            .map_err(sqlite)?;
        let value = f(&tx)?;
        tx.commit().map_err(sqlite)?;
        Ok(value)
    }
}

/// The first of the ids `make` gives, counted from 0, no row of the table
/// has, removed or not (`ids::first_free`).
pub(crate) fn free_id(
    tx: &Transaction,
    table: &str,
    make: impl Fn(u32) -> Uuid,
) -> Result<Uuid, AppError> {
    (0..=u32::MAX)
        .map(make)
        .map(|id| {
            tx.query_row(
                &format!("SELECT NOT EXISTS (SELECT 1 FROM {table} WHERE id = ?1)"),
                [Sql(id)],
                |row| row.get::<_, bool>(0),
            )
            .map(|free| free.then_some(id))
            .map_err(sqlite)
        })
        .find_map(Result::transpose)
        .unwrap_or_else(|| Err(not_found(&format!("a free id of {table}"))))
}

/// Writes `values` in the row `id`, not removed, of the table; nothing when
/// it has them already, NULLs included. Whether the row is there.
pub(crate) fn update_row(
    tx: &Transaction,
    table: &str,
    id: Uuid,
    values: &[(&str, &dyn ToSql)],
) -> Result<bool, AppError> {
    let names: Vec<&str> = values.iter().map(|(name, _)| *name).collect();
    let marks: Vec<String> = (2..values.len() + 2).map(|i| format!("?{i}")).collect();
    let set: Vec<String> = names
        .iter()
        .zip(&marks)
        .map(|(name, mark)| format!("{name} = {mark}"))
        .collect();
    let id = Sql(id);
    let params: Vec<&dyn ToSql> = std::iter::once(&id as &dyn ToSql)
        .chain(values.iter().map(|(_, value)| *value))
        .collect();
    tx.execute(
        &format!(
            "UPDATE {table} SET {} WHERE id = ?1 AND deleted = 0 AND ({}) IS NOT ({})",
            set.join(", "),
            names.join(", "),
            marks.join(", ")
        ),
        params.as_slice(),
    )
    .and_then(|_| {
        tx.query_row(
            &format!("SELECT EXISTS (SELECT 1 FROM {table} WHERE id = ?1 AND deleted = 0)"),
            [id],
            |row| row.get(0),
        )
    })
    .map_err(sqlite)
}

pub(crate) fn sqlite(e: rusqlite::Error) -> AppError {
    AppError::IO(IOError::Sqlite(e))
}

pub(crate) fn not_found(what: &str) -> AppError {
    AppError::IO(IOError::Msg(format!("not found: {what}")))
}
