//! What an attack tells besides its set (TODO 023 C, B, D), each told or
//! not: the zone it started from, the call of the setter, the hit. Saved in
//! their own columns of the events (migration 0012), empty for the attacks
//! saved before and for every other event.

use crate::{
    errors::{AppError, IOError},
    shapes::{
        enums::{EventTypeEnum, RoleEnum, ZoneEnum},
        technique::SetTypeEnum,
    },
};
use std::fmt;
use std::str::FromStr;

/// The zone an attack starts from, as DataVolley numbers it: 4, 3, 2 in
/// the front row, 7, 8, 9 behind the attack line (7 behind 4, 8 in the
/// middle, 9 behind 2).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum AttackZoneEnum {
    Four,
    Three,
    Two,
    Seven,
    Eight,
    Nine,
}

/// The call of the setter (023 B): the quick set the middle blocker runs
/// for, one of their sets, or none.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum SetterCallEnum {
    Quick(SetTypeEnum),
    NoQuick,
}

/// How the attack is hit (023 D), as DataVolley tells it: hard (`H`), soft
/// spike (`P`), tip (`T`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum AttackHitEnum {
    Hard,
    Soft,
    Tip,
}

/// What the attack tells besides its set; nothing for every other event.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub struct AttackDetails {
    pub start_zone: Option<AttackZoneEnum>,
    pub call: Option<SetterCallEnum>,
    pub hit: Option<AttackHitEnum>,
}

fn invalid(what: &str, value: impl fmt::Display) -> AppError {
    AppError::IO(IOError::Msg(format!("invalid {what}: {value}")))
}

impl AttackZoneEnum {
    pub const ALL: [AttackZoneEnum; 6] = [
        AttackZoneEnum::Four,
        AttackZoneEnum::Three,
        AttackZoneEnum::Two,
        AttackZoneEnum::Seven,
        AttackZoneEnum::Eight,
        AttackZoneEnum::Nine,
    ];

    /// The number of the zone, as saved.
    pub fn number(&self) -> u8 {
        match self {
            AttackZoneEnum::Four => 4,
            AttackZoneEnum::Three => 3,
            AttackZoneEnum::Two => 2,
            AttackZoneEnum::Seven => 7,
            AttackZoneEnum::Eight => 8,
            AttackZoneEnum::Nine => 9,
        }
    }

    pub fn from_number(number: i64) -> Result<Self, AppError> {
        Self::ALL
            .into_iter()
            .find(|zone| i64::from(zone.number()) == number)
            .ok_or_else(|| invalid("attack start zone", number))
    }

    /// The zones of a row, in the order the scout goes through them: 4,
    /// 3, 2 in the front row, 7, 8, 9 behind.
    pub fn of_row(back_row: bool) -> [AttackZoneEnum; 3] {
        match back_row {
            false => [
                AttackZoneEnum::Four,
                AttackZoneEnum::Three,
                AttackZoneEnum::Two,
            ],
            true => [
                AttackZoneEnum::Seven,
                AttackZoneEnum::Eight,
                AttackZoneEnum::Nine,
            ],
        }
    }

    /// The zone of the court.
    pub fn zone(&self) -> ZoneEnum {
        match self {
            AttackZoneEnum::Four => ZoneEnum::Four,
            AttackZoneEnum::Three => ZoneEnum::Three,
            AttackZoneEnum::Two => ZoneEnum::Two,
            AttackZoneEnum::Seven => ZoneEnum::Seven,
            AttackZoneEnum::Eight => ZoneEnum::Eight,
            AttackZoneEnum::Nine => ZoneEnum::Nine,
        }
    }

    /// The zone of the court an attack starts from, if one.
    pub fn of_zone(zone: ZoneEnum) -> Option<AttackZoneEnum> {
        Self::ALL.into_iter().find(|z| z.zone() == zone)
    }

    /// Behind the attack line.
    pub fn back_row(&self) -> bool {
        matches!(
            self,
            AttackZoneEnum::Seven | AttackZoneEnum::Eight | AttackZoneEnum::Nine
        )
    }
}

impl SetterCallEnum {
    /// Every call: the sets of the middle blockers (not their attacks with
    /// no set, 023 G), then none.
    pub fn all() -> Vec<SetterCallEnum> {
        SetTypeEnum::available(RoleEnum::MiddleBlocker, false)
            .into_iter()
            .filter(|set| !set.without_set())
            .map(SetterCallEnum::Quick)
            .chain(std::iter::once(SetterCallEnum::NoQuick))
            .collect()
    }
}

/// As saved: the code of the set called (`1`, `CC`...), `E` for none.
impl fmt::Display for SetterCallEnum {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            SetterCallEnum::Quick(set) => write!(f, "{set}"),
            SetterCallEnum::NoQuick => write!(f, "E"),
        }
    }
}

impl FromStr for SetterCallEnum {
    type Err = AppError;
    fn from_str(s: &str) -> Result<Self, Self::Err> {
        SetterCallEnum::all()
            .into_iter()
            .find(|call| call.to_string() == s.to_uppercase())
            .ok_or_else(|| invalid("setter call", s))
    }
}

impl AttackHitEnum {
    pub const ALL: [AttackHitEnum; 3] =
        [AttackHitEnum::Hard, AttackHitEnum::Soft, AttackHitEnum::Tip];
}

/// As saved, the letters of DataVolley.
impl fmt::Display for AttackHitEnum {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let code = match self {
            AttackHitEnum::Hard => "H",
            AttackHitEnum::Soft => "P",
            AttackHitEnum::Tip => "T",
        };
        write!(f, "{code}")
    }
}

impl FromStr for AttackHitEnum {
    type Err = AppError;
    fn from_str(s: &str) -> Result<Self, Self::Err> {
        AttackHitEnum::ALL
            .into_iter()
            .find(|hit| hit.to_string() == s.to_uppercase())
            .ok_or_else(|| invalid("attack hit", s))
    }
}

impl AttackDetails {
    pub fn is_empty(&self) -> bool {
        *self == AttackDetails::default()
    }

    /// Whether an event of `event_type` can tell them: only an attack, or
    /// nothing told.
    pub fn fits(&self, event_type: EventTypeEnum) -> bool {
        event_type == EventTypeEnum::A || self.is_empty()
    }

    /// As the columns of the events keep them: every value parsed, and
    /// only on an attack.
    pub fn from_columns(
        event_type: EventTypeEnum,
        start_zone: Option<i64>,
        call: Option<&str>,
        hit: Option<&str>,
    ) -> Result<AttackDetails, AppError> {
        let details = AttackDetails {
            start_zone: start_zone.map(AttackZoneEnum::from_number).transpose()?,
            call: call.map(SetterCallEnum::from_str).transpose()?,
            hit: hit.map(AttackHitEnum::from_str).transpose()?,
        };
        match details.fits(event_type) {
            true => Ok(details),
            false => Err(AppError::IO(IOError::Msg(format!(
                "attack details on event {event_type}"
            )))),
        }
    }

    /// The columns of the events: zone, call, hit.
    pub fn columns(&self) -> (Option<u8>, Option<String>, Option<String>) {
        (
            self.start_zone.map(|zone| zone.number()),
            self.call.map(|call| call.to_string()),
            self.hit.map(|hit| hit.to_string()),
        )
    }
}
