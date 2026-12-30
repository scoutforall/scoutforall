use crate::{
    domain::sql::Sql,
    errors::{AppError, IOError},
    logging::logger::log_error,
    providers::{
        sqlite::{
            Database, not_found,
            persons::player_now,
            rows::{
                ASKED_LIVE, live_team, seen_sql, team_ids, team_rows, write_player, write_team,
            },
            sqlite,
            summary::forget_team,
            update_row,
        },
        team_reader::TeamReader,
        team_writer::{PlayerInput, TeamInput, TeamWriter},
    },
    shapes::{
        listed::{Listed, Unreadable},
        player::PlayerEntry,
        team::TeamEntry,
    },
};
use async_trait::async_trait;
use rusqlite::Transaction;
use uuid::Uuid;

pub struct SqliteTeamReader(Database);

impl SqliteTeamReader {
    pub fn new(db: Database) -> Self {
        Self(db)
    }

    /// The team, removed or not: what the matches of a removed team A are
    /// read with, for its team B.
    pub fn read_any(&self, team_id: &Uuid) -> Result<TeamEntry, AppError> {
        self.0.read(|tx| read_any_team(tx, team_id))
    }

    /// Whether a team was ever saved here, a removed one too: the data of
    /// an installation used before.
    pub fn any_team_ever(&self) -> Result<bool, AppError> {
        self.0.read(|tx| {
            tx.query_row("SELECT EXISTS (SELECT 1 FROM teams)", [], |row| row.get(0))
                .map_err(sqlite)
        })
    }
}

/// The team not removed, or an error.
pub(crate) fn read_team(tx: &Transaction, team_id: &Uuid) -> Result<TeamEntry, AppError> {
    match live_team(tx, *team_id)? {
        true => read_any_team(tx, team_id),
        false => Err(not_found(&format!("team {team_id}"))),
    }
}

/// The team, removed or not: what its matches seen by the other team are
/// read with.
pub(crate) fn read_any_team(tx: &Transaction, team_id: &Uuid) -> Result<TeamEntry, AppError> {
    team_rows(tx, *team_id)?
        .ok_or_else(|| not_found(&format!("team {team_id}")))?
        .entry()
}

#[async_trait]
impl TeamReader for SqliteTeamReader {
    async fn read_all(&self) -> Result<Vec<Listed<TeamEntry>>, AppError> {
        self.0.read(|tx| {
            Ok(team_ids(tx)?
                .into_iter()
                .map(|id| {
                    Uuid::parse_str(&id)
                        .map_err(|_| AppError::IO(IOError::Msg(format!("team id {id:?}"))))
                        .and_then(|team| read_team(tx, &team))
                        .map_err(|e| {
                            log_error(&format!("team {id:?} is unreadable: {e}"));
                            Unreadable { id, reason: None }
                        })
                })
                .collect())
        })
    }

    async fn read_single(&self, team_id: &Uuid) -> Result<TeamEntry, AppError> {
        self.0.read(|tx| read_team(tx, team_id))
    }

    async fn exists(&self, team_id: &Uuid) -> Result<bool, AppError> {
        self.0.read(|tx| {
            tx.query_row(
                "SELECT EXISTS (SELECT 1 FROM teams WHERE id = ?1 AND deleted = 0)",
                [Sql(*team_id)],
                |row| row.get(0),
            )
            .map_err(sqlite)
        })
    }
}

pub struct SqliteTeamWriter(Database);

impl SqliteTeamWriter {
    pub fn new(db: Database) -> Self {
        Self(db)
    }
}

/// The data of the team, never its players.
fn update_team(tx: &Transaction, team: &TeamEntry) -> Result<TeamEntry, AppError> {
    match update_row(
        tx,
        "teams",
        team.id,
        &[
            ("name", &team.name),
            ("year", &team.year),
            ("classification", &team.classification),
            ("gender", &team.gender),
            ("country", &team.country),
        ],
    )? {
        true => forget_team(tx, team.id).and_then(|()| read_team(tx, &team.id)),
        false => Err(not_found(&format!("team {}", team.id))),
    }
}

