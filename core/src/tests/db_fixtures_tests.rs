//! The databases and the archives of the released versions with the
//! database (`fixtures/db`, see its README): every database migrates to
//! this version keeping every row as it was, with the schema of a new one;
//! every match replays to the scores its version read; every archive, the
//! whole one too, imports and replays the same (TODO/024).

#[cfg(test)]
mod tests {
    use crate::tests::{ids::sequence, video_sql::place};
    use crate::{
        db,
        localization::Language,
        providers::{
            match_reader::MatchReader,
            sqlite::{
                Database,
                archive::{self, Kind},
                matches::SqliteMatchReader,
                sets::SqliteSetReader,
                teams::read_team,
                whole_archive,
            },
        },
        storage::{fs::FsStore, layout},
    };
    use rusqlite::{Connection, OpenFlags, types::Value};
    use serde_json::{Value as Json, json};
    use std::{
        collections::BTreeMap,
        path::{Path, PathBuf},
    };
    use tempfile::TempDir;
    use uuid::Uuid;

    /// The released versions where the schema or the data saved changed,
    /// and the schema each one writes.
    const VERSIONS: [(&str, i64); 9] = [
        ("v1.0.0", 1),
        ("v1.1.0", 4),
        ("v1.2.0", 6),
        ("v1.3.0", 7),
        ("v1.4.1", 9),
        ("v1.5.0", 9),
        ("v1.6.1", 11),
        ("v1.12.0", 12),
        ("v1.13.0", 13),
    ];

    fn fixtures(version: &str) -> PathBuf {
        Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("src/tests/fixtures/db")
            .join(version)
    }

    /// The points of each set of each match, A and B when both sides are
    /// scouted, as the version read them back (`expected.json`).
    fn expected(version: &str) -> BTreeMap<String, Json> {
        let file = std::fs::read(fixtures(version).join("expected.json")).unwrap();
        serde_json::from_slice(&file).unwrap()
    }

    /// The database of the version, copied: the fixture stays as it is.
    fn copied(version: &str) -> (TempDir, PathBuf) {
        let dir = TempDir::new().unwrap();
        let file = dir.path().join(layout::DATABASE);
        std::fs::copy(fixtures(version).join("data").join(layout::DATABASE), &file).unwrap();
        (dir, file)
    }

    /// Every row of every table, by the columns it has, in order.
    type Dump = BTreeMap<String, (Vec<String>, Vec<Vec<Value>>)>;

    fn dump(db: &Connection) -> Dump {
        let tables: Vec<String> = db
            .prepare("SELECT name FROM sqlite_schema WHERE type = 'table' AND name NOT LIKE 'sqlite_%' ORDER BY name")
            .unwrap()
            .query_map([], |row| row.get(0))
            .unwrap()
            .collect::<Result<_, _>>()
            .unwrap();
        tables
            .into_iter()
            .map(|table| {
                let columns = columns(db, &table);
                let rows = rows(db, &table, &columns);
                (table, (columns, rows))
            })
            .collect()
    }

    fn columns(db: &Connection, table: &str) -> Vec<String> {
        db.prepare(&format!(
            "SELECT name FROM pragma_table_info('{table}') ORDER BY cid"
        ))
        .unwrap()
        .query_map([], |row| row.get(0))
        .unwrap()
        .collect::<Result<_, _>>()
        .unwrap()
    }

    fn rows(db: &Connection, table: &str, columns: &[String]) -> Vec<Vec<Value>> {
        let list = columns.join(", ");
        let order = (1..=columns.len())
            .map(|n| n.to_string())
            .collect::<Vec<_>>()
            .join(", ");
        let mut statement = db
            .prepare(&format!("SELECT {list} FROM {table} ORDER BY {order}"))
            .unwrap();
        statement
            .query_map([], |row| {
                (0..columns.len()).map(|i| row.get::<_, Value>(i)).collect()
            })
            .unwrap()
            .collect::<Result<_, _>>()
            .unwrap()
    }

