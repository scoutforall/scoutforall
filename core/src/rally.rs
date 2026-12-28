//! A set scouted on both sides (`scouting = both`): one sequence of
//! touches, each saved once, by the team playing it and from its point of
//! view; the stream of each side, the one `Snapshot` replays, is derived
//! from it (the projection).
//!
//! The stream of a side is its own touches, plus what the other side's
//! touches tell it, never saved:
//! - the freeball the other side sends (`FB`) is the side's `OF`, and the
//!   other way round, at the same place of the rally;
//! - a rally ended by the other side, without a touch of the side ending
//!   it too, is closed at the end of the point: the side's `OE` when it
//!   won it, `OS` when it lost it, or its fault (`F`, the team's) when the
//!   other side told its error without a touch (`OE`); a point without a
//!   cause (`PW`, `PL`) is the other one's, the other way round.
//!
//! What a side is told goes on with its own inverted P1 (`going_on`).
//!
//! The other side of the same point (an ace, then the reception error)
//! comes right after the touch ending it, with the same winner.
use crate::{
    domain::Side,
    shapes::{
        enums::{EvalEnum, EventTypeEnum, LineupRulesEnum, TeamSideEnum},
        flags::EventFlags,
        set::SetEntry,
        snapshot::{EventEntry, Snapshot},
        technique::TechniqueEnum,
    },
};
use chrono::{DateTime, Utc};
use std::collections::{BTreeMap, btree_map::Entry};

/// An event of the stream of a side, with the touch of the sequence it
/// comes from: the touch itself, or the one telling it.
#[derive(Debug, Clone, PartialEq)]
pub struct Projected {
    pub entry: EventEntry,
    pub source: usize,
}

/// A set scouted on both sides as saved: the starts of the sides (their
/// events aside) and the touches in order.
#[derive(Debug, Clone, PartialEq)]
pub struct Touches {
    pub a: SetEntry,
    pub b: SetEntry,
    pub touches: Vec<(Side, EventEntry)>,
}

/// The streams of the two sides of a set.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Streams {
    pub a: Vec<Projected>,
    pub b: Vec<Projected>,
}

impl Streams {
    pub fn of(&self, side: Side) -> &[Projected] {
        match side {
            Side::A => &self.a,
            Side::B => &self.b,
        }
    }

    /// The events of the side, without where each comes from.
    pub fn entries(self, side: Side) -> Vec<EventEntry> {
        let stream = match side {
            Side::A => self.a,
            Side::B => self.b,
        };
        stream.into_iter().map(|p| p.entry).collect()
    }

    /// The side told what the other did.
    fn tell(
        self,
        side: Side,
        event_type: EventTypeEnum,
        timestamp: DateTime<Utc>,
        source: usize,
    ) -> Self {
        self.tell_with(side, event_type, None, timestamp, source)
    }

    fn tell_with(
        self,
        side: Side,
        event_type: EventTypeEnum,
        technique: Option<TechniqueEnum>,
        timestamp: DateTime<Utc>,
        source: usize,
    ) -> Self {
        let flags = going_on(self.of(side).last().map(|p| &p.entry));
        let entry = EventEntry {
            technique,
            ..told(event_type, timestamp, flags)
        };
        self.push(side, entry, source)
    }

    fn push(mut self, side: Side, entry: EventEntry, source: usize) -> Self {
        let projected = Projected { entry, source };
        match side {
            Side::A => self.a.push(projected),
            Side::B => self.b.push(projected),
        }
        self
    }
}

/// A point told by one side only so far.
#[derive(Debug, Clone, Copy)]
struct Point {
    winner: Side,
    // the side telling it, and the event it tells it with
    told_by: Side,
    event_type: EventTypeEnum,
    source: usize,
    timestamp: DateTime<Utc>,
}

#[derive(Debug, Clone, Copy)]
enum State {
    Playing,
    Told(Point),
}

/// The team winning the rally the touch of the side ends, if it does.
fn winner(side: Side, entry: &EventEntry) -> Option<Side> {
    entry
        .event_type
        .rally_winner(entry.eval)
        .map(|team| Side::of(side, team))
}

