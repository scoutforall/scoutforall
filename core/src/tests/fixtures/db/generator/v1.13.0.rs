//! Generator of the fixtures of the database (TODO/024), for v1.13.0: the
//! database this version leaves and the archives it exports, with the
//! matches scouted through its own rules (`Snapshot::add_event` validates
//! every event, as the scouting screen does) and saved through its own
//! providers, as the apps do.
//!
//!     DB_FIXTURE_OUT=<folder> cargo test -p scout4all-core gen_db_fixture -- --ignored --nocapture

#[cfg(test)]
mod tests {
    use crate::{
        analytics::{finished::QueuedFinishedMatches, finished::FinishedMatches, queue_manager::QueueManager},
        assets::{set_person_photo, set_team_logo},
        db,
        domain::{ScoutingMode, Side as Touch},
        dvw::{
            self,
            import::{OpponentChoice, TeamChoice, match_date, match_plan, opponent_plan, save_import, team_plan},
            model::Side,
        },
        localization::Language,
        match_form::{CompetitionInput, MatchInput, Opponent},
        providers::{
            match_reader::MatchReader,
            match_writer::MatchWriter,
            set_writer::SetWriter,
            sqlite::{
                Database,
                archive::{self, Contacts, Subject},
                matches::{SqliteMatchReader, SqliteMatchWriter},
                queue::SqliteQueue,
                sets::{SqliteSetReader, SqliteSetWriter},
                teams::SqliteTeamWriter,
                training::SqliteTraining,
                venues::SqliteVenues,
                video::SqliteVideoProfiles,
                whole_archive,
            },
            team_writer::{PlayerDetails, PlayerInput, TeamInput, TeamWriter},
            training_reader::TrainingReader,
            training_writer::TrainingWriter,
        },
        shapes::{
            country::CountryCode,
            court_zone::{CourtCell, CourtTarget, ServeStartEnum, SubzoneEnum, TargetKind},
            enums::{
                EvalEnum, EventTypeEnum, GenderEnum, LanguageEnum, RoleEnum, TeamClassificationEnum,
                TeamSideEnum,
            },
            attack::{AttackDetails, AttackHitEnum, AttackZoneEnum, SetterCallEnum},
            flags::{BlockersEnum, EventFlags, ReceptionSchemeEnum},
            r#match::{MatchEntry, MatchSource},
            player::PlayerEntry,
            set::SetEntry,
            snapshot::{EventEntry, Snapshot},
            team::TeamEntry,
            technique::{ServeTypeEnum, TechniqueEnum},
        },
        training::{
            ActivityInput, ActivityStatus, AttendanceInput, AttendanceStatus, form::SessionForm,
            venue::VenueInput,
        },
        tests::rally_fuzz_tests::tests::{Team as FuzzTeam, play_set},
        video::{Anchor, EventRef, VideoFile, VideoProfile, VideoProfiles, video_midnight},
    };
    use chrono::{DateTime, Duration, FixedOffset, NaiveDate, Utc};
    use serde_json::{Map, Value as Json, json};
    use std::{
        path::PathBuf,
        sync::{Arc, atomic::AtomicBool},
    };
    use uuid::Uuid;

    /// xorshift64*: the same choices every run.
    struct Rng(u64);

    impl Rng {
        fn new(seed: u64) -> Self {
            Self(seed.wrapping_mul(0x9E37_79B9_7F4A_7C15) | 1)
        }
        fn f(&mut self) -> f64 {
            self.0 ^= self.0 >> 12;
            self.0 ^= self.0 << 25;
            self.0 ^= self.0 >> 27;
            (self.0.wrapping_mul(0x2545_F491_4F6C_DD1D) >> 11) as f64 / (1u64 << 53) as f64
        }
        fn pick<T: Copy>(&mut self, choices: &[(T, f64)]) -> T {
            let total: f64 = choices.iter().map(|(_, w)| w.max(0.0)).sum();
            let mut r = self.f() * total;
            for (c, w) in choices {
                r -= w.max(0.0);
                if r < 0.0 {
                    return *c;
                }
            }
            choices[0].0
        }
    }

