use crate::{
    errors::{AppError, IOError},
    localization::Labels,
    shapes::{
        attack::AttackZoneEnum,
        enums::{CardEnum, EvalEnum, EventTypeEnum, RoleEnum, WithDesc},
        snapshot::EventEntry,
    },
};
use serde::{Deserialize, Serialize};
use std::fmt;
use std::str::FromStr;
use uuid::Uuid;

/// The set an attacker receives, in the scouting notation:
///
/// - middle blockers: 1, 2, 3, 4, C, the double C (CC), B, 7 and the fast
///   (F);
/// - outside hitters in the front row: high (A), 5, super (S), 9, quick (Q);
/// - the opposite in the front row: high (A), 6, super (S), quick (Q);
/// - outside hitters in the back row: high (A), pipe (0);
/// - the opposite in the back row: high (A), 8;
/// - and the attacks with no set, as DataVolley tells them (TODO 023 G):
///   the setter's second touch (PP), another's second touch (P2), the ball
///   coming back over the net (PR). They count in the attacks of the
///   player and in the counter-attacks, not in the distribution.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum SetTypeEnum {
    One,
    Two,
    Three,
    Four,
    C,
    DoubleC,
    B,
    Seven,
    Fast,
    High,
    Five,
    Six,
    Super,
    Nine,
    Quick,
    Pipe,
    Eight,
    SetterDump,
    SecondTouch,
    Overpass,
}

/// The serve: float (F) or spin (S).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ServeTypeEnum {
    Float,
    Spin,
}

/// How an event was played, saved in the last column of the events: the
/// set received by the attacker, or the serve. Missing in the sets scouted
/// up to v0.4.3.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum TechniqueEnum {
    Set(SetTypeEnum),
    Serve(ServeTypeEnum),
    /// A sanction given to the staff (coach, assistant, manager), not to a
    /// player.
    Staff,
    /// An expulsion or a disqualification leaving nobody to come in: the
    /// team is incomplete and the set goes to the other one (rule 6.4.3).
    Incomplete,
}

/// The code of `TechniqueEnum::Staff`, as saved.
const STAFF: &str = "STAFF";
/// The code of `TechniqueEnum::Incomplete`, as saved.
const INCOMPLETE: &str = "INCOMPLETE";

impl SetTypeEnum {
    /// In the order of the codes; the ones added last, last: the bit of a
    /// set in a `SetTypeSet` is its place here.
    pub const ALL: [SetTypeEnum; 20] = [
        SetTypeEnum::One,
        SetTypeEnum::Two,
        SetTypeEnum::Three,
        SetTypeEnum::Four,
        SetTypeEnum::C,
        SetTypeEnum::DoubleC,
        SetTypeEnum::B,
        SetTypeEnum::Seven,
        SetTypeEnum::Fast,
        SetTypeEnum::High,
        SetTypeEnum::Five,
        SetTypeEnum::Six,
        SetTypeEnum::Super,
        SetTypeEnum::Nine,
        SetTypeEnum::Quick,
        SetTypeEnum::Pipe,
        SetTypeEnum::Eight,
        SetTypeEnum::SetterDump,
        SetTypeEnum::SecondTouch,
        SetTypeEnum::Overpass,
    ];

    /// An attack with no set (023 G): not in the distribution.
    pub fn without_set(&self) -> bool {
        matches!(
            self,
            SetTypeEnum::SetterDump | SetTypeEnum::SecondTouch | SetTypeEnum::Overpass
        )
    }
    /// The sets an attacker can receive, told by their role and row, then
    /// the attacks with no set (see [`SetTypeEnum::available_from`], the
    /// wings from the zone their role and row tell).
    pub fn available(role: RoleEnum, back_row: bool) -> Vec<SetTypeEnum> {
        Self::available_from(role, back_row, None)
    }

