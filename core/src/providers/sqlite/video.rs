//! The profiles of the videos of the matches in the database (TODO/001,
//! step 15): `match_videos`, `match_video_files`,
//! `match_video_corrections`, turned into the profile of today by
//! `VideoRows`, from A's side.
//!
//! - The profile is saved as a whole, but only the rows that change are
//!   written: its files keep their id and, unless moved, their place, one
//!   left out is marked removed. It's exported only with a
//!   whole archive. Where each file is is of this device
//!   (`match_video_paths`): a file may have no path here, its path is then
//!   empty; the exports rewrite the paths (`whole_archive`).
//! - Its events are referred to by their ids: an event corrected in its
//!   row (`SetWriter::update`) keeps its correction; the one of an event
//!   undone, or of a set removed, isn't read, but stays for when the event
//!   comes back.
//! - The video of a removed match, or of one of another team A or of a
//!   removed one, isn't read nor saved; it stays, and comes back with its match.

use crate::{
    domain::{
        MatchVideo, MatchVideoFile, VideoAnchor, VideoCorrection,
        adapters::{EventRefs, VideoRows},
        sql::Sql,
    },
    errors::{AppError, IOError},
    ids::NewId,
    places::{place, place_moved},
    providers::sqlite::{
        Database,
        matches::match_uuid,
        not_found,
        rows::{seen_sql, set_rows},
        sqlite,
    },
    video::{
        PendingIdentity, ReadVideo, Repoint, StoredProfile, VideoProfile, VideoProfiles, VideoUse,
    },
    video_copy::Content,
};
use async_trait::async_trait;
use chrono::{DateTime, FixedOffset, Utc};
use rusqlite::{OptionalExtension, Transaction, params};
use std::collections::{HashMap, HashSet};
use uuid::Uuid;

pub struct SqliteVideoProfiles(pub Database);

#[async_trait]
impl VideoProfiles for SqliteVideoProfiles {
    async fn read(&self, team_id: &Uuid, match_id: &str) -> Result<StoredProfile, AppError> {
        self.0
            .read(|tx| stored_video(tx, team_id, match_id).map(|(stored, _)| stored))
    }

    async fn uses(&self) -> Result<Vec<VideoUse>, AppError> {
        self.0.read(|tx| {
            tx.prepare(&format!(
                "SELECT m.id, a.name, coalesce(b.name, m.team_b_name, ''), m.start, p.path, f.name, f.size
                 FROM match_video_files f
                 JOIN match_video_paths p ON p.file_id = f.id
                 JOIN matches m ON m.id = f.match_id
                 JOIN teams a ON a.id = m.team_a
                 LEFT JOIN teams b ON b.id = m.team_b
                 WHERE {} AND f.deleted = 0
                 ORDER BY julianday(m.start), m.id, f.position, f.id",
                seen_sql("m")
            ))
            .and_then(|mut statement| {
                statement
                    .query_map([], |r| {
                        Ok(VideoUse {
                            match_id: r.get::<_, Sql<Uuid>>(0)?.0,
                            team: r.get(1)?,
                            opponent: r.get(2)?,
                            start: r.get::<_, Sql<DateTime<FixedOffset>>>(3)?.0,
                            path: r.get(4)?,
                            name: r.get(5)?,
                            size: r
                                .get::<_, Option<i64>>(6)?
                                .and_then(|s| u64::try_from(s).ok()),
                        })
                    })?
                    .collect::<Result<Vec<_>, _>>()
            })
            .map_err(sqlite)
        })
    }

    async fn repoint_all(&self, all: &[Repoint]) -> Result<(), AppError> {
        self.0.write(|tx| {
            all.iter().try_for_each(|one| {
                one.from.iter().try_for_each(|path| {
                    tx.execute(
                        "UPDATE match_video_files SET name = coalesce(name, ?2),
                         size = coalesce(size, ?3)
                         WHERE id IN (SELECT file_id FROM match_video_paths WHERE path = ?1)
                           AND (coalesce(name, ?2), coalesce(size, ?3)) IS NOT (name, size)",
                        params![path, one.name, one.size.and_then(|s| i64::try_from(s).ok())],
                    )
                    .and_then(|_| {
                        tx.execute(
                            "UPDATE match_video_paths SET path = ?2 WHERE path = ?1",
                            params![path, one.to],
                        )
                    })
                    .map(|_| ())
                    .map_err(sqlite)
                })?;
                one.content.as_ref().map_or(Ok(()), |content| {
                    fill_identity(tx, &one.to, content).map(drop)
                })
            })
        })
    }