/// The flags of an event a side is told, after `last` in its stream: the
/// inverted P1 is a state, going on until the side changes it, as while
/// scouting; the others are of one touch. Canonical at the start of a set.
fn going_on(last: Option<&EventEntry>) -> EventFlags {
    EventFlags::default().with_inverted_p1(last.is_some_and(|e| e.flags.inverted_p1()))
}

/// The stream of a side of a set of both sides sent up to v1.8.1: what it
/// was told had no flags, so the inverted P1 was lost there. The point a
/// side scouts itself without a touch looks the same as one it was told: it
/// goes on with the P1 too.
pub(crate) fn with_p1_going_on<'a>(stream: impl IntoIterator<Item = &'a mut EventEntry>) {
    use EventTypeEnum::{F, FB, OE, OF, OS, PL, PW};
    let mut last: Option<&EventEntry> = None;
    for entry in stream {
        let tellable = matches!(entry.event_type, OF | FB | OE | OS | F | PW | PL)
            && entry.player.is_none()
            && entry.flags == EventFlags::default();
        if tellable {
            entry.flags = going_on(last);
        }
        last = Some(entry);
    }
}

/// An event telling the side what the other did: a team event, no player,
/// no evaluation, the time of the touch telling it.
fn told(event_type: EventTypeEnum, timestamp: DateTime<Utc>, flags: EventFlags) -> EventEntry {
    EventEntry {
        timestamp,
        event_type,
        player: None,
        eval: None,
        target_player: None,
        technique: None,
        flags,
        attack: Default::default(),
    }
}

/// What the side is told of a point the other side ended with this event.
fn told_to_the_other(ended_by: EventTypeEnum, won: bool) -> EventTypeEnum {
    if let Some(told) = ended_by.sanction_of_the_other() {
        return told;
    }
    match (won, ended_by) {
        (_, EventTypeEnum::PW) => EventTypeEnum::PL,
        (_, EventTypeEnum::PL) => EventTypeEnum::PW,
        (true, _) => EventTypeEnum::OE,
        (false, EventTypeEnum::OE) => EventTypeEnum::F,
        (false, _) => EventTypeEnum::OS,
    }
}

/// The point to the side not telling it yet.
fn close(streams: Streams, point: &Point) -> Streams {
    let side = point.told_by.other();
    let event_type = told_to_the_other(point.event_type, side == point.winner);
    streams.tell(side, event_type, point.timestamp, point.source)
}

/// The touch, in a rally being played.
fn play(streams: Streams, source: usize, side: Side, entry: &EventEntry) -> (Streams, State) {
    let streams = streams.push(side, entry.clone(), source);
    // a sanction is told to the other team at once, a red card's point with
    // it: nothing the other side writes is the other half of it
    if let Some(told) = entry.event_type.sanction_of_the_other() {
        // an incomplete team gives the other the set: told with it
        let technique = entry.technique.filter(|t| *t == TechniqueEnum::Incomplete);
        return (
            streams.tell_with(side.other(), told, technique, entry.timestamp, source),
            State::Playing,
        );
    }
    match (winner(side, entry), entry.event_type) {
        (Some(winner), event_type) => (
            streams,
            State::Told(Point {
                winner,
                told_by: side,
                event_type,
                source,
                timestamp: entry.timestamp,
            }),
        ),
        (None, EventTypeEnum::FB) => (
            streams.tell(side.other(), EventTypeEnum::OF, entry.timestamp, source),
            State::Playing,
        ),
        (None, EventTypeEnum::OF) => (
            streams.tell(side.other(), EventTypeEnum::FB, entry.timestamp, source),
            State::Playing,
        ),
        (None, _) => (streams, State::Playing),
    }
}

/// The streams of the two sides of a set, from its touches in order.
pub fn project(touches: &[(Side, EventEntry)]) -> Streams {
    let (streams, state) = touches.iter().enumerate().fold(
        (Streams::default(), State::Playing),
        |(streams, state), (source, (side, entry))| match state {
            // the other side of the same point: never a serve, starting
            // the next rally
            State::Told(point)
                if *side != point.told_by
                    && entry.event_type != EventTypeEnum::S
                    && entry.event_type.sanction().is_none()
                    && winner(*side, entry) == Some(point.winner) =>
            {
                (streams.push(*side, entry.clone(), source), State::Playing)
            }
            State::Told(point) => play(close(streams, &point), source, *side, entry),
            State::Playing => play(streams, source, *side, entry),
        },
    );
    match state {
        State::Told(point) => close(streams, &point),
        State::Playing => streams,
    }
}