    /// What a table is: its columns (name, type, not null, default,
    /// primary key), its foreign keys and its indexes.
    fn shape(db: &Connection) -> BTreeMap<String, Vec<Vec<Value>>> {
        let tables: Vec<String> = db
            .prepare("SELECT name FROM sqlite_schema WHERE type = 'table' ORDER BY name")
            .unwrap()
            .query_map([], |row| row.get(0))
            .unwrap()
            .collect::<Result<_, _>>()
            .unwrap();
        let query = |sql: String| -> Vec<Vec<Value>> {
            let mut statement = db.prepare(&sql).unwrap();
            let n = statement.column_count();
            statement
                .query_map([], |row| (0..n).map(|i| row.get::<_, Value>(i)).collect())
                .unwrap()
                .collect::<Result<_, _>>()
                .unwrap()
        };
        tables
            .into_iter()
            .flat_map(|t| {
                [
                    (
                        format!("{t} columns"),
                        query(format!(
                            "SELECT name, type, \"notnull\", dflt_value, pk FROM pragma_table_info('{t}') ORDER BY name"
                        )),
                    ),
                    (
                        format!("{t} foreign keys"),
                        query(format!(
                            "SELECT \"table\", \"from\", \"to\", on_update, on_delete FROM pragma_foreign_key_list('{t}') ORDER BY 1, 2"
                        )),
                    ),
                    (
                        format!("{t} indexes"),
                        query(format!(
                            "SELECT \"unique\", origin, partial, (SELECT group_concat(name) FROM pragma_index_info(il.name)) FROM pragma_index_list('{t}') AS il ORDER BY 4, 1, 2"
                        )),
                    ),
                ]
            })
            .collect()
    }

    /// The rows of before as schema 14 has them: no place for the members,
    /// the places of the activities and of the files as texts in the same
    /// order, the paths of the files apart.
    fn as_of_14(before: Dump) -> Dump {
        let places = |value: &Value| match value {
            Value::Integer(n) => Value::Text(place(*n)),
            other => other.clone(),
        };
        before
            .into_iter()
            .map(|(table, (columns, rows))| {
                let gone = match table.as_str() {
                    "team_members" => "position",
                    "match_video_files" => "path",
                    _ => "",
                };
                let texts = matches!(table.as_str(), "training_activities" | "match_video_files");
                let mut rows: Vec<Vec<Value>> = rows
                    .into_iter()
                    .map(|row| {
                        columns
                            .iter()
                            .zip(row)
                            .filter(|(column, _)| *column != gone)
                            .map(|(column, value)| match texts && column == "position" {
                                true => places(&value),
                                false => value,
                            })
                            .collect()
                    })
                    .collect();
                rows.sort_by_cached_key(|row| format!("{row:?}"));
                let columns = columns.into_iter().filter(|c| c != gone).collect();
                (table, (columns, rows))
            })
            .collect()
    }

    /// The files of the videos by match, in their order: path and name.
    fn paths(db: &Connection, sql: &str) -> Vec<(String, String)> {
        db.prepare(sql)
            .unwrap()
            .query_map([], |row| Ok((row.get(0)?, row.get(1)?)))
            .unwrap()
            .collect::<Result<_, _>>()
            .unwrap()
    }

    /// The database of every version opens in this one: migrated in place,
    /// every row of before still there with the same values (`as_of_14`),
    /// the columns added empty, the ids of the files the same as those of
    /// its whole archive imported, every match of this device, the schema the same as a new database's.
    #[test]
    fn every_database_migrates_keeping_its_rows() {
        let mut new_one = Connection::open_in_memory().unwrap();
        db::migrate(&mut new_one, db::MIGRATIONS).unwrap();
        let fresh_shape = shape(&new_one);
        for (version, schema) in VERSIONS {
            let (_dir, file) = copied(version);
            let films;
            let before = {
                let old =
                    Connection::open_with_flags(&file, OpenFlags::SQLITE_OPEN_READ_ONLY).unwrap();
                assert_eq!(db::user_version(&old).unwrap(), schema, "{version}");
                films = paths(
                    &old,
                    "SELECT match_id, path FROM match_video_files ORDER BY match_id, position",
                );
                as_of_14(dump(&old))
            };
            assert!(
                before
                    .get("events")
                    .is_some_and(|(_, rows)| !rows.is_empty()),
                "{version}: no events"
            );
            let migrated = db::open(&file).unwrap();
            assert_eq!(
                db::user_version(&migrated).unwrap(),
                db::schema_version(),
                "{version}"
            );
            let after = dump(&migrated);
            for (table, (columns, rows)) in &before {
                let (now_columns, _) = after
                    .get(table)
                    .unwrap_or_else(|| panic!("{version}: table {table} gone"));
                assert!(
                    columns.iter().all(|c| now_columns.contains(c)),
                    "{version}: a column of {table} gone"
                );
                let mut now = self::rows(&migrated, table, columns);
                now.sort_by_cached_key(|row| format!("{row:?}"));
                assert_eq!(&now, rows, "{version}: the rows of {table}");
                // the columns added are empty on the rows of before
                for added in now_columns
                    .iter()
                    .filter(|c| !columns.contains(c) && c.as_str() != "id")
                {
                    let filled: i64 = migrated
                        .query_row(
                            &format!("SELECT count(*) FROM {table} WHERE {added} IS NOT NULL"),
                            [],
                            |row| row.get(0),
                        )
                        .unwrap();
                    let default: Option<String> = migrated
                        .query_row(
                            &format!(
                                "SELECT dflt_value FROM pragma_table_info('{table}') WHERE name = '{added}'"
                            ),
                            [],
                            |row| row.get(0),
                        )
                        .unwrap();
                    if default.is_none() {
                        assert_eq!(filled, 0, "{version}: {table}.{added} filled");
                    }
                }
            }
            assert_eq!(
                paths(
                    &migrated,
                    "SELECT f.match_id, p.path FROM match_video_files f
                     JOIN match_video_paths p ON p.file_id = f.id
                     ORDER BY f.match_id, f.position"
                ),
                films,
                "{version}: the files of the videos"
            );
            let not_here: i64 = migrated
                .query_row(
                    "SELECT count(*) FROM matches WHERE id NOT IN
                         (SELECT match_id FROM matches_born_here)",
                    [],
                    |row| row.get(0),
                )
                .unwrap();
            assert_eq!(not_here, 0, "{version}: matches not of this device");
            assert_eq!(shape(&migrated), fresh_shape, "{version}: the schema");
            let check: String = migrated
                .query_row("PRAGMA integrity_check", [], |row| row.get(0))
                .unwrap();
            assert_eq!(check, "ok", "{version}");
            let broken: i64 = migrated
                .query_row("SELECT count(*) FROM pragma_foreign_key_check", [], |row| {
                    row.get(0)
                })
                .unwrap();
            assert_eq!(broken, 0, "{version}: foreign keys");
        }
    }

