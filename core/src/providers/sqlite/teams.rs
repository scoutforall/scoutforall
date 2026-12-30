use crate::{
    domain::{Team, sql::Sql},
    errors::{AppError, IOError},
    logging::logger::log_error,
    providers::{
        sqlite::{
            Database, not_found,
            rows::{team_ids, team_row, team_rows, write_player, write_team},
            sqlite,
            summary::{forget_team, refresh},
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
use rusqlite::{Transaction, params};
use uuid::Uuid;

pub struct SqliteTeamReader(Database);

impl SqliteTeamReader {
    pub fn new(db: Database) -> Self {
        Self(db)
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
            TeamInput::Existing(team) => self.0.write(|tx| {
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
            }),
        }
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
            } => details.given_to(PlayerEntry {
                name,
                role: Some(role),
                number,
                ..PlayerEntry::new(self.0.new_id())
            }),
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

    /// D16: the matches against a name are removed with the team, those
    /// against a team stay to it, the removed team becoming a name (when
    /// it was A, B becomes A). What the removed team scouted of them is
    /// lost. The persons stay, and so do its memberships, its logo and the
    /// videos of its matches.
    async fn remove(&self, team_id: &Uuid) -> Result<(), AppError> {
        self.0.write(|tx| {
            let Some(team) = team_row(tx, *team_id)?.filter(|t| !t.deleted) else {
                return Ok(());
            };
            match_ids_where(tx, *team_id, AGAINST_A_NAME)?
                .into_iter()
                .try_for_each(|m| {
                    // their rows of the cache go with `forget_team` below
                    tx.execute("UPDATE matches SET deleted = 1 WHERE id = ?1", [Sql(m)])
                        .map(|_| ())
                        .map_err(sqlite)
                })?;
            // A's status doesn't come from B: its row of the cache holds
            match_ids_where(tx, *team_id, AS_B)?
                .into_iter()
                .try_for_each(|m| b_lost(tx, m, &team))?;
            match_ids_where(tx, *team_id, AS_A_AGAINST_A_TEAM)?
                .into_iter()
                .try_for_each(|m| {
                    a_lost(tx, m, &team)?;
                    refresh(tx, m)
                })?;
            tx.execute(
                "UPDATE teams SET deleted = 1 WHERE id = ?1",
                [Sql(*team_id)],
            )
            .map_err(sqlite)?;
            // its training goes with it (TODO/021 §2)
            [
                "training_sessions",
                "microcycles",
                "mesocycles",
                "training_programs",
            ]
            .iter()
            .try_for_each(|table| {
                tx.execute(
                    &format!("UPDATE {table} SET deleted = 1 WHERE team_id = ?1 AND deleted = 0"),
                    [Sql(*team_id)],
                )
                .map(|_| ())
                .map_err(sqlite)
            })?;
            forget_team(tx, *team_id)
        })
    }
}

/// The matches of team A against a name (or a removed team).
const AGAINST_A_NAME: &str = "team_a = ?1 AND NOT EXISTS (SELECT 1 FROM teams b
                                    WHERE b.id = matches.team_b AND b.deleted = 0)";
/// The matches of team A against a team.
const AS_A_AGAINST_A_TEAM: &str = "team_a = ?1 AND EXISTS (SELECT 1 FROM teams b
                                         WHERE b.id = matches.team_b AND b.deleted = 0)";
/// The matches of team B.
const AS_B: &str = "team_b = ?1";