/// Why a set scouted on both sides doesn't replay.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Incoherence {
    /// the two sides don't start with the serve of the same team
    Serving,
    /// the event of the side, told by the touch at `source` (its own or
    /// the other side's), can't follow in the side's stream
    Refused {
        side: Side,
        source: usize,
        reason: String,
    },
    /// the two sides don't give the same rallies to the same team: a
    /// guard, the projection telling each point to both
    Points,
}

impl std::fmt::Display for Incoherence {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Incoherence::Serving => write!(f, "the two sides don't start with the same serve"),
            Incoherence::Refused {
                side,
                source,
                reason,
            } => write!(
                f,
                "touch {source} doesn't follow on side {side:?}: {reason}"
            ),
            Incoherence::Points => write!(f, "the two sides don't agree on the points"),
        }
    }
}

/// The snapshot of the side, its stream replayed from its start.
fn replay_side(
    start: &SetEntry,
    side: Side,
    stream: &[Projected],
    max_substitutions: u8,
) -> Result<Snapshot, Incoherence> {
    let rules = start.lineup_rules.unwrap_or(LineupRulesEnum::CURRENT);
    let events = stream.iter().map(|projected| &projected.entry);
    start
        .replay_each(events, max_substitutions, rules, |_| ())
        .map_err(|refused| Incoherence::Refused {
            side,
            // a lineup refused is told on the first event
            source: stream
                .get(refused.index.unwrap_or(0))
                .map_or(0, |projected| projected.source),
            reason: refused.error.to_string(),
        })
}

/// The snapshots of A and B, each from its point of view: their starts
/// (lineup, serving team as each sees it; their events aside) and the
/// touches of the set in order. The two streams must replay and give each
/// rally to the same team.
pub fn replay(
    start_a: &SetEntry,
    start_b: &SetEntry,
    touches: &[(Side, EventEntry)],
    max_substitutions: u8,
) -> Result<(Snapshot, Snapshot), Incoherence> {
    let streams = project(touches);
    // each start tells the serving team from its side: both `Us` (or both
    // `Them`) are two different teams serving
    let a = match start_a.serving_team == start_b.serving_team {
        true => Err(Incoherence::Serving),
        false => replay_side(start_a, Side::A, &streams.a, max_substitutions),
    }?;
    let b = replay_side(start_b, Side::B, &streams.b, max_substitutions)?;
    let points_of = |snapshot: &Snapshot, side: Side| -> Vec<Side> {
        snapshot
            .points
            .iter()
            .map(|team| Side::of(side, *team))
            .collect()
    };
    match points_of(&a, Side::A) == points_of(&b, Side::B) {
        true => Ok((a, b)),
        false => Err(Incoherence::Points),
    }
}

/// The side the ball is on after `touches`: where the last touch of the
/// ball left it as its side sees it while the rally goes on, the serving
/// team's (as `a`, the snapshot of A, tells it) before the serve and once a
/// point is over.
pub fn ball_side(touches: &[(Side, EventEntry)], a: &Snapshot) -> Side {
    last_touch(touches)
        .and_then(|(s, e)| ball_after(*s, e))
        .unwrap_or(match a.get_ball_side() {
            TeamSideEnum::Us => Side::A,
            TeamSideEnum::Them => Side::B,
        })
}

/// The last touch of the ball in `touches` (changes of the lineup aside).
fn last_touch(touches: &[(Side, EventEntry)]) -> Option<&(Side, EventEntry)> {
    touches
        .iter()
        .rev()
        .find(|(_, e)| !e.event_type.outside_the_rally())
}

/// The side of the net the touch of the side leaves the ball on, while
/// the rally goes on (see `EventTypeEnum::ball_side_after`).
pub(crate) fn ball_after(side: Side, entry: &EventEntry) -> Option<Side> {
    entry
        .event_type
        .ball_side_after(entry.eval)
        .map(|team| Side::of(side, team))
}

