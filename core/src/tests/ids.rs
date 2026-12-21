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
