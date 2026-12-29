//! What an attack tells besides its set (TODO 023 C, B, D; migration
//! 0012): the start zone, the call of the setter, the hit. Every value goes
//! and comes back as saved, in the database and in the archives; what
//! isn't one of them, or is on another event, is refused; the events saved
//! before have none; a correction that makes the attack another event
//! drops them.
#[cfg(test)]
mod tests {
    use crate::tests::ids::{new_id, sequence};
    use crate::tests::video_sql::before_v14;
    use crate::{
        constants::DEFAULT_MAX_SUBSTITUTIONS,
        db,
        domain::{Event, Side},
        errors::AppError,
        event_edit::Draft,
        providers::{
            match_writer::MatchWriter,
            set_writer::SetWriter,
            sqlite::{
                Database,
                archive::{Subject, export, import},
                matches::SqliteMatchWriter,
                rows::{events, insert_event, next_seq, update_event},
                sets::SqliteSetWriter,
                sqlite,
                teams::SqliteTeamWriter,
            },
            team_writer::{TeamInput, TeamWriter},
        },
        shapes::{
            attack::{AttackDetails, AttackHitEnum, AttackZoneEnum, SetterCallEnum},
            enums::{EvalEnum, EventTypeEnum, RoleEnum, TeamSideEnum},
            r#match::MatchEntry,
            player::PlayerEntry,
            set::SetEntry,
            snapshot::{EventEntry, Snapshot},
            technique::SetTypeEnum,
        },
        tests::sqlite_archive_tests::tests::{database, en},
        zipped::unzip,
    };
    use serde_json::Value as Json;
    use std::{collections::BTreeMap, str::FromStr};
    use uuid::Uuid;

    // ---- the values, as saved

    #[test]
    fn every_start_zone_goes_and_comes_back_as_its_number() {
        let numbers: Vec<u8> = AttackZoneEnum::ALL.iter().map(|z| z.number()).collect();
        assert_eq!(numbers, [4, 3, 2, 7, 8, 9]);
        for zone in AttackZoneEnum::ALL {
            assert_eq!(
                AttackZoneEnum::from_number(i64::from(zone.number())).unwrap(),
                zone
            );
        }
        let back: Vec<bool> = AttackZoneEnum::ALL.iter().map(|z| z.back_row()).collect();
        assert_eq!(back, [false, false, false, true, true, true]);
    }

    #[test]
    fn a_start_zone_that_is_not_one_is_refused() {
        for number in [i64::MIN, -4, 0, 1, 5, 6, 10, 34, i64::MAX] {
            assert!(AttackZoneEnum::from_number(number).is_err(), "{number}");
        }
    }

    /// The calls are the sets of the middle blockers, then none (`E`):
    /// a call is kept when the set is the one called.
    #[test]
    fn the_calls_are_the_sets_of_the_middle_blockers_and_none() {
        let codes: Vec<String> = SetterCallEnum::all()
            .iter()
            .map(|c| c.to_string())
            .collect();
        assert_eq!(codes, ["1", "2", "3", "4", "C", "CC", "B", "7", "F", "E"]);
        for call in SetterCallEnum::all() {
            assert_eq!(SetterCallEnum::from_str(&call.to_string()).unwrap(), call);
            assert_eq!(
                SetterCallEnum::from_str(&call.to_string().to_lowercase()).unwrap(),
                call
            );
        }
        assert_eq!(
            SetterCallEnum::from_str("CC").unwrap(),
            SetterCallEnum::Quick(SetTypeEnum::DoubleC)
        );
        assert_eq!(
            SetterCallEnum::from_str("E").unwrap(),
            SetterCallEnum::NoQuick
        );
    }

    #[test]
    fn a_call_that_is_not_a_set_of_the_middle_blockers_is_refused() {
        // the sets of the others, the attacks with no set (of the middle
        // blockers too), the codes of DataVolley, nothing
        for code in [
            "A", "S", "5", "6", "9", "Q", "0", "8", "PP", "P2", "PR", "K1", "KE", "", " 1", "1 ",
            "C C",
        ] {
            assert!(SetterCallEnum::from_str(code).is_err(), "{code:?}");
        }
    }

