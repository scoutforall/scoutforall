use crate::ids::NewId;
use crate::{
    domain::{
        Competition, Match, RosterEntry, ScoutingMode, Side, Team, TeamRef, adapters::MatchRows,
        sql::Sql,
    },
    errors::{AppError, IOError, MatchError},
    localization::Language,
    logging::logger::log_error,
    match_form::{CompetitionInput, MatchInput, Opponent, RosterNumber, saved_numbers},
    providers::{
        match_reader::{MatchReader, PlayedOn},
        match_writer::MatchWriter,
        sqlite::{
            Database,
            competitions::{
                competition_row, competition_rows, insert_competition, live_competition,
            },
            not_found,
            rows::{
                born_here, insert_match, live_team, match_ids, match_rows, matches_as_b,
                matches_both, matches_scouted_as_b, team_row, unique_numbers, write_roster,
                write_team,
            },
            sets::numbered,
            sqlite,
            summary::{cached, competition_of, forget, opponent_of, refresh, save},
            teams::{read_any_team, read_team},
            training::check_match,
            update_row,
            venues::find_or_create,
            video::stored_video,
        },
    },
    shapes::{
        enums::{EventTypeEnum, RoleEnum},
        listed::{Listed, Unreadable},
        r#match::{
            MatchEntry, MatchSource, MatchStatus, MatchSummary, PlayedMatch, ScoutedSummary,
        },
        set_uses::SetTypeCounts,
        team::TeamEntry,
        technique::TechniqueEnum,
    },
    video::SeenVideo,
};
use async_trait::async_trait;
use chrono::{DateTime, FixedOffset, NaiveDate, Utc};
use rusqlite::{OptionalExtension, Transaction, params};
use std::cmp::Ordering;
use std::collections::{HashMap, HashSet};
use uuid::Uuid;

/// The id of a match, its UUID as text.
pub(crate) fn match_uuid(match_id: &str) -> Result<Uuid, AppError> {
    Uuid::parse_str(match_id)
        .ok()
        .filter(|id| id.to_string() == match_id)
        .ok_or_else(|| AppError::IO(IOError::Msg(format!("invalid match: {match_id:?}"))))
}

/// The match of team A `team`, with the status its sets replay to.
pub(crate) fn replayed(
    tx: &Transaction,
    team: &TeamEntry,
    match_id: &str,
    language: &Language,
) -> Result<(MatchEntry, MatchStatus), AppError> {
    let id = match_uuid(match_id)?;
    let rows = match_rows(tx, id)?
        .filter(|rows| rows.row.team_a == team.id)
        .ok_or_else(|| not_found(&format!("match {match_id} of team {}", team.id)))?;
    let team_b = match &rows.row.team_b {
        TeamRef::Team(b) => team_row(tx, *b)?,
        TeamRef::Name(_) => None,
    };
    let entry = rows.entry(team, team_b.as_ref())?;
    let entry = MatchEntry {
        sets: numbered(entry.sets, language, match_id)?,
        ..entry
    };
    let status = replay_status(&entry, language)?;
    Ok((entry, status))
}

/// What of a match its team B sees it with.
#[derive(Debug, Clone, PartialEq)]
pub struct SeenByB {
    pub a: TeamEntry,
    /// removed: B then only sees the match, or removes it
    pub a_removed: bool,
    /// whether B plays at home
    pub home: bool,
}

/// A match scouted on both sides, as the analysis of its team B picks it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BothMatch {
    pub id: String,
    pub team_b: Uuid,
    pub name_b: String,
    pub home_b: bool,
}

pub struct SqliteMatchReader {
    db: Database,
    language: Language,
}

impl SqliteMatchReader {
    pub fn new(db: Database, language: Language) -> Self {
        Self { db, language }
    }

    /// The match of team A `team`, with the status its sets replay to.
    fn entry(
        &self,
        tx: &Transaction,
        team: &TeamEntry,
        match_id: &str,
    ) -> Result<(MatchEntry, MatchStatus), AppError> {
        replayed(tx, team, match_id, &self.language)
    }

    /// The match of team A `team` from B's side, scouted on both sides
    /// (`MatchRows::entry_of_b`): its sets first checked to replay alike
    /// on both sides (`SetRows::sides`), an error naming the touch that
    /// doesn't. `None` scouting only A, and with team B removed: its
    /// touches count for A, but aren't shown.
    pub fn read_of_b(
        &self,
        team: &TeamEntry,
        match_id: &str,
    ) -> Result<Option<MatchEntry>, AppError> {
        self.db.read(|tx| self.entry_of_b(tx, team, match_id))
    }

    fn entry_of_b(
        &self,
        tx: &Transaction,
        team: &TeamEntry,
        match_id: &str,
    ) -> Result<Option<MatchEntry>, AppError> {
        let id = match_uuid(match_id)?;
        let rows = match_rows(tx, id)?
            .filter(|rows| rows.row.team_a == team.id)
            .ok_or_else(|| not_found(&format!("match {match_id} of team {}", team.id)))?;
        match (rows.row.scouting, &rows.row.team_b) {
            (ScoutingMode::Both, TeamRef::Team(b)) if live_team(tx, *b)? => {
                rows.sets
                    .iter()
                    .filter(|s| !s.row.deleted)
                    .try_for_each(|s| s.sides(rows.row.max_substitutions).map(|_| ()))?;
                let team_b = read_team(tx, b)?;
                rows.entry_of_b(team, &team_b)?
                    .map(|entry| {
                        numbered(entry.sets.clone(), &self.language, match_id)
                            .map(|sets| MatchEntry { sets, ..entry })
                    })
                    .transpose()
            }
            _ => Ok(None),
        }
    }

    /// The match of team A `team_id` as the side sees it (`read_of_b`),
    /// with its video and what tells its events, all read together. `None`
    /// for B of a match it isn't told of.
    pub fn with_video(
        &self,
        team_id: &Uuid,
        match_id: &str,
        side: Side,
    ) -> Result<Option<SeenVideo>, AppError> {
        self.db.read(|tx| {
            let team = read_team(tx, team_id)?;
            let the_match = match side {
                Side::A => Some(self.entry(tx, &team, match_id)?.0),
                Side::B => self.entry_of_b(tx, &team, match_id)?,
            };
            let origins = match side {
                Side::A => None,
                Side::B => match_rows(tx, match_uuid(match_id)?)?.map(|rows| rows.origins_of_b()),
            };
            let (stored, events) = stored_video(tx, team_id, match_id)?;
            Ok(the_match.map(|the_match| SeenVideo {
                the_match,
                stored,
                events,
                origins,
            }))
        })
    }

