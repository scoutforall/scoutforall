//! The match of a DataVolley file saved (`dvw::import`), whole or not at
//! all: the teams, their new players, the match, its sets, the roster of
//! team B are one transaction. What it makes has ids computed from the file
//! (`ids`): the same file imported by two devices gives the same rows. What
//! is here, or was removed, is never written over.

use crate::{
    domain::{ScoutingMode, Side, sql::Sql},
    dvw::import::{
        ImportedSides, MatchPlan, OpponentPlan, TeamPlan, normalized, teams_of, told_again,
    },
    errors::{AppError, MatchError},
    ids::{self, NewId},
    localization::Language,
    match_form::{CompetitionInput, MatchInput},
    player_form::removed,
    providers::sqlite::{
        Database, free_id,
        matches::{create_match, played_on, replayed, write_roster_of_b},
        rows::{born_here, insert_event, write_player, write_set, write_team},
        sets::rows_of_sides,
        sqlite,
        summary::refresh,
        teams::read_team,
        update_row,
        venues::find_or_create,
    },
    shapes::{r#match::MatchEntry, team::TeamEntry},
};
use chrono::{DateTime, Utc};
use rusqlite::{Connection, OptionalExtension, Transaction};
use std::{collections::HashSet, sync::Arc};
use uuid::Uuid;

/// The ids of the teams and of the persons here, removed ones too: a team or
/// a player a file makes takes none of them.
pub fn taken(db: &Database) -> Result<HashSet<Uuid>, AppError> {
    db.read(|tx| {
        tx.prepare("SELECT id FROM teams UNION SELECT id FROM persons")
            .and_then(|mut statement| {
                statement
                    .query_map([], |row| row.get::<_, Sql<Uuid>>(0).map(|id| id.0))?
                    .collect()
            })
            .map_err(sqlite)
    })
}

/// Saves the import: see the module. A match imported already
/// (`imported_already`), or its id still that of a match here (its day or
/// its sets corrected since): `MatchAlreadyExists`, nothing saved.
pub(crate) fn save(
    db: &Database,
    language: &Language,
    team: &TeamPlan,
    opponent: &OpponentPlan,
    plan: &MatchPlan,
) -> Result<MatchEntry, AppError> {
    let entry = &plan.entry;
    let day = entry.date.date_naive();
    let scores = entry.set_scores()?;
    let exists = |id: String| AppError::Match(MatchError::MatchAlreadyExists(id));
    db.write(|tx| {
        let saved = played_on(tx, &teams_of(plan, opponent), day, language)?;
        if let Some(saved) = told_again(plan, opponent, saved)? {
            return Err(exists(saved.id));
        }
        let against = normalized(&plan.file_names.1);
        let made = |n: u32| ids::dvw_match(entry.team.id, day, &against, &scores, n);
        if let Some(live) = live_match(tx, &made)? {
            return Err(exists(live.to_string()));
        }
        let id = free_id(tx, "matches", made)?;
        let saved_team = save_team(tx, team, db.now())?;
        if let Some(b) = opponent.team() {
            save_team(tx, b, db.now())?;
        }
        // who was removed from the team since the plan played all the same
        let gone = team
            .team
            .players
            .iter()
            .filter(|p| saved_team.find_player(p.id).is_none())
            .map(removed);
        let players_then = TeamEntry {
            players: saved_team.players.iter().cloned().chain(gone).collect(),
            ..saved_team.clone()
        };
        let input = MatchInput {
            scouting: match plan.sides {
                ImportedSides::Both(_) => ScoutingMode::Both,
                ImportedSides::A(_) => ScoutingMode::A,
            },
            ..plan.input.clone()
        };
        let competition = match &input.competition {
            Some(CompetitionInput::New { name, .. }) => {
                let name = normalized(name);
                always(free_id(tx, "competitions", |n| {
                    ids::dvw_competition(&name, saved_team.year, n)
                })?)
            }
            Some(CompetitionInput::Existing(_)) | None => db.ids().clone(),
        };
        create_match(tx, id, &players_then, input, &competition, db.now())?;
        update_row(
            tx,
            "matches",
            id,
            &[
                ("source", &entry.source),
                ("video_clock", &entry.video_clock),
            ],
        )?;
        if let Some((name, address)) = plan.venue_names() {
            let key = normalized(&name);
            let new = always(free_id(tx, "venues", |n| ids::dvw_venue(&key, n))?);
            let venue = find_or_create(tx, &name, &address, &new)?;
            update_row(tx, "matches", id, &[("venue_id", &Sql(venue.id))])?;
        }
        write_sets(tx, id, plan, db.ids())?;
        born_here(tx, id)?;
        if opponent.team().is_some() {
            write_roster_of_b(tx, id, None, &plan.roster_b)?;
        }
        refresh(tx, id)?;
        // as it was saved, not as it was planned; the team too, that now has
        // who the match tells of
        let team_now = read_team(tx, &saved_team.id)?;
        replayed(tx, &team_now, &id.to_string(), language).map(|(m, _)| m)
    })
}

/// What asks for the one new id it needs.
fn always(id: Uuid) -> NewId {
    Arc::new(move || id)
}

/// The match here, not removed, with one of the ids of this file; they're
/// taken one after another (`free_id`).
fn live_match(tx: &Connection, made: &impl Fn(u32) -> Uuid) -> Result<Option<Uuid>, AppError> {
    for id in (0..=u32::MAX).map(made) {
        let deleted: Option<bool> = tx
            .query_row(
                "SELECT deleted FROM matches WHERE id = ?1",
                [Sql(id)],
                |row| row.get(0),
            )
            .optional()
            .map_err(sqlite)?;
        match deleted {
            None => return Ok(None),
            Some(false) => return Ok(Some(id)),
            Some(true) => {}
        }
    }
    Ok(None)
}

/// The new team, or the new players of one there: it may have changed since
/// the plan. The id of a new one taken since: `AppError::Changed`, the plan
/// is to be made again.
fn save_team(tx: &Transaction, plan: &TeamPlan, now: DateTime<Utc>) -> Result<TeamEntry, AppError> {
    let team = &plan.team;
    let here = |table: &str, id: Uuid| -> Result<bool, AppError> {
        tx.query_row(
            &format!("SELECT EXISTS (SELECT 1 FROM {table} WHERE id = ?1)"),
            [Sql(id)],
            |row| row.get(0),
        )
        .map_err(sqlite)
    };
    if plan.new_team {
        return match here("teams", team.id)? {
            true => Err(AppError::Changed(format!("team {}", team.id))),
            false => write_team(tx, team, now).and_then(|()| read_team(tx, &team.id)),
        };
    }
    let there = read_team(tx, &team.id)?;
    for player in &team.players {
        let new = plan.new_players.contains(&player.id);
        if !new || there.find_player(player.id).is_some() {
            continue;
        }
        match here("persons", player.id)? {
            // someone else's by now: the plan is to be made again
            true => return Err(AppError::Changed(format!("player {}", player.id))),
            false => write_player(tx, team.id, player, now)?,
        }
    }
    read_team(tx, &team.id)
}

fn write_sets(
    tx: &Transaction,
    id: Uuid,
    plan: &MatchPlan,
    new_id: &NewId,
) -> Result<(), AppError> {
    let max = plan.entry.max_substitutions;
    let sets = match &plan.sides {
        ImportedSides::Both(sets) => sets
            .iter()
            .map(|s| rows_of_sides(id, max, &s.a, Some(&s.b), &s.touches, new_id))
            .collect::<Result<Vec<_>, _>>()?,
        ImportedSides::A(_) => plan
            .entry
            .sets
            .iter()
            .map(|set| {
                let touches: Vec<_> = set.events.iter().map(|e| (Side::A, e.clone())).collect();
                rows_of_sides(id, max, set, None, &touches, new_id)
            })
            .collect::<Result<Vec<_>, _>>()?,
    };
    sets.into_iter().try_for_each(|set| {
        let set = set.placed();
        write_set(tx, &set)?;
        set.events.iter().try_for_each(|e| insert_event(tx, e))
    })
}
