//! The tables ready to be synced (TODO/000, phase 1, schema 14): the places
//! of the lists, the ids of the files of the videos, the rows marked
//! removed, the numbers of a roster, the matches of this device.

#[cfg(test)]
mod tests {
    use crate::{
        constants::DEFAULT_MAX_SUBSTITUTIONS,
        db::{self, MIGRATIONS},
        domain::sql::Sql,
        ids,
        localization::Language,
        match_form::{MatchInput, Opponent, RosterNumber},
        places::{place, places_after},
        providers::{
            match_reader::MatchReader,
            match_writer::MatchWriter,
            set_writer::SetWriter,
            sqlite::{
                Database,
                archive::{Contacts, Subject, export, import},
                sqlite,
                video::SqliteVideoProfiles,
                whole_archive,
            },
            team_writer::{TeamInput, TeamWriter},
        },
        shapes::{
            enums::{EvalEnum, EventTypeEnum, RoleEnum, TeamSideEnum},
            r#match::MatchEntry,
            player::PlayerEntry,
            set::SetEntry,
            snapshot::EventEntry,
            team::TeamEntry,
        },
        tests::{Sqlite, clock, ids::new_id, video_sql},
        video::{StoredProfile, VideoFile, VideoProfile, VideoProfiles},
        zipped::{unzip, zip_files},
    };
    use chrono::{DateTime, FixedOffset};
    use rusqlite::{Connection, params};
    use serde_json::{Map, Value as Json};
    use std::path::Path;
    use uuid::Uuid;

    fn uuid(text: &str) -> Uuid {
        Uuid::parse_str(text).unwrap()
    }

    // the places

    /// Four ids of version 4 that, without the `8` at the end, give a place
    /// that is another one followed by `00`, with nothing between the two.
    #[test]
    fn no_place_is_another_one_followed_by_zeros() {
        let [lo, hi, a] = [
            "70000000-0000-4000-8000-000000000001",
            "7fffffff-ffff-4fff-8fff-ffffffffffff",
            "77777777-7777-4747-8787-777777777777",
        ]
        .map(|id| place(None, None, &uuid(id)));
        let b = place(
            Some(&lo),
            Some(&hi),
            &uuid("77777777-7747-4787-8777-777777777700"),
        );
        assert!(b.starts_with(a.trim_end_matches('8')), "{a} {b}");
        let (left, right) = if a < b { (a, b) } else { (b, a) };
        let middle = place(
            Some(&left),
            Some(&right),
            &uuid("11111111-1111-4111-8111-111111111111"),
        );
        assert!(left < middle && middle < right, "{left} {middle} {right}");
    }

    /// xorshift64*: the same choices every run.
    fn random(state: &mut u64) -> u64 {
        *state ^= *state >> 12;
        *state ^= *state << 25;
        *state ^= *state >> 27;
        state.wrapping_mul(0x2545_F491_4F6C_DD1D)
    }

    fn below(state: &mut u64, n: usize) -> usize {
        usize::try_from(random(state) % u64::try_from(n).unwrap()).unwrap()
    }

    /// Two devices apart add at the same point, then a third element goes
    /// between the two, wherever it is in the list and whatever the list
    /// was migrated from; the database takes every place made.
    #[test]
    fn between_two_places_there_is_always_another() {
        let db = db::open_in_memory().unwrap();
        db.execute_batch(
            "INSERT INTO teams (id, name, year)
                 VALUES ('aaaaaaaa-0000-4000-8000-000000000001', 'A', 2026);
             INSERT INTO training_sessions (id, team_id, start_local, duration_min)
                 VALUES ('bbbbbbbb-0000-4000-8000-000000000001',
                         'aaaaaaaa-0000-4000-8000-000000000001', '2026-11-26T18:00', 90);",
        )
        .unwrap();
        let mut state = 7;
        let id = |state: &mut u64| {
            let (high, low) = (random(state), random(state));
            uuid::Builder::from_random_bytes(
                ((u128::from(high) << 64) | u128::from(low)).to_be_bytes(),
            )
            .into_uuid()
        };
        for trial in 0..40 {
            let mut list: Vec<String> = (0..trial % 5).map(video_sql::place).collect();
            for _ in 0..60 {
                let at = below(&mut state, list.len() + 1);
                let (before, after) = (
                    at.checked_sub(1).and_then(|i| list.get(i)).cloned(),
                    list.get(at).cloned(),
                );
                let mut two = [id(&mut state), id(&mut state)]
                    .map(|id| place(before.as_deref(), after.as_deref(), &id));
                two.sort();
                let [low, high] = two;
                let middle = place(Some(&low), Some(&high), &id(&mut state));
                list.splice(at..at, [low, middle, high]);
                assert!(list.windows(2).all(|w| w[0] < w[1]), "{trial}: {list:?}");
            }
            for position in &list {
                // made: with the id of its row
                let row = match position.len() {
                    20 => id(&mut state),
                    n => uuid(&position[n - 33..n - 1]),
                };
                db.execute(
                    "INSERT INTO training_activities (id, session_id, position, name)
                     VALUES (?1, 'bbbbbbbb-0000-4000-8000-000000000001', ?2, 'x')",
                    params![row.to_string(), position],
                )
                .unwrap_or_else(|e| panic!("{position}: {e}"));
            }
        }
    }

