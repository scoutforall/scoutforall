//! The rules of the tables to be synced (TODO/000, phase 1, step 4): never a
//! `DELETE`, and only the rows that change are written.

use rusqlite::Connection;

/// The tables of this device alone: their rows may go for good.
const OF_THIS_DEVICE: [&str; 4] = [
    "match_summary",
    "match_video_paths",
    "matches_born_here",
    "upload_queue",
];

fn synced(db: &Connection) -> Vec<String> {
    db.prepare(
        "SELECT name FROM main.sqlite_schema WHERE type = 'table' AND name NOT LIKE 'sqlite_%'",
    )
    .and_then(|mut s| {
        s.query_map([], |r| r.get::<_, String>(0))?
            .collect::<Result<Vec<_>, _>>()
    })
    .expect("the tables")
    .into_iter()
    .filter(|t| !OF_THIS_DEVICE.contains(&t.as_str()))
    .collect()
}

/// Every database of the tests of the core refuses a `DELETE` on a synced
/// table: whatever a test does proves the rule.
pub(crate) fn forbid_deletes(db: &Connection) {
    synced(db).iter().for_each(|t| {
        db.execute_batch(&format!(
            "CREATE TEMP TRIGGER IF NOT EXISTS no_delete_{t} BEFORE DELETE ON main.{t}
             BEGIN SELECT RAISE(ABORT, 'DELETE from the synced table {t}'); END;"
        ))
        .expect("a trigger");
    });
}

/// For a test that makes by hand a database of before.
pub(crate) fn allow_deletes(db: &Connection) {
    synced(db).iter().for_each(|t| {
        db.execute_batch(&format!("DROP TRIGGER IF EXISTS temp.no_delete_{t}"))
            .expect("no trigger");
    });
}

mod tests {
    use super::OF_THIS_DEVICE;
    use crate::tests::PutTeam;
    use crate::{
        assets,
        constants::DEFAULT_MAX_SUBSTITUTIONS,
        errors::AppError,
        localization::Language,
        match_form::{MatchInput, Opponent, RosterNumber},
        providers::{
            match_reader::MatchReader,
            match_writer::MatchWriter,
            set_writer::SetWriter,
            sqlite::{
                Database,
                archive::{Subject, export, import},
                persons::SqlitePersons,
                sqlite,
                training::SqliteTraining,
                venues::SqliteVenues,
                video::SqliteVideoProfiles,
            },
            team_reader::TeamReader,
            team_writer::{PlayerInput, TeamInput, TeamWriter},
            training_cycles::TrainingCycles,
            training_reader::TrainingReader,
            training_writer::TrainingWriter,
        },
        shapes::{
            enums::{EventTypeEnum, RoleEnum, TeamSideEnum},
            r#match::MatchEntry,
            player::PlayerEntry,
            snapshot::EventEntry,
            team::TeamEntry,
        },
        tests::{Sqlite, clock, database, ids::new_id},
        training::{
            AttendanceInput, AttendanceStatus, SessionInput, SessionStatus,
            cycles::{CycleInput, Level, Span},
            form::SessionForm,
            venue::VenueInput,
        },
        video::{EventRef, StoredProfile, VideoFile, VideoProfile, VideoProfiles},
    };
    use chrono::{DateTime, FixedOffset, NaiveDate};
    use image::{DynamicImage, ImageFormat, RgbaImage};
    use std::{io::Cursor, path::Path};
    use uuid::Uuid;

    // what is written, by triggers that count it

    fn sql(db: &Database, text: &str) {
        db.write(|tx| tx.execute_batch(text).map_err(sqlite))
            .unwrap();
    }

    fn count(db: &Database, text: &str) -> i64 {
        db.read(|tx| tx.query_row(text, [], |r| r.get(0)).map_err(sqlite))
            .unwrap()
    }

    fn some_text(db: &Database, text: &str) -> Option<String> {
        db.read(|tx| tx.query_row(text, [], |r| r.get(0)).map_err(sqlite))
            .unwrap()
    }

    fn watch(db: &Database, tables: &[&str]) {
        sql(db, "CREATE TEMP TABLE written (t TEXT)");
        for t in tables {
            for op in ["INSERT", "UPDATE"] {
                sql(
                    db,
                    &format!(
                        "CREATE TEMP TRIGGER seen_{op}_{t} AFTER {op} ON main.{t}
                         BEGIN INSERT INTO written VALUES ('{op} {t}'); END;"
                    ),
                );
            }
        }
    }

    /// The rows written since the last time asked.
    fn written(db: &Database) -> Vec<String> {
        let seen = db
            .read(|tx| {
                tx.prepare("SELECT t FROM temp.written ORDER BY rowid")
                    .and_then(|mut s| s.query_map([], |r| r.get(0))?.collect())
                    .map_err(sqlite)
            })
            .unwrap();
        sql(db, "DELETE FROM temp.written");
        seen
    }

    // the data