    #[test]
    fn every_hit_goes_and_comes_back_as_the_letter_of_datavolley() {
        let codes: Vec<String> = AttackHitEnum::ALL.iter().map(|h| h.to_string()).collect();
        assert_eq!(codes, ["H", "P", "T"]);
        for hit in AttackHitEnum::ALL {
            assert_eq!(AttackHitEnum::from_str(&hit.to_string()).unwrap(), hit);
            assert_eq!(
                AttackHitEnum::from_str(&hit.to_string().to_lowercase()).unwrap(),
                hit
            );
        }
        for code in ["", "X", "HP", "Hard", " H"] {
            assert!(AttackHitEnum::from_str(code).is_err(), "{code:?}");
        }
    }

    /// Every combination of the three, each told or not.
    fn every_details() -> Vec<AttackDetails> {
        let zones = std::iter::once(None).chain(AttackZoneEnum::ALL.map(Some));
        zones
            .flat_map(|start_zone| {
                let calls =
                    std::iter::once(None).chain(SetterCallEnum::all().into_iter().map(Some));
                calls.flat_map(move |call| {
                    std::iter::once(None)
                        .chain(AttackHitEnum::ALL.map(Some))
                        .map(move |hit| AttackDetails {
                            start_zone,
                            call,
                            hit,
                        })
                })
            })
            .collect()
    }

    /// The events file of the statistics upload: always 10 columns, the
    /// details last, and every combination read back.
    #[test]
    fn the_events_file_carries_every_combination_in_its_last_columns() {
        let of = |event_type, attack| EventEntry {
            timestamp: "2026-10-19T20:00:00Z".parse().unwrap(),
            event_type,
            player: Some(Uuid::nil()),
            eval: Some(EvalEnum::Perfect),
            target_player: None,
            technique: None,
            flags: Default::default(),
            attack,
        };
        let told: Vec<EventEntry> = every_details()
            .into_iter()
            .map(|details| of(EventTypeEnum::A, details))
            .chain(std::iter::once(of(EventTypeEnum::S, Default::default())))
            .collect();
        let mut writer = csv::WriterBuilder::new()
            .has_headers(false)
            .from_writer(vec![]);
        for event in &told {
            writer.serialize(event).unwrap();
        }
        let file = String::from_utf8(writer.into_inner().unwrap()).unwrap();
        for (row, event) in file.lines().zip(&told) {
            let columns: Vec<&str> = row.split(',').collect();
            let (zone, call, hit) = event.attack.columns();
            assert_eq!(columns.len(), 10, "{row}");
            assert_eq!(
                columns[7..],
                [
                    zone.map(|z| z.to_string()).unwrap_or_default(),
                    call.unwrap_or_default(),
                    hit.unwrap_or_default()
                ]
            );
        }
        let read: Vec<EventEntry> = csv::ReaderBuilder::new()
            .has_headers(false)
            .from_reader(file.as_bytes())
            .deserialize()
            .collect::<Result<_, _>>()
            .unwrap();
        assert_eq!(read, told);
    }

    #[test]
    fn the_columns_read_back_every_combination() {
        let all = every_details();
        assert_eq!(all.len(), 7 * 11 * 4);
        for details in all {
            let (zone, call, hit) = details.columns();
            let read = AttackDetails::from_columns(
                EventTypeEnum::A,
                zone.map(i64::from),
                call.as_deref(),
                hit.as_deref(),
            )
            .unwrap();
            assert_eq!(read, details);
        }
    }

