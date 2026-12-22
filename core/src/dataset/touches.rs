//! `touches.csv`: a row for each event of the rallies finished, as its side
//! scouted it. The changes of the lineup have no row: they move the states.
//!
//! There is no table of the performance profiles (how a player or a team is
//! doing so far, by fundamental, phase, rotation...), on purpose: a profile
//! is a running sum of these rows, and writing it at each update, for each
//! filter, would take from 4 to 19 times as many rows to tell nothing more,
//! and never every filter. What only the core knows is how it scores a
//! touch, so each row has its scores: the mean of `positive_score` or
//! `efficiency_score` over any touches, times 100, is their positiveness or
//! efficiency as the app shows it. Who sums them (`scoutforall-data`) has to
//! keep to the states before the one described, or the outcome gets in its
//! own profile.

use super::{
    fields::{FieldState, FieldStatus},
    lineups::{place, playing_position},
    phase_code,
    replay::{Played, Players, Rally},
    side_code,
};
use crate::{
    domain::Side,
    rally::interleave,
    shapes::{
        court_zone::{CourtTarget, TargetKind},
        enums::{EvalEnum, EventTypeEnum, PhaseEnum, TeamSideEnum},
        flags::BlockersEnum,
        snapshot::EventEntry,
        stats::{AttackKey, Metric},
        technique::TechniqueEnum,
    },
};
use serde::Serialize;
use serde_json::{Map, Value};

/// An event. For what is empty, and the values nobody may have chosen, see
/// `field_status` (`super::fields`).
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct TouchRow {
    // the rally, as in `rallies.csv`
    pub archive: String,
    pub side: &'static str,
    pub set: u8,
    pub rally: usize,
    /// from 1, in the rally
    pub event_index: usize,
    /// from 1, in the events file of the set
    pub source_row: usize,
    pub state_before: usize,
    pub state_after: usize,
    pub event_type: EventTypeEnum,
    pub evaluation: Option<EvalEnum>,
    /// what the evaluation counts in the metrics of the app
    /// (`Metric::score`): 1 or 0 for the positiveness, 1, 0 or -1 for the
    /// efficiency; empty with no evaluation. No other place is to have
    /// these rules: `A!` is positive but not efficient, `/` is good for the
    /// serve and bad for the reception
    pub positive_score: Option<i32>,
    pub efficiency_score: Option<i32>,
    /// as saved, only when the translation of the old rules changed it
    pub saved_event_type: Option<EventTypeEnum>,
    pub saved_evaluation: Option<EvalEnum>,
    /// all the bits, as saved (`shapes::flags`)
    pub flags: u16,
    /// it ended the rally
    pub terminal: bool,
    // when the rally started: the same up to its end
    pub score_us: u8,
    pub score_them: u8,
    pub phase: &'static str,
    pub rotation: u8,
    pub setter_front_row: bool,
    pub lineup_id: usize,
    pub opponent_rotation: Option<u8>,
    pub opponent_lineup_id: Option<usize>,
    /// the player, by number in the side of the archive
    pub player_ref: Option<usize>,
    // worked out by the replay, for the players on court
    pub role: Option<String>,
    /// `setter`, `oh1`, `mb2`, `opposite`, `oh2`, `mb1`: the place from the
    /// setter; `libero` wherever it plays
    pub lineup_role: Option<&'static str>,
    /// 1-6, in the order of rotation
    pub rotational_position: Option<usize>,
    /// 1-6, where they play once the serve is made or received: not for
    /// the serve and the reception
    pub playing_position: Option<usize>,
    pub back_row: Option<bool>,
    // told by the scout
    pub serve_type: Option<String>,
    pub serve_start: Option<u8>,
    /// where the ball went: `6`, `6A`, `1D-6A`
    pub target: Option<String>,
    /// how precise it is: `zone`, `cell`, `pair` (two cells side by side)
    pub target_kind: Option<&'static str>,
    /// the weight of each zone, in JSON
    pub target_zones: Option<String>,
    /// `0`-`3`, `hole`
    pub blockers: Option<&'static str>,
    pub set_type: Option<String>,
    pub attack_start_zone: Option<u8>,
    /// the zone the role and the row of the attacker tell, also when
    /// another is told
    pub conventional_attack_zone: Option<String>,
    pub setter_call: Option<String>,
    pub attack_hit: Option<String>,
    /// a second touch, a ball coming back: empty with the set not told
    pub attack_without_set: Option<bool>,
    // the event before in the rally: theirs may be between, not scouted
    pub previous_event_type: Option<EventTypeEnum>,
    pub previous_evaluation: Option<EvalEnum>,
    pub recorded_attacks_before: usize,
    // the two sides together, with both scouted (`rally::interleave`)
    /// the place in the one sequence of the rally, from 1: the events of
    /// the two sides telling the same thing (`FB` and `OF`, `A#` and `OS`)
    /// have the same
    pub rally_order: Option<usize>,
    /// their last touch before, by its `event_index` there: the serve for a
    /// reception, the attack for a dig. Never what they're told (`OS`,
    /// `OE`, `OF`)
    pub opponent_event_index: Option<usize>,
    pub opponent_event_type: Option<EventTypeEnum>,
    pub opponent_evaluation: Option<EvalEnum>,
    /// our reception, from it on
    pub initial_reception_eval: Option<EvalEnum>,
    pub reception_scheme: Option<u8>,
    pub inverted_p1: Option<bool>,
    /// `us`, `them`: the side the ball is on, by the last event scouted
    pub ball_side_before: &'static str,
    /// empty when the rally is over
    pub ball_side_after: Option<&'static str>,
    /// our possession, in side out
    pub possession_index: Option<u8>,
    // only of an attack
    /// it ended the first rally of a side out
    pub first_attack: Option<bool>,
    pub counter_attack: Option<bool>,
    pub freeball_attack: Option<bool>,
    /// only of a dig: after our attack blocked back
    pub cover: Option<bool>,
    /// `us`, `them`, when it ended the rally
    pub point_winner: Option<&'static str>,
    /// the rally, at its end
    pub won: bool,
    pub score_us_after: u8,
    pub score_them_after: u8,
    pub field_status: Option<String>,
}