    /// The roster of B in the last match of team A `team` against the same
    /// team B before the match `match_id` (by date) that has one, with the
    /// numbers and roles of that match: matches scouting only A write none
    /// and are skipped. `None` when there is no such match, or B is a name
    /// or removed.
    pub fn previous_roster_of_b(
        &self,
        team: &TeamEntry,
        match_id: &str,
    ) -> Result<Option<Vec<RosterNumber>>, AppError> {
        let id = match_uuid(match_id)?;
        self.db.read(|tx| {
            let Some(rows) = match_rows(tx, id)?.filter(|rows| rows.row.team_a == team.id) else {
                return Err(not_found(&format!("match {match_id} of team {}", team.id)));
            };
            let b = match rows.row.team_b {
                TeamRef::Team(b) if live_team(tx, b)? => b,
                _ => return Ok(None),
            };
            let previous: Option<Uuid> = tx
                .query_row(
                    "SELECT m.id FROM matches m
                     WHERE m.team_a = ?1 AND m.team_b = ?2 AND m.deleted = 0 AND m.id != ?3
                       AND julianday(m.start) < julianday(?4)
                       AND EXISTS (SELECT 1 FROM match_roster r
                                   WHERE r.match_id = m.id AND r.team_id = ?2
                                     AND r.deleted = 0)
                     ORDER BY julianday(m.start) DESC, m.id DESC LIMIT 1",
                    params![Sql(team.id), Sql(b), Sql(id), Sql(rows.row.start)],
                    |r| r.get::<_, Sql<Uuid>>(0).map(|s| s.0),
                )
                .optional()
                .map_err(sqlite)?;
            previous
                .map(|previous| {
                    Ok(match_rows(tx, previous)?
                        .map(|rows| {
                            rows.roster
                                .iter()
                                .filter(|r| r.team_id == b)
                                .map(|r| RosterNumber {
                                    player: r.person_id,
                                    number: r.number,
                                    role: r.role,
                                })
                                .collect()
                        })
                        .unwrap_or_default())
                })
                .transpose()
        })
    }

    /// For each set of the match scouted on both sides, and each event of
    /// B's side (`read_of_b`), the index of the event of A's side coming
    /// from the same touch, if any (`MatchRows::origins_of_b`). Empty
    /// scouting only A, or with team B removed.
    pub fn origins_of_b(
        &self,
        team: &TeamEntry,
        match_id: &str,
    ) -> Result<Vec<(u8, Vec<Option<usize>>)>, AppError> {
        let id = match_uuid(match_id)?;
        self.db.read(|tx| {
            let rows = match_rows(tx, id)?
                .filter(|rows| rows.row.team_a == team.id)
                .ok_or_else(|| not_found(&format!("match {match_id} of team {}", team.id)))?;
            match rows.row.team_b {
                TeamRef::Team(b) if live_team(tx, b)? => Ok(rows.origins_of_b()),
                _ => Ok(vec![]),
            }
        })
    }

    /// Team A `team_id`, with all its players, its match and the `details`
    /// of it, read together: what its form is made of, and what
    /// `MatchWriter::edit` checks.
    pub fn for_form(
        &self,
        team_id: &Uuid,
        match_id: &str,
    ) -> Result<(TeamEntry, MatchEntry, Match, Option<Competition>), AppError> {
        self.db.read(|tx| {
            let team = read_team(tx, team_id)?;
            let (entry, _) = self.entry(tx, &team, match_id)?;
            let row = match_rows(tx, match_uuid(match_id)?)?
                .map(|rows| rows.row)
                .ok_or_else(|| not_found(&format!("match {match_id} of team {team_id}")))?;
            let (row, competition) = told(tx, row)?;
            Ok((team, entry, row, competition))
        })
    }

    /// The row of the match of team A `team`, for its form, with the
    /// competition it's played in. What was removed isn't told: no
    /// competition, and team B as its name; saving the form as it is keeps
    /// the links (`update_match`). Scouted on both sides B stays a team:
    /// it can't change.
    pub fn details(
        &self,
        team: &TeamEntry,
        match_id: &str,
    ) -> Result<(Match, Option<Competition>), AppError> {
        let id = match_uuid(match_id)?;
        self.db.read(|tx| {
            let row = match_rows(tx, id)?
                .map(|rows| rows.row)
                .filter(|row| row.team_a == team.id)
                .ok_or_else(|| not_found(&format!("match {match_id} of team {}", team.id)))?;
            told(tx, row)
        })
    }

    /// The summaries of these matches, each of its team A, in their
    /// order: from the cache (`summary`), the matches without a row of
    /// this version replayed and their rows written.
    fn summaries(
        &self,
        matches: &[(TeamEntry, String)],
    ) -> Result<Vec<Listed<MatchSummary>>, AppError> {
        let cached: Vec<Option<Listed<MatchSummary>>> = self.db.read(|tx| {
            Ok(matches
                .iter()
                .map(
                    |(team, id)| match match_uuid(id).and_then(|uuid| cached(tx, team, uuid)) {
                        Ok(Some(summary)) => Some(Ok(summary)),
                        Ok(None) => None,
                        Err(e) => Some(Err(unreadable(id, team, e))),
                    },
                )
                .collect())
        })?;
        let missing: Vec<&(TeamEntry, String)> = matches
            .iter()
            .zip(&cached)
            .filter(|(_, summary)| summary.is_none())
            .map(|(m, _)| m)
            .collect();
        let rebuilt = match missing.as_slice() {
            [] => vec![],
            missing => self.db.write(|tx| {
                missing
                    .iter()
                    .map(|(team, id)| match self.listed(tx, team, id) {
                        Ok((m, status)) => {
                            let summary = MatchSummary {
                                competition_id: competition_of(tx, match_uuid(id)?)?,
                                opponent_team: opponent_of(tx, match_uuid(id)?)?,
                                ..MatchSummary::of(&m, &status)
                            };
                            save(tx, match_uuid(id)?, &summary).map(|()| Ok(summary))
                        }
                        Err(unreadable) => Ok(Err(unreadable)),
                    })
                    .collect::<Result<Vec<_>, _>>()
            })?,
        };
        let mut rebuilt = rebuilt.into_iter();
        Ok(cached
            .into_iter()
            .filter_map(|summary| summary.or_else(|| rebuilt.next()))
            .collect())
    }