    /// Only an attack tells them: on any other event, one of them is
    /// refused; none is every event as before.
    #[test]
    fn only_an_attack_tells_them() {
        let one_each = [
            (Some(4), None, None),
            (None, Some("1"), None),
            (None, None, Some("H")),
        ];
        for event_type in EventTypeEnum::ALL {
            let none = AttackDetails::from_columns(event_type, None, None, None).unwrap();
            assert!(none.is_empty(), "{event_type}");
            assert!(none.fits(event_type));
            for (zone, call, hit) in one_each {
                let read = AttackDetails::from_columns(event_type, zone, call, hit);
                assert_eq!(read.is_ok(), event_type == EventTypeEnum::A, "{event_type}");
            }
        }
    }

    // ---- the database

    const MATCH: &str = "aaaaaaaa-0000-4000-8000-00000000000a";

    /// A database with a match and its set 1, no event.
    fn with_a_set() -> Database {
        let db = database();
        db.write(|tx| {
            tx.execute_batch(&format!(
                "INSERT INTO teams (id, name, year)
                     VALUES ('bbbbbbbb-0000-4000-8000-00000000000b', 'A', 2026);
                 INSERT INTO matches (id, team_a, team_b_name, home, scouting, start,
                         max_substitutions)
                     VALUES ('{MATCH}', 'bbbbbbbb-0000-4000-8000-00000000000b', 'B', 'a', 'a',
                             '2026-11-26T12:00:00+01:00', 6);
                 INSERT INTO sets (match_id, number, serving) VALUES ('{MATCH}', 1, 'a');"
            ))
            .map_err(sqlite)
        })
        .unwrap();
        db
    }

    fn entry(event_type: EventTypeEnum, attack: AttackDetails) -> EventEntry {
        EventEntry {
            timestamp: crate::tests::clock::now(),
            event_type,
            player: None,
            eval: None,
            target_player: None,
            technique: None,
            flags: Default::default(),
            attack,
        }
    }

    fn append(db: &Database, entry: EventEntry) -> Result<Uuid, AppError> {
        let match_id = Uuid::parse_str(MATCH).unwrap();
        let id = new_id();
        db.write(|tx| {
            insert_event(
                tx,
                &Event {
                    id,
                    match_id,
                    set_number: 1,
                    seq: next_seq(tx, match_id, 1)?,
                    side: Side::A,
                    entry,
                    deleted: false,
                },
            )
        })
        .map(|()| id)
    }

    fn read(db: &Database) -> Result<Vec<EventEntry>, AppError> {
        let match_id = Uuid::parse_str(MATCH).unwrap();
        db.read(|tx| events(tx, match_id, 1))
            .map(|events| events.into_iter().map(|e| e.entry).collect())
    }

    #[test]
    fn every_combination_is_saved_and_read_back() {
        let db = with_a_set();
        let all = every_details();
        for details in &all {
            append(&db, entry(EventTypeEnum::A, *details)).unwrap();
        }
        let read: Vec<AttackDetails> = read(&db).unwrap().iter().map(|e| e.attack).collect();
        assert_eq!(read, all);
    }