    #[test]
    fn a_place_is_total() {
        let id = new_id();
        // the same place on both sides, or the two inverted: after the first
        let one = video_sql::place(1);
        for after in [video_sql::place(1), video_sql::place(0)] {
            assert!(place(Some(&one), Some(&after), &id) > one);
        }
        let ids: Vec<Uuid> = (0..100).map(|_| new_id()).collect();
        let places = places_after(Some(&one), &ids);
        assert!(places[0] > one);
        assert!(places.windows(2).all(|w| w[0] < w[1]));
    }

    /// Only the two forms, the made one with the id of its row.
    #[test]
    fn the_database_takes_no_other_place() {
        let db = Sqlite::new().db;
        db.read(|tx| {
            crate::tests::synced_rows_tests::allow_deletes(tx);
            Ok(())
        })
        .unwrap();
        let id = "cccccccc-0000-4000-8000-000000000001";
        assert!(try_sql(
            &db,
            "INSERT INTO teams (id, name, year)
                 VALUES ('aaaaaaaa-0000-4000-8000-000000000001', 'A', 2026);
             INSERT INTO training_sessions (id, team_id, start_local, duration_min)
                 VALUES ('bbbbbbbb-0000-4000-8000-000000000001',
                         'aaaaaaaa-0000-4000-8000-000000000001', '2026-11-26T18:00', 90);",
        ));
        let insert = |position: &str| {
            format!(
                "INSERT INTO training_activities (id, session_id, position, name)
                 VALUES ('{id}', 'bbbbbbbb-0000-4000-8000-000000000001', {position}, 'x')"
            )
        };
        let own = place(None, None, &uuid(id));
        let of_another = place(None, None, &new_id());
        let migrated = video_sql::place(3);
        for wrong in [
            format!("'{}'", "f".repeat(34)),
            format!("'{migrated}' || char(0) || 'X'"),
            format!("'{own}' || char(0) || 'X'"),
            format!("'{own}0'"),
            // no digit before the id
            format!("'{}8'", uuid(id).simple()),
            format!("'{of_another}'"),
            "''".to_string(),
        ] {
            assert!(!try_sql(&db, &insert(&wrong)), "{wrong}");
        }
        for right in [own, migrated] {
            assert!(try_sql(&db, &insert(&format!("'{right}'"))), "{right}");
            assert!(try_sql(&db, "DELETE FROM training_activities"));
        }
    }

    // the ids

    /// Written here, never to be changed: the archives of before must give
    /// the same ids forever.
    #[test]
    fn the_id_of_a_file_of_before_never_changes() {
        let id = "dddddddd-0000-4000-8000-000000000004";
        let first = ids::video_file(id, 0);
        assert_eq!(first.get_version_num(), 5);
        assert_eq!(first, ids::video_file(&id.to_uppercase(), 0));
        assert_eq!(
            [first, ids::video_file(id, 1), ids::video_file(id, 100_000)].map(|id| id.to_string()),
            VIDEO_FILE_IDS
        );
    }

    const VIDEO_FILE_IDS: [&str; 3] = [
        "848e1496-ea49-590f-a516-53571f382258",
        "81cb6620-42dc-54ff-9df4-db53687e2697",
        "24e0e561-fa89-5540-b591-883701ca481f",
    ];

    // the migration

    const OLD_MATCH: &str = "dddddddd-0000-4000-8000-000000000004";