    /// The matches the team can remove: those it's A of, and those it's B
    /// of once A is removed (`MatchWriter::remove`).
    pub fn removable(&self, team: &TeamEntry) -> Result<HashSet<String>, AppError> {
        self.db.read(|tx| {
            tx.prepare(
                "SELECT m.id FROM matches m JOIN teams a ON a.id = m.team_a
                 WHERE m.deleted = 0
                   AND (m.team_a = ?1 OR (m.team_b = ?1 AND a.deleted = 1))",
            )
            .and_then(|mut statement| {
                statement
                    .query_map([Sql(team.id)], |r| {
                        r.get::<_, Sql<Uuid>>(0).map(|id| id.0.to_string())
                    })?
                    .collect()
            })
            .map_err(sqlite)
        })
    }

    /// Every match the team plays, from its side, the most recent first,
    /// then the unreadable ones: those it's A of (`read_summaries`), and
    /// those it's B of, scouted from A's side only: A's summary seen by B,
    /// whether A is removed or not (its opponent is then only a name).
    pub async fn played(&self, team: &TeamEntry) -> Result<Vec<Listed<PlayedMatch>>, AppError> {
        let as_a = self.read_summaries(team).await?.into_iter().map(|listed| {
            listed.map(|summary| PlayedMatch {
                summary,
                scouted_by: None,
            })
        });
        let (readable, unreadable): (Vec<_>, Vec<_>) = self.db.read(|tx| {
            Ok(matches_as_b(tx, team.id)?
                .into_iter()
                .map(|(id, a, home)| match team_a_of(tx, &a) {
                    Ok(a) => Ok((a, id, home)),
                    Err(e) => Err(unreadable(&id, team, e)),
                })
                .partition(Result::is_ok))
        })?;
        let readable: Vec<_> = readable.into_iter().flatten().collect();
        let matches: Vec<_> = readable
            .iter()
            .map(|((a, _), id, _)| (a.clone(), id.clone()))
            .collect();
        let as_b = self.summaries(&matches)?.into_iter().zip(&readable).map(
            |(listed, ((a, live), _, home))| {
                listed.map(|summary| PlayedMatch {
                    summary: summary.seen_by_b(live.then_some(a.id), a.name.clone(), home.is_b()),
                    scouted_by: Some(a.id),
                })
            },
        );
        let unreadable = unreadable.into_iter().filter_map(Result::err).map(Err);
        let mut played: Vec<_> = as_a.chain(as_b).chain(unreadable).collect();
        played.sort_by(|a, b| recent_first(a, b, |m| m.summary.date));
        Ok(played)
    }

    /// The summaries of the matches that scouted the players of `team`
    /// (as `read_scouted` reads them), each from its side, in order of
    /// date. The unreadable ones are left out.
    pub async fn scouted_summaries(
        &self,
        team: &TeamEntry,
    ) -> Result<Vec<ScoutedSummary>, AppError> {
        let as_a = self
            .read_summaries(team)
            .await?
            .into_iter()
            .filter_map(Result::ok)
            .map(|summary| ScoutedSummary {
                summary,
                team_a: None,
            });
        let as_b: Vec<_> = self.db.read(|tx| {
            Ok(matches_scouted_as_b(tx, team.id)?
                .into_iter()
                .filter_map(|(id, a, home)| team_a_of(tx, &a).ok().map(|a| (a, id, home)))
                .collect())
        })?;
        let matches: Vec<_> = as_b
            .iter()
            .map(|((a, _), id, _)| (a.clone(), id.clone()))
            .collect();
        let as_b = self.summaries(&matches)?.into_iter().zip(as_b).filter_map(
            |(listed, ((a, live), _, home))| {
                listed.ok().map(|summary| ScoutedSummary {
                    summary: summary.seen_by_b(live.then_some(a.id), a.name.clone(), home.is_b()),
                    team_a: Some(a),
                })
            },
        );
        let mut scouted: Vec<_> = as_a.chain(as_b).collect();
        scouted.sort_by_key(|m| m.summary.date);
        Ok(scouted)
    }

    /// The matches of team A `team` scouted on both sides, with the team B
    /// of each and whether B plays at home, in order of date: B's side of
    /// each is `read_of_b`. A team B removed, or that can't be read, is left
    /// out.
    pub fn both_matches(&self, team: &TeamEntry) -> Result<Vec<BothMatch>, AppError> {
        self.db.read(|tx| {
            Ok(matches_both(tx, team.id)?
                .into_iter()
                .filter_map(|(id, b, home)| {
                    read_team(tx, &b).ok().map(|b| BothMatch {
                        id,
                        team_b: b.id,
                        name_b: b.name,
                        home_b: home.is_b(),
                    })
                })
                .collect())
        })
    }

    /// The ids of the matches scouted on both sides whose team B is `team`.
    pub fn scouted_as_b(&self, team: Uuid) -> Result<HashSet<String>, AppError> {
        self.db.read(|tx| {
            Ok(matches_scouted_as_b(tx, team)?
                .into_iter()
                .map(|(id, ..)| id)
                .collect())
        })
    }

    /// The matches of team A `team` scouted on both sides whose team B is
    /// removed, with its name: their sets can't change (`sets::changeable`).
    pub fn locked(&self, team: Uuid) -> Result<HashMap<String, String>, AppError> {
        self.db.read(|tx| {
            matches_both(tx, team)?
                .into_iter()
                .map(|(id, b, _)| Ok(team_row(tx, b)?.filter(|b| b.deleted).map(|b| (id, b.name))))
                .filter_map(Result::transpose)
                .collect()
        })
    }