    /// The sets an attacker can receive starting from `zone` (none: the
    /// zone their role and row tell, see [`wing_zone`]), then the attacks
    /// with no set:
    ///
    /// - the middle blockers their quick sets, from wherever (023 C,
    ///   decision 4);
    /// - the outside and opposite hitters the sets of the zone (023 C,
    ///   decision 7): 4 high, 5, super, 9, quick; 3 high, 9; 2 high, 6,
    ///   super, quick; 8 high, super, pipe; 9 high, super, 8; 7 high,
    ///   super;
    /// - then another's second touch and the ball coming back; the setter
    ///   only their second touch and the ball coming back, the libero none.
    pub fn available_from(
        role: RoleEnum,
        back_row: bool,
        zone: Option<AttackZoneEnum>,
    ) -> Vec<SetTypeEnum> {
        use AttackZoneEnum as Z;
        use RoleEnum::*;
        use SetTypeEnum::*;
        let without_set = [SecondTouch, Overpass];
        let sets: &[SetTypeEnum] = match role {
            MiddleBlocker => &[One, Two, Three, Four, C, DoubleC, B, Seven, Fast],
            Setter => return vec![SetterDump, Overpass],
            Libero => return vec![],
            OutsideHitter | OppositeHitter => match wing_zone(role, back_row, zone) {
                Z::Four => &[High, Five, Super, Nine, Quick],
                Z::Three => &[High, Nine],
                Z::Two => &[High, Six, Super, Quick],
                Z::Eight => &[High, Super, Pipe],
                Z::Nine => &[High, Super, Eight],
                Z::Seven => &[High, Super],
            },
        };
        sets.iter().copied().chain(without_set).collect()
    }

    /// The set chosen before the scout picks one, told by the role and row
    /// of the attacker (see [`SetTypeEnum::preselected_from`]).
    pub fn preselected(
        role: RoleEnum,
        back_row: bool,
        previous: Option<(EventTypeEnum, Option<EvalEnum>)>,
        theirs: Option<(EventTypeEnum, Option<EvalEnum>)>,
    ) -> Option<SetTypeEnum> {
        Self::preselected_from(role, back_row, None, previous, theirs)
    }

    /// The set chosen before the scout picks one, told by the role and row
    /// of the attacker, the zone they start from (none: the one their role
    /// and row tell), by our touch before the attack (event and
    /// evaluation, `None` for an event without one) and, scouting both
    /// sides, by theirs right before it; always one of
    /// [`SetTypeEnum::available_from`]:
    ///
    /// - the ball coming back, after their reception (our serve `/`) or
    ///   their dig `/`: the ball coming back (PR) for everyone;
    /// - the setter: their second touch (PP);
    /// - middle blockers: 1;
    /// - the wings behind: the pipe (0) from 8, 8 from 9, high from 7;
    /// - the wings in front, after a reception or a dig `#`: super (high
    ///   in 3); `+`: 5 in 4, 6 in 2, 9 in 3; `-` or `!`: high;
    /// - the wings in front, after their freeball (`OF`), an attack of ours
    ///   `+` or `!` or a block `+`: super (high in 3);
    /// - the wings in front, after anything else: high.
    pub fn preselected_from(
        role: RoleEnum,
        back_row: bool,
        zone: Option<AttackZoneEnum>,
        previous: Option<(EventTypeEnum, Option<EvalEnum>)>,
        theirs: Option<(EventTypeEnum, Option<EvalEnum>)>,
    ) -> Option<SetTypeEnum> {
        use AttackZoneEnum as Z;
        use EvalEnum::*;
        use EventTypeEnum::*;
        use RoleEnum::*;
        let came_back = matches!(previous, Some((S, Some(Over))))
            || matches!(theirs, Some((P | D, Some(Over))));
        let zone = wing_zone(role, back_row, zone);
        let pushed = matches!(
            previous,
            Some(
                (P | D, Some(Perfect))
                    | (OF, _)
                    | (A, Some(Positive | Exclamative))
                    | (B, Some(Positive))
            )
        );
        let good = matches!(previous, Some((P | D, Some(Positive))));
        let set = match (role, zone) {
            (Libero, _) => return None,
            _ if came_back => SetTypeEnum::Overpass,
            (Setter, _) => SetTypeEnum::SetterDump,
            (MiddleBlocker, _) => SetTypeEnum::One,
            (_, Z::Eight) => SetTypeEnum::Pipe,
            (_, Z::Nine) => SetTypeEnum::Eight,
            (_, Z::Seven) => SetTypeEnum::High,
            (_, Z::Four) if good => SetTypeEnum::Five,
            (_, Z::Two) if good => SetTypeEnum::Six,
            (_, Z::Three) if good => SetTypeEnum::Nine,
            (_, Z::Four | Z::Two) if pushed => SetTypeEnum::Super,
            _ => SetTypeEnum::High,
        };
        Some(set)
    }