    async fn pending_identities(&self) -> Result<Vec<PendingIdentity>, AppError> {
        self.0.read(|tx| {
            tx.prepare(&format!(
                "SELECT p.path, max(f.size)
                 FROM match_video_files f
                 JOIN match_video_paths p ON p.file_id = f.id
                 JOIN matches m ON m.id = f.match_id
                 WHERE {} AND f.deleted = 0
                 GROUP BY p.path
                 HAVING max(f.sha256) IS NULL
                 ORDER BY min(julianday(m.start)), p.path",
                seen_sql("m")
            ))
            .and_then(|mut statement| {
                statement
                    .query_map([], |r| {
                        Ok(PendingIdentity {
                            path: r.get(0)?,
                            size: r
                                .get::<_, Option<i64>>(1)?
                                .and_then(|s| u64::try_from(s).ok()),
                        })
                    })?
                    .collect::<Result<Vec<_>, _>>()
            })
            .map_err(sqlite)
        })
    }

    async fn identify(&self, paths: &[String], content: &Content) -> Result<usize, AppError> {
        self.0.write(|tx| {
            paths.iter().try_fold(0, |written, path| {
                fill_identity(tx, path, content).map(|n| written + n)
            })
        })
    }

    async fn move_file(
        &self,
        team_id: &Uuid,
        match_id: &str,
        file_id: &Uuid,
        past: &Uuid,
        earlier: bool,
    ) -> Result<ReadVideo, AppError> {
        self.0.write(|tx| {
            let id = match_of(tx, team_id, match_id)?;
            let listed: Vec<(Uuid, String)> = saved_files(tx, id)?
                .into_iter()
                .map(|f| (f.id, f.position))
                .collect();
            let (first, second) = match earlier {
                true => (past, file_id),
                false => (file_id, past),
            };
            let near = listed
                .iter()
                .zip(listed.iter().skip(1))
                .any(|((a, _), (b, _))| a == first && b == second);
            if !near {
                return Err(AppError::Changed(format!("video of match {match_id}")));
            }
            place_moved(&listed, file_id, earlier).map_or(Ok(()), |position| {
                tx.execute(
                    "UPDATE match_video_files SET position = ?2 WHERE id = ?1",
                    params![Sql(*file_id), position],
                )
                .map(|_| ())
                .map_err(sqlite)
            })?;
            read_video(tx, id)
        })
    }

    async fn write(
        &self,
        team_id: &Uuid,
        match_id: &str,
        read: &ReadVideo,
        profile: &VideoProfile,
    ) -> Result<ReadVideo, AppError> {
        self.0.write(|tx| {
            let id = match_of(tx, team_id, match_id)?;
            let now = read_video(tx, id)?;
            // of events that were there when it was read
            VideoRows::of(profile, id, &read.events)?;
            let profile = VideoProfile::retold(&read.profile, profile, |event| {
                read.events.retold(event, &now.events)
            })
            .and_then(|(read, mine)| VideoProfile::merged(&read, &mine, &now.profile))
            .ok_or_else(|| AppError::Changed(format!("video of match {match_id}")))?;
            write_video(
                tx,
                &VideoRows::of(&profile, id, &now.events)?,
                &now.events,
                self.0.ids(),
            )?;
            read_video(tx, id)
        })
    }
}

/// The video of the match as saved, an empty one without, and its events.
fn read_video(tx: &Transaction, id: Uuid) -> Result<ReadVideo, AppError> {
    let events = EventRefs::of(&set_rows(tx, id)?);
    let profile = video_rows(tx, id)?.map_or_else(VideoProfile::default, |r| r.profile(&events));
    Ok(ReadVideo { profile, events })
}