    /// The matches that scouted the players of `team`, each from its side:
    /// those it's A of, and those scouted on both sides it's B of. The
    /// unreadable ones are left out, as in the analysis.
    pub async fn read_scouted(&self, team: &TeamEntry) -> Result<Vec<MatchEntry>, AppError> {
        let as_a = self.read_all(team).await?;
        let as_b = self.db.read(|tx| matches_scouted_as_b(tx, team.id))?;
        let as_b = as_b.into_iter().filter_map(|(id, a, _)| {
            self.db
                .read(|tx| read_any_team(tx, &a))
                .and_then(|a| self.read_of_b(&a, &id))
                .ok()
                .flatten()
        });
        Ok(as_a
            .into_iter()
            .filter_map(Result::ok)
            .chain(as_b)
            .collect())
    }

    /// How many times `team` attacked with each set in its matches started
    /// before `match_id` (see `SetTypeUses`): as A, and as B where both
    /// sides are scouted; the removed matches, sets and events left out,
    /// and a set of a later version.
    pub fn set_types_before(&self, team: Uuid, match_id: &str) -> Result<SetTypeCounts, AppError> {
        self.db.read(|tx| {
            let Some(start) = tx
                .query_row("SELECT start FROM matches WHERE id = ?1", [match_id], |r| {
                    r.get::<_, Sql<DateTime<FixedOffset>>>(0)
                })
                .optional()
                .map_err(sqlite)?
            else {
                return Ok(SetTypeCounts::new());
            };
            let rows: Vec<(DateTime<FixedOffset>, String, u32)> = tx
                .prepare(
                    "SELECT m.start, e.technique, COUNT(*)
                     FROM matches m JOIN events e ON e.match_id = m.id
                     JOIN sets s ON s.match_id = e.match_id AND s.number = e.set_number
                     WHERE m.deleted = 0 AND m.id <> ?2 AND s.deleted = 0 AND e.deleted = 0
                       AND e.event_type = ?3 AND e.technique IS NOT NULL
                       AND ((m.team_a = ?1 AND e.side = 'a')
                            OR (m.team_b = ?1 AND m.scouting = 'both' AND e.side = 'b'))
                     GROUP BY m.id, e.technique",
                )
                .and_then(|mut statement| {
                    statement
                        .query_map(params![Sql(team), match_id, EventTypeEnum::A], |r| {
                            Ok((
                                r.get::<_, Sql<DateTime<FixedOffset>>>(0)?.0,
                                r.get(1)?,
                                r.get(2)?,
                            ))
                        })?
                        .collect::<Result<_, _>>()
                })
                .map_err(sqlite)?;
            Ok(rows
                .into_iter()
                .filter(|(at, ..)| *at < start.0)
                .filter_map(|(_, code, count)| {
                    match TechniqueEnum::parse(EventTypeEnum::A, &code) {
                        Ok(TechniqueEnum::Set(set)) => Some((set, count)),
                        _ => None,
                    }
                })
                .fold(SetTypeCounts::new(), |mut counts, (set, count)| {
                    *counts.entry(set).or_default() += count;
                    counts
                }))
        })
    }

    /// The match in which `team` is B, as B sees it; `None` when the team isn't B of that match, or the
    /// match was removed.
    pub fn played_as_b(
        &self,
        team: &TeamEntry,
        match_id: &str,
    ) -> Result<Option<SeenByB>, AppError> {
        self.db.read(|tx| {
            matches_as_b(tx, team.id)?
                .into_iter()
                .find(|(id, ..)| id == match_id)
                .map(|(_, a, home)| {
                    Ok(SeenByB {
                        a_removed: !live_team(tx, a)?,
                        a: read_any_team(tx, &a)?,
                        home: home.is_b(),
                    })
                })
                .transpose()
        })
    }

    fn listed(
        &self,
        tx: &Transaction,
        team: &TeamEntry,
        match_id: &str,
    ) -> Listed<(MatchEntry, MatchStatus)> {
        self.entry(tx, team, match_id)
            .map_err(|e| unreadable(match_id, team, e))
    }
}

#[async_trait]
impl MatchReader for SqliteMatchReader {
    async fn read_all(&self, team: &TeamEntry) -> Result<Vec<Listed<MatchEntry>>, AppError> {
        Ok(self
            .read_all_with_status(team)
            .await?
            .into_iter()
            .map(|listed| listed.map(|(entry, _)| entry))
            .collect())
    }

    async fn read_all_with_status(
        &self,
        team: &TeamEntry,
    ) -> Result<Vec<Listed<(MatchEntry, MatchStatus)>>, AppError> {
        let mut entries: Vec<_> = self.db.read(|tx| {
            Ok(match_ids(tx, team.id)?
                .iter()
                .map(|id| self.listed(tx, team, id))
                .collect())
        })?;
        entries.sort_by(|a, b| recent_first(a, b, |(m, _)| m.date));
        Ok(entries)
    }

    async fn read_some(&self, team: &TeamEntry, ids: &[String]) -> Vec<Listed<MatchEntry>> {
        let read = self.db.read(|tx| {
            Ok(ids
                .iter()
                .map(|id| self.listed(tx, team, id).map(|(entry, _)| entry))
                .collect::<Vec<_>>())
        });
        match read {
            Ok(read) => read,
            // the database itself can't be read: none of them
            Err(e) => ids
                .iter()
                .map(|id| {
                    Err(unreadable(
                        id,
                        team,
                        AppError::IO(IOError::Msg(e.to_string())),
                    ))
                })
                .collect(),
        }
    }

    /// From the cache (`summary`): the matches without a row of this
    /// version are replayed, and their rows written.
    async fn read_summaries(
        &self,
        team: &TeamEntry,
    ) -> Result<Vec<Listed<MatchSummary>>, AppError> {
        let ids = self.db.read(|tx| match_ids(tx, team.id))?;
        let matches: Vec<_> = ids.into_iter().map(|id| (team.clone(), id)).collect();
        let mut summaries = self.summaries(&matches)?;
        summaries.sort_by(|a, b| recent_first(a, b, |s| s.date));
        Ok(summaries)
    }

    async fn read_single(&self, team: &TeamEntry, match_id: &str) -> Result<MatchEntry, AppError> {
        self.db
            .read(|tx| self.entry(tx, team, match_id))
            .map(|(entry, _)| entry)
    }

