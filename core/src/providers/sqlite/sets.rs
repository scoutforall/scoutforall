use crate::ids::NewId;
use crate::{
    domain::{
        Event, ScoutingMode, Side,
        adapters::{SetRows, Sides},
        sql::Sql,
    },
    errors::{AppError, IOError, MatchError},
    localization::Language,
    providers::{
        set_reader::SetReader,
        set_writer::{SetRead, SetWriter},
        sqlite::{
            Database,
            matches::match_uuid,
            not_found,
            rows::{
                born_here, events, insert_event, next_seq, remove_event, set_rows, team_row,
                update_event, write_set,
            },
            sqlite,
            summary::refresh,
        },
    },
    rally::{Touches, replay},
    shapes::{
        enums::{ScoutingRulesEnum, TeamSideEnum},
        r#match::MatchEntry,
        set::SetEntry,
        snapshot::EventEntry,
    },
};
use async_trait::async_trait;
use rusqlite::{OptionalExtension, Transaction, params};
use uuid::Uuid;

/// The sets numbered from 1 without gaps, as the files want them: a
/// match with a gap can't be read.
pub(crate) fn numbered(
    sets: Vec<SetEntry>,
    language: &Language,
    match_id: &str,
) -> Result<Vec<SetEntry>, AppError> {
    let gap = sets
        .iter()
        .zip(1..)
        .any(|(set, number)| set.set_number != number);
    match gap {
        true => Err(AppError::Match(MatchError::LoadSetError(format!(
            "{} ({match_id})",
            language.labels().wrong_set_numbering
        )))),
        false => Ok(sets),
    }
}

pub struct SqliteSetReader {
    db: Database,
    language: Language,
}

impl SqliteSetReader {
    pub fn new(db: Database, language: Language) -> Self {
        Self { db, language }
    }
}

#[async_trait]
impl SetReader for SqliteSetReader {
    async fn read_all(&self, m: &MatchEntry) -> Result<Vec<SetEntry>, AppError> {
        let id = match_uuid(&m.id)?;
        let sets = self.db.read(|tx| {
            set_rows(tx, id)?
                .iter()
                .map(SetRows::entry)
                .collect::<Result<Vec<_>, _>>()
        })?;
        numbered(sets, &self.language, &m.id)
    }
}

impl SqliteSetReader {
    /// The set scouted on both sides as saved, to scout it again; `None`
    /// for a set scouted on A alone or not saved, and with team B removed:
    /// its touches count for A, but aren't shown.
    pub fn read_touches(
        &self,
        m: &MatchEntry,
        set_number: u8,
    ) -> Result<Option<Touches>, AppError> {
        let id = match_uuid(&m.id)?;
        self.db.read(|tx| match teams_of(tx, id)?.b_removed {
            true => Ok(None),
            false => Ok(set_rows(tx, id)?
                .iter()
                .find(|s| s.row.number == set_number)
                .and_then(SetRows::both)),
        })
    }

    /// The snapshots of both sides of each set, in order: B's only for a
    /// match scouted on both sides (see `SetRows::sides`).
    pub fn read_sides(&self, m: &MatchEntry) -> Result<Vec<Sides>, AppError> {
        let id = match_uuid(&m.id)?;
        self.db.read(|tx| {
            set_rows(tx, id)?
                .iter()
                .map(|set| set.sides(m.max_substitutions))
                .collect()
        })
    }
}

pub struct SqliteSetWriter {
    db: Database,
    language: Language,
}

impl SqliteSetWriter {
    pub fn new(db: Database, language: Language) -> Self {
        Self { db, language }
    }

    #[cfg(test)]
    pub(crate) fn db(&self) -> &Database {
        &self.db
    }
}

/// Whether the set is saved: `Some(true)` removed.
fn saved(tx: &Transaction, match_id: Uuid, set_number: u8) -> Result<Option<bool>, AppError> {
    tx.query_row(
        "SELECT deleted FROM sets WHERE match_id = ?1 AND number = ?2",
        params![Sql(match_id), set_number],
        |row| row.get(0),
    )
    .optional()
    .map_err(sqlite)
}

