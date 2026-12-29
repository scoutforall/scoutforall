//! The places of the elements of a list the user orders (the activities of
//! a session, the files of a video): a text, compared byte by byte, between
//! any two of which there's always another. Moving an element writes only
//! its own row, and two devices apart never give the same place to two
//! elements: each place ends with the id of its element.
//!
//! A place is either
//! - migrated from the integers of before (schema 14): `8` and 19 digits;
//! - made here: the shortest text between the two places around, the 32
//!   hexadecimal digits of the id, an `8`. The `8` at the end matters: no
//!   place is another one followed by only zeros, between which nothing
//!   fits.
//!
//! The database checks the two forms (`migrations/0014_sync_ready.sql`).

use uuid::Uuid;

const DIGITS: [char; 16] = [
    '0', '1', '2', '3', '4', '5', '6', '7', '8', '9', 'a', 'b', 'c', 'd', 'e', 'f',
];

/// The place of the element `id` after `before` and before `after`, the
/// ends of the list when none. Of two places not in order (the same one
/// twice, only from data made by hand) the first counts.
pub fn place(before: Option<&str>, after: Option<&str>, id: &Uuid) -> String {
    let after = after.filter(|after| before.is_none_or(|before| before < *after));
    format!("{}{}8", between(before, after), id.simple())
}

/// The places of `ids`, one after the other, after `before`.
pub fn places_after(before: Option<&str>, ids: &[Uuid]) -> Vec<String> {
    ids.iter().fold(vec![], |mut places, id| {
        let next = place(places.last().map(String::as_str).or(before), None, id);
        places.push(next);
        places
    })
}

/// The new place of the element `id` of `listed` (in order), one earlier
/// (`up`) or one later: the only one that changes. None at the end already.
pub fn place_moved(listed: &[(Uuid, String)], id: &Uuid, up: bool) -> Option<String> {
    let at = |i: Option<usize>| {
        i.and_then(|i| listed.get(i))
            .map(|(_, position)| position.as_str())
    };
    let here = listed.iter().position(|(other, _)| other == id)?;
    match up {
        true => {
            at(here.checked_sub(1)).map(|after| place(at(here.checked_sub(2)), Some(after), id))
        }
        false => at(Some(here + 1)).map(|before| place(Some(before), at(Some(here + 2)), id)),
    }
}

fn digit(c: u8) -> usize {
    char::from(c)
        .to_digit(16)
        .and_then(|d| usize::try_from(d).ok())
        .unwrap_or_default()
}

/// The shortest text after `before` and before `after`, whatever follows
/// it: `after` never starts with it.
fn between(before: Option<&str>, after: Option<&str>) -> String {
    let before = before.unwrap_or_default().as_bytes();
    // while what's written is the start of `after`, it's a limit
    let mut limit = after.map(str::as_bytes);
    let mut out = String::new();
    // past the longest of the two a digit is always free
    let longest = before.len().max(after.map_or(0, str::len));
    for i in 0..=longest {
        let low = before.get(i).copied().map_or(0, digit);
        let high = limit.and_then(|l| l.get(i)).copied().map_or(16, digit);
        if high > low + 1 {
            out.extend(DIGITS.get((low + high) / 2));
            return out;
        }
        out.extend(DIGITS.get(low));
        if low < high {
            limit = None;
        }
    }
    out
}