    async fn played_on(&self, teams: &[Uuid], day: NaiveDate) -> Result<Vec<PlayedOn>, AppError> {
        self.db.read(|tx| {
            let mut statement = tx
                .prepare(
                    // not those of a removed team A: B can't change them, it
                    // may import its own
                    "SELECT id, team_a, team_b, start FROM matches
                     WHERE deleted = 0 AND (team_a = ?1 OR team_b = ?1)
                       AND team_a IN (SELECT id FROM teams WHERE deleted = 0)",
                )
                .map_err(sqlite)?;
            let mut rows = vec![];
            for team in teams {
                let of_team = statement
                    .query_map(params![Sql(*team)], |row| {
                        Ok((
                            row.get::<_, Sql<Uuid>>(0)?.0,
                            row.get::<_, Sql<Uuid>>(1)?.0,
                            row.get::<_, Option<Sql<Uuid>>>(2)?.map(|b| b.0),
                            row.get::<_, Sql<DateTime<FixedOffset>>>(3)?.0,
                        ))
                    })
                    .map_err(sqlite)?
                    .collect::<Result<Vec<_>, _>>()
                    .map_err(sqlite)?;
                rows.extend(of_team);
            }
            rows.sort_by_key(|(id, _, _, start)| (*start, *id));
            rows.dedup_by_key(|(id, ..)| *id);
            rows.into_iter()
                .filter(|(.., start)| start.date_naive() == day)
                .map(|(id, a, b, _)| {
                    let team = read_team(tx, &a)?;
                    Ok(self
                        .entry(tx, &team, &id.to_string())
                        .ok()
                        .and_then(|(m, _)| {
                            m.set_scores().ok().map(|scores| PlayedOn {
                                id: m.id.clone(),
                                team_a: a,
                                team_b: b,
                                names: (team.name.clone(), m.opponent.clone()),
                                scores,
                            })
                        }))
                })
                .filter_map(Result::transpose)
                .collect()
        })
    }

    async fn exists(&self, team: &TeamEntry, match_id: &str) -> Result<bool, AppError> {
        let Ok(id) = match_uuid(match_id) else {
            return Ok(false);
        };
        self.db.read(|tx| {
            tx.query_row(
                "SELECT EXISTS (SELECT 1 FROM matches m JOIN teams a ON a.id = m.team_a
                                WHERE m.id = ?1 AND m.team_a = ?2
                                AND m.deleted = 0 AND a.deleted = 0)",
                params![Sql(id), Sql(team.id)],
                |row| row.get(0),
            )
            .map_err(sqlite)
        })
    }
}

pub struct SqliteMatchWriter(Database);

impl SqliteMatchWriter {
    pub fn new(db: Database) -> Self {
        Self(db)
    }
}

/// Team B as saved for a match of team A `team`: a team not removed, a
/// new one without players (the year, classification and gender
/// of A: likely of the same league; its country too when none is told), or
/// a name; the team, for its name.
fn saved_team_b(
    tx: &Transaction,
    team: &TeamEntry,
    opponent: &Opponent,
    new_id: &NewId,
    now: DateTime<Utc>,
) -> Result<(TeamRef, Option<Team>), AppError> {
    match opponent {
        Opponent::Name(name) => Ok((TeamRef::Name(name.clone()), None)),
        Opponent::Team(id) => team_row(tx, *id)?
            .filter(|b| !b.deleted && b.id != team.id)
            .map(|b| (TeamRef::Team(b.id), Some(b)))
            .ok_or_else(|| not_found(&format!("team {id}"))),
        Opponent::NewTeam { name, country } => {
            let b = TeamEntry {
                id: new_id(),
                name: name.clone(),
                year: team.year,
                classification: team.classification,
                gender: team.gender,
                country: country.or(team.country),
                players: vec![],
            };
            write_team(tx, &b, now)?;
            team_row(tx, b.id)?
                .map(|row| (TeamRef::Team(b.id), Some(row)))
                .ok_or_else(|| not_found(&format!("team {}", b.id)))
        }
    }
}

/// The competition as saved for a match of team A `team`: one not
/// removed, or a new one of the season of A (its year and the next), its
/// gender and country; a new one with the name of one of that season is
/// that one.
fn saved_competition(
    tx: &Transaction,
    team: &TeamEntry,
    competition: Option<&CompetitionInput>,
    new_id: &NewId,
) -> Result<Option<Uuid>, AppError> {
    match competition {
        None => Ok(None),
        Some(CompetitionInput::Existing(id)) => competition_row(tx, *id)?
            .filter(|c| !c.deleted)
            .map(|c| Some(c.id))
            .ok_or_else(|| not_found(&format!("competition {id}"))),
        Some(CompetitionInput::New { name, format }) => {
            let season = format!("{}/{}", team.year, team.year.saturating_add(1));
            // the one of the name and the season if there's one already
            // (the form of a competition keeps them apart): no twin
            let same = |a: &str, b: &str| a.trim().to_lowercase() == b.trim().to_lowercase();
            let there = competition_rows(tx)?.into_iter().find(|c| {
                same(&c.name, name) && same(c.season.as_deref().unwrap_or_default(), &season)
            });
            match there {
                Some(c) => Ok(Some(c.id)),
                None => {
                    let c = Competition {
                        id: new_id(),
                        name: name.clone(),
                        format: *format,
                        season: Some(season),
                        gender: team.gender,
                        country: team.country,
                        friendly: false,
                        deleted: false,
                    };
                    insert_competition(tx, &c)?;
                    Ok(Some(c.id))
                }
            }
        }
    }
}

/// An error when B has lineups or touches in the match `id`: it can't be
/// scouted only on A's side, they would be lost. Its roster alone doesn't
/// count: a match only of A may have it.
fn nothing_of_b(tx: &Transaction, id: Uuid) -> Result<(), AppError> {
    let scouted: bool = tx
        .query_row(
            "SELECT EXISTS (SELECT 1 FROM set_lineups
                            WHERE match_id = ?1 AND side = ?2 AND deleted = 0)
                 OR EXISTS (SELECT 1 FROM events
                            WHERE match_id = ?1 AND side = ?2 AND deleted = 0)",
            params![Sql(id), Side::B],
            |row| row.get(0),
        )
        .map_err(sqlite)?;
    match scouted {
        false => Ok(()),
        true => Err(AppError::IO(IOError::Msg(format!(
            "match {id}: team B is scouted, it can't be only on A's side"
        )))),
    }
}