/// An error when another player of the team as it's now has the number of
/// `player`: the form was checked before, on the team as it was.
fn number_free(team: &TeamEntry, player: &PlayerEntry) -> Result<(), AppError> {
    let taken = team
        .active_players()
        .iter()
        .any(|p| p.id != player.id && p.number == player.number);
    match taken {
        true => Err(AppError::Changed(format!(
            "number {} of team {}",
            player.number, team.id
        ))),
        false => Ok(()),
    }
}

#[async_trait]
impl TeamWriter for SqliteTeamWriter {
    async fn save(&self, input: TeamInput) -> Result<TeamEntry, AppError> {
        match input {
            TeamInput::New {
                id,
                name,
                classification,
                gender,
                country,
                year,
                players,
            } => {
                let team = TeamEntry {
                    id: id.unwrap_or_else(|| self.0.new_id()),
                    name,
                    classification,
                    gender,
                    country,
                    year,
                    players,
                };
                self.0.write(|tx| write_team(tx, &team, self.0.now()))?;
                Ok(team)
            }
            TeamInput::Existing(team) => self.0.write(|tx| update_team(tx, &team)),
        }
    }

    async fn edit(&self, read: &TeamEntry, team: TeamEntry) -> Result<TeamEntry, AppError> {
        let data = |t: &TeamEntry| {
            let TeamEntry {
                id,
                name,
                year,
                classification,
                gender,
                country,
                players: _,
            } = t;
            (*id, name.clone(), *year, *classification, *gender, *country)
        };
        self.0.write(|tx| {
            let now = read_team(tx, &team.id)?;
            match data(&now) == data(read) {
                true => update_team(tx, &team),
                false => Err(AppError::Changed(format!("team {}", team.id))),
            }
        })
    }

    async fn edit_player(
        &self,
        read: &PlayerEntry,
        player: PlayerEntry,
        team: &mut TeamEntry,
    ) -> Result<PlayerEntry, AppError> {
        *team = self.0.write(|tx| {
            let there = read_team(tx, &team.id)?;
            if player_now(tx, &there, player.id)?.as_ref() != Some(read) {
                return Err(AppError::Changed(format!("player {}", player.id)));
            }
            number_free(&there, &player)?;
            write_player(tx, team.id, &player, self.0.now())?;
            read_team(tx, &team.id)
        })?;
        Ok(player)
    }

    async fn add_players(
        &self,
        team_id: &Uuid,
        players: &[PlayerEntry],
    ) -> Result<TeamEntry, AppError> {
        // nobody to add: only read, without waiting for who is writing
        if players.is_empty() {
            return self.0.read(|tx| read_team(tx, team_id));
        }
        self.0.write(|tx| {
            read_team(tx, team_id)?;
            players
                .iter()
                .try_for_each(|player| write_player(tx, *team_id, player, self.0.now()))?;
            read_team(tx, team_id)
        })
    }

    async fn save_player(
        &self,
        input: PlayerInput,
        team: &mut TeamEntry,
    ) -> Result<PlayerEntry, AppError> {
        let player = match input {
            PlayerInput::New {
                name,
                role,
                number,
                details,
            } => {
                let player = details.given_to(PlayerEntry {
                    name,
                    role: Some(role),
                    number,
                    ..PlayerEntry::new(self.0.new_id())
                });
                *team = self.0.write(|tx| {
                    number_free(&read_team(tx, &team.id)?, &player)?;
                    write_player(tx, team.id, &player, self.0.now())?;
                    read_team(tx, &team.id)
                })?;
                return Ok(player);
            }
            PlayerInput::Existing(existing) => existing,
        };
        *team = self
            .add_players(&team.id, std::slice::from_ref(&player))
            .await?;
        Ok(player)
    }