/// An error when the set isn't as it was `read`: whoever writes would lose
/// what was saved since. By what it holds, whatever its rows: a touch undone
/// and told again the same is the same set.
fn as_read(
    tx: &Transaction,
    match_id: Uuid,
    set_number: u8,
    read: SetRead<'_>,
) -> Result<(), AppError> {
    let sets = set_rows(tx, match_id)?;
    let saved = sets.iter().find(|s| s.row.number == set_number);
    let same = match (saved, read) {
        (None, SetRead::Missing) => true,
        (Some(saved), SetRead::A(set)) => saved.both().is_none() && saved.entry()? == *set,
        (Some(saved), SetRead::Both { a, b, touches }) => saved
            .both()
            .is_some_and(|saved| saved.a == *a && saved.b == *b && saved.touches == touches),
        (Some(_), SetRead::Missing) | (None, SetRead::A(_) | SetRead::Both { .. }) => false,
    };
    match same {
        true => Ok(()),
        false => Err(AppError::Match(MatchError::SetChanged(format!(
            "set {set_number} of match {match_id}"
        )))),
    }
}

/// An error when a set after this one is saved: with a touch undone this
/// one would be in progress again, and there would be two.
fn last_one(tx: &Transaction, match_id: Uuid, set_number: u8) -> Result<(), AppError> {
    let later: bool = tx
        .query_row(
            "SELECT EXISTS (SELECT 1 FROM sets
                            WHERE match_id = ?1 AND number > ?2 AND deleted = 0)",
            params![Sql(match_id), set_number],
            |row| row.get(0),
        )
        .map_err(sqlite)?;
    match later {
        false => Ok(()),
        true => Err(AppError::Match(MatchError::SetChanged(format!(
            "set {set_number} of match {match_id}: the next one is started"
        )))),
    }
}

/// An error when the set before this one is in progress: undone, maybe,
/// since the start of this one was asked.
fn after_one_over(
    tx: &Transaction,
    m: &MatchEntry,
    match_id: Uuid,
    set_number: u8,
) -> Result<(), AppError> {
    let sets = set_rows(tx, match_id)?;
    let before = sets.iter().find(|s| s.row.number + 1 == set_number);
    let over = match before {
        None => true,
        Some(set) => set
            .sides(m.max_substitutions)?
            .a
            .get_set_winner(set.row.number)
            .is_some(),
    };
    match over {
        true => Ok(()),
        false => Err(AppError::Match(MatchError::SetChanged(format!(
            "set {set_number} of match {match_id}: the one before it is in progress"
        )))),
    }
}

/// What of a match says whether its sets can change.
struct Teams {
    removed: bool,
    scouting: ScoutingMode,
    a_removed: bool,
    b_removed: bool,
}

fn teams_of(tx: &Transaction, match_id: Uuid) -> Result<Teams, AppError> {
    let (a, b, scouting, gone) = tx
        .query_row(
            "SELECT team_a, team_b, scouting, deleted FROM matches WHERE id = ?1",
            [Sql(match_id)],
            |r| {
                Ok((
                    r.get::<_, Sql<Uuid>>(0)?.0,
                    r.get::<_, Option<Sql<Uuid>>>(1)?.map(|b| b.0),
                    r.get::<_, ScoutingMode>(2)?,
                    r.get::<_, bool>(3)?,
                ))
            },
        )
        .optional()
        .map_err(sqlite)?
        .ok_or_else(|| not_found(&format!("match {match_id}")))?;
    let removed = |team: Uuid| team_row(tx, team).map(|team| team.is_some_and(|team| team.deleted));
    Ok(Teams {
        removed: gone,
        scouting,
        a_removed: removed(a)?,
        b_removed: b.map_or(Ok(false), removed)?,
    })
}