/// Team A of a match, removed or not, and whether it's still there.
fn team_a_of(tx: &Transaction, a: &Uuid) -> Result<(TeamEntry, bool), AppError> {
    Ok((read_any_team(tx, a)?, live_team(tx, *a)?))
}

/// The removed team B of the match when `opponent` leaves it as the form
/// shows it, its name: the link stays, to come back with the team.
fn hidden_team_b(
    tx: &Transaction,
    row: &Match,
    opponent: &Opponent,
) -> Result<Option<TeamRef>, AppError> {
    let Some(b) = row.team_b.team_id() else {
        return Ok(None);
    };
    // as the forms compare the names written
    let same = |a: &str, b: &str| a.trim().to_lowercase() == b.trim().to_lowercase();
    Ok(team_row(tx, b)?
        .filter(|b| b.deleted)
        .filter(|b| match opponent {
            Opponent::Team(id) => *id == b.id,
            Opponent::Name(name) => same(name, &b.name),
            Opponent::NewTeam { .. } => false,
        })
        .map(|b| TeamRef::Team(b.id)))
}

/// Who the side has put on court, on the bench as libero or in a touch, in
/// the sets not removed.
fn used(rows: &MatchRows, side: Side) -> HashSet<Uuid> {
    rows.sets
        .iter()
        .filter(|s| !s.row.deleted)
        .flat_map(|s| {
            s.lineups
                .iter()
                .filter(move |l| l.side == side)
                .flat_map(|l| {
                    l.positions
                        .iter()
                        .copied()
                        .chain([l.libero, l.setter])
                        .chain(l.fallback_libero)
                })
                .chain(
                    s.events
                        .iter()
                        .filter(move |e| e.side == side && !e.deleted)
                        .flat_map(|e| e.entry.player.into_iter().chain(e.entry.target_player)),
                )
        })
        .collect()
}

/// An error when team A of the match is removed: B only sees it, or
/// removes it.
fn not_only_seen(tx: &Transaction, id: Uuid) -> Result<(), AppError> {
    let only_seen: bool = tx
        .query_row(
            "SELECT EXISTS (SELECT 1 FROM matches m JOIN teams a ON a.id = m.team_a
                            WHERE m.id = ?1 AND a.deleted = 1)",
            [Sql(id)],
            |row| row.get(0),
        )
        .map_err(sqlite)?;
    match only_seen {
        false => Ok(()),
        true => Err(AppError::IO(IOError::Msg(format!(
            "match {id}: team A is removed, the match can't change"
        )))),
    }
}

/// The row of a match as its form tells it (`SqliteMatchReader::details`).
fn told(tx: &Transaction, row: Match) -> Result<(Match, Option<Competition>), AppError> {
    let competition = live_competition(tx, row.competition_id)?;
    let removed_b = match row.team_b.team_id() {
        Some(b) if row.scouting == ScoutingMode::A => team_row(tx, b)?.filter(|b| b.deleted),
        _ => None,
    };
    let row = Match {
        competition_id: competition.as_ref().map(|c| c.id),
        team_b: removed_b.map_or(row.team_b, |b| TeamRef::Name(b.name)),
        ..row
    };
    Ok((row, competition))
}

/// The roster of team B of the match, a team: `numbers` in place of the
/// saved one, if that is still as `read` when given.
fn write_roster_of_b(
    tx: &Transaction,
    id: Uuid,
    read: Option<&[RosterNumber]>,
    numbers: &[RosterNumber],
) -> Result<(), AppError> {
    let rows = match_rows(tx, id)?.ok_or_else(|| not_found(&format!("match {id}")))?;
    not_only_seen(tx, id)?;
    let TeamRef::Team(b) = rows.row.team_b else {
        return Err(AppError::IO(IOError::Msg(format!(
            "match {id}: team B is a name, without a roster"
        ))));
    };
    if !live_team(tx, b)? {
        return Err(not_found(&format!("team {b}")));
    }
    let key = |n: &RosterNumber| (n.player, n.number, n.role);
    let saved: HashSet<_> = rows
        .roster
        .iter()
        .filter(|r| r.team_id == b)
        .map(|r| (r.person_id, r.number, r.role))
        .collect();
    if read.is_some_and(|read| read.iter().map(key).collect::<HashSet<_>>() != saved) {
        return Err(AppError::Changed(format!("match {id}: roster of team {b}")));
    }
    // whoever B has put on court, on the bench as libero or in a
    // touch stays on the roster: the check is made here, in the
    // transaction, whatever asks for it
    let used = used(&rows, Side::B);
    if let Some(missing) = used
        .iter()
        .find(|p| !numbers.iter().any(|n| n.player == **p))
    {
        return Err(AppError::IO(IOError::Msg(format!(
            "match {id}: player {missing} of team B played, it stays on the roster"
        ))));
    }
    let entries: Vec<RosterEntry> = numbers
        .iter()
        .map(|n| RosterEntry {
            match_id: id,
            team_id: b,
            person_id: n.player,
            number: n.number,
            role: n.role,
        })
        .collect();
    write_roster(tx, id, b, &entries)?;
    unique_numbers(tx, id)
}