    /// A quick set of the middle blockers: 1, 2, 3, 4, C, CC, B, 7, F.
    pub fn of_middle_blockers(&self) -> bool {
        use SetTypeEnum::*;
        matches!(
            self,
            One | Two | Three | Four | C | DoubleC | B | Seven | Fast
        )
    }

    /// The name of the sets called by a word, e.g. "high" for A.
    pub fn friendly_name(&self, labels: &Labels) -> Option<&'static str> {
        use SetTypeEnum::*;
        match self {
            Fast => Some(labels.fast_set),
            High => Some(labels.high_set),
            Super => Some(labels.super_set),
            Quick => Some(labels.quick_set),
            Pipe => Some(labels.pipe_set),
            SetterDump => Some(labels.setter_dump_set),
            SecondTouch => Some(labels.second_touch_set),
            Overpass => Some(labels.overpass_set),
            One | Two | Three | Four | C | DoubleC | B | Seven | Five | Six | Nine | Eight => None,
        }
    }
}

/// The zone a wing starts from: the one told, or the one their role and
/// row tell (the outside hitter from 4, or 8 behind; the opposite from 2,
/// or 9 behind).
fn wing_zone(role: RoleEnum, back_row: bool, zone: Option<AttackZoneEnum>) -> AttackZoneEnum {
    zone.unwrap_or(match (role, back_row) {
        (RoleEnum::OppositeHitter, false) => AttackZoneEnum::Two,
        (RoleEnum::OppositeHitter, true) => AttackZoneEnum::Nine,
        (_, true) => AttackZoneEnum::Eight,
        (_, false) => AttackZoneEnum::Four,
    })
}

impl fmt::Display for SetTypeEnum {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        use SetTypeEnum::*;
        let label = match self {
            One => "1",
            Two => "2",
            Three => "3",
            Four => "4",
            C => "C",
            DoubleC => "CC",
            B => "B",
            Seven => "7",
            Fast => "F",
            High => "A",
            Five => "5",
            Six => "6",
            Super => "S",
            Nine => "9",
            Quick => "Q",
            Pipe => "0",
            Eight => "8",
            SetterDump => "PP",
            SecondTouch => "P2",
            Overpass => "PR",
        };
        write!(f, "{}", label)
    }
}

impl FromStr for SetTypeEnum {
    type Err = AppError;
    fn from_str(s: &str) -> Result<Self, Self::Err> {
        SetTypeEnum::ALL
            .into_iter()
            .find(|set| set.to_string() == s.to_uppercase())
            .ok_or_else(|| AppError::IO(IOError::Msg(format!("invalid set type: {}", s))))
    }
}

impl WithDesc<SetTypeEnum> for SetTypeEnum {
    /// the set with its name, if it has one, e.g. "A (high)" or "5"
    fn with_desc(self, labels: &Labels) -> (SetTypeEnum, String) {
        let desc = match self.friendly_name(labels) {
            Some(name) => format!("{} ({})", self, name),
            None => self.to_string(),
        };
        (self, desc)
    }
}

impl ServeTypeEnum {
    pub const ALL: [ServeTypeEnum; 2] = [ServeTypeEnum::Float, ServeTypeEnum::Spin];