    /// A database of v13 with places far apart, a file with an empty path,
    /// a match whose id isn't a UUID.
    fn of_v13(path: &Path) {
        let odd = "not a uuid, but of thirty-six chars!";
        assert_eq!(odd.len(), 36);
        db::open_with(path, &MIGRATIONS[..13])
            .unwrap()
            .execute_batch(&format!(
                "INSERT INTO teams (id, name, year)
                     VALUES ('aaaaaaaa-0000-4000-8000-000000000001', 'A', 2026);
                 INSERT INTO training_sessions (id, team_id, start_local, duration_min)
                     VALUES ('bbbbbbbb-0000-4000-8000-000000000001',
                             'aaaaaaaa-0000-4000-8000-000000000001', '2026-11-26T18:00', 90);
                 INSERT INTO training_activities (id, session_id, position, name, deleted) VALUES
                     ('cccccccc-0000-4000-8000-000000000001',
                      'bbbbbbbb-0000-4000-8000-000000000001', 65535, 'last', 0),
                     ('cccccccc-0000-4000-8000-000000000002',
                      'bbbbbbbb-0000-4000-8000-000000000001', 9, 'second', 1),
                     ('cccccccc-0000-4000-8000-000000000003',
                      'bbbbbbbb-0000-4000-8000-000000000001', 10, 'third', 0),
                     ('cccccccc-0000-4000-8000-000000000004',
                      'bbbbbbbb-0000-4000-8000-000000000001', 0, 'first', 0);
                 INSERT INTO matches (id, team_a, team_b_name, start, max_substitutions, deleted)
                     VALUES ('{OLD_MATCH}', 'aaaaaaaa-0000-4000-8000-000000000001', 'X',
                             '2026-11-26T12:00:00Z', 6, 0),
                            ('{odd}', 'aaaaaaaa-0000-4000-8000-000000000001', 'X',
                             '2026-11-26T12:00:00Z', 6, 1);
                 INSERT INTO match_videos (match_id) VALUES ('{OLD_MATCH}'), ('{odd}');
                 INSERT INTO match_video_files (match_id, position, path) VALUES
                     ('{OLD_MATCH}', 100000, 'last.mp4'), ('{OLD_MATCH}', 65535, 'second.mp4'),
                     ('{OLD_MATCH}', 0, ''), ('{odd}', 0, 'odd.mp4');"
            ))
            .unwrap();
    }

    fn column(db: &Connection, sql: &str) -> Vec<String> {
        db.prepare(sql)
            .unwrap()
            .query_map([], |row| row.get(0))
            .unwrap()
            .collect::<Result<_, _>>()
            .unwrap()
    }