impl TouchRow {
    /// The columns, in the order of the fields.
    pub const COLUMNS: [&str; 64] = [
        "archive",
        "side",
        "set",
        "rally",
        "event_index",
        "source_row",
        "state_before",
        "state_after",
        "event_type",
        "evaluation",
        "positive_score",
        "efficiency_score",
        "saved_event_type",
        "saved_evaluation",
        "flags",
        "terminal",
        "score_us",
        "score_them",
        "phase",
        "rotation",
        "setter_front_row",
        "lineup_id",
        "opponent_rotation",
        "opponent_lineup_id",
        "player_ref",
        "role",
        "lineup_role",
        "rotational_position",
        "playing_position",
        "back_row",
        "serve_type",
        "serve_start",
        "target",
        "target_kind",
        "target_zones",
        "blockers",
        "set_type",
        "attack_start_zone",
        "conventional_attack_zone",
        "setter_call",
        "attack_hit",
        "attack_without_set",
        "previous_event_type",
        "previous_evaluation",
        "recorded_attacks_before",
        "rally_order",
        "opponent_event_index",
        "opponent_event_type",
        "opponent_evaluation",
        "initial_reception_eval",
        "reception_scheme",
        "inverted_p1",
        "ball_side_before",
        "ball_side_after",
        "possession_index",
        "first_attack",
        "counter_attack",
        "freeball_attack",
        "cover",
        "point_winner",
        "won",
        "score_us_after",
        "score_them_after",
        "field_status",
    ];
}

fn team_code(team: TeamSideEnum) -> &'static str {
    match team {
        TeamSideEnum::Us => "us",
        TeamSideEnum::Them => "them",
    }
}

fn blockers_code(blockers: BlockersEnum) -> &'static str {
    match blockers {
        BlockersEnum::NoBlock => "0",
        BlockersEnum::One => "1",
        BlockersEnum::Two => "2",
        BlockersEnum::Three => "3",
        BlockersEnum::Hole => "hole",
    }
}

fn target_kind(target: &CourtTarget) -> &'static str {
    match target {
        CourtTarget::Zone(_) => "zone",
        CourtTarget::Cell(_) => "cell",
        CourtTarget::Pair(_, _) => "pair",
    }
}

/// E.g. `{"1":0.5,"6":0.5}`.
fn target_zones(target: &CourtTarget) -> String {
    let zones: Map<String, Value> = target
        .zones()
        .into_iter()
        .map(|(zone, weight)| (zone.to_string(), weight.into()))
        .collect();
    Value::Object(zones).to_string()
}

/// The other side of a rally.
struct Opponent<'a> {
    rally: &'a Rally<'a>,
    /// the places of our events and of theirs in the one sequence, when
    /// there is only one
    places: Option<(Vec<usize>, Vec<usize>)>,
}

