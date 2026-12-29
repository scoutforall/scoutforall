//! The core never makes an id at random by itself: the app gives it what to
//! ask ([`NewId`]), as it does for the time (`clock`). The database carries
//! it for its providers; the functions without a database take it as an
//! argument.

use {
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
