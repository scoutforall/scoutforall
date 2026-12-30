use crate::{analytics::queue::UploadQueue, errors::AppError};
use async_trait::async_trait;
use uuid::Uuid;

#[async_trait]
pub trait QueueWriter {
    async fn save(&self, queue: &UploadQueue) -> Result<(), AppError>;

    /// Takes the match out of the queue only if it's gone: removed, or no
    /// more of `team_id`; whether it did. One that can't be read for now
    /// (its team removed, which may come back) stays.
    async fn drop_gone(&self, team_id: &Uuid, match_id: &str) -> Result<bool, AppError>;
}