    /// The points of every match of `expected` in `db` that it holds, as
    /// this version reads them.
    async fn scores(db: &Database, expected: &BTreeMap<String, Json>) -> BTreeMap<String, Json> {
        let language = Language::default();
        let matches = SqliteMatchReader::new(db.clone(), language.clone());
        let sets = SqliteSetReader::new(db.clone(), language);
        let mut scores = BTreeMap::new();
        for id in expected.keys() {
            let team: Option<String> = db
                .read(|tx| {
                    Ok(tx
                        .query_row(
                            "SELECT team_a FROM matches WHERE id = ?1 AND deleted = 0",
                            [id],
                            |row| row.get(0),
                        )
                        .ok())
                })
                .unwrap();
            let Some(team) = team else { continue };
            let team_id: Uuid = team.parse().unwrap();
            let team = db.read(|tx| read_team(tx, &team_id)).unwrap();
            let m = matches.read_single(&team, id).await.unwrap();
            assert_eq!(m.replay_issue(), None, "{id}");
            let points: Vec<Json> = sets
                .read_sides(&m)
                .unwrap()
                .iter()
                .map(|s| {
                    json!({
                        "a": [s.a.score_us, s.a.score_them],
                        "b": s.b.as_ref().map(|b| json!([b.score_us, b.score_them])),
                    })
                })
                .collect();
            scores.insert(id.clone(), Json::from(points));
        }
        scores
    }

    /// Every match of every database replays to the points its version
    /// read, and the lists of every team read every match.
    #[tokio::test]
    async fn every_match_of_a_database_replays_as_its_version_read_it() {
        for (version, _) in VERSIONS {
            let (_dir, file) = copied(version);
            let db = Database::new(
                db::open(&file).unwrap(),
                sequence(),
                crate::tests::clock::utc_now(),
            );
            let expected = expected(version);
            assert_eq!(scores(&db, &expected).await, expected, "{version}");
            let teams: Vec<String> = db
                .read(|tx| {
                    let mut statement = tx
                        .prepare("SELECT id FROM teams WHERE deleted = 0")
                        .map_err(crate::providers::sqlite::sqlite)?;
                    let ids = statement
                        .query_map([], |row| row.get(0))
                        .and_then(|rows| rows.collect())
                        .map_err(crate::providers::sqlite::sqlite)?;
                    Ok(ids)
                })
                .unwrap();
            let reader = SqliteMatchReader::new(db.clone(), Language::default());
            for id in teams {
                let team = db.read(|tx| read_team(tx, &id.parse().unwrap())).unwrap();
                for listed in reader.read_summaries(&team).await.unwrap() {
                    listed.unwrap_or_else(|e| panic!("{version} {}: {e:?}", team.name));
                }
            }
        }
    }

    /// The archives of the version, by file name.
    fn archives(version: &str) -> BTreeMap<String, Vec<u8>> {
        std::fs::read_dir(fixtures(version).join("export"))
            .unwrap()
            .map(|entry| {
                let entry = entry.unwrap();
                (
                    entry.file_name().to_string_lossy().to_string(),
                    std::fs::read(entry.path()).unwrap(),
                )
            })
            .collect()
    }

