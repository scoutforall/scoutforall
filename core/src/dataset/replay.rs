//! The replay of a side of a match, rally by rally: what every table reads.

use super::{RowReport, lineups::Lineups, side_code};
use crate::{
    analytics::archive::{ArchiveIssue, IssueKind, UploadedRow, UploadedSet},
    domain::Side,
    shapes::{
        enums::{EventTypeEnum, LineupRulesEnum, PhaseEnum, TeamSideEnum},
        lineup::Lineup,
        set::Refused,
        snapshot::{EventEntry, Snapshot},
        stats::{EventKey, FirstRallyKey},
    },
};
use std::collections::BTreeSet;
use uuid::Uuid;

/// A side of a match.
pub(super) struct Replayed<'a> {
    /// the ones finished
    pub rallies: Vec<Rally<'a>>,
    pub players: Players,
    pub lineups: Lineups,
    /// the rows of the rallies not finished
    pub unfinished: Vec<RowReport>,
}

/// A rally finished: a touch at least.
pub(super) struct Rally<'a> {
    pub set: u8,
    /// from 1, in the set
    pub number: usize,
    /// the sets won before, us and them
    pub sets_won: (u8, u8),
    pub start: Start,
    /// the lineup playing it: it changes only between two rallies
    pub lineup_id: usize,
    /// the rallies of the set won in a row just before, us and them
    pub streak: (usize, usize),
    pub touches: Vec<Played<'a>>,
    pub winner: TeamSideEnum,
    pub score_after: (u8, u8),
}

/// How a rally starts.
#[derive(Clone, Copy)]
pub(super) struct Start {
    pub state: usize,
    pub score: (u8, u8),
    pub phase: PhaseEnum,
    /// where the setter is: 1-6
    pub rotation: u8,
}

/// An event of a rally.
pub(super) struct Played<'a> {
    pub row: &'a UploadedRow,
    /// as the current rules tell it
    pub event: &'a EventEntry,
    pub state_after: usize,
    /// the lineup it was played with
    pub lineup: Lineup,
    pub ball_before: TeamSideEnum,
    /// what the statistics counted of it
    pub key: Option<EventKey>,
    /// the first rally of the side out, when it ended it
    pub first_rally: Option<FirstRallyKey>,
    /// our possession it was played in, in side out
    pub possession: Option<u8>,
}

/// The players of a side of an archive, by number: the tables tell them so
/// from one set to another, never by their id.
#[derive(Default)]
pub(super) struct Players(Vec<Uuid>);

impl Players {
    /// The number of a player, from 1.
    pub fn number(&self, player: &Uuid) -> Option<usize> {
        self.0.iter().position(|id| id == player).map(|i| i + 1)
    }

    fn meet(&mut self, lineup: &Lineup) {
        let on_court = lineup.get_positions_without_libero();
        for player in on_court.into_iter().chain([lineup.get_current_libero()]) {
            if !self.0.contains(&player) {
                self.0.push(player);
            }
        }
    }
}

impl Start {
    fn of(state: usize, snapshot: &Snapshot) -> Option<Self> {
        Some(Start {
            state,
            score: (snapshot.score_us, snapshot.score_them),
            phase: snapshot.current_lineup.get_current_phase(),
            rotation: snapshot
                .current_lineup
                .get_current_rotation()
                .ok()?
                .saturating_add(1),
        })
    }

    pub fn setter_front_row(&self) -> bool {
        (2..=4).contains(&self.rotation)
    }
}

impl Rally<'_> {
    /// How many of its first `n` events are attacks of ours.
    pub fn attacks_before(&self, n: usize) -> usize {
        self.touches
            .iter()
            .take(n)
            .filter(|t| t.event.event_type == EventTypeEnum::A)
            .count()
    }
}

/// The sets where the two sides don't tell the same rallies: by number, the
/// score and the phase of one seen from the other, and one winner. Checked,
/// never taken for granted: the opponent of these sets is left empty.
pub(super) fn unpaired_sets(a: &[Rally], b: &[Rally]) -> BTreeSet<u8> {
    let of = |rallies: &[Rally], set: u8| -> Vec<(TeamSideEnum, PhaseEnum, (u8, u8))> {
        rallies
            .iter()
            .filter(|r| r.set == set)
            .map(|r| (r.winner, r.start.phase, r.start.score))
            .collect()
    };
    let seen_from_b = |(winner, phase, (us, them))| {
        (
            match winner {
                TeamSideEnum::Us => TeamSideEnum::Them,
                TeamSideEnum::Them => TeamSideEnum::Us,
            },
            match phase {
                PhaseEnum::Break => PhaseEnum::SideOut,
                PhaseEnum::SideOut => PhaseEnum::Break,
            },
            (them, us),
        )
    };
    let sets: BTreeSet<u8> = a.iter().chain(b).map(|r| r.set).collect();
    sets.into_iter()
        .filter(|set| {
            let from_a: Vec<_> = of(a, *set).into_iter().map(seen_from_b).collect();
            from_a != of(b, *set)
        })
        .collect()
}