/// Whether the touch answers the other side's touch, telling the same
/// transition: the reception of a serve, the dig or the block of an
/// attack, the cover after a block.
pub fn answers(touch: EventTypeEnum, answered: EventTypeEnum) -> bool {
    matches!(
        (answered, touch),
        (EventTypeEnum::S, EventTypeEnum::P)
            | (EventTypeEnum::A, EventTypeEnum::D | EventTypeEnum::B)
            | (EventTypeEnum::B, EventTypeEnum::D)
    )
}

/// Whether a touch, of a set of both sides, is paired with the touch
/// before it (it answers it) and with the one after it (answering it): a
/// block has both. The touches are given by their side and their kind.
pub fn paired<S: PartialEq>(
    before: Option<(S, EventTypeEnum)>,
    (side, touch): (S, EventTypeEnum),
    after: Option<(S, EventTypeEnum)>,
) -> (bool, bool) {
    let answered = before.is_some_and(|(s, e)| s != side && answers(touch, e));
    let answering = after.is_some_and(|(s, e)| s != side && answers(e, touch));
    (answered, answering)
}

/// The evaluations of the answer to the other side's touch (see
/// `answers`): the two touches tell the same transition, so the answered
/// one decides the answer (TODO/001, §4.2). One value is no choice for the
/// scout; none, no answer at all (a serve or an attack error).
///
/// | serve | reception |
/// |---|---|
/// | `#` | `=` |
/// | `/` | `/` |
/// | `+` | `-` |
/// | `!` | `!` |
/// | `-` | `#` or `+` |
///
/// | attack | dig | block |
/// |---|---|---|
/// | `#` | `=` | `=` (never `/`) |
/// | `/` | | `#` |
/// | `-` | `# +` | `+` |
/// | `+` | `- /` | `-` |
/// | `!` | | `!` |
///
/// The block `/` (an invasion) answers nothing: a fault.
///
/// | block | cover of the attackers |
/// |---|---|
/// | `!` | `! -` |
/// | `+`, `-` | (the ball stays with the blockers) |
pub fn answer_evals(
    answered: EventTypeEnum,
    eval: Option<EvalEnum>,
    answer: EventTypeEnum,
) -> &'static [EvalEnum] {
    use EvalEnum::*;
    use EventTypeEnum::*;
    match (answered, eval, answer) {
        (S, Some(Perfect), P) | (A, Some(Perfect), D | B) => &[Error],
        (S, Some(Over), P) => &[Over],
        (S, Some(Positive), P) => &[Negative],
        (S, Some(Exclamative), P) => &[Exclamative],
        (S, Some(Negative), P) => &[Perfect, Positive],
        (A, Some(Over), B) => &[Perfect],
        (A, Some(Negative), D) => &[Perfect, Positive],
        (A, Some(Negative), B) => &[Positive],
        (A, Some(Positive), D) => &[Negative, Over],
        (A, Some(Positive), B) => &[Negative],
        (A, Some(Exclamative), B) => &[Exclamative],
        (B, Some(Exclamative), D) => &[Exclamative, Negative],
        _ => &[],
    }
}

/// Whether the side can add the touch now, after the touches so far,
/// replayed as `a` and `b` (see [`replay`]): the stream of the side must
/// offer it, with its evaluation, and
/// - a touch of the ball must find it on the side's half, where the last
///   touch left it as its side sees it, or else answer the other side's
///   last touch (see `answers`) with an evaluation `answer_evals` admits:
///   in play, leaving the ball where that touch did (their serve `/`, our
///   reception `/`), or the other half of the point that touch ended
///   (their ace, our reception error), which the stream of the side has
///   closed already;
/// - after its own attack `+` (the roads open) the side plays again, the
///   other side's dig `/` untold: an attack or a freeball, never a dig, a
///   block or a reception without the other side's attack;
/// - after a serve in play, only the reception of the other side;
/// - a fault, a point without a cause, a substitution, a libero or setter
///   change need nothing more;
///   the block `/` (an invasion) is a fault, but never right after the
///   other side's attack: that attack isn't saved;
/// - any other block answers the other side's attack, never a ball coming
///   over without one;
/// - the other side's point, error or freeball (`OS`, `OE`, `OF`) never:
///   its touches tell them.
pub fn admits(
    touches: &[(Side, EventEntry)],
    a: &Snapshot,
    b: &Snapshot,
    side: Side,
    entry: &EventEntry,
) -> bool {
    let own = match side {
        Side::A => a,
        Side::B => b,
    };
    let touch = last_touch(touches);
    // the other half of the point: closed in the stream of the side
    let other_half = touch.is_some_and(|(s, e)| {
        *s != side && winner(*s, e).is_some() && answers(entry.event_type, e.event_type)
    });
    let offered = own.get_available_options().contains(&entry.event_type)
        && entry
            .eval
            .is_none_or(|eval| own.available_evals(entry.event_type).contains(&eval));
    (offered || other_half) && follows(touch, ball_side(touches, a), side, entry)
}