    const PLAYERS: [(u8, &str, RoleEnum); 13] = [
        (1, "Giulia Neri", RoleEnum::Setter),
        (2, "Marta Villa", RoleEnum::OutsideHitter),
        (3, "Sara Conti", RoleEnum::MiddleBlocker),
        (4, "Elena Ferri", RoleEnum::OppositeHitter),
        (5, "Chiara Galli", RoleEnum::OutsideHitter),
        (6, "Laura Fabbri", RoleEnum::MiddleBlocker),
        (7, "Paola Riva", RoleEnum::Libero),
        (8, "Anna Longo", RoleEnum::Libero),
        (9, "Irene Sala", RoleEnum::Setter),
        (10, "Silvia Moro", RoleEnum::OutsideHitter),
        (11, "Beatrice Gatti", RoleEnum::MiddleBlocker),
        (12, "Federica Testa", RoleEnum::OppositeHitter),
        // removed from the team after it's made
        (13, "Noemi Pace", RoleEnum::OutsideHitter),
    ];

    /// The details of a player (v1.4: nationality, hand, federation id,
    /// contacts), only on some of them.
    fn details(number: u8) -> PlayerDetails {
        PlayerDetails {
            birth_date: (number <= 3)
                .then(|| NaiveDate::from_ymd_opt(2004, 3, number as u32))
                .flatten(),
            height_cm: (number <= 4).then_some(170 + number as u16),
            notes: match number {
                1 => "capitana, mancina".to_string(),
                _ => String::new(),
            },
            nationality: (number == 2).then(|| CountryCode::known("BR")).flatten(),
            federation_id: match number {
                1 => "FIPAV-0001".to_string(),
                _ => String::new(),
            },
            email: match number {
                1 => "giulia.neri@example.com".to_string(),
                _ => String::new(),
            },
            phone: match number {
                1 => "+39 333 000 0001".to_string(),
                _ => String::new(),
            },
            birth_place: match number {
                1 => "Arezzo".to_string(),
                _ => String::new(),
            },
            ..Default::default()
        }
    }

    fn by_number(team: &TeamEntry, number: u8) -> Uuid {
        team.players
            .iter()
            .find(|p| p.number == number && !p.deleted)
            .map(|p| p.id)
            .expect("player")
    }

    /// The roster of a match: the players of the team but `out`.
    fn roster(team: &TeamEntry, out: &[u8]) -> Vec<Uuid> {
        team.players
            .iter()
            .filter(|p| !p.deleted && !out.contains(&p.number))
            .map(|p| p.id)
            .collect()
    }

    fn weight(event: EventTypeEnum) -> f64 {
        use EventTypeEnum::*;
        match event {
            R => 0.1,
            CL => 0.02,
            CS => 0.01,
            F => 0.04,
            FB => 0.15,
            OF => 0.2,
            D => 0.6,
            OS => 0.12,
            OE => 0.07,
            // the sanctions (v1.13)
            YC | RC | EX | DQ | OYC | ORC | OEX | ODQ => 0.02,
            _ => 1.0,
        }
    }

    fn eval_weight(eval: EvalEnum) -> f64 {
        use EvalEnum::*;
        match eval {
            Perfect => 0.18,
            Error => 0.12,
            Over => 0.15,
            _ => 1.0,
        }
    }