/// An error when the sets and the touches of the match can't change: the
/// match is removed (a session may still be open on it), or team
/// A is removed (B only sees the match), or B is and both are scouted (its
/// touches count but aren't shown). They can again once the team is back.
fn changeable(tx: &Transaction, match_id: Uuid) -> Result<(), AppError> {
    let teams = teams_of(tx, match_id)?;
    if teams.removed {
        return Err(not_found(&format!("match {match_id}")));
    }
    let removed = match (teams.a_removed, teams.b_removed, teams.scouting) {
        (true, _, _) => Some("A"),
        (false, true, ScoutingMode::Both) => Some("B"),
        _ => None,
    };
    match removed {
        None => Ok(()),
        Some(side) => Err(AppError::IO(IOError::Msg(format!(
            "match {match_id}: team {side} is removed, its sets can't change"
        )))),
    }
}

/// The set about to be written whole. One removed is made again: what it
/// had is undone here, for every write that brings a set back, or its old
/// touches would come back as the new ones.
fn about_to_write(tx: &Transaction, match_id: Uuid, set_number: u8) -> Result<(), AppError> {
    changeable(tx, match_id)?;
    first_scouted_here(tx, match_id)?;
    match saved(tx, match_id, set_number)? {
        Some(true) => tx
            .execute(
                "UPDATE events SET deleted = 1
                 WHERE match_id = ?1 AND set_number = ?2 AND deleted = 0",
                params![Sql(match_id), set_number],
            )
            .map(|_| ())
            .map_err(sqlite),
        _ => Ok(()),
    }
}

/// The set saved and not removed, of a match that can change, or an error.
fn played(tx: &Transaction, match_id: Uuid, set_number: u8) -> Result<(), AppError> {
    match saved(tx, match_id, set_number)? {
        Some(false) => changeable(tx, match_id),
        _ => Err(not_found(&format!("set {set_number} of match {match_id}"))),
    }
}

/// The events of A, appended after the last place of the set.
fn append(
    tx: &Transaction,
    match_id: Uuid,
    set_number: u8,
    entries: &[EventEntry],
    new_id: &NewId,
) -> Result<(), AppError> {
    append_of(tx, match_id, set_number, Side::A, entries, new_id)
}

/// The events of `side`, appended after the last place of the set.
fn append_of(
    tx: &Transaction,
    match_id: Uuid,
    set_number: u8,
    side: Side,
    entries: &[EventEntry],
    new_id: &NewId,
) -> Result<(), AppError> {
    let first = next_seq(tx, match_id, set_number)?;
    entries.iter().zip(first..).try_for_each(|(entry, seq)| {
        insert_event(
            tx,
            &Event {
                id: new_id(),
                match_id,
                set_number,
                seq,
                side,
                entry: entry.clone(),
                deleted: false,
            },
        )
    })
}

/// The set saved with older scouting rules brought to the current ones,
/// before an event of the current rules joins its events or leaves them:
/// each event translated in its row (`SetRows::translated`), the rows the
/// current rules leave out undone, the set saying the current rules. A set with the current rules stays as it is.
fn upgrade(tx: &Transaction, match_id: Uuid, set_number: u8) -> Result<(), AppError> {
    let sets = set_rows(tx, match_id)?;
    let set = sets
        .iter()
        .find(|s| s.row.number == set_number)
        .filter(|s| s.row.scouting_rules != Some(ScoutingRulesEnum::CURRENT));
    match set {
        None => Ok(()),
        Some(set) => {
            set.translated()
                .into_iter()
                .try_for_each(|(row, told)| match told {
                    None => remove_event(tx, row.id),
                    Some(entry) if entry != row.entry => update_event(tx, row.id, row.side, &entry),
                    Some(_) => Ok(()),
                })?;
            tx.execute(
                "UPDATE sets SET scouting_rules = ?3 WHERE match_id = ?1 AND number = ?2",
                params![Sql(match_id), set_number, ScoutingRulesEnum::CURRENT],
            )
            .map(|_| ())
            .map_err(sqlite)
        }
    }
}