/// What [`admits`] asks of the two sides together, whatever the stream of
/// the side offers: the last touch of the ball (`touch`), the side the ball
/// is on after it (`ball`), and the touch that would come next.
fn follows(touch: Option<&(Side, EventEntry)>, ball: Side, side: Side, entry: &EventEntry) -> bool {
    use EventTypeEnum::*;
    let last = touch.filter(|(s, _)| *s != side);
    let after = ball_after(side, entry);
    // a serve still in play: the reception of the other side comes next
    let serve_in_play = matches!(
        touch,
        Some((_, e)) if e.event_type == S && ball_after(side, e).is_some()
    );
    // on the side's half, or answering in play where the last touch left
    // the ball
    let in_play = ball == side || after == Some(ball);
    // the side's own attack `+`, the roads open: back to it
    let open_roads = touch.is_some_and(|(s, e)| {
        *s == side && e.event_type == A && e.eval == Some(EvalEnum::Positive)
    });
    let touch_admitted = |event_type: EventTypeEnum| match (serve_in_play, last) {
        (true, Some(_)) => event_type == P && in_play,
        (true, None) => false,
        (false, Some((s, e))) if winner(*s, e).is_some() => ball == side,
        (false, Some((_, e))) => ball == side || answers(event_type, e.event_type) && in_play,
        (false, None) => ball == side || open_roads && matches!(event_type, A | FB),
    };
    let answered = last.filter(|(_, e)| answers(entry.event_type, e.event_type));
    let fits = |answered: &EventEntry| {
        entry.eval.is_some_and(|eval| {
            answer_evals(answered.event_type, answered.eval, entry.event_type).contains(&eval)
        })
    };
    match (entry.event_type, answered) {
        (OS | OE | OF, _) => false,
        (B, _) if entry.eval == Some(EvalEnum::Over) => {
            !last.is_some_and(|(_, e)| e.event_type == A)
        }
        // a block answers the other side's attack, nothing else
        (B, None) => false,
        (F | PW | PL | R | CL | LR | LF | CS, _) => true,
        // at a dead ball only: before the serve of either side
        (e, _) if e.sanction().is_some() => touch.is_none_or(|(s, e)| winner(*s, e).is_some()),
        // the other half of the point
        (_, Some((s, e))) if winner(*s, e).is_some() => fits(e),
        (event_type, Some((_, e))) => fits(e) && touch_admitted(event_type),
        (event_type, None) => touch_admitted(event_type),
    }
}

/// The place of each event of the two sides of a rally in its one sequence
/// of touches, from 1: the events telling the same thing (their freeball
/// and ours, our point and `OS`) have the same place.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Places {
    pub a: Vec<usize>,
    pub b: Vec<usize>,
}

impl Places {
    pub fn of(&self, side: Side) -> &[usize] {
        match side {
            Side::A => &self.a,
            Side::B => &self.b,
        }
    }

    fn with(&self, side: Side, place: usize) -> Self {
        let mut places = self.clone();
        match side {
            Side::A => places.a.push(place),
            Side::B => places.b.push(place),
        }
        places
    }
}

/// A way to put in order the first events of the two sides.
struct Merged {
    places: Places,
    /// another way gets here too
    ambiguous: bool,
}