/// The profile of the match of team A `team_id`, if any, and its events.
pub(crate) fn stored_video(
    tx: &Transaction,
    team_id: &Uuid,
    match_id: &str,
) -> Result<(StoredProfile, EventRefs), AppError> {
    let id = match_of(tx, team_id, match_id)?;
    let events = EventRefs::of(&set_rows(tx, id)?);
    let stored = video_rows(tx, id)?.map_or(StoredProfile::Missing, |rows| {
        StoredProfile::Profile(rows.profile(&events))
    });
    Ok((stored, events))
}

/// The id of the match of team A `team_id`, neither removed.
fn match_of(tx: &Transaction, team_id: &Uuid, match_id: &str) -> Result<Uuid, AppError> {
    let id = match_uuid(match_id)?;
    tx.query_row(
        "SELECT EXISTS (SELECT 1 FROM matches m JOIN teams a ON a.id = m.team_a
                        WHERE m.id = ?1 AND m.team_a = ?2 AND m.deleted = 0 AND a.deleted = 0)",
        params![Sql(id), Sql(*team_id)],
        |row| row.get::<_, bool>(0),
    )
    .map_err(sqlite)
    .and_then(|found| match found {
        true => Ok(id),
        false => Err(not_found(&format!("match {match_id} of team {team_id}"))),
    })
}

/// The video of the match, if any: the files in their order, the
/// corrections in the order of the ids of their events.
pub(crate) fn video_rows(tx: &Transaction, match_id: Uuid) -> Result<Option<VideoRows>, AppError> {
    type AnchorColumns = (Option<Sql<DateTime<Utc>>>, Option<i64>, Option<Sql<Uuid>>);
    let anchor: Option<AnchorColumns> = tx
        .query_row(
            "SELECT anchor_at, anchor_offset_ms, anchor_event FROM match_videos
             WHERE match_id = ?1 AND deleted = 0",
            [Sql(match_id)],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
        )
        .optional()
        .map_err(sqlite)?;
    let Some(anchor) = anchor else {
        return Ok(None);
    };
    let anchor = match anchor {
        (Some(at), Some(offset_ms), event) => Some(VideoAnchor {
            at: at.0,
            offset_ms,
            event: event.map(|e| e.0),
        }),
        (None, None, None) => None,
        (at, offset, event) => {
            return Err(AppError::IO(IOError::Msg(format!(
                "video of match {match_id}: anchor not valid: {:?}, {offset:?}, {:?}",
                at.map(|a| a.0),
                event.map(|e| e.0)
            ))));
        }
    };
    let files = tx
        .prepare(
            "SELECT coalesce(p.path, ''), f.name, f.start, f.size, f.sha256, f.id
             FROM match_video_files f LEFT JOIN match_video_paths p ON p.file_id = f.id
             WHERE f.match_id = ?1 AND f.deleted = 0 ORDER BY f.position, f.id",
        )
        .and_then(|mut statement| {
            statement
                .query_map([Sql(match_id)], |r| {
                    Ok(MatchVideoFile {
                        id: Some(r.get::<_, Sql<Uuid>>(5)?.0),
                        match_id,
                        path: r.get(0)?,
                        name: r.get(1)?,
                        start: r
                            .get::<_, Option<Sql<DateTime<FixedOffset>>>>(2)?
                            .map(|s| s.0),
                        size: r
                            .get::<_, Option<i64>>(3)?
                            .and_then(|s| u64::try_from(s).ok()),
                        sha256: r.get(4)?,
                    })
                })?
                .collect::<Result<Vec<_>, _>>()
        })
        .map_err(sqlite)?;
    let corrections = tx
        .prepare(
            "SELECT event_id, by_ms FROM match_video_corrections
             WHERE match_id = ?1 AND deleted = 0 ORDER BY event_id",
        )
        .and_then(|mut statement| {
            statement
                .query_map([Sql(match_id)], |r| {
                    Ok(VideoCorrection {
                        match_id,
                        event_id: r.get::<_, Sql<Uuid>>(0)?.0,
                        by_ms: r.get(1)?,
                    })
                })?
                .collect::<Result<Vec<_>, _>>()
        })
        .map_err(sqlite)?;
    Ok(Some(VideoRows {
        row: MatchVideo { match_id, anchor },
        files,
        corrections,
    }))
}

