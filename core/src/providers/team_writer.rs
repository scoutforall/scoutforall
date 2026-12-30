use crate::{
    errors::AppError,
    shapes::{
        country::CountryCode,
        enums::{GenderEnum, RoleEnum, TeamClassificationEnum},
        player::{DominantHand, PlayerEntry},
        team::TeamEntry,
    },
};
use async_trait::async_trait;
use chrono::NaiveDate;
use uuid::Uuid;

pub enum TeamInput {
    New {
        id: Option<Uuid>,
        name: String,
        year: u16,
        classification: Option<TeamClassificationEnum>,
        gender: Option<GenderEnum>,
        country: Option<CountryCode>,
        players: Vec<PlayerEntry>,
    },
    Existing(TeamEntry),
}

/// What a player has beyond name, role and number: all optional.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct PlayerDetails {
    pub birth_date: Option<NaiveDate>,
    /// in centimetres
    pub height_cm: Option<u16>,
    pub notes: String,
    pub nationality: Option<CountryCode>,
    pub dominant_hand: Option<DominantHand>,
    pub federation_id: String,
    pub email: String,
    /// in E.164
    pub phone: String,
    pub birth_place: String,
}

impl PlayerDetails {
    /// `player` with these details, the rest of them kept. Every detail is
    /// named, so one added here doesn't compile until it is handed on.
    pub fn given_to(self, player: PlayerEntry) -> PlayerEntry {
        let PlayerDetails {
            birth_date,
            height_cm,
            notes,
            nationality,
            dominant_hand,
            federation_id,
            email,
            phone,
            birth_place,
        } = self;
        PlayerEntry {
            birth_date,
            height_cm,
            notes,
            nationality,
            dominant_hand,
            federation_id,
            email,
            phone,
            birth_place,
            ..player
        }
    }
}

pub enum PlayerInput {
    New {
        name: String,
        role: RoleEnum,
        number: u8,
        details: PlayerDetails,
    },
    Existing(PlayerEntry),
}

#[async_trait]
pub trait TeamWriter {
    /// A new team, with its players, or the data of one there: never its
    /// players, which `team` may have as they were.
    async fn save(&self, team: TeamInput) -> Result<TeamEntry, AppError>;

    /// The data of a team changed, if it's still as `read`:
    /// `AppError::Changed` when it isn't.
    async fn edit(&self, read: &TeamEntry, team: TeamEntry) -> Result<TeamEntry, AppError>;

    /// Adds the players to the team (one there already is updated), the
    /// others as they are now; the team read back.
    async fn add_players(
        &self,
        team_id: &Uuid,
        players: &[PlayerEntry],
    ) -> Result<TeamEntry, AppError>;

    /// The player changed, or a person of the registry put in the team, if
    /// they are still as `read` (`SqlitePersons::player`) and nobody else of
    /// the team has the number: `AppError::Changed` when it isn't so.
    async fn edit_player(
        &self,
        read: &PlayerEntry,
        player: PlayerEntry,
        team: &mut TeamEntry,
    ) -> Result<PlayerEntry, AppError>;

    /// Saves the player alone; `team` is read back. A new one with a number
    /// taken since `team` was read is refused: `AppError::Changed`.
    async fn save_player(
        &self,
        player: PlayerInput,
        team: &mut TeamEntry,
    ) -> Result<PlayerEntry, AppError>;

    /// Removes the player from the team: out of its file when no match
    /// tells of them, otherwise kept for those matches as
    /// `player_form::removed` leaves them.
    async fn remove_player(&self, player_id: Uuid, team: &mut TeamEntry) -> Result<(), AppError>;

    /// Removes the team: what only it has is no longer seen, nothing of it
    /// is lost.
    async fn remove(&self, team_id: &Uuid) -> Result<(), AppError>;
}
