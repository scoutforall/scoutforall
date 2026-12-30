//! The writes of a set as it's saved now, for the tests that aren't about
//! who read it before (`SetRead`): the ones about it are at
//! the end of `sqlite_sides_tests`.

use crate::{
    domain::{
        Side,
        adapters::{EventRefs, SetRows},
    },
    errors::AppError,
    providers::{
        set_writer::{SetRead, SetWriter},
        sqlite::{
            matches::match_uuid, rows::set_rows, sets::SqliteSetWriter, video::SqliteVideoProfiles,
        },
    },
    rally::Touches,
    shapes::{enums::TeamSideEnum, r#match::MatchEntry, set::SetEntry, snapshot::EventEntry},
    video::{ReadVideo, StoredProfile, VideoProfile, VideoProfiles},
};
use uuid::Uuid;

/// The set as saved, held for its `SetRead`.
struct Saved {
    set: Option<SetEntry>,
    both: Option<Touches>,
}

impl Saved {
    fn of(writer: &SqliteSetWriter, m: &MatchEntry, set_number: u8) -> Result<Self, AppError> {
        let id = match_uuid(&m.id)?;
        writer.db().read(|tx| {
            let sets = set_rows(tx, id)?;
            let set = sets.iter().find(|s| s.row.number == set_number);
            Ok(Self {
                set: set.map(SetRows::entry).transpose()?,
                both: set.and_then(SetRows::both),
            })
        })
    }

    fn read(&self) -> SetRead<'_> {
        match (&self.both, &self.set) {
            (Some(t), _) => SetRead::Both {
                a: &t.a,
                b: &t.b,
                touches: &t.touches,
            },
            (None, Some(set)) => SetRead::A(set),
            (None, None) => SetRead::Missing,
        }
    }
}

impl SqliteVideoProfiles {
    /// The profile in place of the one there now.
    pub async fn write_now(
        &self,
        team_id: &Uuid,
        match_id: &str,
        profile: &VideoProfile,
    ) -> Result<(), AppError> {
        let now = self.seen_now(team_id, match_id).await?;
        self.write(team_id, match_id, &now, profile)
            .await
            .map(|_| ())
    }

    /// The video as a screen opened now reads it.
    pub async fn seen_now(&self, team_id: &Uuid, match_id: &str) -> Result<ReadVideo, AppError> {
        let profile = match self.read(team_id, match_id).await? {
            StoredProfile::Profile(now) => now,
            StoredProfile::Missing | StoredProfile::Newer(_) => VideoProfile::default(),
        };
        let sets = self.0.read(|tx| set_rows(tx, match_uuid(match_id)?))?;
        Ok(ReadVideo {
            profile,
            events: EventRefs::of(&sets),
        })
    }
}

impl SqliteSetWriter {
    /// A set saved as an import does, whatever the one before it: `create`
    /// wants it over.
    #[allow(clippy::too_many_arguments)]
    pub async fn put(
        &self,
        m: &MatchEntry,
        set_number: u8,
        serving_team: TeamSideEnum,
        positions: [Uuid; 6],
        libero: Uuid,
        fallback_libero: Option<Uuid>,
        setter: Uuid,
        events: Vec<EventEntry>,
    ) -> Result<SetEntry, AppError> {
        let set = SetEntry {
            events,
            ..SetEntry::new(
                set_number,
                serving_team,
                positions,
                libero,
                fallback_libero,
                setter,
            )?
        };
        self.update(m, SetRead::Missing, &set).await?;
        Ok(set)
    }

    pub async fn append_event_now(
        &self,
        m: &MatchEntry,
        set_number: u8,
        event: &EventEntry,
    ) -> Result<(), AppError> {
        let saved = Saved::of(self, m, set_number)?;
        self.append_event(m, set_number, saved.read(), event).await
    }

    pub async fn append_touch_now(
        &self,
        m: &MatchEntry,
        set_number: u8,
        side: Side,
        event: &EventEntry,
    ) -> Result<(), AppError> {
        let saved = Saved::of(self, m, set_number)?;
        self.append_touch(m, set_number, saved.read(), side, event)
            .await
    }

    pub async fn remove_last_touch_now(
        &self,
        m: &MatchEntry,
        set_number: u8,
    ) -> Result<Option<(Side, EventEntry)>, AppError> {
        let saved = Saved::of(self, m, set_number)?;
        self.remove_last_touch(m, set_number, saved.read()).await
    }

    pub async fn remove_last_event_now(
        &self,
        m: &MatchEntry,
        set_number: u8,
    ) -> Result<Option<EventEntry>, AppError> {
        let saved = Saved::of(self, m, set_number)?;
        self.remove_last_event(m, set_number, saved.read()).await
    }

    pub async fn update_now(&self, m: &MatchEntry, set: &SetEntry) -> Result<(), AppError> {
        let saved = Saved::of(self, m, set.set_number)?;
        self.update(m, saved.read(), set).await
    }

    pub async fn update_sides_now(
        &self,
        m: &MatchEntry,
        a: &SetEntry,
        b: Option<&SetEntry>,
        touches: &[(Side, EventEntry)],
    ) -> Result<(), AppError> {
        let saved = Saved::of(self, m, a.set_number)?;
        self.update_sides(m, saved.read(), a, b, touches).await
    }
}
