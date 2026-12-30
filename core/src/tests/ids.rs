//! The ids the tests give the core: one after another, never at random.

use crate::ids::{NewId, in_sequence};
use uuid::Uuid;

/// The id of something new.
pub(crate) fn new_id() -> Uuid {
    in_sequence()()
}

/// What a database or a function asks for the ids: the same count as
/// [`new_id`], so that none comes twice.
pub(crate) fn sequence() -> NewId {
    in_sequence()
}

#[test]
fn no_id_twice_whoever_gives_it() {
    let (one, other) = (sequence(), sequence());
    let made = [new_id(), one(), other(), one(), new_id()];
    assert!(made.windows(2).all(|w| w[0] < w[1]), "{made:?}");
    assert!(made.iter().all(|id| id.get_version_num() == 4), "{made:?}");
    // as with one at random, the text in capitals is another
    assert!(
        made.iter()
            .map(|id| id.to_string())
            .all(|id| id != id.to_uppercase()),
        "{made:?}"
    );
}

/// Never to be changed: what another version, or another device, made from
/// the same file is known by these.
#[test]
fn the_computed_ids_are_always_the_same() {
    use crate::ids::{
        dvw_competition, dvw_match, dvw_player, dvw_team, dvw_venue, event, legacy_match,
    };
    let team = uuid::uuid!("bbbbbbbb-0000-4000-8000-00000000000b");
    let day = chrono::NaiveDate::from_ymd_opt(2026, 11, 26).unwrap();
    let made = [
        dvw_team("cortona volley", 2026, "regional", "women", 0),
        dvw_team("cortona volley", 2026, "regional", "women", 1),
        dvw_player(team, 10, "anna rossi", 0),
        dvw_competition("serie c", 2026, 0),
        dvw_venue("palasport", 0),
        dvw_match(team, day, "arezzo", &[(25, 20), (23, 25)], 0),
        legacy_match(team, "20261126_arezzo"),
        event(team, 1, 0),
        event(team, 1, 1),
    ];
    assert_eq!(
        made.map(|id| id.to_string()),
        [
            "b4c43281-aee8-50c3-a5e8-edb9a0d09c7a",
            "dcb0d571-f15b-5fad-b45d-afe37a6748f0",
            "39ca108e-d0ce-5c78-9c96-bb536767db45",
            "2b9ae873-fa90-5c2f-a3f8-2a358277e3a3",
            "03a260eb-ed8b-5c70-aba2-6c47ec4fd4da",
            "ca9b976a-3a2e-5021-84dc-780f60bb7c32",
            "12ace159-81c8-556e-99c6-73581451eff8",
            "94988147-b31d-523f-b35f-39b9fae20939",
            "bbdf1d78-77a8-5249-966e-73a4a4d408ca"
        ]
    );
}

/// An id taken is never given: the next one is.
#[test]
fn the_first_free_id_is_given() {
    let make = |n: u32| Uuid::from_u128(u128::from(n));
    assert_eq!(crate::ids::first_free(|_| false, make), make(0));
    assert_eq!(crate::ids::first_free(|id| id < make(3), make), make(3));
}