/// The sequence of a rally back from its two streams, the other way round
/// from [`project`]: for who has only them, with no times to tell the
/// order (the statistics uploaded). `serving` is the side serving, `a` and
/// `b` the events of the finished rally in each stream, no changes of the
/// lineup.
///
/// The order is the one the touches allow (see [`admits`]): each stream
/// keeps its own, and every touch finds the ball on its side or answers the
/// one before. `None` when no order does, or more than one.
pub fn interleave(serving: Side, a: &[EventEntry], b: &[EventEntry]) -> Option<Places> {
    let stream = |side| match side {
        Side::A => a,
        Side::B => b,
    };
    // by how many events of A and of B are placed, and the side playing
    // the last touch: all that what comes next depends on. Each step
    // places at least one, so the ways to a place are all known when it's
    // the first left
    let mut open = BTreeMap::from([(
        (0usize, 0usize, 0usize, Side::A),
        Merged {
            places: Places::default(),
            ambiguous: false,
        },
    )]);
    let mut whole: Option<Merged> = None;
    while let Some(((placed, in_a, in_b, last), merged)) = open.pop_first() {
        let at = |side| match side {
            Side::A => in_a,
            Side::B => in_b,
        };
        let next_place = merged.places.a.iter().chain(&merged.places.b).max();
        let place = next_place.map_or(1, |p| p + 1);
        let touch = at(last)
            .checked_sub(1)
            .and_then(|i| stream(last).get(i))
            .map(|e| (last, e.clone()));
        let ball = touch
            .as_ref()
            .and_then(|(s, e)| ball_after(*s, e))
            .unwrap_or(serving);
        for side in Side::ALL {
            let other = side.other();
            let Some(entry) = stream(side).get(at(side)) else {
                continue;
            };
            // a point no side has a touch for: both are told it
            let untold = matches!(entry.event_type, EventTypeEnum::OS | EventTypeEnum::OE);
            if !untold && !follows(touch.as_ref(), ball, side, entry) {
                continue;
            }
            let places = merged.places.with(side, place);
            let answer = stream(other).get(at(other));
            let left = |side: Side| stream(side).len() - at(side);
            let Some(point) = winner(side, entry) else {
                // the freeball is told to the other side at once
                let sent = entry.event_type == EventTypeEnum::FB;
                if sent && answer.is_none_or(|e| e.event_type != EventTypeEnum::OF) {
                    continue;
                }
                let places = match sent {
                    true => places.with(other, place),
                    false => places,
                };
                let more = 1 + usize::from(sent);
                let (in_a, in_b) = match side {
                    Side::A => (in_a + 1, in_b + usize::from(sent)),
                    Side::B => (in_a + usize::from(sent), in_b + 1),
                };
                let merged = Merged {
                    places,
                    ambiguous: merged.ambiguous,
                };
                meet(open.entry((placed + more, in_a, in_b, side)), merged);
                continue;
            };
            // the end of the rally: the other side is told it, or has its
            // own half of the point
            let Some(answer) = answer.filter(|_| left(side) == 1 && left(other) == 1) else {
                continue;
            };
            let told_as = told_to_the_other(entry.event_type, other == point);
            let ended = (side, entry.clone());
            let places = if answer.event_type == told_as && answer.eval.is_none() {
                places.with(other, place)
            } else if winner(other, answer) == Some(point)
                && answers(answer.event_type, entry.event_type)
                && follows(Some(&ended), other, other, answer)
            {
                places.with(other, place + 1)
            } else {
                continue;
            };
            whole = Some(match whole {
                Some(found) => Merged {
                    ambiguous: found.ambiguous || merged.ambiguous || found.places != places,
                    places,
                },
                None => Merged {
                    places,
                    ambiguous: merged.ambiguous,
                },
            });
        }
    }
    whole.filter(|w| !w.ambiguous).map(|w| w.places)
}

/// Another way to the same place: ambiguous unless it's the same order.
fn meet<K: Ord>(entry: Entry<K, Merged>, way: Merged) {
    entry
        .and_modify(|found| {
            found.ambiguous |= way.ambiguous || found.places != way.places;
        })
        .or_insert(way);
}