/// The events of A of the set, not removed, in order.
fn events_of_a(tx: &Transaction, match_id: Uuid, set_number: u8) -> Result<Vec<Event>, AppError> {
    Ok(events(tx, match_id, set_number)?
        .into_iter()
        .filter(|e| e.side == Side::A)
        .collect())
}

/// Whether the set, not removed, has the lineup of B: scouted on both sides.
fn on_both_sides(tx: &Transaction, match_id: Uuid, set_number: u8) -> Result<bool, AppError> {
    tx.query_row(
        "SELECT EXISTS (SELECT 1 FROM set_lineups l
             JOIN sets s ON s.match_id = l.match_id AND s.number = l.set_number
             WHERE l.match_id = ?1 AND l.set_number = ?2 AND l.side = ?3
               AND l.deleted = 0 AND s.deleted = 0)",
        params![Sql(match_id), set_number, Side::B],
        |row| row.get(0),
    )
    .map_err(sqlite)
}

/// An error for a set scouted on A alone.
fn on_both(tx: &Transaction, match_id: Uuid, set_number: u8) -> Result<(), AppError> {
    match on_both_sides(tx, match_id, set_number)? {
        true => Ok(()),
        false => Err(AppError::IO(IOError::Msg(format!(
            "set {set_number} of match {match_id} is scouted on A alone: it has no touches of B"
        )))),
    }
}

/// An error for a set scouted on both sides: the events of A alone would
/// spoil it (scouting on both sides is TODO/001, phase 3).
fn of_a_only(tx: &Transaction, match_id: Uuid, set_number: u8) -> Result<(), AppError> {
    match on_both_sides(tx, match_id, set_number)? {
        true => Err(AppError::IO(IOError::Msg(format!(
            "set {set_number} of match {match_id} is scouted on both sides: \
             the events of A alone can't change it"
        )))),
        false => Ok(()),
    }
}

/// The set as `rows` has it, in place of the one saved with the events
/// `saved` (not removed, in order): each event in its place, a changed one
/// updated in its row, the ones beyond removed, the new ones appended
/// after the last place of the set.
fn rewrite(tx: &Transaction, rows: &SetRows, saved: &[Event]) -> Result<(), AppError> {
    write_set(tx, rows)?;
    saved
        .iter()
        .zip(&rows.events)
        .filter(|(old, new)| old.side != new.side || old.entry != new.entry)
        .try_for_each(|(old, new)| update_event(tx, old.id, new.side, &new.entry))?;
    saved
        .iter()
        .skip(rows.events.len())
        .try_for_each(|old| remove_event(tx, old.id))?;
    let first = next_seq(tx, rows.row.match_id, rows.row.number)?;
    rows.events
        .get(saved.len()..)
        .unwrap_or_default()
        .iter()
        .zip(first..)
        .try_for_each(|(event, seq)| {
            insert_event(
                tx,
                &Event {
                    seq,
                    ..event.clone()
                },
            )
        })
}

/// The rows of set `a` of match `id`, with the start of B when it's scouted
/// on both sides; an error when its touches don't replay.
pub(crate) fn rows_of_sides(
    id: Uuid,
    max_substitutions: u8,
    a: &SetEntry,
    b: Option<&SetEntry>,
    touches: &[(Side, EventEntry)],
    new_id: &NewId,
) -> Result<SetRows, AppError> {
    let not_coherent = |reason: String| {
        AppError::Match(MatchError::LoadSetError(format!(
            "set {} of match {}: {reason}",
            a.set_number, id
        )))
    };
    match (b, touches.iter().all(|(side, _)| *side == Side::A)) {
        (Some(b), _) => replay(a, b, touches, max_substitutions)
            .map_err(|e| not_coherent(e.to_string()))
            .and_then(|_| SetRows::of_both(a, b, touches, id, new_id)),
        (None, true) => SetRows::of(
            &SetEntry {
                events: touches.iter().map(|(_, e)| e.clone()).collect(),
                ..a.clone()
            },
            id,
            new_id,
        ),
        (None, false) => Err(not_coherent("touches of B without its lineup".into())),
    }
}

