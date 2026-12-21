//! The ids of the new things: at random in the app, one after another in
//! the tests (`scout4all_core::ids::in_sequence`). As for the time
//! (`clock`), the core and the screens ask what they are given.

use scout4all_core::ids::NewId;
use std::sync::Arc;
use uuid::Uuid;

/// The generator of the app: at random (UUID v4), so that two devices
/// never give the same id.
// the only place that makes one at random (the lint denies it everywhere
// else, see clippy.toml)
#[allow(clippy::disallowed_methods)]
pub fn random() -> NewId {
    Arc::new(Uuid::new_v4)
}