    /// The membership is removed, never the person: a player a match tells
    /// of stays in the team, removed, the others are no longer read.
    async fn remove_player(&self, player_id: Uuid, team: &mut TeamEntry) -> Result<(), AppError> {
        *team = self.0.write(|tx| {
            read_team(tx, &team.id)?;
            tx.execute(
                "UPDATE team_members SET deleted = 1
                 WHERE team_id = ?1 AND person_id = ?2 AND deleted = 0",
                [Sql(team.id), Sql(player_id)],
            )
            .map_err(sqlite)?;
            forget_team(tx, team.id)?;
            read_team(tx, &team.id)
        })?;
        Ok(())
    }

    /// D16: only the team is marked removed, nothing it has is written: it
    /// all comes back with it. What it hides is told by who reads: its
    /// training, its matches against a name or a removed team
    /// (`rows::seen_sql`); those against a team stay to it.
    async fn remove(&self, team_id: &Uuid) -> Result<(), AppError> {
        self.0.write(|tx| {
            let removed = tx
                .execute(
                    "UPDATE teams SET deleted = 1 WHERE id = ?1 AND deleted = 0",
                    [Sql(*team_id)],
                )
                .map_err(sqlite)?;
            match removed {
                0 => Ok(()),
                _ => forget_team(tx, *team_id),
            }
        })
    }
}

/// The matches the team `?1` plays with a team not removed: they stay to it.
const WITH_A_TEAM: &str = "EXISTS (SELECT 1 FROM teams o WHERE o.deleted = 0 AND o.id <> ?1
                                   AND o.id IN (m.team_a, m.team_b))";

/// The matches seen of team `team`, not removed, chosen by `filter`.
fn match_ids_where(tx: &Transaction, team: Uuid, filter: &str) -> Result<Vec<Uuid>, AppError> {
    tx.prepare(&format!(
        "SELECT m.id FROM matches m
         WHERE ?1 IN (m.team_a, m.team_b) AND {ASKED_LIVE} AND {} AND ({filter})
         ORDER BY m.start, m.id",
        seen_sql("m")
    ))
    .and_then(|mut statement| {
        statement
            .query_map([Sql(team)], |row| row.get::<_, Sql<Uuid>>(0).map(|id| id.0))?
            .collect::<Result<_, _>>()
    })
    .map_err(sqlite)
}

/// What removing a team does to its matches (D16), for the confirmation.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct TeamRemoval {
    /// against a team: they stay to it
    pub kept: usize,
    /// against a name or a removed team: no longer seen, like the team
    pub removed: usize,
    /// the sessions of training, no longer seen either
    pub sessions: usize,
}

impl SqliteTeamReader {
    /// The matches `TeamWriter::remove` would hide with the team.
    pub fn removed_matches(&self, team_id: &Uuid) -> Result<Vec<Uuid>, AppError> {
        self.0
            .read(|tx| match_ids_where(tx, *team_id, &format!("NOT {WITH_A_TEAM}")))
    }

    /// What `TeamWriter::remove` would do to the matches of the team.
    pub fn removal(&self, team_id: &Uuid) -> Result<TeamRemoval, AppError> {
        self.0.read(|tx| {
            let count = |filter: &str| match_ids_where(tx, *team_id, filter).map(|m| m.len());
            Ok(TeamRemoval {
                kept: count(WITH_A_TEAM)?,
                removed: count(&format!("NOT {WITH_A_TEAM}"))?,
                sessions: usize::try_from(
                    tx.query_row(
                        "SELECT count(*) FROM training_sessions s JOIN teams t ON t.id = s.team_id
                         WHERE s.team_id = ?1 AND s.deleted = 0 AND t.deleted = 0",
                        [Sql(*team_id)],
                        |row| row.get::<_, i64>(0),
                    )
                    .map_err(sqlite)?,
                )
                .unwrap_or_default(),
            })
        })
    }
}