/// Updates the match `id` with `input`: team B changes, unless both teams
/// are scouted. A competition or a team B removed, which the form doesn't
/// tell of, stays unless another is chosen. The roster: who played is on it;
/// the players left out go; number and role as in
/// `numbers`, else the ones added copy them from the team (D9) and the
/// others keep those of the match; empty, none yet.
fn update_match(
    tx: &Transaction,
    id: Uuid,
    input: MatchInput,
    new_id: &NewId,
    now: DateTime<Utc>,
) -> Result<(), AppError> {
    let MatchInput {
        opponent,
        date,
        home,
        max_substitutions,
        notes,
        roster,
        numbers,
        friendly,
        competition,
        stage,
        round,
        // chosen at the creation, never changed
        scouting: _,
        venue_id,
    } = input;
    let rows = match_rows(tx, id)?.ok_or_else(|| not_found(&format!("match {id}")))?;
    let team = read_team(tx, &rows.row.team_a)?;
    let team_b = match hidden_team_b(tx, &rows.row, &opponent)? {
        Some(hidden) => hidden,
        None => saved_team_b(tx, &team, &opponent, new_id, now)?.0,
    };
    if rows.row.scouting == ScoutingMode::Both && team_b != rows.row.team_b {
        return Err(AppError::IO(IOError::Msg(format!(
            "match {id}: team B of a match scouted on both sides can't change"
        ))));
    }
    let played = rows.sets.iter().any(|s| !s.row.deleted);
    // two devices may have put a session on it: the rest can still be saved
    let moved = rows.row.start.naive_local() != date.naive_local()
        || team_b.team_id() != rows.row.team_b.team_id();
    if !played && moved {
        let teams: Vec<Uuid> = [Some(rows.row.team_a), team_b.team_id()]
            .into_iter()
            .flatten()
            .collect();
        check_match(tx, &teams, date, rows.row.duration_min)?;
    }
    let competition_id = match (&competition, rows.row.competition_id) {
        (None, Some(saved)) if live_competition(tx, Some(saved))?.is_none() => Some(saved),
        _ => saved_competition(tx, &team, competition.as_ref(), new_id)?,
    };
    // checked here, in the transaction, whoever asks: a set may have been
    // saved since the form was read. A match played without a roster can
    // stay so; its first one has whoever played, as any other.
    let without = roster.is_empty() && !rows.roster.iter().any(|r| r.team_id == rows.row.team_a);
    let used = used(&rows, Side::A);
    if let Some(missing) = used.iter().find(|p| !without && !roster.contains(p)) {
        return Err(AppError::IO(IOError::Msg(format!(
            "match {id}: player {missing} of team A played, it stays on the roster"
        ))));
    }
    let (team_b, team_b_name) = team_b.columns();
    update_row(
        tx,
        "matches",
        id,
        &[
            ("team_b", &team_b.map(Sql)),
            ("team_b_name", &team_b_name),
            ("start", &Sql(date)),
            ("home", &home),
            ("max_substitutions", &max_substitutions),
            ("notes", &notes),
            ("friendly", &friendly),
            ("competition_id", &competition_id.map(Sql)),
            ("stage", &stage),
            ("round", &round),
            ("venue_id", &venue_id.map(Sql)),
        ],
    )?;
    let team_a = rows.row.team_a;
    let entries = roster
        .iter()
        .map(|person_id| {
            let given = numbers.iter().find(|n| n.player == *person_id);
            let saved = rows
                .roster
                .iter()
                .find(|r| r.team_id == team_a && r.person_id == *person_id);
            let player = team.find_player(*person_id);
            let (number, role) = match (given, saved, player) {
                (Some(n), _, _) => (n.number, n.role),
                (None, Some(r), _) => (r.number, r.role),
                (None, None, Some(p)) => (p.number, p.role),
                (None, None, None) => {
                    return Err(not_found(&format!("player {person_id} of team {team_a}")));
                }
            };
            Ok(RosterEntry {
                match_id: id,
                team_id: team_a,
                person_id: *person_id,
                number,
                role,
            })
        })
        .collect::<Result<Vec<_>, AppError>>()?;
    write_roster(tx, id, team_a, &entries)?;
    // the roster of a team B no more in the match goes with it
    tx.execute(
        "UPDATE match_roster SET deleted = 1 WHERE match_id = ?1 AND deleted = 0 AND team_id NOT IN
             (SELECT team_a FROM matches WHERE id = ?1
              UNION SELECT team_b FROM matches WHERE id = ?1 AND team_b IS NOT NULL)",
        params![Sql(id)],
    )
    .map_err(sqlite)?;
    unique_numbers(tx, id)?;
    // the substitutions decide how the sets replay
    refresh(tx, id)
}

#[async_trait]
impl MatchWriter for SqliteMatchWriter {
    /// A match with a new id: two matches against the same opponent on the
    /// same day are two matches (no `MatchAlreadyExists`). Its roster
    /// takes number and role from `numbers`, else copies them from the
    /// team (D9); empty, none yet (the call-ups to choose later).
    async fn create(&self, team: &TeamEntry, input: MatchInput) -> Result<MatchEntry, AppError> {
        let id = self.0.new_id();
        let pending = input.roster.is_empty();
        let m = MatchEntry {
            source: Default::default(),
            video_clock: false,
            opponent: String::new(),
            date: input.date,
            id: id.to_string(),
            team: team
                .with_match_numbers(&input.numbers)
                .with_roster(&input.roster),
            home: input.home.is_a(),
            max_substitutions: input.max_substitutions,
            notes: input.notes,
            roster: input.roster,
            sets: vec![],
        };
        self.0.write(|tx| {
            let (team_b, b) = saved_team_b(tx, team, &input.opponent, self.0.ids(), self.0.now())?;
            let competition_id =
                saved_competition(tx, team, input.competition.as_ref(), self.0.ids())?;
            let teams: Vec<Uuid> = [Some(team.id), team_b.team_id()]
                .into_iter()
                .flatten()
                .collect();
            check_match(tx, &teams, input.date, None)?;
            let rows = MatchRows::of(&m, id, team_b, None, self.0.ids())?;
            let rows = MatchRows {
                row: Match {
                    home: input.home,
                    friendly: input.friendly,
                    competition_id,
                    stage: input.stage,
                    round: input.round,
                    scouting: input.scouting,
                    venue_id: input.venue_id,
                    ..rows.row
                },
                // `of` gives the whole team to a match without a roster
                roster: match pending {
                    true => vec![],
                    false => rows.roster,
                },
                ..rows
            };
            insert_match(tx, &rows)?;
            born_here(tx, id)?;
            refresh(tx, id)?;
            rows.entry(team, b.as_ref())
        })
    }