/// The first set of a match makes it of this device, wherever the match
/// came from (one shared before it's played, scouted here); not a set of a
/// match that has any, even removed.
fn first_scouted_here(tx: &Transaction, match_id: Uuid) -> Result<(), AppError> {
    let any: bool = tx
        .query_row(
            "SELECT EXISTS (SELECT 1 FROM sets WHERE match_id = ?1)",
            [Sql(match_id)],
            |row| row.get(0),
        )
        .map_err(sqlite)?;
    match any {
        true => Ok(()),
        false => born_here(tx, match_id),
    }
}

#[async_trait]
impl SetWriter for SqliteSetWriter {
    /// A removed set with the same number comes back as this one, without
    /// its old events (`about_to_write`).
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
    ) -> Result<SetEntry, AppError> {
        let id = match_uuid(&m.id)?;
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
        let rows = SetRows::of(&set, id, self.db.ids())?;
        self.db.write(|tx| match saved(tx, id, set_number)? {
            Some(false) => Err(AppError::IO(IOError::Msg(
                self.language.labels().match_already_exists.to_string(),
            ))),
            _ => {
                after_one_over(tx, m, id, set_number)?;
                about_to_write(tx, id, set_number)?;
                write_set(tx, &rows)?;
                append(tx, id, set_number, &set.events, self.db.ids())?;
                refresh(tx, id)
            }
        })?;
        Ok(set)
    }

    async fn create_both(
        &self,
        m: &MatchEntry,
        a: &SetEntry,
        b: &SetEntry,
    ) -> Result<(), AppError> {
        let id = match_uuid(&m.id)?;
        let rows = SetRows::of_both(a, b, &[], id, self.db.ids())?;
        self.db.write(|tx| match saved(tx, id, a.set_number)? {
            Some(false) => Err(AppError::IO(IOError::Msg(
                self.language.labels().match_already_exists.to_string(),
            ))),
            _ => {
                after_one_over(tx, m, id, a.set_number)?;
                about_to_write(tx, id, a.set_number)?;
                write_set(tx, &rows)?;
                refresh(tx, id)
            }
        })
    }

    async fn append_event(
        &self,
        m: &MatchEntry,
        set_number: u8,
        read: SetRead<'_>,
        event: &EventEntry,
    ) -> Result<(), AppError> {
        let id = match_uuid(&m.id)?;
        self.db.write(|tx| {
            played(tx, id, set_number)?;
            as_read(tx, id, set_number, read)?;
            of_a_only(tx, id, set_number)?;
            upgrade(tx, id, set_number)?;
            append(
                tx,
                id,
                set_number,
                std::slice::from_ref(event),
                self.db.ids(),
            )?;
            refresh(tx, id)
        })
    }

    async fn append_touch(
        &self,
        m: &MatchEntry,
        set_number: u8,
        read: SetRead<'_>,
        side: Side,
        event: &EventEntry,
    ) -> Result<(), AppError> {
        let id = match_uuid(&m.id)?;
        self.db.write(|tx| {
            played(tx, id, set_number)?;
            as_read(tx, id, set_number, read)?;
            on_both(tx, id, set_number)?;
            append_of(
                tx,
                id,
                set_number,
                side,
                std::slice::from_ref(event),
                self.db.ids(),
            )?;
            refresh(tx, id)
        })
    }

    /// The last touch, marked removed: it keeps its place.
    async fn remove_last_touch(
        &self,
        m: &MatchEntry,
        set_number: u8,
        read: SetRead<'_>,
    ) -> Result<Option<(Side, EventEntry)>, AppError> {
        let id = match_uuid(&m.id)?;
        self.db.write(|tx| {
            played(tx, id, set_number)?;
            as_read(tx, id, set_number, read)?;
            last_one(tx, id, set_number)?;
            on_both(tx, id, set_number)?;
            let removed = events(tx, id, set_number)?
                .pop()
                .map(|last| remove_event(tx, last.id).map(|()| (last.side, last.entry)))
                .transpose()?;
            refresh(tx, id)?;
            Ok(removed)
        })
    }

    /// The last event of A, marked removed: it keeps its place.
    async fn remove_last_event(
        &self,
        m: &MatchEntry,
        set_number: u8,
        read: SetRead<'_>,
    ) -> Result<Option<EventEntry>, AppError> {
        let id = match_uuid(&m.id)?;
        self.db.write(|tx| {
            played(tx, id, set_number)?;
            as_read(tx, id, set_number, read)?;
            last_one(tx, id, set_number)?;
            of_a_only(tx, id, set_number)?;
            upgrade(tx, id, set_number)?;
            let removed = events_of_a(tx, id, set_number)?
                .pop()
                .map(|last| remove_event(tx, last.id).map(|()| last.entry))
                .transpose()?;
            refresh(tx, id)?;
            Ok(removed)
        })
    }

    /// The set as `set` has it: its events in their places, a changed one
    /// updated in its row, the ones beyond removed or appended.
    async fn update(
        &self,
        m: &MatchEntry,
        read: SetRead<'_>,
        set: &SetEntry,
    ) -> Result<(), AppError> {
        let id = match_uuid(&m.id)?;
        let rows = SetRows::of(set, id, self.db.ids())?;
        self.db.write(|tx| {
            of_a_only(tx, id, set.set_number)?;
            as_read(tx, id, set.set_number, read)?;
            about_to_write(tx, id, set.set_number)?;
            let saved = events_of_a(tx, id, set.set_number)?;
            rewrite(tx, &rows, &saved)?;
            refresh(tx, id)
        })
    }

    async fn update_sides(
        &self,
        m: &MatchEntry,
        read: SetRead<'_>,
        a: &SetEntry,
        b: Option<&SetEntry>,
        touches: &[(Side, EventEntry)],
    ) -> Result<(), AppError> {
        let id = match_uuid(&m.id)?;
        let rows = rows_of_sides(id, m.max_substitutions, a, b, touches, self.db.ids())?;
        self.db.write(|tx| {
            as_read(tx, id, a.set_number, read)?;
            about_to_write(tx, id, a.set_number)?;
            let saved = events(tx, id, a.set_number)?;
            rewrite(tx, &rows, &saved)?;
            refresh(tx, id)
        })
    }

    /// Only the set is marked removed: its lineups and its events stay,
    /// not read, and come back with it. Only the last one: a gap in the
    /// numbers makes the match unreadable (`numbered`). One removed already,
    /// or never saved: nothing to do.
    async fn remove(&self, m: &MatchEntry, set_number: u8) -> Result<(), AppError> {
        let id = match_uuid(&m.id)?;
        self.db.write(|tx| {
            if saved(tx, id, set_number)? != Some(false) {
                return Ok(());
            }
            changeable(tx, id)?;
            let last: u8 = tx
                .query_row(
                    "SELECT max(number) FROM sets WHERE match_id = ?1 AND deleted = 0",
                    [Sql(id)],
                    |row| row.get(0),
                )
                .map_err(sqlite)?;
            if last != set_number {
                return Err(AppError::IO(IOError::Msg(format!(
                    "set {set_number} of match {id}: only the last set, {last}, can be removed"
                ))));
            }
            tx.execute(
                "UPDATE sets SET deleted = 1 WHERE match_id = ?1 AND number = ?2",
                params![Sql(id), set_number],
            )
            .map_err(sqlite)?;
            refresh(tx, id)
        })
    }
}
