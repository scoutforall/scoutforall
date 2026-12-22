//! `rallies.csv`: a row for each rally finished, as its side scouted it.

use super::side_code;
use crate::{
    analytics::archive::{ArchiveIssue, IssueKind, UploadedSet},
    domain::Side,
    shapes::{
        enums::{EvalEnum, EventTypeEnum, LineupRulesEnum, PhaseEnum, TeamSideEnum},
        set::Refused,
        snapshot::{EventEntry, Snapshot},
    },
};
use serde::Serialize;

/// A rally. What isn't there is empty: it doesn't apply (no reception in
/// break), or it wasn't scouted.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct RallyRow {
    pub archive: String,
    /// `a`, `b`: the side telling it, "us" below
    pub side: &'static str,
    pub set: u8,
    /// from 1, in the set
    pub rally: usize,
    /// the states of the replay of the side, from 0 at the start of the
    /// match: one more at each event, the changes of the lineup too, and
    /// at the start of each set
    pub state_before: usize,
    pub state_after: usize,
    // before the rally
    pub sets_won_us: u8,
    pub sets_won_them: u8,
    pub score_us: u8,
    pub score_them: u8,
    pub score_diff: i16,
    /// the end of the set, a close score (`Moment`)
    pub late: bool,
    pub close: bool,
    /// the rallies of the set won in a row just before
    pub point_streak_us: usize,
    pub point_streak_them: usize,
    /// `break` (we serve), `side_out`
    pub phase: &'static str,
    /// where the setter is: 1-6
    pub rotation: u8,
    pub setter_front_row: bool,
    // known once the rally is played
    pub reception_evaluation: Option<EvalEnum>,
    /// how many received; 3 also when the scout told nothing
    pub reception_scheme: Option<u8>,
    /// only in rotation 1 in side out
    pub inverted_p1: Option<bool>,
    pub recorded_playing_events: usize,
    pub evaluated_fundamentals: usize,
    pub recorded_attacks: usize,
    /// at least a fundamental evaluated
    pub covered: bool,
    /// the event ending the first rally of a side out, up to our first
    /// attack (`Snapshot::record_first_rally`)
    pub first_rally_ending: Option<EventTypeEnum>,
    pub first_rally_ending_eval: Option<EvalEnum>,
    /// how many times the ball was ours to play, in side out
    pub side_out_possessions: Option<u8>,
    pub won: bool,
    pub terminal_event_type: EventTypeEnum,
    pub terminal_evaluation: Option<EvalEnum>,
    pub point_attribution: &'static str,
    pub score_us_after: u8,
    pub score_them_after: u8,
}

impl RallyRow {
    /// The columns, in the order of the fields.
    pub const COLUMNS: [&str; 34] = [
        "archive",
        "side",
        "set",
        "rally",
        "state_before",
        "state_after",
        "sets_won_us",
        "sets_won_them",
        "score_us",
        "score_them",
        "score_diff",
        "late",
        "close",
        "point_streak_us",
        "point_streak_them",
        "phase",
        "rotation",
        "setter_front_row",
        "reception_evaluation",
        "reception_scheme",
        "inverted_p1",
        "recorded_playing_events",
        "evaluated_fundamentals",
        "recorded_attacks",
        "covered",
        "first_rally_ending",
        "first_rally_ending_eval",
        "side_out_possessions",
        "won",
        "terminal_event_type",
        "terminal_evaluation",
        "point_attribution",
        "score_us_after",
        "score_them_after",
    ];
}

/// Whose the point is, and how.
fn attribution(event: &EventEntry, winner: TeamSideEnum) -> &'static str {
    use EventTypeEnum::*;
    match (event.event_type, winner) {
        (PW | PL, _) => "unattributed",
        (OE, _) => "their_error",
        (OS, _) => "their_point",
        (F, _) => "our_fault",
        (_, TeamSideEnum::Us) => "our_point",
        (_, TeamSideEnum::Them) => "our_error",
    }
}

/// How a rally starts.
#[derive(Clone, Copy)]
struct Start {
    state: usize,
    score: (u8, u8),
    phase: PhaseEnum,
    rotation: u8,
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
}

