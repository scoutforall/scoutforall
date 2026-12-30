//! The matches to upload, read from the database (TODO/001, D14): the
//! archive in the format of the files of today, from A's side, the same
//! the API had before the database, and, when both teams were scouted
//! (`"both"`), the sets of B in files of their own: random ids, no names.

use crate::{
    analytics::upload::{
        MatchContext, SideB, ToUpload, UploadSource, written_set_files, written_set_files_of_b,
    },
    domain::{Home, ScoutingMode, TeamRef, sql::Sql},
    errors::AppError,
    localization::Language,
    providers::sqlite::{
        Database,
        competitions::competition_row,
        matches::{match_uuid, replayed},
        rows::{live_team, match_rows, team_row},
        sets::numbered,
        sqlite,
        teams::read_team,
    },
    shapes::{country::CountryCode, r#match::MatchEntry, team::TeamEntry},
};
use async_trait::async_trait;
use rusqlite::{OptionalExtension, Transaction, params};
use uuid::Uuid;

pub struct SqliteUploads {
    db: Database,
    language: Language,
}

impl SqliteUploads {
    pub fn new(db: Database, language: Language) -> Self {
        Self { db, language }
    }
}

#[async_trait]
impl UploadSource for SqliteUploads {
    /// A match removed, or of another team A, can't be read.
    async fn read(&self, team_id: &Uuid, match_id: &str) -> Result<ToUpload, AppError> {
        self.db.read(|tx| {
            let team = read_team(tx, team_id)?;
            let (entry, _) = replayed(tx, &team, match_id, &self.language)?;
            let file_id = legacy_id(tx, match_uuid(match_id)?, team_id)?
                .unwrap_or_else(|| match_id.to_string());
            let details = details_of(tx, &team, match_id, &self.language)?;
            Ok(ToUpload {
                set_files: written_set_files(&entry)?,
                file_id,
                entry,
                opponent_country: details.opponent_country,
                neutral: details.neutral,
                context: details.context,
                side_b: details.side_b,
            })
        })
    }
}

/// What the upload tells of a match besides team A's side.
#[derive(Default)]
struct Details {
    opponent_country: Option<CountryCode>,
    neutral: bool,
    context: MatchContext,
    side_b: Option<SideB>,
}

/// The country of team B when it's a team (also when removed since),
/// whether the match was played on neutral ground, what it's played for
/// (its competition also when removed since), and team B's sets when both
/// teams were scouted and B isn't removed.
fn details_of(
    tx: &Transaction,
    team: &TeamEntry,
    match_id: &str,
    language: &Language,
) -> Result<Details, AppError> {
    let Some(rows) = match_rows(tx, match_uuid(match_id)?)? else {
        return Ok(Details::default());
    };
    let opponent_country = match &rows.row.team_b {
        TeamRef::Team(b) => team_row(tx, *b)?.and_then(|b| b.country),
        TeamRef::Name(_) => None,
    };
    let neutral = rows.row.home == Home::Neutral;
    let competition = rows
        .row
        .competition_id
        .map(|id| competition_row(tx, id))
        .transpose()?
        .flatten();
    let context = MatchContext::new(rows.row.friendly, competition.as_ref(), rows.row.stage);
    let side_b = match (rows.row.scouting, &rows.row.team_b) {
        (ScoutingMode::Both, TeamRef::Team(b)) if live_team(tx, *b)? => {
            let team_b = read_team(tx, b)?;
            rows.entry_of_b(team, &team_b)?
                .map(|e| {
                    numbered(e.sets.clone(), language, match_id)
                        .map(|sets| MatchEntry { sets, ..e })
                })
                .transpose()?
                .map(|e| {
                    written_set_files_of_b(&e).map(|set_files| SideB {
                        team_id: team_b.id,
                        set_files,
                    })
                })
                .transpose()?
        }
        _ => None,
    };
    Ok(Details {
        opponent_country,
        neutral,
        context,
        side_b,
    })
}

/// Where the match was before the database, when it was in a folder of
/// its team A: its file keeps the name it had.
fn legacy_id(tx: &Transaction, id: Uuid, team_a: &Uuid) -> Result<Option<String>, AppError> {
    tx.query_row(
        "SELECT legacy_id FROM matches
         WHERE id = ?1 AND legacy_team = ?2 AND legacy_id IS NOT NULL",
        params![Sql(id), Sql(*team_a)],
        |row| row.get(0),
    )
    .optional()
    .map_err(sqlite)
}
