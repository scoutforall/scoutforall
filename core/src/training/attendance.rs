//! The attendance of a session edited by two at a time: what each changed,
//! player by player.

use crate::{merge, training::AttendanceInput};
use uuid::Uuid;

/// What was changed in `mine` since it was `read`, on the attendance as it's
/// `now`: who was added or taken off, and of each the state, the note, the
/// number, being a guest. `Err` the first person changed in both to
/// something else, or changed in one and taken off in the other.
pub fn merged_attendance(
    read: &[AttendanceInput],
    mine: &[AttendanceInput],
    now: &[AttendanceInput],
) -> Result<Vec<AttendanceInput>, Uuid> {
    let of = |rows: &[AttendanceInput], id: Uuid| rows.iter().find(|r| r.person_id == id).cloned();
    let added = mine
        .iter()
        .filter(|row| of(now, row.person_id).is_none())
        .map(|row| row.person_id);
    now.iter()
        .map(|row| row.person_id)
        .chain(added)
        .filter_map(|id| {
            one(of(read, id), of(mine, id), of(now, id))
                .ok_or(id)
                .transpose()
        })
        .collect()
}

/// `None` when it changed in both.
#[allow(clippy::option_option)]
fn one(
    read: Option<AttendanceInput>,
    mine: Option<AttendanceInput>,
    now: Option<AttendanceInput>,
) -> Option<Option<AttendanceInput>> {
    match (&read, &mine, &now) {
        (Some(read), Some(mine), Some(now)) => {
            let guest = |r: &AttendanceInput| (r.guest, r.makeup);
            let (is_guest, makeup) = merge::merged(&guest(read), guest(mine), guest(now))?;
            Some(Some(AttendanceInput {
                person_id: now.person_id,
                number: merge::merged(&read.number, mine.number, now.number)?,
                status: merge::merged(&read.status, mine.status, now.status)?,
                note: merge::merged(&read.note, mine.note.clone(), now.note.clone())?,
                guest: is_guest,
                makeup,
            }))
        }
        _ => merge::merged(&read, mine, now),
    }
}