    fn players(names: &str) -> Vec<PlayerEntry> {
        (1..=9)
            .map(|n| PlayerEntry {
                name: format!("{names} {n}"),
                number: n,
                role: Some(match n {
                    7 => RoleEnum::Libero,
                    1 => RoleEnum::Setter,
                    _ => RoleEnum::OutsideHitter,
                }),
                ..PlayerEntry::new(new_id())
            })
            .collect()
    }

    async fn team_of(p: &Sqlite, name: &str, players: Vec<PlayerEntry>) -> TeamEntry {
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

    fn date() -> DateTime<FixedOffset> {
        DateTime::parse_from_rfc3339("2026-10-18T18:00:00+02:00").unwrap()
    }

    fn input(opponent: Opponent, players: &[&PlayerEntry]) -> MatchInput {
        MatchInput {
            opponent,
            ..MatchInput::against(
                "",
                date(),
                true,
                DEFAULT_MAX_SUBSTITUTIONS,
                "",
                players.iter().map(|p| p.id).collect(),
            )
        }
    }

    fn named(players: &[&PlayerEntry]) -> MatchInput {
        input(Opponent::Name("Visiting".into()), players)
    }

    fn numbered(who: &PlayerEntry, number: u8) -> RosterNumber {
        RosterNumber {
            player: who.id,
            number,
            role: who.role,
        }
    }

    async fn with_match() -> (Sqlite, TeamEntry, MatchEntry) {
        let p = Sqlite::new();
        let a = team_of(&p, "A", players("a")).await;
        let all: Vec<&PlayerEntry> = a.players.iter().take(8).collect();
        let m = p.match_writer.create(&a, named(&all)).await.unwrap();
        (p, a, m)
    }

    fn error_of_theirs() -> EventEntry {
        EventEntry {
            timestamp: clock::now(),
            event_type: EventTypeEnum::OE,
            player: None,
            eval: None,
            target_player: None,
            technique: None,
            flags: Default::default(),
            attack: Default::default(),
        }
    }

    async fn set_one(p: &Sqlite, a: &TeamEntry, m: &MatchEntry, events: usize) {
        let id = |i: usize| a.players[i].id;
        p.set_writer
            .create(
                m,
                1,
                TeamSideEnum::Us,
                [id(0), id(1), id(2), id(3), id(4), id(5)],
                id(6),
                None,
                id(0),
                (0..events).map(|_| error_of_theirs()).collect(),
            )
            .await
            .unwrap();
    }

    // the rule

    /// No `DELETE` in the code of the core but on the tables of this
    /// device: also where no test goes.
    #[test]
    fn no_delete_on_a_synced_table() {
        fn sources(dir: &Path, found: &mut Vec<(String, String)>) {
            for entry in std::fs::read_dir(dir).unwrap().flatten() {
                let path = entry.path();
                match path.is_dir() {
                    true if path.ends_with("tests") || path.ends_with("migrations") => {}
                    true => sources(&path, found),
                    false if path.extension().is_some_and(|e| e == "rs") => found.push((
                        path.display().to_string(),
                        std::fs::read_to_string(&path).unwrap(),
                    )),
                    false => {}
                }
            }
        }
        let mut all = vec![];
        sources(&Path::new(env!("CARGO_MANIFEST_DIR")).join("src"), &mut all);
        assert!(all.len() > 50, "{}", all.len());
        let mut seen = 0;
        for (file, text) in &all {
            assert!(
                !text.contains("INSERT OR REPLACE") && !text.contains("REPLACE INTO"),
                "{file}"
            );
            for after in text.split("DELETE FROM").skip(1) {
                let table: String = after
                    .trim_start()
                    .chars()
                    .take_while(|c| c.is_alphanumeric() || *c == '_')
                    .collect();
                assert!(OF_THIS_DEVICE.contains(&table.as_str()), "{file}: {table}");
                seen += 1;
            }
        }
        assert!(seen > 0);
    }

    #[test]
    fn a_delete_fails_in_the_tests() {
        let db = database();
        let refused = db.write(|tx| tx.execute("DELETE FROM venues", []).map_err(sqlite));
        assert!(refused.is_ok(), "nothing to delete");
        crate::tests::gym(&db);
        let refused = db.write(|tx| tx.execute("DELETE FROM venues", []).map_err(sqlite));
        assert!(refused.is_err());
    }

    // the roster

    #[tokio::test]
    async fn only_the_rows_of_the_roster_that_change_are_written() {
        let (p, a, m) = with_match().await;
        let pl = &a.players;
        let all: Vec<&PlayerEntry> = pl.iter().take(8).collect();
        let roster = |who: &str| {
            count(
                &p.db,
                &format!("SELECT count(*) FROM match_roster WHERE {who}"),
            )
        };
        watch(&p.db, &["match_roster"]);
        // nothing changes
        p.match_writer.update(&m, named(&all)).await.unwrap();
        assert_eq!(written(&p.db), Vec::<String>::new());
        // two swap, three go around
        for given in [
            vec![numbered(&pl[0], 2), numbered(&pl[1], 1)],
            vec![
                numbered(&pl[0], 3),
                numbered(&pl[1], 2),
                numbered(&pl[2], 1),
            ],
        ] {
            let changed = MatchInput {
                numbers: given.clone(),
                ..named(&all)
            };
            p.match_writer.update(&m, changed).await.unwrap();
            assert_eq!(
                written(&p.db),
                vec!["UPDATE match_roster"; given.len()],
                "{given:?}"
            );
        }
        // one out: the row stays, removed
        p.match_writer.update(&m, named(&all[..7])).await.unwrap();
        assert_eq!(written(&p.db), ["UPDATE match_roster"]);
        assert_eq!((roster("deleted = 0"), roster("deleted = 1")), (7, 1));
        // another takes the number 8, free now
        let ninth = MatchInput {
            numbers: vec![numbered(&pl[8], 8)],
            ..named(&[&all[..7], &[&pl[8]]].concat())
        };
        p.match_writer.update(&m, ninth).await.unwrap();
        assert_eq!(written(&p.db), ["INSERT match_roster"]);
        // the one out called up again with the number taken: refused, and
        // nothing changes
        let taken = named(&[&all[..], &[&pl[8]]].concat());
        assert!(p.match_writer.update(&m, taken).await.is_err());
        assert_eq!((roster("deleted = 0"), roster("deleted = 1")), (8, 1));
        written(&p.db);
        // with another number, the same row
        let back = MatchInput {
            numbers: vec![numbered(&pl[7], 18)],
            ..named(&[&all[..], &[&pl[8]]].concat())
        };
        p.match_writer.update(&m, back).await.unwrap();
        assert!(!written(&p.db).contains(&"INSERT match_roster".to_string()));
        assert_eq!((roster("deleted = 0"), roster("deleted = 1")), (9, 0));
        // the same player twice
        let twice = named(&[&all[..], &[&pl[0]]].concat());
        assert!(p.match_writer.update(&m, twice).await.is_err());
    }

    #[tokio::test]
    async fn the_two_teams_of_a_match_can_have_the_same_numbers() {
        let p = Sqlite::new();
        let a = team_of(&p, "A", players("a")).await;
        let b = team_of(&p, "B", players("b")).await;
        let all: Vec<&PlayerEntry> = a.players.iter().collect();
        let m = p
            .match_writer
            .create(&a, input(Opponent::Team(b.id), &all))
            .await
            .unwrap();
        let theirs: Vec<RosterNumber> =
            b.players.iter().map(|pl| numbered(pl, pl.number)).collect();
        p.match_writer.save_roster_of_b(&m, &theirs).await.unwrap();
        watch(&p.db, &["match_roster"]);
        p.match_writer.save_roster_of_b(&m, &theirs).await.unwrap();
        assert_eq!(written(&p.db), Vec::<String>::new());
        p.match_writer
            .save_roster_of_b(&m, &theirs[..8])
            .await
            .unwrap();
        assert_eq!(written(&p.db), ["UPDATE match_roster"]);
        // B a name: its roster stays, removed; B again, it's to be chosen
        p.match_writer.update(&m, named(&all)).await.unwrap();
        let of_b = format!(
            "SELECT count(*) FROM match_roster WHERE deleted = 0 AND team_id = '{}'",
            b.id
        );
        assert_eq!(count(&p.db, &of_b), 0);
        p.match_writer.save_roster_of_b(&m, &theirs).await.err();
        p.match_writer
            .update(&m, input(Opponent::Team(b.id), &all))
            .await
            .unwrap();
        assert_eq!(count(&p.db, &of_b), 0);
        p.match_writer.save_roster_of_b(&m, &theirs).await.unwrap();
        assert_eq!(count(&p.db, &of_b), 9);
    }

    // a save writes only its own

    /// Two copies of the team, as two forms open: each save is of its
    /// player, or of the team alone.
    #[tokio::test]
    async fn a_save_from_an_old_copy_undoes_nothing() {
        let p = Sqlite::new();
        let a = team_of(&p, "A", players("a")).await;
        let renamed = |i: usize, name: &str| {
            PlayerInput::Existing(PlayerEntry {
                name: name.into(),
                ..a.players[i].clone()
            })
        };
        let (mut one, mut two, mut three) = (a.clone(), a.clone(), a.clone());
        let w = &p.team_writer;
        w.save_player(renamed(0, "first"), &mut one).await.unwrap();
        w.save_player(renamed(1, "second"), &mut two).await.unwrap();
        let added = PlayerInput::New {
            name: "added".into(),
            role: RoleEnum::Setter,
            number: 40,
            details: Default::default(),
        };
        let added = w.save_player(added, &mut one).await.unwrap().id;
        w.remove_player(a.players[2].id, &mut three).await.unwrap();
        // the copy given back is the team as it is now
        assert_eq!(three.find_player(added).map(|p| p.number), Some(40));
        w.save(TeamInput::Existing(TeamEntry {
            name: "B".into(),
            ..a.clone()
        }))
        .await
        .unwrap();
        let read = p.team_reader.read_single(&a.id).await.unwrap();
        let name = |id: Uuid| read.find_player(id).map(|p| p.name.as_str());
        assert_eq!(read.name, "B");
        assert_eq!(name(a.players[0].id), Some("first"));
        assert_eq!(name(a.players[1].id), Some("second"));
        assert_eq!(name(added), Some("added"));
        assert_eq!(name(a.players[2].id), None);
        // a team removed meanwhile isn't brought back
        w.remove(&a.id).await.unwrap();
        assert!(w.save(TeamInput::Existing(a.clone())).await.is_err());
        assert!(w.save_player(renamed(0, "x"), &mut one).await.is_err());
        assert!(!p.team_reader.exists(&a.id).await.unwrap());
    }

    /// Everything saved again as it is, with its values and without: no row
    /// of any synced table is written.
    #[tokio::test]
    async fn what_is_the_same_is_not_written() {
        let (p, a, m) = with_match().await;
        set_one(&p, &a, &m, 2).await;
        let training = SqliteTraining::new(p.db.clone());
        let venues = SqliteVenues::new(p.db.clone());
        let level = Level::Microcycle;
        let session = training
            .create_session(&a.id, session_at(23, 18))
            .await
            .unwrap();
        let week = CycleInput {
            parent_id: None,
            title: String::new(),
            start: NaiveDate::from_ymd_opt(2026, 11, 2).unwrap(),
            span: Span::Weeks(1),
            objectives: String::new(),
            notes: String::new(),
        };
        let cycle = training
            .create_cycle(&a.id, level, week.clone(), vec![])
            .await
            .unwrap();
        let gym = VenueInput::named("Gym").unwrap();
        let venue = venues.create(gym.clone()).unwrap();
        let mut full = a.players[1].clone();
        full.birth_date = NaiveDate::from_ymd_opt(2008, 3, 14);
        full.height_cm = Some(180);
        let mut copy = a.clone();
        p.team_writer
            .save_player(PlayerInput::Existing(full), &mut copy)
            .await
            .unwrap();
        let all: Vec<&PlayerEntry> = a.players.iter().take(8).collect();
        let tables = p.db.read(|tx| Ok(super::synced(tx))).unwrap();
        watch(
            &p.db,
            &tables.iter().map(String::as_str).collect::<Vec<_>>(),
        );
        let team = p.team_reader.read_single(&a.id).await.unwrap();
        p.team_writer
            .save(TeamInput::Existing(team.clone()))
            .await
            .unwrap();
        p.team_writer
            .add_players(&team.id, &team.players)
            .await
            .unwrap();
        p.match_writer.update(&m, named(&all)).await.unwrap();
        p.match_writer
            .save_source(&m, m.source, m.video_clock)
            .await
            .unwrap();
        training
            .update_session(&session.id, session_at(23, 18))
            .await
            .unwrap();
        training
            .set_session_status(&session.id, SessionStatus::Planned)
            .await
            .unwrap();
        training
            .update_cycle(level, &cycle.id, week, false)
            .await
            .unwrap();
        venues.update(&venue.id, gym).unwrap();
        venues.set_pinned(&venue.id, venue.pinned).unwrap();
        assert_eq!(written(&p.db), Vec::<String>::new());
        // from a value to none, and back: written
        let mut bare = team.players[1].clone();
        bare.height_cm = None;
        for player in [bare, team.players[1].clone()] {
            p.team_writer
                .save_player(PlayerInput::Existing(player), &mut copy)
                .await
                .unwrap();
            assert_eq!(written(&p.db), ["UPDATE persons"]);
        }
        // two players swap their numbers: the match itself is the same
        let swapped = MatchInput {
            numbers: vec![numbered(&a.players[0], 2), numbered(&a.players[1], 1)],
            ..named(&all)
        };
        p.match_writer.update(&m, swapped).await.unwrap();
        assert_eq!(written(&p.db), ["UPDATE match_roster"; 2]);
    }

    /// Removed twice, whether the second time is refused or not: nothing
    /// more is written.
    #[tokio::test]
    async fn what_is_removed_already_is_not_written() {
        let (p, mut a, m) = with_match().await;
        set_one(&p, &a, &m, 2).await;
        let training = SqliteTraining::new(p.db.clone());
        let venues = SqliteVenues::new(p.db.clone());
        let persons = SqlitePersons::new(p.db.clone());
        let session = training
            .create_session(&a.id, session_at(23, 18))
            .await
            .unwrap();
        let venue = venues.create(VenueInput::named("Gym").unwrap()).unwrap();
        let (erased, member) = (a.players[1].id, a.players[2].id);
        assets::store_person_photo(&p.db, &erased.to_string(), Some(&png())).unwrap();
        assets::store_team_logo(&p.db, &a.id.to_string(), Some(&png())).unwrap();
        let tables = p.db.read(|tx| Ok(super::synced(tx))).unwrap();
        watch(
            &p.db,
            &tables.iter().map(String::as_str).collect::<Vec<_>>(),
        );
        let team = a.id;
        for again in [false, true] {
            let mut seen = vec![];
            let mut step = |what: &str| seen.push((what.to_string(), written(&p.db)));
            let _ = persons.remove(&erased);
            step("person");
            assets::store_team_logo(&p.db, &team.to_string(), None).unwrap();
            step("logo");
            let _ = p.team_writer.remove_player(member, &mut a).await;
            step("player");
            let _ = venues.remove(&venue.id);
            step("venue");
            let _ = training.remove_session(&session.id).await;
            step("session");
            let _ = p.set_writer.remove(&m, 1).await;
            step("set");
            let _ = p.match_writer.remove(&team, &m.id).await;
            step("match");
            let _ = p.team_writer.remove(&team).await;
            step("team");
            for (what, rows) in seen {
                assert_eq!(rows.is_empty(), again, "{what} (again: {again}): {rows:?}");
            }
        }
        assert!(persons.remove(&new_id()).is_err());
    }

    // the lineups

    #[tokio::test]
    async fn a_lineup_is_written_only_when_it_changes() {
        let (p, a, m) = with_match().await;
        set_one(&p, &a, &m, 2).await;
        let read = p.match_reader.read_single(&a, &m.id).await.unwrap();
        watch(&p.db, &["sets", "set_lineups", "events"]);
        p.set_writer.update_now(&m, &read.sets[0]).await.unwrap();
        assert_eq!(written(&p.db), Vec::<String>::new());
        let mut set = read.sets[0].clone();
        set.initial_positions.swap(1, 2);
        p.set_writer.update_now(&m, &set).await.unwrap();
        assert_eq!(written(&p.db), ["UPDATE set_lineups"]);
        let read = p.match_reader.read_single(&a, &m.id).await.unwrap();
        assert_eq!(read.sets[0].initial_positions, set.initial_positions);
    }

    // the video

    fn file(path: &str) -> VideoFile {
        VideoFile {
            id: None,
            path: path.into(),
            name: Some(path.into()),
            start: None,
            size: None,
            sha256: None,
        }
    }

    async fn profile_of(p: &Sqlite, a: &TeamEntry, m: &MatchEntry) -> VideoProfile {
        match SqliteVideoProfiles(p.db.clone())
            .read(&a.id, &m.id)
            .await
            .unwrap()
        {
            StoredProfile::Profile(profile) => profile,
            _ => panic!("no video"),
        }
    }

    #[tokio::test]
    async fn a_video_writes_only_what_changes() {
        let (p, a, m) = with_match().await;
        set_one(&p, &a, &m, 3).await;
        let videos = SqliteVideoProfiles(p.db.clone());
        let first = VideoProfile {
            files: ["a", "b", "c", "d"].map(file).to_vec(),
            ..Default::default()
        }
        .tied_to(EventRef::of_a(1, 0), clock::start(), 5)
        .corrected(EventRef::of_a(1, 1), 100)
        .corrected(EventRef::of_a(1, 2), 200);
        videos.write_now(&a.id, &m.id, &first).await.unwrap();
        // tying drops the corrections or not: read what's there
        let saved = profile_of(&p, &a, &m).await;
        assert_eq!(saved.corrections.len(), 2);
        watch(
            &p.db,
            &[
                "match_videos",
                "match_video_files",
                "match_video_paths",
                "match_video_corrections",
            ],
        );
        videos.write_now(&a.id, &m.id, &saved).await.unwrap();
        assert_eq!(written(&p.db), Vec::<String>::new());
        // one moved, wherever it goes: only its row
        for (from, to) in [(0, 3), (3, 0), (1, 2), (2, 1), (0, 1), (3, 1)] {
            let mut moved = profile_of(&p, &a, &m).await;
            let one = moved.files.remove(from);
            moved.files.insert(to, one);
            videos.write_now(&a.id, &m.id, &moved).await.unwrap();
            assert_eq!(
                written(&p.db),
                ["UPDATE match_video_files"],
                "{from} to {to}"
            );
            assert_eq!(profile_of(&p, &a, &m).await.files, moved.files);
        }
        // moved by the user: the row of that file, whichever it passes
        sql(
            &p.db,
            "CREATE TEMP TABLE moved (id TEXT);
             CREATE TEMP TRIGGER the_moved AFTER UPDATE ON main.match_video_files
             BEGIN INSERT INTO moved VALUES (NEW.id); END;",
        );
        for (from, earlier) in [(0, false), (1, true), (1, false), (2, true), (3, true)] {
            let before = profile_of(&p, &a, &m).await.files;
            let id = before[from].id.unwrap();
            let past = if earlier { from - 1 } else { from + 1 };
            let moved = videos
                .move_file(&a.id, &m.id, &id, &before[past].id.unwrap(), earlier)
                .await
                .unwrap();
            assert_eq!(
                some_text(&p.db, "SELECT group_concat(id) FROM temp.moved"),
                Some(id.to_string())
            );
            sql(&p.db, "DELETE FROM temp.moved");
            let mut expected = before;
            expected.swap(from, past);
            assert_eq!(profile_of(&p, &a, &m).await.files, expected);
            assert_eq!(moved.profile.files, expected);
        }
        // not next to each other any more, or gone: nothing
        written(&p.db);
        let ids: Vec<Uuid> = profile_of(&p, &a, &m)
            .await
            .files
            .iter()
            .filter_map(|f| f.id)
            .collect();
        for (file, past, earlier) in [
            (ids[0], ids[2], false),
            (ids[0], ids[1], true),
            (new_id(), ids[0], true),
            (ids[0], new_id(), false),
        ] {
            assert!(matches!(
                videos.move_file(&a.id, &m.id, &file, &past, earlier).await,
                Err(AppError::Changed(_))
            ));
        }
        assert_eq!(written(&p.db), Vec::<String>::new());
        // one correction, one file less
        let now = profile_of(&p, &a, &m).await;
        videos
            .write_now(&a.id, &m.id, &now.corrected(EventRef::of_a(1, 1), 150))
            .await
            .unwrap();
        assert_eq!(written(&p.db), ["UPDATE match_video_corrections"]);
        let mut less = profile_of(&p, &a, &m).await;
        less.files.pop();
        videos.write_now(&a.id, &m.id, &less).await.unwrap();
        assert_eq!(written(&p.db), ["UPDATE match_video_files"]);
        assert_eq!(
            count(
                &p.db,
                "SELECT count(*) FROM match_video_files WHERE deleted = 1"
            ),
            1
        );
        assert_eq!(count(&p.db, "SELECT count(*) FROM match_video_paths"), 3);
    }

    /// What was told of an event undone comes back with it, also when the
    /// video is saved meanwhile.
    #[tokio::test]
    async fn the_video_of_a_hidden_event_stays() {
        let (p, a, m) = with_match().await;
        set_one(&p, &a, &m, 3).await;
        let videos = SqliteVideoProfiles(p.db.clone());
        let last = EventRef::of_a(1, 2);
        let first = VideoProfile {
            files: vec![file("a")],
            ..Default::default()
        }
        .tied_to(last, clock::start(), 5)
        .corrected(EventRef::of_a(1, 0), 100)
        .corrected(last, 200);
        videos.write_now(&a.id, &m.id, &first).await.unwrap();
        let before = profile_of(&p, &a, &m).await;
        p.set_writer.remove_last_event_now(&m, 1).await.unwrap();
        let mut shown = profile_of(&p, &a, &m).await;
        assert_eq!(shown.corrections.len(), 1);
        assert_eq!(shown.anchor.as_ref().unwrap().event, None);
        shown.files.push(file("b"));
        videos.write_now(&a.id, &m.id, &shown).await.unwrap();
        sql(&p.db, "UPDATE events SET deleted = 0");
        let back = profile_of(&p, &a, &m).await;
        assert_eq!(back.anchor, before.anchor);
        assert_eq!(back.corrections, before.corrections);
        assert_eq!(back.files.len(), 2);
    }

    /// The video of a removed match comes back with it.
    #[tokio::test]
    async fn the_video_comes_back_with_its_match() {
        let (p, a, m) = with_match().await;
        let archive = export(
            &p.db,
            Subject::Match(Uuid::parse_str(&m.id).unwrap()),
            clock::now(),
        )
        .unwrap();
        let videos = SqliteVideoProfiles(p.db.clone());
        let profile = VideoProfile {
            files: vec![file("a"), file("b")],
            ..Default::default()
        };
        videos.write_now(&a.id, &m.id, &profile).await.unwrap();
        let before = profile_of(&p, &a, &m).await;
        p.match_writer.remove(&a.id, &m.id).await.unwrap();
        assert!(videos.read(&a.id, &m.id).await.is_err());
        assert!(videos.uses().await.unwrap().is_empty());
        import(&p.db, &archive, &Language::default()).unwrap();
        assert_eq!(profile_of(&p, &a, &m).await, before);
    }

    #[test]
    fn a_file_added_leaves_the_others_in_their_order() {
        let at = |path: &str, minute: Option<u32>| VideoFile {
            start: minute.map(|m| date() + chrono::Duration::minutes(i64::from(m))),
            ..file(path)
        };
        let paths =
            |files: Vec<VideoFile>| -> Vec<String> { files.into_iter().map(|f| f.path).collect() };
        // moved by the user: not in the order of their starts
        let there = vec![at("20", Some(20)), at("10", Some(10)), at("none", None)];
        assert_eq!(
            paths(crate::video::with_added(
                there,
                vec![at("30", Some(30)), at("5", Some(5)), at("other", None)]
            )),
            ["5", "20", "10", "30", "none", "other"]
        );
    }

    // the training

    fn session_at(day: u32, hour: u32) -> SessionInput {
        SessionForm {
            start: NaiveDate::from_ymd_opt(2026, 11, day).and_then(|d| d.and_hms_opt(hour, 0, 0)),
            ..SessionForm::default()
        }
        .validate()
        .unwrap()
    }

    #[tokio::test]
    async fn only_the_attendance_that_changes_is_written() {
        let p = Sqlite::new();
        let a = team_of(&p, "A", players("a")).await;
        let training = SqliteTraining::new(p.db.clone());
        let s = training
            .create_session(&a.id, session_at(23, 18))
            .await
            .unwrap()
            .id;
        let rows = async || -> Vec<AttendanceInput> {
            training
                .attendance(&s)
                .await
                .unwrap()
                .rows
                .iter()
                .map(AttendanceInput::from)
                .collect()
        };
        training.save_attendance(&s, rows().await).await.unwrap();
        watch(&p.db, &["training_attendance"]);
        training.save_attendance(&s, rows().await).await.unwrap();
        assert_eq!(written(&p.db), Vec::<String>::new());
        let mut changed = rows().await;
        changed[2].status = AttendanceStatus::Absent;
        training.save_attendance(&s, changed).await.unwrap();
        assert_eq!(written(&p.db), ["UPDATE training_attendance"]);
        let mut less = rows().await;
        let out = less.remove(0);
        training.save_attendance(&s, less.clone()).await.unwrap();
        assert_eq!(written(&p.db), ["UPDATE training_attendance"]);
        assert_eq!(rows().await.len(), 8);
        // back: the same row
        less.push(out);
        training.save_attendance(&s, less).await.unwrap();
        assert_eq!(written(&p.db), ["UPDATE training_attendance"]);
        assert_eq!(rows().await.len(), 9);
    }

    /// Two sessions one on the other, as two devices may make them: what
    /// doesn't move them is saved; moving one there isn't, nor is taking
    /// one back from cancelled.
    #[tokio::test]
    async fn sessions_one_on_the_other_can_still_be_noted() {
        let p = Sqlite::new();
        let a = team_of(&p, "A", vec![]).await;
        let training = SqliteTraining::new(p.db.clone());
        let one = training
            .create_session(&a.id, session_at(23, 18))
            .await
            .unwrap();
        let two = training
            .create_session(&a.id, session_at(24, 18))
            .await
            .unwrap();
        sql(
            &p.db,
            &format!(
                "UPDATE training_sessions SET start_local =
                     (SELECT start_local FROM training_sessions WHERE id = '{}')
                 WHERE id = '{}'",
                one.id, two.id
            ),
        );
        let noted = |status| SessionInput {
            notes: "noted".into(),
            status,
            ..session_at(23, 18)
        };
        let saved = training
            .update_session(&two.id, noted(SessionStatus::Completed))
            .await
            .unwrap();
        assert_eq!(saved.notes, "noted");
        training
            .update_session_in_series(
                &two.id,
                noted(SessionStatus::Planned),
                crate::training::series::SeriesScope::All,
            )
            .await
            .unwrap();
        // moved within the other: refused
        let later = SessionInput {
            start: session_at(23, 18).start + chrono::Duration::minutes(5),
            ..noted(SessionStatus::Planned)
        };
        assert!(training.update_session(&two.id, later).await.is_err());
        // cancelled, then back
        training
            .update_session(&two.id, noted(SessionStatus::Cancelled))
            .await
            .unwrap();
        assert!(
            training
                .update_session(&two.id, noted(SessionStatus::Planned))
                .await
                .is_err()
        );
    }

    #[tokio::test]
    async fn cycles_one_on_the_other_can_still_be_noted() {
        let p = Sqlite::new();
        let a = team_of(&p, "A", vec![]).await;
        let training = SqliteTraining::new(p.db.clone());
        let weeks = |day: u32, notes: &str| CycleInput {
            parent_id: None,
            title: String::new(),
            start: NaiveDate::from_ymd_opt(2026, 11, day).unwrap(),
            span: Span::Weeks(1),
            objectives: String::new(),
            notes: notes.into(),
        };
        let level = Level::Microcycle;
        training
            .create_cycle(&a.id, level, weeks(2, ""), vec![])
            .await
            .unwrap();
        let two = training
            .create_cycle(&a.id, level, weeks(9, ""), vec![])
            .await
            .unwrap();
        sql(
            &p.db,
            &format!(
                "UPDATE microcycles SET start_date = '2026-11-02' WHERE id = '{}'",
                two.id
            ),
        );
        let saved = training
            .update_cycle(level, &two.id, weeks(2, "noted"), false)
            .await
            .unwrap();
        assert_eq!(saved.notes, "noted");
        assert!(
            training
                .update_cycle(level, &two.id, weeks(3, "noted"), false)
                .await
                .is_err()
        );
    }

    /// The same for a match with a session on it.
    #[tokio::test]
    async fn a_match_with_a_session_on_it_can_still_be_noted() {
        let (p, a, m) = with_match().await;
        let training = SqliteTraining::new(p.db.clone());
        let s = training
            .create_session(&a.id, session_at(23, 18))
            .await
            .unwrap();
        sql(
            &p.db,
            &format!(
                "UPDATE training_sessions SET start_local = '2026-10-18T18:00' WHERE id = '{}'",
                s.id
            ),
        );
        let all: Vec<&PlayerEntry> = a.players.iter().take(8).collect();
        let noted = MatchInput {
            notes: "noted".into(),
            ..named(&all)
        };
        p.match_writer.update(&m, noted.clone()).await.unwrap();
        let later = MatchInput {
            date: date() + chrono::Duration::minutes(5),
            ..noted
        };
        assert!(p.match_writer.update(&m, later).await.is_err());
    }

    // a person removed from the registry (D16)

    fn png() -> Vec<u8> {
        let mut bytes = Cursor::new(vec![]);
        DynamicImage::ImageRgba8(RgbaImage::new(8, 8))
            .write_to(&mut bytes, ImageFormat::Png)
            .unwrap();
        bytes.into_inner()
    }

    #[tokio::test]
    async fn a_person_removed_never_comes_back_with_an_archive() {
        let p = Sqlite::new();
        let a = team_of(&p, "A", players("a")).await;
        let erased = a.players[0].id;
        // in another team too, unknown here when it's imported
        let there = Sqlite::new();
        import(
            &there.db,
            &export(&p.db, Subject::Team(a.id), clock::now()).unwrap(),
            &Language::default(),
        )
        .unwrap();
        assets::store_person_photo(&there.db, &erased.to_string(), Some(&png())).unwrap();
        let c = team_of(&there, "C", a.players.clone()).await;
        let archives =
            [a.id, c.id].map(|team| export(&there.db, Subject::Team(team), clock::now()).unwrap());

        SqlitePersons::new(p.db.clone()).remove(&erased).unwrap();
        for (archive, team) in archives.iter().zip([a.id, c.id]) {
            let imported = import(&p.db, archive, &Language::default()).unwrap();
            assert_eq!(imported.persons.erased, 1);
            let told = imported
                .summary(Language::default().labels())
                .unwrap_or_default();
            assert!(told.contains("you deleted from the registry"), "{told}");
            let read = p.team_reader.read_single(&team).await.unwrap();
            assert!(
                read.players.iter().all(|pl| pl.id != erased || pl.deleted),
                "{team}"
            );
        }
        assert_eq!(
            count(
                &p.db,
                &format!(
                    "SELECT count(*) FROM persons WHERE id = '{erased}' AND deleted = 1
                     AND name = '' AND created_at IS NULL AND photo_asset_id IS NULL"
                )
            ),
            1
        );
        assert_eq!(
            count(
                &p.db,
                &format!(
                    "SELECT count(*) FROM team_members
                     WHERE person_id = '{erased}' AND deleted = 0"
                )
            ),
            0
        );
        // nor a photo given by hand
        assert!(assets::store_person_photo(&p.db, &erased.to_string(), Some(&png())).is_err());
    }

    // when a person and a member were added

    #[tokio::test]
    async fn the_date_of_a_person_and_of_a_member_is_of_the_first_time() {
        let p = Sqlite::new();
        let mut a = team_of(&p, "A", players("a")).await;
        let one = a.players[0].clone();
        let of_person = format!("SELECT created_at FROM persons WHERE id = '{}'", one.id);
        let of_member = format!(
            "SELECT created_at FROM team_members WHERE person_id = '{}' AND team_id = '{}'",
            one.id, a.id
        );
        let dates = || (some_text(&p.db, &of_person), some_text(&p.db, &of_member));
        let first = dates();
        assert!(
            first
                .0
                .as_ref()
                .is_some_and(|at| at.starts_with("2026-11-26T12:"))
        );
        assert_eq!(first.0, first.1);
        // removed from the team and back, saved again
        p.team_writer.remove_player(one.id, &mut a).await.unwrap();
        a.players.retain(|pl| pl.id != one.id);
        a.players.push(one.clone());
        p.team_writer.put(a.clone()).await.unwrap();
        assert_eq!(dates(), first);
        // an archive keeps them, and never makes one up
        let archive = export(&p.db, Subject::Team(a.id), clock::now()).unwrap();
        let there = Sqlite::new();
        import(&there.db, &archive, &Language::default()).unwrap();
        assert_eq!(some_text(&there.db, &of_person), first.0);
        assert_eq!(some_text(&there.db, &of_member), first.1);
        sql(
            &p.db,
            "UPDATE persons SET created_at = NULL; UPDATE team_members SET created_at = NULL",
        );
        p.team_writer.put(a.clone()).await.unwrap();
        assert_eq!(dates(), (None, None));
        let archive = export(&p.db, Subject::Team(a.id), clock::now()).unwrap();
        let there = Sqlite::new();
        import(&there.db, &archive, &Language::default()).unwrap();
        assert_eq!(some_text(&there.db, &of_person), None);
        // a guest of the registry has its own
        let guest = SqlitePersons::new(p.db.clone()).create("Guest").unwrap();
        assert!(
            some_text(
                &p.db,
                &format!("SELECT created_at FROM persons WHERE id = '{}'", guest.id)
            )
            .is_some()
        );
    }
}
