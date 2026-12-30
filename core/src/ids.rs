//! The core never makes an id at random by itself: the app gives it what to
//! ask ([`NewId`]), as it does for the time (`clock`). The database carries
//! it for its providers; the functions without a database take it as an
//! argument.

use {
    chrono::NaiveDate,
    std::sync::{
        Arc,
        atomic::{AtomicU32, Ordering},
    },
    uuid::{Builder, Uuid},
};

/// The id of something new, by the generator of the app.
pub type NewId = Arc<dyn Fn() -> Uuid + Send + Sync>;

/// The ids of the files of the videos (`video_file`) are made in this
/// namespace: never to be changed, or the same archive gives others.
const VIDEO_FILES: Uuid = uuid::uuid!("5b0c7a52-6a0e-4c0f-9d0b-3f1f5a1f0e14");

/// The namespaces of what an import makes, one for each kind of thing:
/// never to be changed either, or two devices with the same file, or the
/// same one imported again later, would make two things of one.
const DVW_TEAMS: Uuid = uuid::uuid!("ef962138-2489-494b-9b87-dc640f690d05");
const DVW_PLAYERS: Uuid = uuid::uuid!("13596f49-2fe9-453b-8c2a-13faf0cb5bc2");
const DVW_COMPETITIONS: Uuid = uuid::uuid!("2e6182cc-112f-458a-a718-991eefe5d028");
const DVW_VENUES: Uuid = uuid::uuid!("0b8ab263-7b77-4237-a4a3-19712e92b055");
const DVW_MATCHES: Uuid = uuid::uuid!("0804b951-67ff-4b61-bb75-931153e16bde");
const LEGACY_MATCHES: Uuid = uuid::uuid!("c08fc8df-a947-46ac-a10e-13a4be955b2e");
const EVENTS: Uuid = uuid::uuid!("fd9506a0-9c78-4fb5-876f-a87de922e9f6");

/// The parts one after another, none taken for a piece of the next.
fn computed(namespace: &Uuid, parts: &[&str]) -> Uuid {
    Uuid::new_v5(namespace, parts.join("\n").as_bytes())
}

/// The first of the ids `make` gives, counted from 0, that isn't `taken`:
/// what is here, or was, is never written over by an import.
pub fn first_free(taken: impl Fn(Uuid) -> bool, make: impl Fn(u32) -> Uuid) -> Uuid {
    (0..=u32::MAX)
        .map(&make)
        .find(|id| !taken(*id))
        .unwrap_or_else(|| make(0))
}

/// The id of the team a DataVolley file makes; its name as compared
/// (`dvw::import::normalized`), as in the ones below.
pub fn dvw_team(name: &str, year: u16, level: &str, gender: &str, attempt: u32) -> Uuid {
    computed(
        &DVW_TEAMS,
        &[name, &year.to_string(), level, gender, &attempt.to_string()],
    )
}

/// The id of the player a DataVolley file adds to the team.
pub fn dvw_player(team: Uuid, number: u8, name: &str, attempt: u32) -> Uuid {
    computed(
        &DVW_PLAYERS,
        &[
            &team.to_string(),
            &number.to_string(),
            name,
            &attempt.to_string(),
        ],
    )
}

/// The id of the competition a DataVolley file makes, of the season that
/// starts in `year`.
pub fn dvw_competition(name: &str, year: u16, attempt: u32) -> Uuid {
    computed(
        &DVW_COMPETITIONS,
        &[name, &year.to_string(), &attempt.to_string()],
    )
}

/// The id of the gym a DataVolley file makes.
pub fn dvw_venue(name: &str, attempt: u32) -> Uuid {
    computed(&DVW_VENUES, &[name, &attempt.to_string()])
}

/// The id of the match of a DataVolley file: of team A `team`, that day,
/// against `opponent` (its name in the file, normalized: here it may be
/// changed), with those scores of the sets.
pub fn dvw_match(
    team: Uuid,
    day: NaiveDate,
    opponent: &str,
    scores: &[(u8, u8)],
    attempt: u32,
) -> Uuid {
    let scores: Vec<String> = scores
        .iter()
        .map(|(us, them)| format!("{us}-{them}"))
        .collect();
    computed(
        &DVW_MATCHES,
        &[
            &team.to_string(),
            &day.to_string(),
            opponent,
            &scores.join(","),
            &attempt.to_string(),
        ],
    )
}

/// The id of a match of a version before the database, from where it was
/// (`domain::LegacyId`): the team and the id of its folder.
pub fn legacy_match(team: Uuid, id: &str) -> Uuid {
    computed(&LEGACY_MATCHES, &[&team.to_string(), id])
}

/// The id of the event an import makes, from its place in the set.
pub fn event(match_id: Uuid, set_number: u8, seq: u32) -> Uuid {
    computed(
        &EVENTS,
        &[
            &match_id.to_string(),
            &set_number.to_string(),
            &seq.to_string(),
        ],
    )
}

/// The id of the file of video that was at `position` (the integer of
/// before schema 14) in the match: always the same, so that an archive
/// imported twice, or on two devices, gives the same files. The id of the
/// match as it's written: one that isn't a UUID still migrates.
pub fn video_file(match_id: &str, position: i64) -> Uuid {
    Uuid::new_v5(
        &VIDEO_FILES,
        format!("{}/{position}", match_id.to_lowercase()).as_bytes(),
    )
}

/// The generator of the tests: the ids one after another, `00000001-…`,
/// `00000002-…`. One count for the whole process, whoever asks: two apps
/// open in the same test never give the same id to two things, which an
/// import from one to the other would take for one.
pub fn in_sequence() -> NewId {
    static LAST: AtomicU32 = AtomicU32::new(0);
    Arc::new(|| {
        let [a, b, c, d] = LAST
            .fetch_add(1, Ordering::Relaxed)
            .wrapping_add(1)
            .to_be_bytes();
        // version and variant as those of a random one; a letter at the end,
        // so that an id in capitals isn't the same text
        Builder::from_random_bytes([a, b, c, d, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0x0a]).into_uuid()
    })
}