impl<'a> Opponent<'a> {
    fn of(ours: &Rally, theirs: &'a Rally<'a>) -> Self {
        let events = |rally: &Rally| -> Vec<EventEntry> {
            rally.touches.iter().map(|t| t.event.clone()).collect()
        };
        // which one is A is the same for the order: here we are
        let serving = match ours.start.phase {
            PhaseEnum::Break => Side::A,
            PhaseEnum::SideOut => Side::B,
        };
        Opponent {
            rally: theirs,
            places: interleave(serving, &events(ours), &events(theirs)).map(|p| (p.a, p.b)),
        }
    }

    /// The place of our event at `i`.
    fn place(&self, i: usize) -> Option<usize> {
        self.places.as_ref()?.0.get(i).copied()
    }

    /// Their last touch before our event at `i`, with its index from 1.
    fn touch_before(&self, i: usize) -> Option<(usize, &EventEntry)> {
        use EventTypeEnum::{OE, OF, OS};
        let place = self.place(i)?;
        let theirs = &self.places.as_ref()?.1;
        (1..)
            .zip(&self.rally.touches)
            .zip(theirs)
            .filter(|((_, t), at)| **at < place && !matches!(t.event.event_type, OS | OE | OF))
            .last()
            .map(|((index, t), _)| (index, t.event))
    }
}

/// The rows of a rally.
pub(super) fn rows(
    archive: &str,
    side: Side,
    rally: &Rally,
    opponent: Option<&Rally>,
    players: &Players,
) -> Vec<TouchRow> {
    let opponent = opponent.map(|theirs| Opponent::of(rally, theirs));
    (0..rally.touches.len())
        .filter_map(|i| row(archive, side, rally, opponent.as_ref(), players, i))
        .collect()
}