/// The matches not removed of team `team` chosen by `filter`.
fn match_ids_where(tx: &Transaction, team: Uuid, filter: &str) -> Result<Vec<Uuid>, AppError> {
    tx.prepare(&format!(
        "SELECT id FROM matches WHERE deleted = 0 AND ({filter}) ORDER BY start, id"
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
    /// against a name: removed with the team
    pub removed: usize,
    /// the sessions of training, removed with the team
    pub sessions: usize,
}

impl SqliteTeamReader {
    /// The matches `TeamWriter::remove` would remove with the team.
    pub fn removed_matches(&self, team_id: &Uuid) -> Result<Vec<Uuid>, AppError> {
        self.0
            .read(|tx| match_ids_where(tx, *team_id, AGAINST_A_NAME))
    }

    /// What `TeamWriter::remove` would do to the matches of the team.
    pub fn removal(&self, team_id: &Uuid) -> Result<TeamRemoval, AppError> {
        self.0.read(|tx| {
            let count = |filter: &str| match_ids_where(tx, *team_id, filter).map(|m| m.len());
            Ok(TeamRemoval {
                kept: count(AS_A_AGAINST_A_TEAM)? + count(AS_B)?,
                removed: count(AGAINST_A_NAME)?,
                sessions: usize::try_from(
                    tx.query_row(
                        "SELECT count(*) FROM training_sessions WHERE team_id = ?1 AND deleted = 0",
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

/// Team B `team` is removed: B becomes its name, the match is scouted
/// only on A's side, what was scouted of B is lost.
fn b_lost(tx: &Transaction, m: Uuid, team: &Team) -> Result<(), AppError> {
    tx.execute(
        "UPDATE events SET deleted = 1 WHERE match_id = ?1 AND side = 'b' AND deleted = 0",
        [Sql(m)],
    )
    .and_then(|_| {
        tx.execute(
            "UPDATE set_lineups SET deleted = 1
             WHERE match_id = ?1 AND side = 'b' AND deleted = 0",
            [Sql(m)],
        )
    })
    .and_then(|_| {
        tx.execute(
            "UPDATE match_roster SET deleted = 1
             WHERE match_id = ?1 AND team_id = ?2 AND deleted = 0",
            params![Sql(m), Sql(team.id)],
        )
    })
    .and_then(|_| {
        tx.execute(
            "UPDATE matches SET team_b = NULL, team_b_name = ?2, scouting = 'a' WHERE id = ?1",
            params![Sql(m), team.name],
        )
    })
    .map(|_| ())
    .map_err(sqlite)
}

/// Team A `team` is removed: B becomes A, against the name of the removed
/// team. The sides of everything swap; what was scouted of the removed
/// team is lost, and so is a set left without the lineup of the new A
/// (all of them when only A was scouted). The match no longer waits to be
/// uploaded: what A scouted is gone.
fn a_lost(tx: &Transaction, m: Uuid, team: &Team) -> Result<(), AppError> {
    tx.execute(
        "UPDATE events SET side = CASE side WHEN 'a' THEN 'b' ELSE 'a' END,
             deleted = CASE side WHEN 'a' THEN 1 ELSE deleted END
         WHERE match_id = ?1",
        [Sql(m)],
    )
    .and_then(|_| {
        tx.execute(
            "UPDATE set_lineups SET deleted = 1
             WHERE match_id = ?1 AND side = 'a' AND deleted = 0",
            [Sql(m)],
        )
    })
    .and_then(|_| {
        tx.execute(
            "INSERT INTO set_lineups (match_id, set_number, side, p1, p2, p3, p4, p5, p6,
                 libero, fallback_libero, setter)
             SELECT match_id, set_number, 'a', p1, p2, p3, p4, p5, p6,
                 libero, fallback_libero, setter
             FROM set_lineups WHERE match_id = ?1 AND side = 'b' AND deleted = 0
             ON CONFLICT (match_id, set_number, side) DO UPDATE SET
                 p1 = excluded.p1, p2 = excluded.p2, p3 = excluded.p3, p4 = excluded.p4,
                 p5 = excluded.p5, p6 = excluded.p6, libero = excluded.libero,
                 fallback_libero = excluded.fallback_libero, setter = excluded.setter,
                 deleted = 0",
            [Sql(m)],
        )
    })
    .and_then(|_| {
        tx.execute(
            "UPDATE set_lineups SET deleted = 1
             WHERE match_id = ?1 AND side = 'b' AND deleted = 0",
            [Sql(m)],
        )
    })
    .and_then(|_| {
        tx.execute(
            "UPDATE sets SET serving = CASE serving WHEN 'a' THEN 'b' ELSE 'a' END,
                 deleted = CASE WHEN EXISTS (SELECT 1 FROM set_lineups l
                                             WHERE l.match_id = sets.match_id
                                             AND l.set_number = sets.number
                                             AND l.deleted = 0)
                           THEN deleted ELSE 1 END
             WHERE match_id = ?1",
            [Sql(m)],
        )
    })
    .and_then(|_| {
        tx.execute(
            "UPDATE match_roster SET deleted = 1
             WHERE match_id = ?1 AND team_id = ?2 AND deleted = 0",
            params![Sql(m), Sql(team.id)],
        )
    })
    .and_then(|_| {
        tx.execute(
            "UPDATE matches SET team_a = team_b, team_b = NULL, team_b_name = ?2,
                 home = CASE home WHEN 'a' THEN 'b' WHEN 'b' THEN 'a' END, scouting = 'a'
             WHERE id = ?1",
            params![Sql(m), team.name],
        )
    })
    .and_then(|_| tx.execute("DELETE FROM upload_queue WHERE match_id = ?1", [Sql(m)]))
    .map(|_| ())
    .map_err(sqlite)
}
