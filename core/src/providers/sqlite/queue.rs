use crate::{
    analytics::queue::{PendingUpload, UploadQueue},
    domain::sql::Sql,
    errors::AppError,
    providers::{
        queue_reader::QueueReader,
        queue_writer::QueueWriter,
        sqlite::{Database, matches::match_uuid, sqlite},
    },
};
use async_trait::async_trait;
use rusqlite::params;
use std::collections::HashSet;
use uuid::Uuid;

/// The upload queue: the team of a match is its team A. The matches of a
/// removed team A wait, not told nor lost, until the team comes back.
pub struct SqliteQueue(Database);

impl SqliteQueue {
    pub fn new(db: Database) -> Self {
        Self(db)
    }
}

#[async_trait]
impl QueueReader for SqliteQueue {
    async fn load(&self) -> Result<UploadQueue, AppError> {
        self.0.read(|tx| {
            tx.prepare(
                "SELECT q.match_id, m.team_a, q.queued_at, q.retry_count
                 FROM upload_queue q JOIN matches m ON m.id = q.match_id
                      JOIN teams a ON a.id = m.team_a AND a.deleted = 0
                 ORDER BY q.position",
            )
            .and_then(|mut statement| {
                statement
                    .query_map([], |row| {
                        Ok(PendingUpload {
                            match_id: row.get::<_, Sql<Uuid>>(0)?.0.to_string(),
                            team_id: row.get::<_, Sql<Uuid>>(1)?.0,
                            queued_at: row.get(2)?,
                            // saved as counted, shown up to 255
                            retry_count: u8::try_from(row.get::<_, i64>(3)?).unwrap_or(u8::MAX),
                        })
                    })?
                    .collect::<Result<_, _>>()
            })
            .map(UploadQueue::of)
            .map_err(sqlite)
        })
    }
}

#[async_trait]
impl QueueWriter for SqliteQueue {
    /// In place of what was read of it, in its order: a match it never
    /// told of (of a team removed then, or queued since) stays after it.
    ///
    /// Only the matches of this device join it (`matches_born_here`): one
    /// that came from a file, even corrected here, is sent by who scouted
    /// it. What waits already stays, wherever it comes from.
    async fn save(&self, queue: &UploadQueue) -> Result<(), AppError> {
        let pending = queue
            .pending()
            .iter()
            .map(|p| match_uuid(&p.match_id).map(|id| (id, p)))
            .collect::<Result<Vec<_>, _>>()?;
        let read = queue
            .read()
            .iter()
            .map(|id| match_uuid(id))
            .collect::<Result<Vec<_>, _>>()?;
        self.0.write(|tx| {
            let saved: Vec<(Uuid, i64, i64)> = tx
                .prepare(
                    "SELECT match_id, queued_at, retry_count FROM upload_queue ORDER BY position",
                )
                .and_then(|mut statement| {
                    statement
                        .query_map([], |r| {
                            Ok((r.get::<_, Sql<Uuid>>(0)?.0, r.get(1)?, r.get(2)?))
                        })?
                        .collect::<Result<_, _>>()
                })
                .map_err(sqlite)?;
            let here: HashSet<Uuid> = tx
                .prepare("SELECT match_id FROM matches_born_here")
                .and_then(|mut statement| {
                    statement
                        .query_map([], |r| r.get::<_, Sql<Uuid>>(0).map(|id| id.0))?
                        .collect::<Result<_, _>>()
                })
                .map_err(sqlite)?;
            let before: HashSet<Uuid> = saved.iter().map(|(id, ..)| *id).collect();
            let waiting = saved.into_iter().filter(|(id, ..)| {
                !read.contains(id) && !pending.iter().any(|(other, _)| other == id)
            });
            tx.execute("DELETE FROM upload_queue", []).map_err(sqlite)?;
            pending
                .iter()
                .filter(|(id, _)| before.contains(id) || here.contains(id))
                .map(|(id, p)| (*id, p.queued_at, i64::from(p.retry_count)))
                .chain(waiting)
                .zip(0_i64..)
                .try_for_each(|((id, queued_at, retry_count), position)| {
                    tx.execute(
                        "INSERT INTO upload_queue (match_id, position, queued_at, retry_count)
                         VALUES (?1, ?2, ?3, ?4)",
                        params![Sql(id), position, queued_at, retry_count],
                    )
                    .map(|_| ())
                    .map_err(sqlite)
                })
        })
    }

    async fn drop_gone(&self, team_id: &Uuid, match_id: &str) -> Result<bool, AppError> {
        let id = match_uuid(match_id)?;
        self.0.write(|tx| {
            tx.execute(
                "DELETE FROM upload_queue WHERE match_id = ?1 AND NOT EXISTS
                     (SELECT 1 FROM matches WHERE id = ?1 AND team_a = ?2 AND deleted = 0)",
                params![Sql(id), Sql(*team_id)],
            )
            .map(|dropped| dropped > 0)
            .map_err(sqlite)
        })
    }
}