    /// Every archive of every version imports into a new database (the
    /// training after the archive of its team) and its matches replay to
    /// the points of their version.
    #[tokio::test]
    async fn every_archive_imports_and_replays_as_its_version_read_it() {
        let language = Language::default();
        for (version, _) in VERSIONS {
            let expected = expected(version);
            let archives = archives(version);
            for (name, bytes) in archives
                .iter()
                .filter(|(name, _)| name.as_str() != "whole.zip")
            {
                let db = Database::new(
                    db::open_in_memory().unwrap(),
                    sequence(),
                    crate::tests::clock::utc_now(),
                );
                if let Some(team) = name.strip_prefix("training_") {
                    let of_team = archives
                        .get(&format!("team_{team}"))
                        .unwrap_or_else(|| panic!("{version}: no team for {name}"));
                    archive::import(&db, of_team, &language).unwrap();
                }
                let imported = archive::import(&db, bytes, &language)
                    .unwrap_or_else(|e| panic!("{version} {name}: {e:?}"));
                match name.split('_').next() {
                    Some("match") => assert_eq!(imported.kind, Kind::Match, "{name}"),
                    _ => assert_eq!(imported.kind, Kind::Team, "{name}"),
                }
                let scores = scores(&db, &expected).await;
                assert!(
                    scores.iter().all(|(id, s)| expected.get(id) == Some(s)),
                    "{version} {name}: {scores:?}"
                );
                if name.starts_with("match_") {
                    assert_eq!(scores.len(), 1, "{version} {name}");
                }
            }
        }
    }

    /// The archives of a version imported into its own database, migrated:
    /// what they hold is here already, so nothing changes (the persons, the
    /// teams, the training found the same, not "kept local"), the matches
    /// of a team are counted as here and the archive of a match is refused.
    #[tokio::test]
    async fn every_archive_imported_into_its_own_database_changes_nothing() {
        let language = Language::default();
        for (version, _) in VERSIONS {
            let (_dir, file) = copied(version);
            let db = Database::new(
                db::open(&file).unwrap(),
                sequence(),
                crate::tests::clock::utc_now(),
            );
            let before = db.read(|tx| Ok(dump(tx))).unwrap();
            for (name, bytes) in archives(version)
                .iter()
                .filter(|(name, _)| name.as_str() != "whole.zip")
            {
                let imported = archive::import(&db, bytes, &language);
                match name.split('_').next() {
                    Some("match") => assert!(imported.is_err(), "{version} {name}: {imported:?}"),
                    _ => {
                        let imported =
                            imported.unwrap_or_else(|e| panic!("{version} {name}: {e:?}"));
                        let kept_local = [
                            imported.persons,
                            imported.teams,
                            imported.members,
                            imported.competitions,
                            imported.training.cycles,
                            imported.training.sessions,
                        ]
                        .iter()
                        .map(|m| m.added + m.kept_local)
                        .sum::<usize>();
                        assert_eq!(kept_local, 0, "{version} {name}: {imported:?}");
                        assert_eq!(imported.matches, 0, "{version} {name}");
                    }
                }
            }
            let after = db.read(|tx| Ok(dump(tx))).unwrap();
            for (table, rows) in &before {
                assert_eq!(after.get(table), Some(rows), "{version}: {table}");
            }
        }
    }

    /// The whole archive (from v1.6) imports as a new archive with every
    /// match, which replays to the points of its version.
    #[tokio::test]
    async fn every_whole_archive_imports_with_every_match() {
        for (version, _) in VERSIONS {
            let Some(bytes) = archives(version).remove("whole.zip") else {
                continue;
            };
            let data = TempDir::new().unwrap();
            let store = FsStore::new(data.path());
            let made = whole_archive::import(
                &store,
                data.path(),
                &bytes,
                version,
                &Language::default(),
                &sequence(),
            )
            .await
            .unwrap_or_else(|e| panic!("{version}: {e:?}"));
            let folder = data.path().join(layout::archive_folder(&made.id));
            let db = Database::new(
                db::open(&folder.join(layout::DATABASE)).unwrap(),
                sequence(),
                crate::tests::clock::utc_now(),
            );
            let expected = expected(version);
            assert_eq!(scores(&db, &expected).await, expected, "{version}");
            // no match of a file is of this device; its files of video have
            // the ids of the database they came from
            let (_dir, file) = copied(version);
            let source = db::open(&file).unwrap();
            let ids = "SELECT id, match_id FROM match_video_files ORDER BY id";
            let (born, files) = db
                .read(|tx| {
                    let born: i64 = tx
                        .query_row("SELECT count(*) FROM matches_born_here", [], |r| r.get(0))
                        .unwrap();
                    Ok((born, paths(tx, ids)))
                })
                .unwrap();
            assert_eq!(born, 0, "{version}");
            assert!(!files.is_empty(), "{version}");
            assert_eq!(files, paths(&source, ids), "{version}");
        }
    }
}
