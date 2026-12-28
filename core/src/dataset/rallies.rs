//! `rallies.csv`: a row for each rally finished, as its side scouted it.

use super::{fields::FieldStatus, phase_code, replay::Rally, side_code};
use crate::{
    domain::Side,
    shapes::{
        enums::{EvalEnum, EventTypeEnum, TeamSideEnum},
        snapshot::EventEntry,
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
    /// who plays it, in `lineups.csv`
    pub lineup_id: usize,
    // the other side of the same rally: empty with one side only, or when
    // the two don't tell the same rallies of the set (`unpaired_sets`)
    pub opponent_rotation: Option<u8>,
    /// in `lineups.csv`, of the other side
    pub opponent_lineup_id: Option<usize>,
    // known once the rally is played
    pub reception_evaluation: Option<EvalEnum>,
    /// how many received; 3 also when the scout told nothing: `default`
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
    /// what the cells can't tell alone (`super::fields`)
    pub field_status: Option<String>,
}

impl RallyRow {
    /// The columns, in the order of the fields.
    pub const COLUMNS: [&str; 38] = [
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
        "lineup_id",
        "opponent_rotation",
        "opponent_lineup_id",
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
        "field_status",
    ];
}

/// Whose the point is, and how.
fn attribution(event: &EventEntry, winner: TeamSideEnum) -> &'static str {
    use EventTypeEnum::*;
    match (event.event_type, winner) {
        (PW | PL, _) => "unattributed",
        (RC, _) => "our_penalty",
        (ORC, _) => "their_penalty",
        (OE, _) => "their_error",
        (OS, _) => "their_point",
        (F, _) => "our_fault",
        (_, TeamSideEnum::Us) => "our_point",
        (_, TeamSideEnum::Them) => "our_error",
    }
}

/// The row of a rally: `None` for one with no events, there are none.
pub(super) fn row(
    archive: &str,
    side: Side,
    rally: &Rally,
    opponent: Option<&Rally>,
) -> Option<RallyRow> {
    let last = rally.touches.last()?;
    let event = last.event;
    let start = &rally.start;
    let situation = last.key.as_ref().map(|k| k.situation);
    let moment = situation.map(|s| s.moment).unwrap_or_default();
    let first = rally.touches.iter().find_map(|t| t.first_rally.as_ref());
    let evaluated = rally
        .touches
        .iter()
        .filter(|t| t.event.event_type.requires_evaluation() && t.event.eval.is_some())
        .count();
    let mut status = FieldStatus::default();
    Some(RallyRow {
        archive: archive.to_string(),
        side: side_code(side),
        set: rally.set,
        rally: rally.number,
        state_before: start.state,
        state_after: last.state_after,
        sets_won_us: rally.sets_won.0,
        sets_won_them: rally.sets_won.1,
        score_us: start.score.0,
        score_them: start.score.1,
        score_diff: i16::from(start.score.0) - i16::from(start.score.1),
        late: moment.late,
        close: moment.close,
        point_streak_us: rally.streak.0,
        point_streak_them: rally.streak.1,
        phase: phase_code(start.phase),
        rotation: start.rotation,
        setter_front_row: start.setter_front_row(),
        lineup_id: rally.lineup_id,
        opponent_rotation: opponent.map(|r| r.start.rotation),
        opponent_lineup_id: opponent.map(|r| r.lineup_id),
        reception_evaluation: situation.and_then(|s| s.reception),
        reception_scheme: status.reception_scheme(&rally.touches),
        inverted_p1: status.inverted_p1(&rally.touches),
        recorded_playing_events: rally.touches.len(),
        evaluated_fundamentals: evaluated,
        recorded_attacks: rally.attacks_before(rally.touches.len()),
        covered: evaluated > 0,
        first_rally_ending: first.map(|k| k.ending),
        first_rally_ending_eval: first.and_then(|k| k.ending_eval),
        side_out_possessions: last.possession,
        won: rally.winner == TeamSideEnum::Us,
        terminal_event_type: event.event_type,
        terminal_evaluation: event.eval,
        point_attribution: attribution(event, rally.winner),
        score_us_after: rally.score_after.0,
        score_them_after: rally.score_after.1,
        field_status: status.cell(),
    })
}