    #[test]
    fn the_lists_keep_their_order() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("data.sqlite");
        of_v13(&path);
        let db = db::open(&path).unwrap();
        assert_eq!(
            column(
                &db,
                "SELECT name FROM training_activities ORDER BY position"
            ),
            ["first", "second", "third", "last"]
        );
        assert_eq!(
            column(
                &db,
                &format!(
                    "SELECT coalesce(p.path, '-') FROM match_video_files f
                     LEFT JOIN match_video_paths p ON p.file_id = f.id
                     WHERE f.match_id = '{OLD_MATCH}' ORDER BY f.position"
                )
            ),
            ["-", "second.mp4", "last.mp4"]
        );
        assert_eq!(
            column(&db, "SELECT match_id FROM matches_born_here").len(),
            2
        );
    }

    /// A migration that stops halfway leaves the database of before, which
    /// migrates the next time.
    #[test]
    fn a_migration_that_fails_changes_nothing() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("data.sqlite");
        of_v13(&path);
        let everything = |db: &Connection| {
            let tables = column(
                db,
                "SELECT name FROM sqlite_schema WHERE type = 'table' ORDER BY name",
            );
            let schema = column(
                db,
                "SELECT coalesce(sql, name) FROM sqlite_schema ORDER BY type, name",
            );
            let counts: Vec<i64> = tables
                .iter()
                .map(|t| {
                    db.query_row(&format!("SELECT count(*) FROM {t}"), [], |r| r.get(0))
                        .unwrap()
                })
                .collect();
            (db::user_version(db).unwrap(), schema, counts)
        };
        let before = everything(&Connection::open(&path).unwrap());
        let last = MIGRATIONS[13];
        // after the tables made again, before the last ones
        let halfway = last.replace(
            "CREATE TABLE matches_born_here",
            "INSERT INTO nowhere VALUES (1); CREATE TABLE matches_born_here",
        );
        assert_ne!(halfway, last);
        let broken = [&MIGRATIONS[..13], &[halfway.as_str()]].concat();
        assert!(db::open_with(&path, &broken).is_err());
        assert_eq!(everything(&Connection::open(&path).unwrap()), before);
        assert_eq!(db::user_version(&db::open(&path).unwrap()).unwrap(), 14);
    }

    // the rows

    fn date() -> DateTime<FixedOffset> {
        DateTime::parse_from_rfc3339("2026-11-14T18:00:00+01:00").unwrap()
    }

    async fn team(p: &Sqlite, name: &str) -> TeamEntry {
        let players = (1..=8)
            .map(|n| PlayerEntry {
                name: format!("{name} {n}"),
                number: n,
                role: Some(match n {
                    7 => RoleEnum::Libero,
                    1 => RoleEnum::Setter,
                    _ => RoleEnum::OutsideHitter,
                }),
                ..PlayerEntry::new(new_id())
            })
            .collect();
        p.team_writer
            .save(TeamInput::New {
                id: None,
                name: name.into(),
                year: 2026,
                classification: None,
                gender: None,
                country: None,
                players,
            })
            .await
            .unwrap()
    }

    fn input(team: &TeamEntry, opponent: Opponent) -> MatchInput {
        MatchInput {
            opponent,
            ..MatchInput::against(
                "",
                date(),
                true,
                DEFAULT_MAX_SUBSTITUTIONS,
                "",
                team.players.iter().map(|p| p.id).collect(),
            )
        }
    }

    /// A match against another team, on both sides.
    async fn match_of(p: &Sqlite) -> (TeamEntry, TeamEntry, MatchEntry) {
        let (a, b) = (team(p, "A").await, team(p, "B").await);
        let m = p
            .match_writer
            .create(&a, input(&a, Opponent::Team(b.id)))
            .await
            .unwrap();
        (a, b, m)
    }

    fn serve(team: &TeamEntry) -> EventEntry {
        EventEntry {
            timestamp: clock::now(),
            event_type: EventTypeEnum::S,
            player: Some(team.players[0].id),
            eval: Some(EvalEnum::Perfect),
            target_player: None,
            technique: None,
            flags: Default::default(),
            attack: Default::default(),
        }
    }

    async fn scout(p: &Sqlite, team: &TeamEntry, m: &MatchEntry) -> SetEntry {
        let ids: Vec<Uuid> = team.players.iter().map(|p| p.id).collect();
        p.set_writer
            .create(
                m,
                1,
                TeamSideEnum::Us,
                ids[..6].try_into().unwrap(),
                ids[6],
                None,
                ids[0],
                vec![serve(team)],
            )
            .await
            .unwrap()
    }

    fn numbers(team: &TeamEntry, number: impl Fn(u8) -> u8) -> Vec<RosterNumber> {
        team.players
            .iter()
            .map(|p| RosterNumber {
                player: p.id,
                number: number(p.number),
                role: p.role,
            })
            .collect()
    }

    fn count(db: &Database, sql: &str) -> i64 {
        db.read(|tx| tx.query_row(sql, [], |r| r.get(0)).map_err(sqlite))
            .unwrap()
    }

    fn try_sql(db: &Database, sql: &str) -> bool {
        db.write(|tx| tx.execute_batch(sql).map_err(sqlite)).is_ok()
    }

    /// Two players swap their numbers, three turn theirs; the same number
    /// twice is refused, in the match and in the roster of B, and nothing
    /// changes. The two teams may have the same numbers.
    #[tokio::test]
    async fn the_numbers_of_a_roster_are_unique_in_the_code() {
        let p = Sqlite::new();
        let (a, b, m) = match_of(&p).await;
        let swap = |n: u8| match n {
            1 => 2,
            2 => 1,
            n => n,
        };
        let turn = |n: u8| match n {
            1 => 2,
            2 => 3,
            3 => 1,
            n => n,
        };
        let twice = |n: u8| match n {
            2 => 1,
            n => n,
        };
        let sum = "SELECT sum(number * number * length(team_id)) FROM match_roster";
        for valid in [&swap as &dyn Fn(u8) -> u8, &turn] {
            p.match_writer
                .save_roster_of_b(&m, &numbers(&b, valid))
                .await
                .unwrap();
            let with = MatchInput {
                numbers: numbers(&a, valid),
                ..input(&a, Opponent::Team(b.id))
            };
            p.match_writer.update(&m, with).await.unwrap();
        }
        let of = |p: &Sqlite, n: u8, id: Uuid| {
            count(
                &p.db,
                &format!(
                    "SELECT count(*) FROM match_roster WHERE number = {n} AND person_id = '{id}'"
                ),
            )
        };
        assert_eq!(of(&p, 2, a.players[0].id), 1);
        assert_eq!(of(&p, 2, b.players[0].id), 1);
        let before = count(&p.db, sum);
        assert!(
            p.match_writer
                .save_roster_of_b(&m, &numbers(&b, twice))
                .await
                .is_err()
        );
        let with = |numbers| MatchInput {
            numbers,
            ..input(&a, Opponent::Team(b.id))
        };
        assert!(
            p.match_writer
                .update(&m, with(numbers(&a, twice)))
                .await
                .is_err()
        );
        assert_eq!(count(&p.db, sum), before);
        assert_eq!(of(&p, 2, a.players[0].id), 1);
        let matches = count(&p.db, "SELECT count(*) FROM matches");
        assert!(
            p.match_writer
                .create(&a, with(numbers(&a, twice)))
                .await
                .is_err()
        );
        assert_eq!(count(&p.db, "SELECT count(*) FROM matches"), matches);
    }

    /// The archive with the first two players of its roster (of the same
    /// team) with the same number.
    fn with_a_number_twice(archive: &[u8]) -> Vec<u8> {
        let files: Vec<(String, Vec<u8>)> = unzip(archive)
            .unwrap()
            .into_iter()
            .map(|(name, data)| match name.as_str() {
                "match_roster.json" => {
                    let mut rows: Vec<Map<String, Json>> = serde_json::from_slice(&data).unwrap();
                    assert_eq!(rows[0]["team_id"], rows[1]["team_id"]);
                    let number = rows[0]["number"].clone();
                    rows[1].insert("number".into(), number);
                    (name, serde_json::to_vec(&rows).unwrap())
                }
                _ => (name, data),
            })
            .collect();
        zip_files(&files, zip::CompressionMethod::Deflated).unwrap()
    }

    fn whole(db: &Database) -> Vec<u8> {
        whole_archive::export(
            db,
            Path::new("/data"),
            &Map::new(),
            Contacts::Left,
            clock::now(),
        )
        .unwrap()
    }

    #[tokio::test]
    async fn an_archive_with_a_number_twice_is_refused() {
        let p = Sqlite::new();
        let (_, _, m) = match_of(&p).await;
        let one = export(&p.db, Subject::Match(uuid(&m.id)), clock::now()).unwrap();
        let there = Sqlite::new().db;
        assert!(import(&there, &with_a_number_twice(&one), &Language::default()).is_err());
        assert_eq!(count(&there, "SELECT count(*) FROM matches"), 0);
        assert!(import(&there, &one, &Language::default()).is_ok());
        let all = whole(&p.db);
        assert!(whole_archive::check(&all, &Language::default()).is_ok());
        assert!(whole_archive::check(&with_a_number_twice(&all), &Language::default()).is_err());
    }

    /// The two rows that couldn't be inserted again: the roster of a team B
    /// no more in the match, the lineup of B of a match only of A. Removed,
    /// they are, also over the row there; active, they aren't, nor can they
    /// come back.
    #[tokio::test]
    async fn a_removed_row_may_tell_of_a_team_no_more_in_the_match() {
        let p = Sqlite::new();
        let (a, b, m) = match_of(&p).await;
        scout(&p, &a, &m).await;
        let to_a_name = format!(
            "UPDATE matches SET team_b = NULL, team_b_name = 'B', scouting = 'a' WHERE id = '{}'",
            m.id
        );
        assert!(try_sql(&p.db, &to_a_name));
        let person = b.players[0].id;
        let roster = |deleted: u8| {
            format!(
                "INSERT INTO match_roster (match_id, team_id, person_id, number, deleted)
                 VALUES ('{}', '{}', '{person}', 1, {deleted})
                 ON CONFLICT (match_id, team_id, person_id) DO UPDATE SET
                     deleted = excluded.deleted",
                m.id, b.id
            )
        };
        let lineup = |deleted: u8| {
            format!(
                "INSERT INTO set_lineups (match_id, set_number, side, p1, p2, p3, p4, p5, p6,
                         libero, setter, deleted)
                     SELECT match_id, set_number, 'b', p1, p2, p3, p4, p5, p6, libero, setter,
                            {deleted}
                     FROM set_lineups WHERE side = 'a'
                 ON CONFLICT (match_id, set_number, side) DO UPDATE SET
                     deleted = excluded.deleted"
            )
        };
        for row in [&roster as &dyn Fn(u8) -> String, &lineup] {
            assert!(!try_sql(&p.db, &row(0)));
            assert!(try_sql(&p.db, &row(1)));
            assert!(try_sql(&p.db, &row(1)));
            assert!(!try_sql(&p.db, &row(0)));
        }
        assert!(!try_sql(&p.db, "UPDATE match_roster SET deleted = 0"));
        assert!(!try_sql(&p.db, "UPDATE set_lineups SET deleted = 0"));
        // removed, nobody reads them: not the match, nor its archives
        let read = p.match_reader.read_single(&a, &m.id).await.unwrap();
        assert!(read.team.find_player(person).is_none());
        for (archive, tables) in [
            (
                export(&p.db, Subject::Match(uuid(&m.id)), clock::now()).unwrap(),
                ["match_roster.json", "set_lineups.json"],
            ),
            (whole(&p.db), ["match_roster.json", "set_lineups.json"]),
        ] {
            for (name, data) in unzip(&archive).unwrap() {
                if tables.contains(&name.as_str()) {
                    let rows: Vec<Map<String, Json>> = serde_json::from_slice(&data).unwrap();
                    assert!(!rows.is_empty(), "{name}");
                    assert!(rows.iter().all(|r| r["deleted"] == 0), "{name}");
                }
            }
        }
    }

    /// D16 and the images: nothing is left of what's removed.
    #[test]
    fn what_is_removed_keeps_no_data() {
        let db = Sqlite::new().db;
        assert!(try_sql(
            &db,
            "INSERT INTO persons (id, name, created_at)
                 VALUES ('aaaaaaaa-0000-4000-8000-000000000001', 'p', '2026-11-26T12:00:00Z');
             INSERT INTO assets (id, kind, mime, width, height, data)
                 VALUES ('aaaaaaaa-0000-4000-8000-000000000002', 'person_photo', 'image/png',
                         1, 1, x'01');"
        ));
        assert!(!try_sql(&db, "UPDATE persons SET deleted = 1, name = ''"));
        assert!(!try_sql(&db, "UPDATE assets SET deleted = 1"));
        assert!(try_sql(&db, "UPDATE assets SET deleted = 1, data = x''"));
        crate::providers::sqlite::persons::SqlitePersons::new(db.clone())
            .remove(&uuid("aaaaaaaa-0000-4000-8000-000000000001"))
            .unwrap();
        assert_eq!(
            count(&db, "SELECT count(*) FROM persons WHERE created_at IS NULL"),
            1
        );
    }

    // the matches of this device

    fn born_here(db: &Database) -> i64 {
        count(db, "SELECT count(*) FROM matches_born_here")
    }

    /// Scouted here: of this device, not just created here. From a file:
    /// not, even corrected here; unless it came without sets and it's
    /// scouted here.
    #[tokio::test]
    async fn a_match_is_of_the_device_that_scouts_it() {
        let p = Sqlite::new();
        let (a, _, m) = match_of(&p).await;
        assert_eq!(born_here(&p.db), 0);
        let archive =
            |db: &Database| export(db, Subject::Match(uuid(&m.id)), clock::now()).unwrap();
        let empty = archive(&p.db);
        let set = scout(&p, &a, &m).await;
        assert_eq!(born_here(&p.db), 1);
        let scouted = archive(&p.db);

        let other = Sqlite::new();
        import(&other.db, &scouted, &Language::default()).unwrap();
        assert_eq!(born_here(&other.db), 0);
        let mut corrected = set.clone();
        corrected.events[0].eval = Some(EvalEnum::Positive);
        other.set_writer.update_now(&m, &corrected).await.unwrap();
        other
            .set_writer
            .append_event_now(&m, 1, &serve(&a))
            .await
            .unwrap();
        // the set removed and made again: still not scouted here from the
        // start
        other.set_writer.remove(&m, 1).await.unwrap();
        scout(&other, &a, &m).await;
        assert_eq!(born_here(&other.db), 0);

        let third = Sqlite::new();
        import(&third.db, &empty, &Language::default()).unwrap();
        assert_eq!(born_here(&third.db), 0);
        scout(&third, &a, &m).await;
        assert_eq!(born_here(&third.db), 1);
    }

    // the video

    fn file(path: &str) -> VideoFile {
        VideoFile {
            path: path.into(),
            ..Default::default()
        }
    }

    /// The id, the place and the path of the files, in their order.
    fn files(db: &Database) -> Vec<(Uuid, String, String)> {
        db.read(|tx| {
            tx.prepare(
                "SELECT f.id, f.position, coalesce(p.path, '-') FROM match_video_files f
                 LEFT JOIN match_video_paths p ON p.file_id = f.id
                 WHERE f.deleted = 0 ORDER BY f.position",
            )
            .and_then(|mut s| {
                s.query_map([], |r| {
                    Ok((r.get::<_, Sql<Uuid>>(0)?.0, r.get(1)?, r.get(2)?))
                })?
                .collect()
            })
            .map_err(sqlite)
        })
        .unwrap()
    }

    /// A file keeps its id when the list is saved again, and its place
    /// unless it's the one moved.
    #[tokio::test]
    async fn a_file_keeps_its_id_and_its_place() {
        let p = Sqlite::new();
        let (a, _, m) = match_of(&p).await;
        let videos = SqliteVideoProfiles(p.db.clone());
        let write = |paths: &[&str]| {
            let profile = VideoProfile {
                files: paths.iter().map(|path| file(path)).collect(),
                ..Default::default()
            };
            let (videos, team, id) = (&videos, a.id, m.id.clone());
            async move { videos.write_now(&team, &id, &profile).await.unwrap() }
        };
        write(&["a", "b", "c"]).await;
        let three = files(&p.db);
        write(&["a", "b", "c"]).await;
        assert_eq!(files(&p.db), three);
        // one added in the middle: only a new row
        write(&["a", "new", "b", "c"]).await;
        let four = files(&p.db);
        assert_eq!(
            four.iter().map(|f| f.2.as_str()).collect::<Vec<_>>(),
            ["a", "new", "b", "c"]
        );
        assert_eq!(
            [&four[0], &four[2], &four[3]],
            [&three[0], &three[1], &three[2]]
        );
        // one moved: the same ids
        write(&["b", "a", "new", "c"]).await;
        let moved = files(&p.db);
        assert_eq!(
            moved.iter().map(|f| f.2.as_str()).collect::<Vec<_>>(),
            ["b", "a", "new", "c"]
        );
        let sorted = |files: &[(Uuid, String, String)]| {
            let mut ids: Vec<Uuid> = files.iter().map(|f| f.0).collect();
            ids.sort();
            ids
        };
        assert_eq!(sorted(&moved), sorted(&four));
        // the same file twice is two files
        write(&["a", "a"]).await;
        let twice = files(&p.db);
        assert_eq!(twice.len(), 2);
        assert_ne!(twice[0].0, twice[1].0);
    }

    /// Where a file is is of this device: moved, copied or found again, it's
    /// the same file, in the same place; also when two swap their paths, and
    /// for one added with an id of its own.
    #[tokio::test]
    async fn a_file_somewhere_else_is_the_same_file() {
        let p = Sqlite::new();
        let (a, _, m) = match_of(&p).await;
        let videos = SqliteVideoProfiles(p.db.clone());
        assert!(try_sql(
            &p.db,
            &format!(
                "INSERT INTO match_videos (match_id) VALUES ('{}'); {} {}",
                m.id,
                video_sql::file(&m.id, 0, "one.mp4"),
                video_sql::file(&m.id, 1, "two.mp4")
            )
        ));
        let before = files(&p.db);
        let read = async || match videos.read(&a.id, &m.id).await.unwrap() {
            StoredProfile::Profile(profile) => profile,
            _ => panic!("no video"),
        };
        let identity = |files: &[(Uuid, String, String)]| -> Vec<(Uuid, String)> {
            files.iter().map(|f| (f.0, f.1.clone())).collect()
        };
        let mut profile = read().await;
        profile.files[0].path = "copy/one.mp4".into();
        videos.write_now(&a.id, &m.id, &profile).await.unwrap();
        let after = files(&p.db);
        assert_eq!(identity(&after), identity(&before));
        assert_eq!(after[0].2, "copy/one.mp4");
        profile.files[0].path = "two.mp4".into();
        profile.files[1].path = "copy/one.mp4".into();
        videos.write_now(&a.id, &m.id, &profile).await.unwrap();
        assert_eq!(identity(&files(&p.db)), identity(&before));
        // one added, then copied without reading the video again
        let id = new_id();
        profile.files.push(VideoFile {
            id: Some(id),
            ..file("three.mp4")
        });
        videos.write_now(&a.id, &m.id, &profile).await.unwrap();
        let three = files(&p.db);
        assert_eq!(three[2].0, id);
        profile.files[2].path = "copy/three.mp4".into();
        videos.write_now(&a.id, &m.id, &profile).await.unwrap();
        assert_eq!(identity(&files(&p.db)), identity(&three));
        // another id where the file of before was: another file
        let mut replaced = profile.clone();
        let fresh = new_id();
        replaced.files[0].id = Some(fresh);
        videos.write_now(&a.id, &m.id, &replaced).await.unwrap();
        let ids: Vec<Uuid> = files(&p.db).iter().map(|f| f.0).collect();
        assert_eq!(ids, [fresh, three[1].0, three[2].0]);
        // the id of a file of another match, or twice: another file
        let other = p
            .match_writer
            .create(&a, input(&a, Opponent::Name("X".into())))
            .await
            .unwrap();
        profile.files = vec![profile.files[2].clone(), profile.files[2].clone()];
        videos.write_now(&a.id, &other.id, &profile).await.unwrap();
        assert_eq!(files(&p.db).len(), 5);
    }

    /// A whole archive of a session with two activities and a match with
    /// two files of video.
    async fn with_lists() -> Vec<u8> {
        let p = Sqlite::new();
        let (a, _, m) = match_of(&p).await;
        assert!(try_sql(
            &p.db,
            &format!(
                "INSERT INTO match_videos (match_id) VALUES ('{match_id}'); {} {}
                 INSERT INTO training_sessions (id, team_id, start_local, duration_min)
                     VALUES ('bbbbbbbb-0000-4000-8000-000000000001', '{team}',
                             '2026-11-26T18:00', 90);
                 INSERT INTO training_activities (id, session_id, position, name) VALUES
                     ('cccccccc-0000-4000-8000-000000000001',
                      'bbbbbbbb-0000-4000-8000-000000000001', '{}', 'one'),
                     ('cccccccc-0000-4000-8000-000000000002',
                      'bbbbbbbb-0000-4000-8000-000000000001', '{}', 'two');",
                video_sql::file(&m.id, 0, "one.mp4"),
                video_sql::file(&m.id, 1, "two.mp4"),
                video_sql::place(0),
                video_sql::place(1),
                match_id = m.id,
                team = a.id,
            )
        ));
        whole(&p.db)
    }

    /// The archive with each text `from` of its tables as `to`.
    fn with_text(archive: &[u8], tables: &[&str], from: &str, to: &str) -> Vec<u8> {
        let files: Vec<(String, Vec<u8>)> = unzip(archive)
            .unwrap()
            .into_iter()
            .map(|(name, data)| match tables.contains(&name.as_str()) {
                true => {
                    let text = String::from_utf8(data).unwrap();
                    assert!(text.contains(from), "{name}: {from}");
                    (name, text.replace(from, to).into_bytes())
                }
                false => (name, data),
            })
            .collect();
        zip_files(&files, zip::CompressionMethod::Deflated).unwrap()
    }

    /// Refused before anything is written, not at the first change here:
    /// ids that can't be read, places of another form or twice in a list.
    #[tokio::test]
    async fn an_archive_with_lists_that_cannot_be_changed_is_refused() {
        let archive = with_lists().await;
        let refused = |archive: &[u8]| whole_archive::check(archive, &Language::default()).is_err();
        assert!(!refused(&archive));
        let files: Vec<Map<String, Json>> = unzip(&archive)
            .unwrap()
            .into_iter()
            .find(|(name, _)| name == "match_video_files.json")
            .map(|(_, data)| serde_json::from_slice(&data).unwrap())
            .unwrap();
        let file = files[0]["id"].as_str().unwrap();
        let of_video = ["match_video_files.json", "match_video_paths.json"];
        for id in ["x".repeat(36), file.to_uppercase()] {
            assert!(refused(&with_text(&archive, &of_video, file, &id)), "{id}");
        }
        let activity = "cccccccc-0000-4000-8000-000000000001";
        let first = video_sql::place(0);
        let of_training = ["training_activities.json"];
        assert!(refused(&with_text(
            &archive,
            &of_training,
            activity,
            &"x".repeat(36)
        )));
        for table in ["match_video_files.json", "training_activities.json"] {
            for wrong in [
                "f".repeat(34),
                format!("{first}\\u0000X"),
                video_sql::place(1),
            ] {
                assert!(
                    refused(&with_text(&archive, &[table], &first, &wrong)),
                    "{table} {wrong}"
                );
            }
        }
    }

    /// A file this device doesn't have: read without a path, kept when the
    /// video is saved, exported and imported without one.
    #[tokio::test]
    async fn a_file_may_have_no_path_here() {
        let p = Sqlite::new();
        let (a, _, m) = match_of(&p).await;
        let videos = SqliteVideoProfiles(p.db.clone());
        let profile = VideoProfile {
            files: vec![
                VideoFile {
                    name: Some("far.mp4".into()),
                    size: Some(5),
                    ..file("far.mp4")
                },
                file("near.mp4"),
            ],
            ..Default::default()
        };
        videos.write_now(&a.id, &m.id, &profile).await.unwrap();
        assert!(try_sql(
            &p.db,
            "DELETE FROM match_video_paths WHERE path = 'far.mp4'"
        ));
        let before = files(&p.db);
        let StoredProfile::Profile(read) = videos.read(&a.id, &m.id).await.unwrap() else {
            panic!("no video");
        };
        assert_eq!(read.files[0].path, "");
        assert_eq!(read.files[0].name.as_deref(), Some("far.mp4"));
        videos.write_now(&a.id, &m.id, &read).await.unwrap();
        assert_eq!(files(&p.db), before);
        // nobody looks for it on the disk
        assert_eq!(videos.uses().await.unwrap().len(), 1);
        let staged = unzip(&whole(&p.db)).unwrap();
        let rows = |name: &str| -> usize {
            staged
                .iter()
                .find(|(file, _)| file == name)
                .map(|(_, data)| serde_json::from_slice::<Vec<Json>>(data).unwrap().len())
                .unwrap()
        };
        assert_eq!(rows("match_video_files.json"), 2);
        assert_eq!(rows("match_video_paths.json"), 1);
        assert!(whole_archive::check(&whole(&p.db), &Language::default()).is_ok());
    }
}