/// The row of the event at `i`.
fn row(
    archive: &str,
    side: Side,
    rally: &Rally,
    opponent: Option<&Opponent>,
    players: &Players,
    i: usize,
) -> Option<TouchRow> {
    use EventTypeEnum::{A, D, OF, P, S};
    let up_to = rally.touches.get(..=i)?;
    let touch: &Played = up_to.last()?;
    let (event, saved, lineup) = (touch.event, &touch.row.saved, &touch.lineup);
    let (kind, key) = (event.event_type, touch.key.as_ref());
    let previous = i.checked_sub(1).and_then(|p| rally.touches.get(p));
    let winner = kind.rally_winner(event.eval);
    let (technique, details) = (touch.row.has_technique(), touch.row.has_attack_details());
    let mut status = FieldStatus::default();

    // the other events named one once, for nothing (our freeball)
    let player = event.player.filter(|_| kind.asks_player());
    if kind.asks_player() {
        status.told("player_ref", player, true, false);
    }
    if kind.requires_evaluation() {
        status.told("evaluation", event.eval, true, false);
    }
    let position = player.and_then(|p| lineup.find_position(&p));
    let inverted = event.flags.inverted_p1();
    let playing = player
        .filter(|_| !matches!(kind, S | P))
        .and_then(|p| playing_position(lineup, &p, inverted));

    let (mut serve_type, mut serve_start) = (None, None);
    if kind == S {
        let told = match event.technique {
            Some(TechniqueEnum::Serve(serve)) => Some(serve.to_string()),
            _ => None,
        };
        serve_type = status.told("serve_type", told, technique, event.technique.is_some());
        serve_start = status.told(
            "serve_start",
            key.and_then(|k| k.serve_start).map(|z| z.number()),
            technique,
            event.flags.has_serve_start_code(),
        );
    }
    let mut target = None;
    if TargetKind::of(kind).is_some() {
        target = status.told(
            "target",
            key.and_then(|k| k.target),
            technique,
            event.flags.has_target_code(),
        );
    }
    let mut blockers = None;
    if !BlockersEnum::of(kind).is_empty() {
        blockers = status.told(
            "blockers",
            key.and_then(|k| k.blockers).map(blockers_code),
            technique,
            event.flags.has_blockers_code(),
        );
    }
    let mut set_type = None;
    let (mut start_zone, mut call, mut hit) = (None, None, None);
    if kind == A {
        let told = match event.technique {
            Some(TechniqueEnum::Set(set)) => Some(set),
            _ => None,
        };
        set_type = status.told("set_type", told, technique, event.technique.is_some());
        let (zone, called, how) = event.attack.columns();
        start_zone = status.told("attack_start_zone", zone, details, false);
        call = status.told("setter_call", called, details, false);
        hit = status.told("attack_hit", how, details, false);
    }
    let order = opponent.and_then(|o| o.place(i));
    if opponent.is_some() && order.is_none() {
        for field in [
            "rally_order",
            "opponent_event_index",
            "opponent_event_type",
            "opponent_evaluation",
        ] {
            status.add(field, FieldState::Ambiguous);
        }
    }
    let theirs = opponent.and_then(|o| o.touch_before(i));
    let scored = |metric: Metric| {
        let eval = event.eval.filter(|_| kind.requires_evaluation());
        eval.map(|eval| metric.score(kind, eval))
    };
    let of_attack = |is: bool| (kind == A).then_some(is);
    let after = |of: fn(&Played) -> bool| previous.is_some_and(of);

    Some(TouchRow {
        archive: archive.to_string(),
        side: side_code(side),
        set: rally.set,
        rally: rally.number,
        event_index: i + 1,
        source_row: touch.row.row,
        // each event of a rally moves one state
        state_before: touch.state_after.saturating_sub(1),
        state_after: touch.state_after,
        event_type: kind,
        evaluation: event.eval,
        positive_score: scored(Metric::Positive),
        efficiency_score: scored(Metric::Efficiency),
        saved_event_type: (saved.event_type != kind).then_some(saved.event_type),
        saved_evaluation: saved.eval.filter(|_| saved.eval != event.eval),
        flags: touch.row.saved.flags.bits(),
        terminal: winner.is_some(),
        score_us: rally.start.score.0,
        score_them: rally.start.score.1,
        phase: phase_code(rally.start.phase),
        rotation: rally.start.rotation,
        setter_front_row: rally.start.setter_front_row(),
        lineup_id: rally.lineup_id,
        opponent_rotation: opponent.map(|o| o.rally.start.rotation),
        opponent_lineup_id: opponent.map(|o| o.rally.lineup_id),
        player_ref: player.and_then(|p| players.number(&p)),
        role: player
            .and_then(|p| lineup.get_role(&p).ok())
            .map(|r| r.to_string()),
        lineup_role: position
            .and(player)
            .and_then(|p| place(lineup, &p))
            .map(|(_, code)| code),
        rotational_position: position.map(|p| p + 1),
        playing_position: playing,
        back_row: position.and(player).map(|p| lineup.is_back_row_player(&p)),
        serve_type,
        serve_start,
        target: target.map(|t| t.to_string()),
        target_kind: target.as_ref().map(target_kind),
        target_zones: target.as_ref().map(target_zones),
        blockers,
        set_type: set_type.map(|t| t.to_string()),
        attack_start_zone: start_zone,
        conventional_attack_zone: player
            .filter(|_| kind == A)
            .and_then(|p| lineup.get_attack_zone(&p, inverted))
            .map(|z| z.to_string()),
        setter_call: call,
        attack_hit: hit,
        attack_without_set: set_type.map(|t| t.without_set()),
        previous_event_type: previous.map(|p| p.event.event_type),
        previous_evaluation: previous.and_then(|p| p.event.eval),
        recorded_attacks_before: rally.attacks_before(i),
        rally_order: order,
        opponent_event_index: theirs.map(|(index, _)| index),
        opponent_event_type: theirs.map(|(_, e)| e.event_type),
        opponent_evaluation: theirs.and_then(|(_, e)| e.eval),
        initial_reception_eval: key.and_then(|k| k.situation.reception),
        reception_scheme: status.reception_scheme(up_to),
        inverted_p1: status.inverted_p1(up_to),
        ball_side_before: team_code(touch.ball_before),
        ball_side_after: kind.ball_side_after(event.eval).map(team_code),
        possession_index: touch.possession,
        first_attack: of_attack(touch.first_rally.is_some()),
        counter_attack: of_attack(after(|p| {
            AttackKey::counter_attack_after(p.event.event_type, p.event.eval)
        })),
        freeball_attack: of_attack(after(|p| p.event.event_type == OF)),
        cover: key
            .filter(|_| kind == D)
            .and_then(|k| k.touch)
            .map(|t| t.cover),
        point_winner: winner.map(team_code),
        won: rally.winner == TeamSideEnum::Us,
        score_us_after: if winner.is_some() {
            rally.score_after.0
        } else {
            rally.start.score.0
        },
        score_them_after: if winner.is_some() {
            rally.score_after.1
        } else {
            rally.start.score.1
        },
        field_status: status.cell(),
    })
}