    #[test]
    fn the_columns_keep_the_codes() {
        let db = with_a_set();
        append(
            &db,
            entry(
                EventTypeEnum::A,
                AttackDetails {
                    start_zone: Some(AttackZoneEnum::Nine),
                    call: Some(SetterCallEnum::Quick(SetTypeEnum::DoubleC)),
                    hit: Some(AttackHitEnum::Tip),
                },
            ),
        )
        .unwrap();
        append(&db, entry(EventTypeEnum::A, AttackDetails::default())).unwrap();
        let columns: Vec<String> = db
            .read(|tx| {
                tx.prepare(
                    "SELECT concat_ws('|', ifnull(attack_start_zone, '-'),
                         ifnull(setter_call, '-'), ifnull(attack_hit, '-'))
                     FROM events ORDER BY seq",
                )
                .and_then(|mut s| s.query_map([], |r| r.get(0))?.collect())
                .map_err(sqlite)
            })
            .unwrap();
        assert_eq!(columns, ["9|CC|T", "-|-|-"]);
    }

    #[test]
    fn details_on_another_event_are_not_written() {
        let db = with_a_set();
        let details = AttackDetails {
            hit: Some(AttackHitEnum::Hard),
            ..AttackDetails::default()
        };
        for event_type in EventTypeEnum::ALL {
            let written = append(&db, entry(event_type, details));
            assert_eq!(
                written.is_ok(),
                event_type == EventTypeEnum::A,
                "{event_type}"
            );
        }
        // a correction too
        let id = append(&db, entry(EventTypeEnum::A, details)).unwrap();
        let corrected =
            db.write(|tx| update_event(tx, id, Side::A, &entry(EventTypeEnum::S, details)));
        assert!(corrected.is_err());
        let kept = db.write(|tx| update_event(tx, id, Side::A, &entry(EventTypeEnum::A, details)));
        assert!(kept.is_ok());
    }

    /// What isn't one of the values, or is on another event, written by
    /// someone else: reading the set fails, it doesn't guess.
    #[test]
    fn a_column_that_does_not_read_fails_the_set() {
        let cases = [
            ("A", "attack_start_zone = 5"),
            ("A", "attack_start_zone = 0"),
            ("A", "setter_call = 'A'"),
            ("A", "setter_call = 'K1'"),
            ("A", "setter_call = ''"),
            ("A", "attack_hit = 'X'"),
            ("A", "attack_hit = ''"),
            ("S", "attack_start_zone = 4"),
            ("D", "setter_call = '1'"),
            ("B", "attack_hit = 'H'"),
        ];
        for (event_type, set) in cases {
            let db = with_a_set();
            append(
                &db,
                entry(
                    EventTypeEnum::from_str(event_type).unwrap(),
                    AttackDetails::default(),
                ),
            )
            .unwrap();
            db.write(|tx| {
                tx.execute_batch(&format!("UPDATE events SET {set}"))
                    .map_err(sqlite)
            })
            .unwrap();
            assert!(read(&db).is_err(), "{event_type} {set}");
        }
    }

    /// A database of v11 (v1.6.1): its events keep what they had and get
    /// no details.
    #[test]
    fn the_events_of_a_database_of_v11_get_no_details() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("scout4all.db");
        let old = db::open_with(&path, &db::MIGRATIONS[..11]).unwrap();
        old.execute_batch(&format!(
            "INSERT INTO teams (id, name, year)
                 VALUES ('bbbbbbbb-0000-4000-8000-00000000000b', 'A', 2026);
             INSERT INTO matches (id, team_a, team_b_name, home, scouting, start,
                     max_substitutions)
                 VALUES ('{MATCH}', 'bbbbbbbb-0000-4000-8000-00000000000b', 'B', 'a', 'a',
                         '2026-11-26T12:00:00+01:00', 6);
             INSERT INTO sets (match_id, number, serving) VALUES ('{MATCH}', 1, 'a');
             INSERT INTO events (id, match_id, set_number, seq, side, timestamp, event_type,
                     eval, technique, flags)
                 VALUES ('cccccccc-0000-4000-8000-00000000000c', '{MATCH}', 1, 0, 'a',
                         '2026-11-26T11:00:00Z', 'A', '#', '5', 0),
                        ('dddddddd-0000-4000-8000-00000000000d', '{MATCH}', 1, 1, 'a',
                         '2026-11-26T11:00:01Z', 'S', '-', 'F', 8);"
        ))
        .unwrap();
        drop(old);
        let db = Database::new(
            db::open(&path).unwrap(),
            sequence(),
            crate::tests::clock::utc_now(),
        );
        let read = read(&db).unwrap();
        let kept: Vec<(EventTypeEnum, String, u16, bool)> = read
            .iter()
            .map(|e| {
                (
                    e.event_type,
                    e.technique.map(|t| t.to_string()).unwrap_or_default(),
                    e.flags.bits(),
                    e.attack.is_empty(),
                )
            })
            .collect();
        assert_eq!(
            kept,
            [
                (EventTypeEnum::A, "5".to_string(), 0, true),
                (EventTypeEnum::S, "F".to_string(), 8, true)
            ]
        );
    }

    // ---- corrections

    /// A correction that keeps the attack keeps them; one that makes it
    /// another event drops them, as the technique.
    #[test]
    fn a_retyped_attack_drops_them() {
        let details = AttackDetails {
            start_zone: Some(AttackZoneEnum::Two),
            call: Some(SetterCallEnum::NoQuick),
            hit: Some(AttackHitEnum::Soft),
        };
        let positions: [Uuid; 6] = std::array::from_fn(|_| new_id());
        let set =
            SetEntry::new(1, TeamSideEnum::Us, positions, new_id(), None, positions[0]).unwrap();
        let draft = Draft {
            before: Snapshot::new(&set, DEFAULT_MAX_SUBSTITUTIONS).unwrap(),
            event: EventEntry {
                player: Some(positions[3]),
                ..entry(EventTypeEnum::A, details)
            },
        };
        for event_type in EventTypeEnum::ALL {
            let retyped = draft.retyped(event_type, Some(EvalEnum::Positive));
            let expected = match event_type {
                EventTypeEnum::A => details,
                _ => AttackDetails::default(),
            };
            assert_eq!(retyped.attack, expected, "{event_type}");
        }
    }

    // ---- the archives

    /// A team, a match, set 1: our serve, our dig, our attack with
    /// `details`.
    async fn scouted(details: AttackDetails) -> (Database, MatchEntry) {
        let db = database();
        let players: Vec<PlayerEntry> = (1..=7)
            .map(|n| PlayerEntry {
                id: new_id(),
                name: format!("p{n}"),
                number: n,
                role: Some(match n {
                    1 => RoleEnum::Setter,
                    7 => RoleEnum::Libero,
                    _ => RoleEnum::OutsideHitter,
                }),
                ..PlayerEntry::new(new_id())
            })
            .collect();
        let team = SqliteTeamWriter::new(db.clone())
            .save(TeamInput::New {
                id: None,
                name: "Volley Club".into(),
                year: 2026,
                classification: None,
                gender: None,
                country: None,
                players,
            })
            .await
            .unwrap();
        let ids: Vec<Uuid> = team.players.iter().map(|p| p.id).collect();
        let m = SqliteMatchWriter::new(db.clone())
            .create(
                &team,
                crate::match_form::MatchInput::against(
                    "Cortona Volley",
                    crate::tests::clock::now().fixed_offset(),
                    true,
                    DEFAULT_MAX_SUBSTITUTIONS,
                    "",
                    ids.clone(),
                ),
            )
            .await
            .unwrap();
        let touch = |event_type, player: Uuid, eval, attack| EventEntry {
            player: Some(player),
            eval: Some(eval),
            ..entry(event_type, attack)
        };
        SqliteSetWriter::new(db.clone(), en())
            .create(
                &m,
                1,
                TeamSideEnum::Us,
                ids[..6].try_into().unwrap(),
                ids[6],
                None,
                ids[0],
                vec![
                    touch(
                        EventTypeEnum::S,
                        ids[0],
                        EvalEnum::Positive,
                        AttackDetails::default(),
                    ),
                    touch(
                        EventTypeEnum::D,
                        ids[6],
                        EvalEnum::Positive,
                        AttackDetails::default(),
                    ),
                    touch(EventTypeEnum::A, ids[3], EvalEnum::Perfect, details),
                ],
            )
            .await
            .unwrap();
        (db, m)
    }

    fn attacks(db: &Database) -> Vec<AttackDetails> {
        let ids: Vec<String> = db
            .read(|tx| {
                tx.prepare("SELECT id FROM matches")
                    .and_then(|mut s| s.query_map([], |r| r.get(0))?.collect())
                    .map_err(sqlite)
            })
            .unwrap();
        ids.iter()
            .flat_map(|id| {
                let match_id = Uuid::parse_str(id).unwrap();
                db.read(|tx| events(tx, match_id, 1)).unwrap()
            })
            .filter(|e| e.entry.event_type == EventTypeEnum::A)
            .map(|e| e.entry.attack)
            .collect()
    }

    fn archive(db: &Database, m: &MatchEntry) -> Vec<u8> {
        let id = Uuid::parse_str(&m.id).unwrap();
        export(db, Subject::Match(id), crate::tests::clock::now()).unwrap()
    }

    #[tokio::test]
    async fn they_go_and_come_back_in_an_archive() {
        let details = AttackDetails {
            start_zone: Some(AttackZoneEnum::Eight),
            call: Some(SetterCallEnum::Quick(SetTypeEnum::Fast)),
            hit: Some(AttackHitEnum::Hard),
        };
        let (here, m) = scouted(details).await;
        assert_eq!(attacks(&here), [details]);
        let there = database();
        import(&there, &archive(&here, &m), &en()).unwrap();
        assert_eq!(attacks(&there), [details]);
    }

    /// The archive as files, changed, zipped again.
    fn changed(archive: &[u8], change: impl FnOnce(&mut BTreeMap<String, Json>)) -> Vec<u8> {
        let mut files: BTreeMap<String, Json> = unzip(archive)
            .unwrap()
            .into_iter()
            .map(|(name, data)| (name, serde_json::from_slice(&data).unwrap()))
            .collect();
        change(&mut files);
        let files: Vec<(String, Vec<u8>)> = files
            .iter()
            .map(|(name, json)| (name.clone(), serde_json::to_vec(json).unwrap()))
            .collect();
        crate::zipped::zip_files(&files, zip::CompressionMethod::Deflated).unwrap()
    }

    fn events_of(files: &mut BTreeMap<String, Json>) -> &mut Vec<Json> {
        files
            .get_mut("events.json")
            .unwrap()
            .as_array_mut()
            .unwrap()
    }

    /// An archive of v11 (v1.6.1): its events have no such columns, and
    /// read with none.
    #[tokio::test]
    async fn an_archive_of_v11_imports_with_no_details() {
        let (here, m) = scouted(AttackDetails::default()).await;
        let old = changed(&archive(&here, &m), |files| {
            files.get_mut("manifest.json").unwrap()["schema"] = Json::from(11);
            for event in events_of(files) {
                let event = event.as_object_mut().unwrap();
                for column in ["attack_start_zone", "setter_call", "attack_hit"] {
                    assert!(event.remove(column).is_some(), "{column}");
                }
            }
            files
                .iter_mut()
                .for_each(|(name, json)| before_v14(name, json));
        });
        let there = database();
        import(&there, &old, &en()).unwrap();
        assert_eq!(attacks(&there), [AttackDetails::default()]);
    }

    /// Values that don't read, or on another event: the archive is
    /// refused and nothing changes.
    #[tokio::test]
    async fn an_archive_with_details_that_do_not_read_is_refused() {
        let (here, m) = scouted(AttackDetails::default()).await;
        let exported = archive(&here, &m);
        // events in order: serve, dig, attack
        let cases: [(usize, &str, Json); 9] = [
            (2, "attack_start_zone", Json::from(5)),
            (2, "attack_start_zone", Json::from("x")),
            (2, "setter_call", Json::from("A")),
            (2, "setter_call", Json::from("K1")),
            (2, "setter_call", Json::from("CCC")),
            (2, "attack_hit", Json::from("X")),
            (0, "attack_start_zone", Json::from(4)),
            (1, "setter_call", Json::from("1")),
            (0, "attack_hit", Json::from("H")),
        ];
        for (index, column, value) in cases {
            let bad = changed(&exported, |files| {
                let events = events_of(files);
                events.sort_by_key(|e| e["seq"].as_i64());
                events[index][column] = value.clone();
            });
            let there = database();
            let e = import(&there, &bad, &en());
            assert!(e.is_err(), "{index} {column} {value}");
            assert!(attacks(&there).is_empty(), "{index} {column} {value}");
        }
    }
}