/// How many of the last points `team` won in a row.
fn streak(points: &[TeamSideEnum], team: TeamSideEnum) -> usize {
    points.iter().rev().take_while(|p| **p == team).count()
}

/// Replays the sets of a side, by number. The states are counted across
/// the match: one at the start of each set and one after each event, the
/// changes of the lineup too.
pub(super) fn replay(
    side: Side,
    sets: &[UploadedSet],
    max_substitutions: u8,
) -> Result<Replayed<'_>, ArchiveIssue> {
    let mut rallies = vec![];
    let mut players = Players::default();
    let mut lineups = Lineups::default();
    let mut unfinished = vec![];
    let mut sets_won = (0u8, 0u8);
    let mut next_state = 0;
    for set in sets {
        let mut state = next_state;
        let number = set.start.set_number;
        // read back, it replayed: not expected
        let failed = |refused: Refused| ArchiveIssue {
            side: Some(side),
            set: Some(number),
            ..ArchiveIssue::new(
                IssueKind::NotReplayed,
                format!("event {:?} of the ones told", refused.index),
            )
        };
        let rules = set.start.lineup_rules.unwrap_or(LineupRulesEnum::CURRENT);
        let start = set
            .start
            .replay_each([], max_substitutions, rules, |_| ())
            .map_err(failed)?;
        players.meet(&start.current_lineup);
        let mut before = Start::of(state, &start);
        // as the event about to come finds them
        let mut lineup = start.current_lineup.clone();
        let mut ball = start.get_ball_side();
        let mut touches: Vec<Played> = vec![];
        let mut rows = set
            .rows
            .iter()
            .filter_map(|row| row.told.as_ref().map(|event| (row, event)));
        let mut rally = 0;
        let end = set
            .start
            .replay_each(
                set.events().map(|(_, event)| event),
                max_substitutions,
                rules,
                |after| {
                    state += 1;
                    let Some((row, event)) = rows.next() else {
                        return;
                    };
                    players.meet(&after.current_lineup);
                    let played_with = std::mem::replace(&mut lineup, after.current_lineup.clone());
                    let ball_before = std::mem::replace(&mut ball, after.get_ball_side());
                    // only between two rallies
                    if event.event_type.outside_the_rally() {
                        before = Start::of(state, after);
                        return;
                    }
                    touches.push(Played {
                        row,
                        event,
                        state_after: state,
                        lineup: played_with,
                        ball_before,
                        key: after.last_key.clone(),
                        first_rally: after.last_first_rally.clone(),
                        possession: after.last_event_possession(),
                    });
                    let Some(winner) = event.event_type.rally_winner(event.eval) else {
                        return;
                    };
                    let touches = std::mem::take(&mut touches);
                    if let (Some(start), Some(first)) = (before, touches.first()) {
                        rally += 1;
                        let points = after
                            .points
                            .split_last()
                            .map(|(_, before)| before)
                            .unwrap_or_default();
                        let lineup_id = lineups.number(&start, &first.lineup, &players);
                        rallies.push(Rally {
                            set: number,
                            number: rally,
                            sets_won,
                            start,
                            lineup_id,
                            streak: (
                                streak(points, TeamSideEnum::Us),
                                streak(points, TeamSideEnum::Them),
                            ),
                            touches,
                            winner,
                            score_after: (after.score_us, after.score_them),
                        });
                    }
                    before = Start::of(state, after);
                },
            )
            .map_err(failed)?;
        unfinished.extend(touches.iter().map(|touch| RowReport {
            side: side_code(side),
            set: number,
            row: touch.row.row,
        }));
        match end.get_set_winner(number) {
            Some(TeamSideEnum::Us) => sets_won.0 += 1,
            Some(TeamSideEnum::Them) => sets_won.1 += 1,
            None => (),
        }
        // the start of the next set
        next_state = state + 1;
    }
    Ok(Replayed {
        rallies,
        players,
        lineups,
        unfinished,
    })
}