/// What the files saved as `path` are, for the ones that don't know it: a
/// file of another size or with another digest is another file, left as it
/// is. How many rows learned something.
fn fill_identity(tx: &Transaction, path: &str, content: &Content) -> Result<usize, AppError> {
    let size =
        i64::try_from(content.size).map_err(|e| AppError::IO(IOError::Msg(e.to_string())))?;
    tx.execute(
        "UPDATE match_video_files SET size = coalesce(size, ?2), sha256 = coalesce(sha256, ?3)
         WHERE id IN (SELECT file_id FROM match_video_paths WHERE path = ?1)
           AND (size IS NULL OR size = ?2) AND (sha256 IS NULL OR sha256 = ?3)
           AND (size IS NULL OR sha256 IS NULL)",
        params![path, size, content.digest],
    )
    .map_err(sqlite)
}

/// What the database knows of the files by their paths, in the whole
/// archive: the same file can be in other matches.
fn identities(
    tx: &Transaction,
) -> Result<HashMap<String, (Option<u64>, Option<String>)>, AppError> {
    tx.prepare(
        "SELECT p.path, max(f.size), max(f.sha256) FROM match_video_files f
         JOIN match_video_paths p ON p.file_id = f.id
         WHERE f.size IS NOT NULL OR f.sha256 IS NOT NULL GROUP BY p.path",
    )
    .and_then(|mut statement| {
        statement
            .query_map([], |r| {
                Ok((
                    r.get::<_, String>(0)?,
                    (
                        r.get::<_, Option<i64>>(1)?
                            .and_then(|s| u64::try_from(s).ok()),
                        r.get::<_, Option<String>>(2)?,
                    ),
                ))
            })?
            .collect::<Result<HashMap<_, _>, _>>()
    })
    .map_err(sqlite)
}

/// The file with what the database already knows of it, which a profile
/// read before may not have (the screen open while the identity was
/// found): what it says counts; the SHA-256 of a file of another size is
/// not its own.
fn identified(
    file: &MatchVideoFile,
    known: &HashMap<String, (Option<u64>, Option<String>)>,
) -> MatchVideoFile {
    let (size, sha256) = known.get(&file.path).cloned().unwrap_or_default();
    let same = match (file.size, size) {
        (Some(a), Some(b)) => a == b,
        _ => true,
    };
    MatchVideoFile {
        size: file.size.or(size),
        sha256: file.sha256.clone().or(sha256.filter(|_| same)),
        ..file.clone()
    }
}

/// A file of the match as saved: what a profile tells it by, its id, or
/// when it has none its path (its name when it has no path here).
struct Saved {
    id: Uuid,
    position: String,
    path: String,
    name: Option<String>,
}

fn saved_files(tx: &Transaction, match_id: Uuid) -> Result<Vec<Saved>, AppError> {
    tx.prepare(
        "SELECT f.id, f.position, coalesce(p.path, ''), f.name
         FROM match_video_files f LEFT JOIN match_video_paths p ON p.file_id = f.id
         WHERE f.match_id = ?1 AND f.deleted = 0 ORDER BY f.position, f.id",
    )
    .and_then(|mut statement| {
        statement
            .query_map([Sql(match_id)], |r| {
                Ok(Saved {
                    id: r.get::<_, Sql<Uuid>>(0)?.0,
                    position: r.get(1)?,
                    path: r.get(2)?,
                    name: r.get(3)?,
                })
            })?
            .collect::<Result<_, _>>()
    })
    .map_err(sqlite)
}

/// The ids of `files` that are of the files of other matches.
fn of_others(
    tx: &Transaction,
    match_id: Uuid,
    files: &[MatchVideoFile],
) -> Result<HashSet<Uuid>, AppError> {
    files
        .iter()
        .filter_map(|f| f.id)
        .filter_map(|id| {
            tx.query_row(
                "SELECT EXISTS (SELECT 1 FROM match_video_files WHERE id = ?1 AND match_id <> ?2)",
                [Sql(id), Sql(match_id)],
                |r| r.get::<_, bool>(0),
            )
            .map(|there| there.then_some(id))
            .map_err(sqlite)
            .transpose()
        })
        .collect()
}