    struct Scout<'a> {
        writer: &'a SqliteSetWriter,
        rng: Rng,
        clock: DateTime<Utc>,
    }

    impl Scout<'_> {
        fn target(&mut self, event_type: EventTypeEnum) -> Option<CourtTarget> {
            let subzones = SubzoneEnum::ALL.map(|s| (s, 1.0));
            match (TargetKind::of(event_type), self.rng.f()) {
                (None, _) => None,
                (Some(_), r) if r < 0.3 => None,
                (Some(TargetKind::Net), _) => {
                    let zone = self.rng.pick(&[(2, 1.0), (3, 1.0), (4, 1.0)]);
                    CourtTarget::of_zone(zone, None)
                }
                (Some(TargetKind::Cells), r) if r < 0.8 => {
                    let zone = (self.rng.f() * 9.0) as u8 + 1;
                    let subzone = self.rng.pick(&subzones);
                    CourtTarget::of_zone(zone, Some(subzone))
                }
                (Some(TargetKind::Cells), r) if r < 0.9 => {
                    let zone = (self.rng.f() * 9.0) as u8 + 1;
                    CourtTarget::of_zone(zone, None)
                }
                (Some(TargetKind::Cells), _) => (0..50).find_map(|_| {
                    let a = CourtCell::new((self.rng.f() * 9.0) as u8 + 1, self.rng.pick(&subzones))?;
                    let b = CourtCell::new((self.rng.f() * 9.0) as u8 + 1, self.rng.pick(&subzones))?;
                    CourtTarget::pair(a, b)
                }),
            }
        }

        fn blockers(&mut self, event_type: EventTypeEnum) -> Option<BlockersEnum> {
            let all: Vec<(Option<BlockersEnum>, f64)> = BlockersEnum::of(event_type)
                .iter()
                .map(|b| (Some(*b), 1.0))
                .chain([(None, 1.5)])
                .collect();
            self.rng.pick(&all)
        }

        /// Plays the set until it's won, or until `stop` events; returns
        /// the winner and the score.
        async fn play(
            &mut self,
            m: &MatchEntry,
            set_number: u8,
            serving: TeamSideEnum,
            lineup: [u8; 6],
            stop: Option<usize>,
            inverted_p1: bool,
        ) -> (Option<TeamSideEnum>, (u8, u8)) {
            let team = &m.team;
            let positions = lineup.map(|n| by_number(team, n));
            let setter = positions
                .iter()
                .copied()
                .find(|id| {
                    team.players
                        .iter()
                        .any(|p| p.id == *id && p.role == Some(RoleEnum::Setter))
                })
                .expect("setter");
            let set = self
                .writer
                .create(
                    m,
                    set_number,
                    serving,
                    positions,
                    by_number(team, 7),
                    Some(by_number(team, 8)),
                    setter,
                    vec![],
                )
                .await
                .expect("set");
            let mut snapshot = Snapshot::new(&set, m.max_substitutions).expect("snapshot");
            let active: Vec<&PlayerEntry> = team
                .players
                .iter()
                .filter(|p| !p.deleted && (m.roster.is_empty() || m.roster.contains(&p.id)))
                .collect();
            let mut count = 0;
            while snapshot.get_set_winner(set_number).is_none() && Some(count) != stop {
                let options: Vec<(EventTypeEnum, f64)> = snapshot
                    .get_available_options()
                    .iter()
                    .map(|e| (*e, weight(*e)))
                    .collect();
                let mut done = false;
                for _ in 0..500 {
                    let event_type = self.rng.pick(&options);
                    let players: Vec<(Uuid, f64)> = active
                        .iter()
                        .filter(|p| snapshot.can_play(event_type, &p.id))
                        .map(|p| (p.id, 1.0))
                        .collect();
                    let player = match (event_type.requires_player(), players.is_empty()) {
                        (true, true) => continue,
                        (true, false) => Some(self.rng.pick(&players)),
                        (false, _) => None,
                    };
                    let target_player = match event_type {
                        EventTypeEnum::R => {
                            let bench: Vec<(Uuid, f64)> = active
                                .iter()
                                .filter(|p| Some(p.id) != player)
                                .map(|p| (p.id, 1.0))
                                .collect();
                            Some(self.rng.pick(&bench))
                        }
                        _ => None,
                    };
                    let evals: Vec<(EvalEnum, f64)> = event_type
                        .available_evals()
                        .into_iter()
                        .map(|e| (e, eval_weight(e)))
                        .collect();
                    let eval = match evals.is_empty() {
                        true => None,
                        false => Some(self.rng.pick(&evals)),
                    };
                    let technique = match (event_type, player) {
                        (EventTypeEnum::S, Some(_)) => Some(TechniqueEnum::Serve(
                            self.rng
                                .pick(&[(ServeTypeEnum::Float, 1.0), (ServeTypeEnum::Spin, 1.0)]),
                        )),
                        (EventTypeEnum::A, Some(attacker)) => {
                            let types: Vec<_> = snapshot
                                .available_set_types(&attacker, None)
                                .into_iter()
                                .map(|t| (Some(t), 1.0))
                                .chain([(None, 0.5)])
                                .collect();
                            self.rng.pick(&types).map(TechniqueEnum::Set)
                        }
                        _ => None,
                    };
                    let flags = EventFlags::default().with_inverted_p1(inverted_p1);
                    let flags = match event_type {
                        EventTypeEnum::P => flags.with_reception(self.rng.pick(&[
                            (ReceptionSchemeEnum::Three, 0.8),
                            (ReceptionSchemeEnum::Four, 0.1),
                            (ReceptionSchemeEnum::Two, 0.1),
                        ])),
                        _ => flags,
                    };
                    let flags = flags
                        .with_target(self.target(event_type))
                        .with_blockers(self.blockers(event_type))
                        .with_serve_start(match (event_type, self.rng.f()) {
                            (EventTypeEnum::S, r) if r < 0.6 => {
                                Some(self.rng.pick(&ServeStartEnum::ALL.map(|z| (z, 1.0))))
                            }
                            _ => None,
                        });
                    // what an attack tells besides its set (v1.7)
                    let attack = match (event_type, self.rng.f()) {
                        (EventTypeEnum::A, r) if r < 0.7 => AttackDetails {
                            start_zone: self
                                .rng
                                .pick(&AttackZoneEnum::ALL.map(|z| (Some(z), 1.0))),
                            call: self
                                .rng
                                .pick(&[(Some(SetterCallEnum::NoQuick), 1.0), (None, 1.0)]),
                            hit: self.rng.pick(&[
                                (Some(AttackHitEnum::Hard), 1.0),
                                (Some(AttackHitEnum::Soft), 1.0),
                                (Some(AttackHitEnum::Tip), 1.0),
                                (None, 1.0),
                            ]),
                        },
                        _ => AttackDetails::default(),
                    };
                    let event = EventEntry {
                        attack,
                        timestamp: self.clock,
                        event_type,
                        player,
                        eval,
                        target_player,
                        technique,
                        flags,
                    };
                    let mut next = snapshot.clone();
                    if next.add_event(&event).is_ok() {
                        self.writer
                            .append_event(m, set_number, &event)
                            .await
                            .expect("append");
                        snapshot = next;
                        self.clock += Duration::seconds(6);
                        done = true;
                        break;
                    }
                }
                assert!(done, "no valid event after {:?}", snapshot.last_event);
                count += 1;
            }
            println!(
                "{} set {set_number}: {}-{} ({count} events)",
                m.id, snapshot.score_us, snapshot.score_them
            );
            (
                snapshot.get_set_winner(set_number),
                (snapshot.score_us, snapshot.score_them),
            )
        }
    }

    fn date(s: &str) -> DateTime<FixedOffset> {
        DateTime::parse_from_rfc3339(s).expect("date")
    }

    /// A small PNG (2x2), valid for the logos and the photos.
    fn png() -> Vec<u8> {
        let mut out = Vec::new();
        let image = image::RgbImage::from_fn(64, 64, |x, y| {
            image::Rgb([(x * 4) as u8, (y * 4) as u8, 128])
        });
        image::DynamicImage::ImageRgb8(image)
            .write_to(&mut std::io::Cursor::new(&mut out), image::ImageFormat::Png)
            .unwrap();
        out
    }

    #[tokio::test]
    #[ignore]
    async fn gen_db_fixture() {
        let out = PathBuf::from(std::env::var("DB_FIXTURE_OUT").expect("DB_FIXTURE_OUT"));
        let data = out.join("data");
        let export = out.join("export");
        std::fs::create_dir_all(&data).unwrap();
        std::fs::create_dir_all(&export).unwrap();
        let now: DateTime<Utc> = "2025-12-01T10:00:00Z".parse().unwrap();
        let language = Language::new(LanguageEnum::En);

        // at random, as in the app: those of the tests, one after another,
        // would be taken for the ones of the test that reads the fixture
        let new_id: crate::ids::NewId = Arc::new(Uuid::new_v4);
        let db = Database::new(db::open(&data.join("scout4all.db")).unwrap(), new_id.clone());
        let team_writer = SqliteTeamWriter::new(db.clone());
        let match_writer = SqliteMatchWriter::new(db.clone());
        let set_writer = SqliteSetWriter::new(db.clone(), language.clone());
        let set_reader = SqliteSetReader::new(db.clone(), language.clone());
        let match_reader = SqliteMatchReader::new(db.clone(), language.clone());
        let training = SqliteTraining::new(db.clone());
        let venues = SqliteVenues::new(db.clone());
        let videos = SqliteVideoProfiles(db.clone());
        let _ = &set_reader;
        // what the test of the fixture checks: the scores of the sets of
        // each match, as this version scouted them
        let mut expected: Map<String, Json> = Map::new();

        let mut team = team_writer
            .save(TeamInput::New {
                id: None,
                name: "Fixture Volley".to_string(),
                year: 2025,
                classification: Some(TeamClassificationEnum::Regional),
                gender: Some(GenderEnum::Women),
                country: CountryCode::known("IT"),
                players: vec![],
            })
            .await
            .unwrap();
        for (number, name, role) in PLAYERS {
            team_writer
                .save_player(
                    PlayerInput::New {
                        name: name.to_string(),
                        role,
                        number,
                        details: details(number),
                    },
                    &mut team,
                )
                .await
                .unwrap();
        }
        let gone = by_number(&team, 13);
        team_writer.remove_player(gone, &mut team).await.unwrap();
        team.players.sort_by_key(|p| p.number);
        // the images (v1.3): the logo of the team, the photo of number 1
        db.write(|tx| {
            set_team_logo(tx, &new_id, &team.id.to_string(), Some(&png()))?;
            set_person_photo(tx, &new_id, &by_number(&team, 1).to_string(), Some(&png()))
        })
        .unwrap();

        // a gym (v1.2) for the matches at home and the training
        let gym = venues
            .create(VenueInput {
                name: "Palestra Comunale".into(),
                address: "Via dello Sport 1, Arezzo".into(),
                map_url: String::new(),
                coordinates: Some((43.4633, 11.8796)),
                notes: "parcheggio sul retro".into(),
                pinned: true,
            })
            .unwrap();

        let mut scout = Scout {
            writer: &set_writer,
            rng: Rng::new(16),
            clock: "2025-10-04T16:00:00Z".parse().unwrap(),
        };

        // a finished match, at home, in a competition, in the gym
        let mut finished = match_writer
            .create(
                &team,
                MatchInput {
                    competition: Some(CompetitionInput::New {
                        name: "Serie C".into(),
                        format: crate::domain::CompetitionFormat::League,
                    }),
                    round: Some("3".into()),
                    venue_id: Some(gym.id),
                    ..MatchInput::against(
                        "Rivali Pisa",
                        date("2025-10-04T18:00:00+02:00"),
                        true,
                        8,
                        "notes of the match: rientro dopo l'infortunio",
                        roster(&team, &[11]),
                    )
                },
            )
            .await
            .unwrap();
        finished.team = team.clone();
        let lineups = [
            [1, 2, 3, 4, 5, 6],
            [4, 5, 6, 1, 2, 3],
            [2, 3, 4, 5, 6, 1],
            [5, 6, 1, 2, 3, 4],
            [1, 2, 3, 4, 5, 6],
        ];
        let mut serving = TeamSideEnum::Us;
        let (mut us, mut them) = (0, 0);
        let mut scores = vec![];
        for n in 1..=5u8 {
            let (winner, score) = scout
                .play(&finished, n, serving, lineups[(n - 1) as usize], None, n == 2)
                .await;
            scores.push(json!([score.0, score.1]));
            match winner {
                Some(TeamSideEnum::Us) => us += 1,
                Some(TeamSideEnum::Them) => them += 1,
                None => panic!("set not finished"),
            }
            serving = match serving {
                TeamSideEnum::Us => TeamSideEnum::Them,
                TeamSideEnum::Them => TeamSideEnum::Us,
            };
            if us == 3 || them == 3 {
                break;
            }
        }
        expected.insert(finished.id.to_string(), Json::from(scores));

        // a match in progress: one set and part of the second, away
        scout.clock = "2025-10-11T15:00:00Z".parse().unwrap();
        let mut in_progress = match_writer
            .create(
                &team,
                MatchInput::against(
                    "Polisportiva Lucca",
                    date("2025-10-11T17:00:00+02:00"),
                    false,
                    6,
                    "",
                    roster(&team, &[]),
                ),
            )
            .await
            .unwrap();
        in_progress.team = team.clone();
        let (_, a) = scout
            .play(&in_progress, 1, TeamSideEnum::Them, [9, 10, 11, 12, 5, 6], None, false)
            .await;
        let (_, b) = scout
            .play(&in_progress, 2, TeamSideEnum::Us, [1, 2, 3, 4, 5, 6], Some(40), false)
            .await;
        expected.insert(
            in_progress.id.to_string(),
            json!([[a.0, a.1], [b.0, b.1]]),
        );

        // a friendly match without sets
        let empty = match_writer
            .create(
                &team,
                MatchInput {
                    friendly: true,
                    ..MatchInput::against(
                        "Volley Siena",
                        date("2025-10-18T21:00:00+02:00"),
                        true,
                        6,
                        "",
                        roster(&team, &[10, 12]),
                    )
                },
            )
            .await
            .unwrap();
        expected.insert(empty.id.to_string(), json!([]));

        // a match scouted on its video: the files with name, size and
        // start, an anchor on the first event and a correction
        let video = match_writer
            .create(
                &team,
                MatchInput::against(
                    "Pallavolo Prato",
                    date("2025-11-08T18:30:00+01:00"),
                    false,
                    6,
                    "",
                    roster(&team, &[]),
                ),
            )
            .await
            .unwrap();
        let mut video = match_writer
            .save_source(&video, MatchSource::Scout4all, true)
            .await
            .unwrap();
        video.team = team.clone();
        scout.clock = video_midnight(&video) + Duration::seconds(95);
        let (_, a) = scout
            .play(&video, 1, TeamSideEnum::Us, [1, 2, 3, 4, 5, 6], None, false)
            .await;
        let (_, b) = scout
            .play(&video, 2, TeamSideEnum::Them, [4, 5, 6, 1, 2, 3], Some(25), false)
            .await;
        expected.insert(video.id.to_string(), json!([[a.0, a.1], [b.0, b.1]]));
        let first = EventRef::of_a(1, 0);
        let profile = VideoProfile {
            files: vec![
                VideoFile {
                    path: "/Users/coach/Movies/20251108 182500.mp4".into(),
                    name: Some("20251108 182500.mp4".into()),
                    start: Some(date("2025-11-08T18:25:00+01:00")),
                    size: Some(1_234_567),
                    ..Default::default()
                },
                VideoFile {
                    path: "content://com.android.providers.media.documents/document/video%3A42".into(),
                    name: Some("parte 2.mp4".into()),
                    ..Default::default()
                },
            ],
            anchor: Some(Anchor {
                at: video_midnight(&video) + Duration::seconds(95),
                offset_ms: 312_000,
                event: Some(first),
            }),
            ..Default::default()
        }
        .corrected(EventRef::of_a(1, 7), -1500);
        videos.write(&team.id, &video.id.to_string(), &profile).await.unwrap();

        // a match removed: it stays, removed
        let removed = match_writer
            .create(
                &team,
                MatchInput::against(
                    "Annullata",
                    date("2025-11-01T18:00:00+01:00"),
                    true,
                    6,
                    "",
                    roster(&team, &[]),
                ),
            )
            .await
            .unwrap();
        match_writer.remove(&team.id, &removed.id.to_string()).await.unwrap();

        // a second team with some persons of the first (the same persons)
        let mut u19 = team_writer
            .save(TeamInput::New {
                id: None,
                name: "Fixture Volley U19".to_string(),
                year: 2025,
                classification: Some(TeamClassificationEnum::LocalDivision),
                gender: Some(GenderEnum::Women),
                country: CountryCode::known("IT"),
                players: vec![],
            })
            .await
            .unwrap();
        for p in team.players.iter().filter(|p| p.number <= 8 && !p.deleted) {
            team_writer
                .save_player(PlayerInput::Existing(p.clone()), &mut u19)
                .await
                .unwrap();
        }
        team_writer
            .save_player(
                PlayerInput::New {
                    name: "Viola Marchi".into(),
                    role: RoleEnum::OppositeHitter,
                    number: 14,
                    details: PlayerDetails::default(),
                },
                &mut u19,
            )
            .await
            .unwrap();
        u19.players.sort_by_key(|p| p.number);
        let mut u19_match = match_writer
            .create(
                &u19,
                MatchInput::against(
                    "Rivali Pisa U19",
                    date("2025-11-15T15:00:00+01:00"),
                    true,
                    6,
                    "",
                    roster(&u19, &[14]),
                ),
            )
            .await
            .unwrap();
        u19_match.team = u19.clone();
        scout.clock = "2025-11-15T14:00:00Z".parse().unwrap();
        let (_, a) = scout
            .play(&u19_match, 1, TeamSideEnum::Us, [1, 2, 3, 4, 5, 6], None, false)
            .await;
        expected.insert(u19_match.id.to_string(), json!([[a.0, a.1]]));

        // a match scouted on both sides (v1.1): two teams of the fuzz of
        // the rallies, one set as the app saves it, touch by touch
        let (game, touches) = play_set(5);
        let side_team = |t: &FuzzTeam, name: &'static str| {
            let players: Vec<PlayerEntry> = t
                .everyone()
                .into_iter()
                .zip(1u8..)
                .map(|(id, number)| PlayerEntry {
                    id,
                    name: format!("{name} {number}"),
                    number,
                    role: Some(match number {
                        1 => RoleEnum::Setter,
                        7 | 8 => RoleEnum::Libero,
                        _ => RoleEnum::OutsideHitter,
                    }),
                    ..PlayerEntry::new(id)
                })
                .collect();
            TeamInput::New {
                id: None,
                name: name.into(),
                year: 2025,
                classification: None,
                gender: None,
                country: None,
                players,
            }
        };
        let side_a = team_writer.save(side_team(&game.a, "Lato A")).await.unwrap();
        let side_b = team_writer.save(side_team(&game.b, "Lato B")).await.unwrap();
        let mut both = match_writer
            .create(
                &side_a,
                MatchInput {
                    opponent: Opponent::Team(side_b.id),
                    ..MatchInput::against(
                        "",
                        date("2025-11-22T18:00:00+01:00"),
                        true,
                        6,
                        "",
                        game.a.everyone(),
                    )
                },
            )
            .await
            .unwrap();
        both.team = side_a.clone();
        match_writer.save_scouting(&both, ScoutingMode::Both).await.unwrap();
        let start = |t: &FuzzTeam, serving: TeamSideEnum| {
            SetEntry::new(1, serving, t.positions, t.libero, Some(t.fallback_libero), t.positions[0])
                .unwrap()
        };
        let (serves_a, serves_b) = match game.a_serves {
            true => (TeamSideEnum::Us, TeamSideEnum::Them),
            false => (TeamSideEnum::Them, TeamSideEnum::Us),
        };
        set_writer
            .create_both(&both, &start(&game.a, serves_a), &start(&game.b, serves_b))
            .await
            .unwrap();
        for (side, mut event) in touches.into_iter() {
            if event.event_type == EventTypeEnum::S {
                event.technique = Some(TechniqueEnum::Serve(ServeTypeEnum::Spin));
            }
            set_writer.append_touch(&both, 1, side, &event).await.unwrap();
        }
        let _: Option<Touch> = None;

        // the finished match in the upload queue, the statistics allowed
        let finished_matches = QueuedFinishedMatches {
            queue: Arc::new(QueueManager::new(
                Arc::new(SqliteQueue::new(db.clone())),
                Arc::new(SqliteQueue::new(db.clone())),
            )),
            enabled: Arc::new(AtomicBool::new(true)),
        };
        finished_matches.finished(team.id, finished.id.to_string(), now).await;

        // a match imported from DataVolley, into a new team
        let candidates: [(&str, &[u8]); 5] = [
            ("example_data.dvw", include_bytes!("fixtures/dvw/example_data.dvw")),
            ("PM06.dvw", include_bytes!("fixtures/dvw/PM06.dvw")),
            ("DCup-7.dvw", include_bytes!("fixtures/dvw/DCup-7.dvw")),
            ("example-click-scout.dvw", include_bytes!("fixtures/dvw/example-click-scout.dvw")),
            ("three_sets.dvw", include_bytes!("fixtures/three_sets.dvw")),
        ];
        let day = NaiveDate::from_ymd_opt(2025, 10, 25).unwrap();
        let offset = FixedOffset::east_opt(2 * 3600).unwrap();
        let (plan, opponent, mplan) = candidates
            .iter()
            .flat_map(|(name, bytes)| [(name, bytes, Side::Home), (name, bytes, Side::Visiting)])
            .find_map(|(name, bytes, side)| {
                let file = dvw::parse(bytes).ok()?;
                let plan = team_plan(
                    &file,
                    side,
                    TeamChoice::New {
                        classification: Some(TeamClassificationEnum::TopInternational),
                        gender: Some(GenderEnum::Women),
                        country: CountryCode::known("FR"),
                    },
                    &new_id,
                )
                .map_err(|e| println!("{name} {side:?}: team: {e:?}"))
                .ok()?;
                let opponent = opponent_plan(&file, side, &plan.team, OpponentChoice::Name, &new_id)
                    .map_err(|e| println!("{name} {side:?}: opponent: {e:?}"))
                    .ok()?;
                let mplan = match_plan(
                    &file,
                    side,
                    &plan,
                    &opponent,
                    match_date(&file, day, offset),
                    6,
                    language.labels(),
                )
                .map_err(|e| println!("{name} {side:?}: match: {e:?}"))
                .ok()?;
                println!("{name} {side:?}: imported");
                Some((plan, opponent, mplan))
            })
            .expect("a file to import");
        let imported = save_import(
            &plan,
            &opponent,
            &mplan,
            &team_writer,
            &match_reader,
            &match_writer,
            &set_writer,
            &finished_matches,
            now,
        )
        .await
        .expect("import");
        println!("imported {} into {}", imported.id, plan.team.name);
        let imported_scores: Vec<Json> = match_reader
            .read_single(&plan.team, &imported.id.to_string())
            .await
            .unwrap()
            .set_scores()
            .unwrap()
            .iter()
            .map(|(us, them)| json!([us, them]))
            .collect();
        expected.insert(imported.id.to_string(), Json::from(imported_scores));

        // the training (v1.2): a session completed with its activities and
        // who came, one planned, one removed
        let done = training
            .create_session(
                &team.id,
                SessionForm {
                    start: Some(
                        NaiveDate::from_ymd_opt(2025, 10, 7)
                            .unwrap()
                            .and_hms_opt(18, 30, 0)
                            .unwrap(),
                    ),
                    venue: Some(gym.id),
                    title: "Ricezione".into(),
                    objectives: "ricezione flottante".into(),
                    ..SessionForm::default()
                }
                .validate()
                .unwrap(),
            )
            .await
            .unwrap();
        let mut activities = vec![];
        for (name, status) in [
            ("Riscaldamento", ActivityStatus::Completed),
            ("Ricezione a tre", ActivityStatus::Completed),
            ("Partitella", ActivityStatus::Skipped),
        ] {
            activities.push(
                training
                    .add_activity(
                        &done.id,
                        ActivityInput {
                            name: name.into(),
                            description: String::new(),
                            planned_min: Some(20),
                            actual_min: Some(25),
                            notes: String::new(),
                            status,
                        },
                    )
                    .await
                    .unwrap()
                    .id,
            );
        }
        let sheet = training.attendance(&done.id).await.unwrap();
        let rows = sheet
            .rows
            .iter()
            .enumerate()
            .map(|(i, row)| AttendanceInput {
                status: match i % 4 {
                    0 | 1 => AttendanceStatus::Present,
                    2 => AttendanceStatus::Late,
                    _ => AttendanceStatus::Absent,
                },
                note: match i {
                    3 => "influenza".into(),
                    _ => String::new(),
                },
                ..AttendanceInput::from(row)
            })
            .collect();
        training.save_attendance(&done.id, rows).await.unwrap();
        training.complete_session(&done.id, activities).await.unwrap();
        training
            .create_session(
                &team.id,
                SessionForm {
                    start: Some(
                        NaiveDate::from_ymd_opt(2025, 12, 9)
                            .unwrap()
                            .and_hms_opt(18, 30, 0)
                            .unwrap(),
                    ),
                    ..SessionForm::default()
                }
                .validate()
                .unwrap(),
            )
            .await
            .unwrap();
        let dropped = training
            .create_session(
                &team.id,
                SessionForm {
                    start: Some(
                        NaiveDate::from_ymd_opt(2025, 10, 9)
                            .unwrap()
                            .and_hms_opt(18, 30, 0)
                            .unwrap(),
                    ),
                    ..SessionForm::default()
                }
                .validate()
                .unwrap(),
            )
            .await
            .unwrap();
        training.remove_session(&dropped.id).await.unwrap();

        // the matches listed, as the apps do: the cache of the summaries
        for t in [&team, &plan.team, &u19] {
            match_reader.read_summaries(t).await.unwrap();
        }

        let write = |name: String, zip: Vec<u8>| std::fs::write(export.join(name), zip).unwrap();
        write(
            format!("team_{}.zip", team.id),
            archive::export(&db, Subject::Team(team.id), now).unwrap(),
        );
        write(
            format!("team_with_matches_{}.zip", team.id),
            archive::export_with(&db, Subject::TeamWithMatches(team.id), Contacts::Included, now)
                .unwrap(),
        );
        write(
            format!("team_with_matches_{}.zip", u19.id),
            archive::export(&db, Subject::TeamWithMatches(u19.id), now).unwrap(),
        );
        write(
            format!("team_with_matches_{}.zip", plan.team.id),
            archive::export(&db, Subject::TeamWithMatches(plan.team.id), now).unwrap(),
        );
        for m in [&finished, &in_progress, &empty, &video, &u19_match, &imported, &both] {
            write(
                format!("match_{}.zip", m.id),
                archive::export(&db, Subject::Match(m.id.parse().unwrap()), now).unwrap(),
            );
        }
        write(
            format!("team_with_matches_{}.zip", side_a.id),
            archive::export(&db, Subject::TeamWithMatches(side_a.id), now).unwrap(),
        );
        write(
            format!("training_{}.zip", team.id),
            archive::export(&db, Subject::Training(team.id), now).unwrap(),
        );
        // the whole archive (v1.6)
        let settings: Map<String, Json> = Map::new();
        write(
            "whole.zip".into(),
            whole_archive::export(&db, &data, &settings, Contacts::Included, now).unwrap(),
        );
        // the points of each set as this version reads them back: A, and B
        // when both sides are scouted
        let mut expected: Map<String, Json> = Map::new();
        let all = [
            (&team, &finished),
            (&team, &in_progress),
            (&team, &empty),
            (&team, &video),
            (&u19, &u19_match),
            (&plan.team, &imported),
            (&side_a, &both),
        ];
        for (t, m) in all {
            let m = match_reader.read_single(t, &m.id.to_string()).await.unwrap();
            let sets: Vec<Json> = set_reader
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
            expected.insert(m.id.to_string(), Json::from(sets));
        }
        std::fs::write(
            out.join("expected.json"),
            serde_json::to_vec_pretty(&Json::Object(expected)).unwrap(),
        )
        .unwrap();
        // the database whole in its file, as the app leaves it when closed
        db.write(|tx| {
            tx.execute_batch("PRAGMA wal_checkpoint(TRUNCATE);")
                .map_err(crate::providers::sqlite::sqlite)
        })
        .ok();
    }
}
