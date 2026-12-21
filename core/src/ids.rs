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
