use crate::{
    domain::{Match, ScoutingMode},
    errors::AppError,
    match_form::{MatchInput, RosterNumber},
    shapes::{
        r#match::{MatchEntry, MatchSource},
        team::TeamEntry,
    },
};
use async_trait::async_trait;
use uuid::Uuid;

#[async_trait]
pub trait MatchWriter {
    /// A new match of team A `team`: team B and the competition created
    /// when new.
    async fn create(&self, team: &TeamEntry, input: MatchInput) -> Result<MatchEntry, AppError>;

    /// `update`, if the match is still as read: `m` with its roster, `row`
    /// as `SqliteMatchReader::details` tells it; `AppError::Changed` when it
    /// isn't.
    async fn edit(&self, m: &MatchEntry, row: &Match, input: MatchInput) -> Result<(), AppError>;

    async fn update(&self, m: &MatchEntry, input: MatchInput) -> Result<(), AppError>;

    /// `save_roster_of_b`, if the roster is still as `read` (empty, none
    /// yet): `AppError::Changed` when it isn't.
    async fn edit_roster_of_b(
        &self,
        m: &MatchEntry,
        read: &[RosterNumber],
        numbers: &[RosterNumber],
    ) -> Result<(), AppError>;

    /// The roster of team B of the match, a team: these players with
    /// these numbers and roles, in place of the saved one.
    async fn save_roster_of_b(
        &self,
        m: &MatchEntry,
        numbers: &[RosterNumber],
    ) -> Result<(), AppError>;

    /// The match, saved, coming from `source`, with the times of its
    /// events in the video when `video_clock`: a match is created as
    /// scouted here, on the clock.
    async fn save_source(
        &self,
        m: &MatchEntry,
        source: MatchSource,
        video_clock: bool,
    ) -> Result<MatchEntry, AppError>;

    /// The match, saved, scouted as `scouting` from now on: on both sides
    /// only against a team; only A is refused, and nothing changes, when B
    /// has lineups or touches (its roster alone stays).
    async fn save_scouting(&self, m: &MatchEntry, scouting: ScoutingMode) -> Result<(), AppError>;

    /// The match, saved, played in the gym named `name` (a name as the
    /// DataVolley files write it: the gym with that name, whatever its
    /// case, accents and spaces, or a new one, not pinned). Its city, when
    /// given, is the address of a gym made now.
    async fn save_venue_named(
        &self,
        m: &MatchEntry,
        name: &str,
        city: &str,
    ) -> Result<(), AppError>;

    /// Removes the match with its sets, for good: by its folder, so that
    /// a match that can't be read goes too.
    async fn remove(&self, team_id: &Uuid, match_id: &str) -> Result<(), AppError>;
}