/// How many of the last points `team` won in a row.
fn streak(points: &[TeamSideEnum], team: TeamSideEnum) -> usize {
    points.iter().rev().take_while(|p| **p == team).count()
}

/// The rallies of the sets of a side, by number.
pub(super) fn rows(
    archive: &str,
    side: Side,
    sets: &[UploadedSet],
    max_substitutions: u8,
) -> Result<Vec<RallyRow>, ArchiveIssue> {
    let mut rows = vec![];
    let mut won = (0u8, 0u8);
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
        let mut before = Start::of(state, &start);
        // the events of the rally being played
        let mut played: Vec<&EventEntry> = vec![];
        let mut events = set.events().map(|(_, event)| event);
        let mut first = None;
        let mut rally = 0;
        let end = set
            .start
            .replay_each(
                set.events().map(|(_, event)| event),
                max_substitutions,
                rules,
                |after| {
                    state += 1;
                    let Some(event) = events.next() else { return };
                    if event.event_type.changes_lineup() {
                        before = Start::of(state, after);
                        return;
                    }
                    played.push(event);
                    first = after.last_first_rally.clone().or(first.take());
                    let winner = event.event_type.rally_winner(event.eval);
                    if let (Some(winner), Some(start)) = (winner, before) {
                        rally += 1;
                        let points = after
                            .points
                            .split_last()
                            .map(|(_, before)| before)
                            .unwrap_or_default();
                        let situation = after.last_key.as_ref().map(|k| k.situation);
                        let moment = situation.map(|s| s.moment).unwrap_or_default();
                        rows.push(RallyRow {
                            archive: archive.to_string(),
                            side: side_code(side),
                            set: number,
                            rally,
                            state_before: start.state,
                            state_after: state,
                            sets_won_us: won.0,
                            sets_won_them: won.1,
                            score_us: start.score.0,
                            score_them: start.score.1,
                            score_diff: i16::from(start.score.0) - i16::from(start.score.1),
                            late: moment.late,
                            close: moment.close,
                            point_streak_us: streak(points, TeamSideEnum::Us),
                            point_streak_them: streak(points, TeamSideEnum::Them),
                            phase: match start.phase {
                                PhaseEnum::Break => "break",
                                PhaseEnum::SideOut => "side_out",
                            },
                            rotation: start.rotation,
                            setter_front_row: (2..=4).contains(&start.rotation),
                            reception_evaluation: situation.and_then(|s| s.reception),
                            reception_scheme: situation
                                .and_then(|s| s.scheme)
                                .map(|scheme| scheme.players()),
                            inverted_p1: situation.and_then(|s| s.inverted_p1),
                            recorded_playing_events: played.len(),
                            evaluated_fundamentals: evaluated(&played),
                            recorded_attacks: played
                                .iter()
                                .filter(|e| e.event_type == EventTypeEnum::A)
                                .count(),
                            covered: evaluated(&played) > 0,
                            first_rally_ending: first.as_ref().map(|k| k.ending),
                            first_rally_ending_eval: first.as_ref().and_then(|k| k.ending_eval),
                            side_out_possessions: after
                                .last_possession
                                .as_ref()
                                .map(|k| k.possession),
                            won: winner == TeamSideEnum::Us,
                            terminal_event_type: event.event_type,
                            terminal_evaluation: event.eval,
                            point_attribution: attribution(event, winner),
                            score_us_after: after.score_us,
                            score_them_after: after.score_them,
                        });
                    }
                    if winner.is_some() {
                        played.clear();
                        first = None;
                        before = Start::of(state, after);
                    }
                },
            )
            .map_err(failed)?;
        match end.get_set_winner(number) {
            Some(TeamSideEnum::Us) => won.0 += 1,
            Some(TeamSideEnum::Them) => won.1 += 1,
            None => (),
        }
        // the start of the next set
        next_state = state + 1;
    }
    Ok(rows)
}

fn evaluated(events: &[&EventEntry]) -> usize {
    events
        .iter()
        .filter(|e| e.event_type.requires_evaluation() && e.eval.is_some())
        .count()
}
