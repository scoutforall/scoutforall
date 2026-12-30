//! The competitions (D12): shared by the teams that play them, chosen or
//! created in the form of a match, edited and removed in their list.

use crate::{
    competition_form::CompetitionForm,
    domain::{Competition, sql::Sql},
    errors::{AppError, FormError},
    providers::sqlite::{Database, not_found, rows::seen_sql, sqlite, update_row},
};
use rusqlite::{OptionalExtension, Row, Transaction, params};
use uuid::Uuid;

const COLUMNS: &str = "id, name, format, season, gender, country, friendly, deleted";

fn competition(row: &Row) -> rusqlite::Result<Competition> {
    Ok(Competition {
        id: row.get::<_, Sql<Uuid>>(0)?.0,
        name: row.get(1)?,
        format: row.get(2)?,
        season: row.get(3)?,
        gender: row.get(4)?,
        country: row.get(5)?,
        friendly: row.get(6)?,
        deleted: row.get(7)?,
    })
}

/// The competition, removed or not.
pub(crate) fn competition_row(tx: &Transaction, id: Uuid) -> Result<Option<Competition>, AppError> {
    tx.query_row(
        &format!("SELECT {COLUMNS} FROM competitions WHERE id = ?1"),
        [Sql(id)],
        competition,
    )
    .optional()
    .map_err(sqlite)
}

/// The competition a match says it's played in, none when it's removed.
pub(crate) fn live_competition(
    tx: &Transaction,
    id: Option<Uuid>,
) -> Result<Option<Competition>, AppError> {
    let found = id.map(|id| competition_row(tx, id)).transpose()?;
    Ok(found.flatten().filter(|c| !c.deleted))
}

/// The competitions not removed, by name, then the most recent season.
pub(crate) fn competition_rows(tx: &Transaction) -> Result<Vec<Competition>, AppError> {
    tx.prepare(&format!(
        "SELECT {COLUMNS} FROM competitions WHERE deleted = 0
         ORDER BY name COLLATE NOCASE, season DESC, id"
    ))
    .and_then(|mut statement| {
        statement
            .query_map([], competition)?
            .collect::<Result<_, _>>()
    })
    .map_err(sqlite)
}

pub(crate) fn insert_competition(tx: &Transaction, c: &Competition) -> Result<(), AppError> {
    tx.execute(
        &format!("INSERT INTO competitions ({COLUMNS}) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)"),
        params![
            Sql(c.id),
            c.name,
            c.format,
            c.season,
            c.gender,
            c.country,
            c.friendly,
            c.deleted
        ],
    )
    .map(|_| ())
    .map_err(sqlite)
}

fn write_competition(tx: &Transaction, c: &Competition) -> Result<(), AppError> {
    match update_row(
        tx,
        "competitions",
        c.id,
        &[
            ("name", &c.name),
            ("format", &c.format),
            ("season", &c.season),
            ("gender", &c.gender),
            ("country", &c.country),
            ("friendly", &c.friendly),
        ],
    )? {
        false => Err(not_found(&format!("competition {}", c.id))),
        _ => Ok(()),
    }
}

pub struct SqliteCompetitions(Database);

impl SqliteCompetitions {
    pub fn new(db: Database) -> Self {
        Self(db)
    }

    /// The competitions not removed, by name, then the most recent season.
    pub fn read_all(&self) -> Result<Vec<Competition>, AppError> {
        self.0.read(competition_rows)
    }

    /// The competition, removed or not.
    pub fn read(&self, id: Uuid) -> Result<Option<Competition>, AppError> {
        self.0.read(|tx| competition_row(tx, id))
    }

    /// The competitions not removed, as `read_all`, each with how many
    /// matches seen are played in it.
    pub fn read_counted(&self) -> Result<Vec<(Competition, u32)>, AppError> {
        self.0.read(|tx| {
            let counts: std::collections::HashMap<Uuid, u32> = tx
                .prepare(&format!(
                    "SELECT m.competition_id, COUNT(*) FROM matches m
                     WHERE {} AND m.competition_id IS NOT NULL
                     GROUP BY m.competition_id",
                    seen_sql("m")
                ))
                .and_then(|mut statement| {
                    statement
                        .query_map([], |r| Ok((r.get::<_, Sql<Uuid>>(0)?.0, r.get(1)?)))?
                        .collect::<Result<_, _>>()
                })
                .map_err(sqlite)?;
            Ok(competition_rows(tx)?
                .into_iter()
                .map(|c| {
                    let n = counts.get(&c.id).copied().unwrap_or(0);
                    (c, n)
                })
                .collect())
        })
    }

    /// Writes the competition as edited (its form validated): its matches
    /// keep their own `friendly`. A competition removed or not there is
    /// not written.
    pub fn update(&self, c: &Competition) -> Result<(), AppError> {
        self.0.write(|tx| write_competition(tx, c))
    }

    /// Saves what was changed in `form` since it was `read`, on the
    /// competition as it's now; the same field changed elsewhere, or a form
    /// not valid: `AppError::Form`, nothing saved.
    pub fn edit(
        &self,
        id: Uuid,
        read: &CompetitionForm,
        form: &CompetitionForm,
    ) -> Result<(), AppError> {
        self.0.write(|tx| {
            let now = competition_row(tx, id)?
                .filter(|c| !c.deleted)
                .ok_or_else(|| not_found(&format!("competition {id}")))?;
            let others = competition_rows(tx)?;
            let edited = CompetitionForm::merged(read, form, &CompetitionForm::of(&now))
                .and_then(|form| form.validate(&now, &others))
                .map_err(FormError::Competition)?;
            write_competition(tx, &edited)
        })
    }

    /// Removes the competition (only its flag: D7); its matches stay, read
    /// without a competition, their stage and round as they were: they
    /// aren't written, and have it again if it comes back.
    pub fn remove(&self, id: Uuid) -> Result<(), AppError> {
        self.0.write(|tx| {
            let changed = tx
                .execute(
                    "UPDATE competitions SET deleted = 1 WHERE id = ?1 AND deleted = 0",
                    [Sql(id)],
                )
                .map_err(sqlite)?;
            match changed {
                0 => Err(not_found(&format!("competition {id}"))),
                _ => Ok(()),
            }
        })
    }
}
