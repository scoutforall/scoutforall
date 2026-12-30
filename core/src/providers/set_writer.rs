use crate::{
    domain::Side,
    errors::AppError,
    shapes::{enums::TeamSideEnum, r#match::MatchEntry, set::SetEntry, snapshot::EventEntry},
};
use async_trait::async_trait;
use uuid::Uuid;

/// The set as who writes it last read it: written only if it's still so,
/// else `MatchError::SetChanged` and nothing saved. A touch, an undo or a
/// correction of someone else in between is never lost.
#[derive(Debug, Clone, Copy)]
pub enum SetRead<'a> {
    /// not saved, or removed
    Missing,
    /// scouted on A alone, with its events
    A(&'a SetEntry),
    /// scouted on both sides: the starts of the sides and the touches
    Both {
        a: &'a SetEntry,
        b: &'a SetEntry,
        touches: &'a [(Side, EventEntry)],
    },
}

/// The writes of a match removed are an error.
#[async_trait]
pub trait SetWriter {
    /// Starts a set: an error while the one before it is in progress.
    async fn create(
        &self,
        m: &MatchEntry,
        set_number: u8,
        serving_team: TeamSideEnum,
        positions: [Uuid; 6],
        libero: Uuid,
        fallback_libero: Option<Uuid>,
        setter: Uuid,
        events: Vec<EventEntry>,
    ) -> Result<SetEntry, AppError>;

    /// Starts a set scouted on both sides, with no touches: `a` and `b` the
    /// starts of the sides (lineup, serving team as each sees it). A set
    /// saved and not removed: an error; a removed one comes back as this one.
    async fn create_both(&self, m: &MatchEntry, a: &SetEntry, b: &SetEntry)
    -> Result<(), AppError>;

    async fn append_event(
        &self,
        m: &MatchEntry,
        set_number: u8,
        read: SetRead<'_>,
        event: &EventEntry,
    ) -> Result<(), AppError>;

    /// Appends a touch of `side` to a set scouted on both sides. A set
    /// scouted on A alone: an error.
    async fn append_touch(
        &self,
        m: &MatchEntry,
        set_number: u8,
        read: SetRead<'_>,
        side: Side,
        event: &EventEntry,
    ) -> Result<(), AppError>;

    /// Removes the last touch of the set scouted on both sides, of
    /// whichever side, and tells it. An error once the next set is started.
    async fn remove_last_touch(
        &self,
        m: &MatchEntry,
        set_number: u8,
        read: SetRead<'_>,
    ) -> Result<Option<(Side, EventEntry)>, AppError>;

    /// Removes the last event of A, and tells it. An error once the next
    /// set is started.
    async fn remove_last_event(
        &self,
        m: &MatchEntry,
        set_number: u8,
        read: SetRead<'_>,
    ) -> Result<Option<EventEntry>, AppError>;

    /// Saves the set, its descriptor and its events, in place of the one
    /// saved. A set scouted on both sides: an error (its events of A alone
    /// would spoil it).
    async fn update(
        &self,
        m: &MatchEntry,
        read: SetRead<'_>,
        set: &SetEntry,
    ) -> Result<(), AppError>;
    /// Saves the set in place of the one saved: `a` and `b` the starts of
    /// the sides (lineup, serving team as each sees it, their events
    /// aside), B's only for a set scouted on both sides; the touches in
    /// order, each in its place, a changed one updated in its row, the ones
    /// beyond removed or appended. Touches of B without its start, or that
    /// don't replay on both sides: an error, nothing saved.
    async fn update_sides(
        &self,
        m: &MatchEntry,
        read: SetRead<'_>,
        a: &SetEntry,
        b: Option<&SetEntry>,
        touches: &[(Side, EventEntry)],
    ) -> Result<(), AppError>;
    /// Removes the set, if saved: only the last one, with what it has.
    async fn remove(&self, m: &MatchEntry, set_number: u8) -> Result<(), AppError>;
}