    async fn edit(&self, m: &MatchEntry, row: &Match, input: MatchInput) -> Result<(), AppError> {
        let id = match_uuid(&m.id)?;
        let read: HashSet<(Uuid, u8, Option<RoleEnum>)> = saved_numbers(m)
            .into_iter()
            .map(|n| (n.player, n.number, n.role))
            .collect();
        self.0.write(|tx| {
            let rows = match_rows(tx, id)?.ok_or_else(|| not_found(&format!("match {id}")))?;
            let roster: HashSet<(Uuid, u8, Option<RoleEnum>)> = rows
                .roster
                .iter()
                .filter(|r| r.team_id == rows.row.team_a)
                .map(|r| (r.person_id, r.number, r.role))
                .collect();
            match told(tx, rows.row)?.0 == *row && roster == read {
                true => update_match(tx, id, input, self.0.ids(), self.0.now()),
                false => Err(AppError::Changed(format!("match {id}"))),
            }
        })
    }

    /// See `update_match`.
    async fn update(&self, m: &MatchEntry, input: MatchInput) -> Result<(), AppError> {
        let id = match_uuid(&m.id)?;
        self.0
            .write(|tx| update_match(tx, id, input, self.0.ids(), self.0.now()))
    }

    async fn edit_roster_of_b(
        &self,
        m: &MatchEntry,
        read: &[RosterNumber],
        numbers: &[RosterNumber],
    ) -> Result<(), AppError> {
        let id = match_uuid(&m.id)?;
        self.0
            .write(|tx| write_roster_of_b(tx, id, Some(read), numbers))
    }

    async fn save_roster_of_b(
        &self,
        m: &MatchEntry,
        numbers: &[RosterNumber],
    ) -> Result<(), AppError> {
        let id = match_uuid(&m.id)?;
        self.0.write(|tx| write_roster_of_b(tx, id, None, numbers))
    }

    async fn save_source(
        &self,
        m: &MatchEntry,
        source: MatchSource,
        video_clock: bool,
    ) -> Result<MatchEntry, AppError> {
        let id = match_uuid(&m.id)?;
        let found = self.0.write(|tx| {
            not_only_seen(tx, id)?;
            update_row(
                tx,
                "matches",
                id,
                &[("source", &source), ("video_clock", &video_clock)],
            )
        })?;
        match found {
            false => Err(not_found(&format!("match {}", m.id))),
            _ => Ok(MatchEntry {
                source,
                video_clock,
                ..m.clone()
            }),
        }
    }

    async fn save_scouting(&self, m: &MatchEntry, scouting: ScoutingMode) -> Result<(), AppError> {
        let id = match_uuid(&m.id)?;
        self.0.write(|tx| {
            not_only_seen(tx, id)?;
            match (
                update_row(tx, "matches", id, &[("scouting", &scouting)])?,
                scouting,
            ) {
                (false, _) => Err(not_found(&format!("match {}", m.id))),
                (_, ScoutingMode::A) => nothing_of_b(tx, id).and_then(|()| refresh(tx, id)),
                (_, ScoutingMode::Both) => Ok(()),
            }
        })
    }

    async fn save_venue_named(
        &self,
        m: &MatchEntry,
        name: &str,
        city: &str,
    ) -> Result<(), AppError> {
        let id = match_uuid(&m.id)?;
        self.0.write(|tx| {
            not_only_seen(tx, id)?;
            let venue = find_or_create(tx, name, city, self.0.ids())?;
            match update_row(tx, "matches", id, &[("venue_id", &Sql(venue.id))])? {
                false => Err(not_found(&format!("match {}", m.id))),
                _ => Ok(()),
            }
        })
    }

    /// Marked removed, with what it has (D7), by team A; by team B only
    /// once A is removed (one match for both: D2). Its video stays, not read, as long as the match is
    /// removed.
    async fn remove(&self, team_id: &Uuid, match_id: &str) -> Result<(), AppError> {
        let id = match_uuid(match_id)?;
        self.0.write(|tx| {
            let of_a: bool = tx
                .query_row(
                    "SELECT EXISTS (SELECT 1 FROM matches m JOIN teams a ON a.id = m.team_a
                                    WHERE m.id = ?1 AND m.deleted = 0 AND m.team_b = ?2
                                      AND a.id <> ?2 AND a.deleted = 0)",
                    [Sql(id), Sql(*team_id)],
                    |row| row.get(0),
                )
                .map_err(sqlite)?;
            if of_a {
                return Err(AppError::IO(IOError::Msg(format!(
                    "match {id}: only its team A can remove it"
                ))));
            }
            let removed = tx
                .execute(
                    "UPDATE matches SET deleted = 1
                     WHERE id = ?1 AND ?2 IN (team_a, team_b) AND deleted = 0",
                    params![Sql(id), Sql(*team_id)],
                )
                .map_err(sqlite)?;
            match removed {
                0 => Ok(()),
                _ => forget(tx, id),
            }
        })
    }
}

/// The status of the match, as its sets replay: a match whose sets don't
/// replay can't be shown nor scouted, the first event that doesn't tells
/// why.
fn replay_status(entry: &MatchEntry, language: &Language) -> Result<MatchStatus, AppError> {
    entry.get_status().map_err(|e| match entry.replay_issue() {
        Some(issue) => AppError::Match(MatchError::SetNotValid(issue.describe(language.labels()))),
        None => e,
    })
}

/// Why the match `match_id` of the team can't be read (logged).
fn unreadable(match_id: &str, team: &TeamEntry, e: AppError) -> Unreadable {
    log_error(&format!(
        "match {:?} of team {} is unreadable: {}",
        match_id, team.id, e
    ));
    Unreadable {
        id: match_id.to_string(),
        reason: match e {
            AppError::Match(MatchError::SetNotValid(reason)) => Some(reason),
            _ => None,
        },
    }
}

/// The most recent first, then the unreadable ones by name.
fn recent_first<T>(
    a: &Listed<T>,
    b: &Listed<T>,
    date: impl Fn(&T) -> DateTime<FixedOffset>,
) -> Ordering {
    match (a, b) {
        (Ok(a), Ok(b)) => date(b).cmp(&date(a)),
        (Ok(_), Err(_)) => Ordering::Less,
        (Err(_), Ok(_)) => Ordering::Greater,
        (Err(a), Err(b)) => a.id.cmp(&b.id),
    }
}
