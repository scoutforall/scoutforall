//! What a released version does with the data of a newer one (`V17`: a
//! database and archives of the version to release, see the README): it
//! refuses them, never reads them, and leaves the database as it was.
#[cfg(test)]
mod tests {
    use crate::{
        db,
        errors::{AppError, IOError},
        localization::Language,
        providers::sqlite::{Database, archive},
    };
    use std::path::PathBuf;

    fn newer<T: std::fmt::Debug>(what: &str, r: Result<T, AppError>) {
        match r {
            Err(AppError::IO(IOError::DatabaseNewer { found, .. })) => {
                println!("{what}: refused, newer ({found})")
            }
            other => panic!("{what}: {other:?}"),
        }
    }

    #[test]
    #[ignore]
    fn refuses_the_data_of_v17() {
        let dir = PathBuf::from(std::env::var("V17").unwrap());
        let tmp = tempfile::tempdir().unwrap();
        let file = tmp.path().join("scout4all.db");
        std::fs::copy(dir.join("data/scout4all.db"), &file).unwrap();
        let before = std::fs::read(&file).unwrap();
        newer("database", db::open(&file));
        assert_eq!(std::fs::read(&file).unwrap(), before, "database changed");
        let wal = tmp.path().join("scout4all.db-wal");
        assert!(!wal.exists() || std::fs::metadata(&wal).unwrap().len() == 0, "a wal written");
        let language = Language::default();
        for name in ["match.zip", "team.zip", "training.zip", "whole.zip"] {
            let bytes = std::fs::read(dir.join(name)).unwrap();
            let db = Database::new(db::open_in_memory().unwrap());
            newer(&format!("{name} preview"), archive::preview(&bytes, &language));
            newer(&format!("{name} import"), archive::import(&db, &bytes, &language));
        }
    }
}
