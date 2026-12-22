//! `lineups.csv`: a row for each player of each lineup that played a rally.
//!
//! A lineup has a number (`lineup_id`) in the side of the archive, and
//! keeps it when it comes back, in another set too: the same players in the
//! same places, with the same setter and in the same phase. So the rallies
//! of a lineup are the ones with its number, and which sets and states it
//! played are told there. The P1 inverted or not doesn't make another one:
//! it's told rally by rally (`playing_position_inverted`).
//!
//! Beside the six on court, the player out for the libero, or the libero
//! when it's out: the ones who can come in without a substitution.

use super::{
    phase_code,
    replay::{Players, Start},
    side_code,
};
use crate::{
    domain::Side,
    shapes::{
        enums::{PhaseEnum, RoleEnum},
        lineup::Lineup,
    },
};
use serde::Serialize;
use uuid::Uuid;

/// A player of a lineup. All worked out by the replay: nothing to tell in
/// a `field_status`. The positions are empty for who isn't on court.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct LineupRow {
    pub archive: String,
    pub side: &'static str,
    pub lineup_id: usize,
    pub phase: &'static str,
    pub rotation: u8,
    /// as in `touches.csv`, so the columns below
    pub player_ref: usize,
    pub role: Option<String>,
    pub lineup_role: Option<&'static str>,
    pub on_court: bool,
    pub rotational_position: Option<usize>,
    /// 1-6, where they play once the serve is made or received
    pub playing_position: Option<usize>,
    /// the same with the P1 inverted: only in rotation 1 in side out
    pub playing_position_inverted: Option<usize>,
    pub back_row: Option<bool>,
}

impl LineupRow {
    /// The columns, in the order of the fields.
    pub const COLUMNS: [&str; 13] = [
        "archive",
        "side",
        "lineup_id",
        "phase",
        "rotation",
        "player_ref",
        "role",
        "lineup_role",
        "on_court",
        "rotational_position",
        "playing_position",
        "playing_position_inverted",
        "back_row",
    ];
}

/// The place of a player: the role, and which of the two outside hitters
/// or middle blockers.
pub(super) fn place(lineup: &Lineup, player: &Uuid) -> Option<(RoleEnum, &'static str)> {
    use RoleEnum::*;
    if *player == lineup.get_current_libero() {
        return Some((Libero, "libero"));
    }
    [
        (lineup.get_setter(), Setter, "setter"),
        (lineup.get_oh1(), OutsideHitter, "oh1"),
        (lineup.get_mb2(), MiddleBlocker, "mb2"),
        (lineup.get_opposite(), OppositeHitter, "opposite"),
        (lineup.get_oh2(), OutsideHitter, "oh2"),
        (lineup.get_mb1(), MiddleBlocker, "mb1"),
    ]
    .into_iter()
    .find(|(at, _, _)| *at == Some(*player))
    .map(|(_, role, code)| (role, code))
}

/// Where a player plays in the rally, 1-6.
pub(super) fn playing_position(lineup: &Lineup, player: &Uuid, inverted: bool) -> Option<usize> {
    lineup
        .get_rally_positions(inverted)?
        .iter()
        .position(|id| id == player)
        .map(|i| i + 1)
}

#[derive(Debug, Clone, PartialEq)]
struct Member {
    player: usize,
    place: Option<(RoleEnum, &'static str)>,
    rotational: Option<usize>,
    playing: Option<usize>,
    inverted: Option<usize>,
    back_row: Option<bool>,
}

#[derive(Debug, Clone, PartialEq)]
struct Formation {
    phase: PhaseEnum,
    rotation: u8,
    members: Vec<Member>,
}

/// The lineups of a side of an archive, by number.
#[derive(Default)]
pub(super) struct Lineups(Vec<Formation>);

impl Lineups {
    /// The number of the lineup a rally starts with, from 1.
    pub fn number(&mut self, start: &Start, lineup: &Lineup, players: &Players) -> usize {
        let on_court = lineup.get_positions();
        // the player the libero replaces, else the libero
        let out = lineup
            .get_positions_without_libero()
            .into_iter()
            .chain([lineup.get_current_libero()])
            .find(|p| !on_court.contains(p));
        let p1 = start.rotation == 1 && start.phase == PhaseEnum::SideOut;
        let members = on_court
            .iter()
            .chain(out.iter())
            .filter_map(|p| {
                let rotational = lineup.find_position(p).map(|i| i + 1);
                Some(Member {
                    player: players.number(p)?,
                    place: place(lineup, p),
                    rotational,
                    playing: playing_position(lineup, p, false),
                    inverted: p1.then(|| playing_position(lineup, p, true)).flatten(),
                    back_row: rotational.map(|_| lineup.is_back_row_player(p)),
                })
            })
            .collect();
        let formation = Formation {
            phase: start.phase,
            rotation: start.rotation,
            members,
        };
        match self.0.iter().position(|f| *f == formation) {
            Some(i) => i + 1,
            None => {
                self.0.push(formation);
                self.0.len()
            }
        }
    }

    pub fn rows(&self, archive: &str, side: Side) -> impl Iterator<Item = LineupRow> {
        self.0.iter().zip(1..).flat_map(move |(formation, id)| {
            formation.members.iter().map(move |member| LineupRow {
                archive: archive.to_string(),
                side: side_code(side),
                lineup_id: id,
                phase: phase_code(formation.phase),
                rotation: formation.rotation,
                player_ref: member.player,
                role: member.place.map(|(role, _)| role.to_string()),
                lineup_role: member.place.map(|(_, code)| code),
                on_court: member.rotational.is_some(),
                rotational_position: member.rotational,
                playing_position: member.playing,
                playing_position_inverted: member.inverted,
                back_row: member.back_row,
            })
        })
    }
}