    /// The serve chosen before the scout picks one: the one of the last
    /// serve of the player among the events, float if they didn't serve yet.
    pub fn preselected<'a>(
        server: &Uuid,
        events: impl DoubleEndedIterator<Item = &'a EventEntry>,
    ) -> ServeTypeEnum {
        events
            .rev()
            .find_map(|e| match (e.event_type, e.player, e.technique) {
                (EventTypeEnum::S, Some(player), Some(TechniqueEnum::Serve(serve)))
                    if player == *server =>
                {
                    Some(serve)
                }
                _ => None,
            })
            .unwrap_or(ServeTypeEnum::Float)
    }

    pub fn friendly_name(&self, labels: &Labels) -> &'static str {
        match self {
            ServeTypeEnum::Float => labels.float_serve,
            ServeTypeEnum::Spin => labels.spin_serve,
        }
    }
}

impl fmt::Display for ServeTypeEnum {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let label = match self {
            ServeTypeEnum::Float => "F",
            ServeTypeEnum::Spin => "S",
        };
        write!(f, "{}", label)
    }
}

impl FromStr for ServeTypeEnum {
    type Err = AppError;
    fn from_str(s: &str) -> Result<Self, Self::Err> {
        ServeTypeEnum::ALL
            .into_iter()
            .find(|serve| serve.to_string() == s.to_uppercase())
            .ok_or_else(|| AppError::IO(IOError::Msg(format!("invalid serve type: {}", s))))
    }
}

impl WithDesc<ServeTypeEnum> for ServeTypeEnum {
    /// the serve with its name, e.g. "F (float)"
    fn with_desc(self, labels: &Labels) -> (ServeTypeEnum, String) {
        (self, format!("{} ({})", self, self.friendly_name(labels)))
    }
}

impl TechniqueEnum {
    /// The technique saved with the event: its code means a set for an
    /// attack and a serve for a serve (e.g. "F" is the fast or the float).
    pub fn parse(event_type: EventTypeEnum, code: &str) -> Result<TechniqueEnum, AppError> {
        match event_type {
            EventTypeEnum::A => SetTypeEnum::from_str(code).map(TechniqueEnum::Set),
            EventTypeEnum::S => ServeTypeEnum::from_str(code).map(TechniqueEnum::Serve),
            e if e.sanction().is_some() && code == STAFF => Ok(TechniqueEnum::Staff),
            e if code == INCOMPLETE && TechniqueEnum::Incomplete.fits(e) => {
                Ok(TechniqueEnum::Incomplete)
            }
            _ => Err(AppError::IO(IOError::Msg(format!(
                "unexpected technique {} for event {}",
                code, event_type
            )))),
        }
    }

    /// Whether the event can be played with this technique: sets go with
    /// attacks, serves with serves.
    pub fn fits(&self, event_type: EventTypeEnum) -> bool {
        matches!(
            (self, event_type),
            (TechniqueEnum::Set(_), EventTypeEnum::A) | (TechniqueEnum::Serve(_), EventTypeEnum::S)
        ) || (*self == TechniqueEnum::Staff && event_type.sanction().is_some())
            || (*self == TechniqueEnum::Incomplete
                && matches!(
                    event_type.sanction(),
                    Some((CardEnum::Expulsion | CardEnum::Disqualification, _))
                ))
    }

    /// e.g. "A (high)" or "F (float)"
    pub fn description(&self, labels: &Labels) -> String {
        match self {
            TechniqueEnum::Set(set) => set.with_desc(labels).1,
            TechniqueEnum::Serve(serve) => serve.with_desc(labels).1,
            TechniqueEnum::Staff => labels.staff.to_string(),
            TechniqueEnum::Incomplete => labels.incomplete_team.to_string(),
        }
    }
}

impl fmt::Display for TechniqueEnum {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            TechniqueEnum::Set(set) => write!(f, "{}", set),
            TechniqueEnum::Serve(serve) => write!(f, "{}", serve),
            TechniqueEnum::Staff => write!(f, "{}", STAFF),
            TechniqueEnum::Incomplete => write!(f, "{}", INCOMPLETE),
        }
    }
}