/// The id and the place of each of `files`, in their order: those it had
/// when saved already, wherever it is now; a new place only for the ones
/// added or moved. The id of a file added is its own, unless `taken` or of
/// one before it.
fn placed(
    files: &[MatchVideoFile],
    mut saved: Vec<Saved>,
    taken: HashSet<Uuid>,
    new_id: &NewId,
) -> Vec<(Uuid, String)> {
    let mut find =
        |found: &dyn Fn(&Saved) -> bool| saved.iter().position(found).map(|i| saved.remove(i));
    // all by their ids first: a path may be the one another file had
    let by_id: Vec<Option<Saved>> = files
        .iter()
        .map(|f| f.id.and_then(|id| find(&|s| s.id == id)))
        .collect();
    let had: Vec<Option<Saved>> = files
        .iter()
        .zip(by_id)
        .map(|(f, had)| {
            // one with an id is the file it says, or a new one
            had.or_else(|| match f.id {
                Some(_) => None,
                None => find(&|s| s.path == f.path && (!f.path.is_empty() || s.name == f.name)),
            })
        })
        .collect();
    let mut taken: HashSet<Uuid> = had.iter().flatten().map(|s| s.id).chain(taken).collect();
    let ids: Vec<Uuid> = files
        .iter()
        .zip(&had)
        .map(|(f, had)| match (had, f.id) {
            (Some(had), _) => had.id,
            (None, Some(id)) if taken.insert(id) => id,
            (None, _) => new_id(),
        })
        .collect();
    let stays = in_place(&had);
    ids.into_iter()
        .enumerate()
        .fold(Vec::<(Uuid, String)>::new(), |mut done, (i, id)| {
            let kept = |i: usize| {
                had.get(i)
                    .and_then(Option::as_ref)
                    .filter(|_| stays.contains(&i))
                    .map(|f| f.position.as_str())
            };
            let position = match kept(i) {
                Some(position) => position.to_string(),
                None => {
                    let last = done.last().map(|(_, position)| position.as_str());
                    place(last, (i + 1..had.len()).find_map(kept), &id)
                }
            };
            done.push((id, position));
            done
        })
}

/// Which of the files keep their place: the most that are in order already,
/// so that moving one writes only its own row.
fn in_place(had: &[Option<Saved>]) -> HashSet<usize> {
    // for each file, the longest run in order that ends with it
    let runs = had
        .iter()
        .enumerate()
        .fold(Vec::<Vec<usize>>::new(), |mut runs, (i, file)| {
            let run = file.as_ref().map_or_else(Vec::new, |file| {
                let before = runs
                    .iter()
                    .filter(|run| {
                        run.last()
                            .and_then(|last| had.get(*last))
                            .and_then(Option::as_ref)
                            .is_some_and(|last| last.position < file.position)
                    })
                    .max_by_key(|run| run.len());
                before.into_iter().flatten().copied().chain([i]).collect()
            });
            runs.push(run);
            runs
        });
    runs.into_iter()
        .max_by_key(Vec::len)
        .into_iter()
        .flatten()
        .collect()
}

/// The video of the match as `video` has it. Only the rows that change are
/// written; a file or a correction left out is marked removed. What refers
/// to an event not in `events` (undone, or of a removed set) isn't shown to
/// who saves, so it stays as it is: it comes back with its event.
pub(crate) fn write_video(
    tx: &Transaction,
    video: &VideoRows,
    events: &EventRefs,
    new_id: &NewId,
) -> Result<(), AppError> {
    let match_id = video.row.match_id;
    let id = Sql(match_id);
    let known = identities(tx)?;
    let saved = video_rows(tx, match_id)?;
    let anchor = match (video.row.anchor, saved.as_ref().and_then(|s| s.row.anchor)) {
        (Some(new), Some(old))
            if new.event.is_none()
                && (new.at, new.offset_ms) == (old.at, old.offset_ms)
                && old.event.is_some_and(|e| events.event_ref(e).is_none()) =>
        {
            Some(old)
        }
        (new, _) => new,
    };
    tx.execute(
        "INSERT INTO match_videos (match_id, anchor_at, anchor_offset_ms, anchor_event)
         VALUES (?1, ?2, ?3, ?4)
         ON CONFLICT (match_id) DO UPDATE SET anchor_at = excluded.anchor_at,
             anchor_offset_ms = excluded.anchor_offset_ms,
             anchor_event = excluded.anchor_event, deleted = 0
         WHERE anchor_at IS NOT excluded.anchor_at
             OR anchor_offset_ms IS NOT excluded.anchor_offset_ms
             OR anchor_event IS NOT excluded.anchor_event OR deleted <> 0",
        params![
            id,
            anchor.map(|a| Sql(a.at)),
            anchor.map(|a| a.offset_ms),
            anchor.and_then(|a| a.event).map(Sql),
        ],
    )
    .map_err(sqlite)?;
    let had = saved_files(tx, match_id)?;
    let before: Vec<Uuid> = had.iter().map(|f| f.id).collect();
    let places = placed(
        &video.files,
        had,
        of_others(tx, match_id, &video.files)?,
        new_id,
    );
    before
        .iter()
        .filter(|file| !places.iter().any(|(id, _)| id == *file))
        .try_for_each(|file| {
            tx.execute(
                "UPDATE match_video_files SET deleted = 1 WHERE id = ?1",
                [Sql(*file)],
            )
            .map_err(sqlite)
            .and_then(|_| write_path(tx, *file, ""))
        })?;
    video
        .files
        .iter()
        .map(|f| identified(f, &known))
        .zip(&places)
        .try_for_each(|(f, (file_id, position))| {
            tx.execute(
                "INSERT INTO match_video_files (id, match_id, position, name, start, size, sha256)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)
                 ON CONFLICT (id) DO UPDATE SET position = excluded.position,
                     name = excluded.name, start = excluded.start, size = excluded.size,
                     sha256 = excluded.sha256, deleted = 0
                 WHERE position <> excluded.position OR name IS NOT excluded.name
                     OR start IS NOT excluded.start OR size IS NOT excluded.size
                     OR sha256 IS NOT excluded.sha256 OR deleted <> 0",
                params![
                    Sql(*file_id),
                    id,
                    position,
                    f.name,
                    f.start.map(Sql),
                    f.size.and_then(|s| i64::try_from(s).ok()),
                    f.sha256
                ],
            )
            .map_err(sqlite)
            .and_then(|_| write_path(tx, *file_id, &f.path))
        })?;
    saved
        .iter()
        .flat_map(|s| &s.corrections)
        .filter(|old| events.event_ref(old.event_id).is_some())
        .filter(|old| !video.corrections.iter().any(|c| c.event_id == old.event_id))
        .try_for_each(|old| {
            tx.execute(
                "UPDATE match_video_corrections SET deleted = 1
                 WHERE match_id = ?1 AND event_id = ?2",
                params![id, Sql(old.event_id)],
            )
            .map(|_| ())
            .map_err(sqlite)
        })?;
    video.corrections.iter().try_for_each(|c| {
        tx.execute(
            "INSERT INTO match_video_corrections (match_id, event_id, by_ms)
             VALUES (?1, ?2, ?3)
             ON CONFLICT (match_id, event_id) DO UPDATE SET by_ms = excluded.by_ms, deleted = 0
             WHERE by_ms <> excluded.by_ms OR deleted <> 0",
            params![id, Sql(c.event_id), c.by_ms],
        )
        .map(|_| ())
        .map_err(sqlite)
    })
}

/// Where the file is on this device; none when `path` is empty.
fn write_path(tx: &Transaction, file_id: Uuid, path: &str) -> Result<(), AppError> {
    match path {
        "" => tx.execute(
            "DELETE FROM match_video_paths WHERE file_id = ?1",
            [Sql(file_id)],
        ),
        path => tx.execute(
            "INSERT INTO match_video_paths (file_id, path) VALUES (?1, ?2)
             ON CONFLICT (file_id) DO UPDATE SET path = excluded.path
             WHERE path <> excluded.path",
            params![Sql(file_id), path],
        ),
    }
    .map(|_| ())
    .map_err(sqlite)
}
