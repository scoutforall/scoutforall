//! Removals on the database (D16; TODO/000, phase 1, point 5): of a team
//! only its flag is written, the rest is told by who reads and comes back
//! with it. Its matches against a name are hidden, the others stay to the
//! other team: B sees those of a removed A, without changing them; A has a
//! removed B as a name, its touches counting all the same; a person removed from the
//! registry keeps only its id, and the matches played keep them as an
//! anonymous player; a match is removed by either team, with its video.

#[cfg(test)]
mod tests {
    use crate::tests::PutTeam;
    use crate::tests::ids::{new_id, sequence};
    use crate::tests::video_sql::without_ids;
    use crate::{
        analytics::{
            queue::{PendingUpload, UploadQueue},
            upload::UploadSource,
        },
        constants::DEFAULT_MAX_SUBSTITUTIONS,
        domain::{Side, TeamRef, sql::Sql},
        localization::Language,
        match_form::{MatchForm, MatchInput, Opponent},
        providers::{
            match_reader::MatchReader,
            match_writer::MatchWriter,
            queue_reader::QueueReader,
            queue_writer::QueueWriter,
            set_writer::SetWriter,
            sqlite::{
                Database,
                archive::{Back, Contacts, Subject, export, import},
                matches::{SqliteMatchReader, SqliteMatchWriter},
                persons::SqlitePersons,
                queue::SqliteQueue,
                sets::{SqliteSetReader, SqliteSetWriter},
                sqlite,
                teams::{SqliteTeamReader, SqliteTeamWriter, TeamRemoval},
                upload::SqliteUploads,
                video::SqliteVideoProfiles,
                whole_archive::{self, contents},
            },
            team_reader::TeamReader,
            team_writer::{TeamInput, TeamWriter},
        },
        shapes::{
            enums::{EvalEnum, EventTypeEnum, RoleEnum, TeamSideEnum},
            r#match::{MatchEntry, PlayedMatch},
            player::PlayerEntry,
            set::SetEntry,
            snapshot::EventEntry,
            team::TeamEntry,
            technique::{ServeTypeEnum, TechniqueEnum},
        },
        video::{EventRef, StoredProfile, VideoFile, VideoProfile, VideoProfiles},
        zipped::unzip,
    };

    use rusqlite::params;
    use serde_json::Value as Json;
    use uuid::Uuid;

    struct P {
        db: Database,
        teams: SqliteTeamReader,
        team_writer: SqliteTeamWriter,
        matches: SqliteMatchReader,
        match_writer: SqliteMatchWriter,
        set_writer: SqliteSetWriter,
        queue: SqliteQueue,
        videos: SqliteVideoProfiles,
        persons: SqlitePersons,
    }

    fn providers() -> P {
        let db = Database::new(
            crate::db::open_in_memory().unwrap(),
            sequence(),
            crate::tests::clock::utc_now(),
        );
        let language = Language::default();
        P {
            teams: SqliteTeamReader::new(db.clone()),
            team_writer: SqliteTeamWriter::new(db.clone()),
            matches: SqliteMatchReader::new(db.clone(), language.clone()),
            match_writer: SqliteMatchWriter::new(db.clone()),
            set_writer: SqliteSetWriter::new(db.clone(), language),
            queue: SqliteQueue::new(db.clone()),
            videos: SqliteVideoProfiles(db.clone()),
            persons: SqlitePersons::new(db.clone()),
            db,
        }
    }

    fn players(team: &str) -> Vec<PlayerEntry> {
        use RoleEnum::*;
        [
            Setter,
            OutsideHitter,
            MiddleBlocker,
            OppositeHitter,
            OutsideHitter,
            MiddleBlocker,
            Libero,
        ]
        .into_iter()
        .zip(1..)
        .map(|(role, n)| PlayerEntry {
            id: new_id(),
            name: format!("{team} {n}"),
            role: Some(role),
            number: n,
            deleted: false,
            birth_date: chrono::NaiveDate::from_ymd_opt(2008, 3, n.into()),
            height_cm: Some(180),
            notes: "notes".into(),
            nationality: None,
            dominant_hand: None,
            federation_id: String::new(),
            email: String::new(),
            phone: String::new(),
            birth_place: String::new(),
        })
        .collect()
    }

    async fn team(p: &P, name: &str, players: Vec<PlayerEntry>) -> TeamEntry {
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

    fn serve(player: Uuid) -> EventEntry {
        EventEntry {
            timestamp: crate::tests::clock::now(),
            event_type: EventTypeEnum::S,
            player: Some(player),
            eval: Some(EvalEnum::Positive),
            target_player: None,
            technique: Some(TechniqueEnum::Serve(ServeTypeEnum::Float)),
            flags: Default::default(),
            attack: Default::default(),
        }
    }

    fn their_error() -> EventEntry {
        EventEntry {
            timestamp: crate::tests::clock::now(),
            event_type: EventTypeEnum::OE,
            player: None,
            eval: None,
            target_player: None,
            technique: None,
            flags: Default::default(),
            attack: Default::default(),
        }
    }

    /// A match of `team` against a name, at home, with a set: A serves and
    /// B misses.
    async fn scouted(p: &P, team: &TeamEntry) -> MatchEntry {
        let ids: Vec<Uuid> = team.players.iter().map(|p| p.id).collect();
        let m = p
            .match_writer
            .create(
                team,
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
        p.set_writer
            .create(
                &m,
                1,
                TeamSideEnum::Us,
                ids[..6].try_into().unwrap(),
                ids[6],
                None,
                ids[0],
                vec![serve(ids[0]), their_error()],
            )
            .await
            .unwrap();
        p.matches.read_single(team, &m.id).await.unwrap()
    }

    fn execute(db: &Database, sql: &str) {
        db.write(|tx| tx.execute_batch(sql).map_err(sqlite))
            .unwrap()
    }

    fn count(db: &Database, sql: &str) -> i64 {
        db.read(|tx| tx.query_row(sql, [], |r| r.get(0)).map_err(sqlite))
            .unwrap()
    }

    /// Team `b` plays the match as B; with `both`, B is scouted too: its
    /// roster, its lineup of the set and its reception error (B's touches
    /// written by hand: the projection of D8 doesn't exist yet).
    fn against(db: &Database, m: &MatchEntry, b: &TeamEntry, both: bool) {
        let scouting = match both {
            true => "both",
            false => "a",
        };
        execute(
            db,
            &format!(
                "UPDATE matches SET team_b = '{}', team_b_name = NULL, scouting = '{scouting}'
                 WHERE id = '{}'",
                b.id, m.id
            ),
        );
        if !both {
            return;
        }
        let ids: Vec<Uuid> = b.players.iter().map(|p| p.id).collect();
        db.write(|tx| {
            let run = |r: rusqlite::Result<usize>| r.map(|_| ()).map_err(sqlite);
            b.players.iter().try_for_each(|player| {
                run(tx.execute(
                    "INSERT INTO match_roster (match_id, team_id, person_id, number, role)
                     VALUES (?1, ?2, ?3, ?4, ?5)",
                    params![m.id, Sql(b.id), Sql(player.id), player.number, player.role],
                ))
            })?;
            run(tx.execute(
                "INSERT INTO set_lineups (match_id, set_number, side, p1, p2, p3, p4, p5, p6,
                     libero, fallback_libero, setter)
                 VALUES (?1, 1, 'b', ?2, ?3, ?4, ?5, ?6, ?7, ?8, NULL, ?2)",
                params![
                    m.id,
                    Sql(ids[0]),
                    Sql(ids[1]),
                    Sql(ids[2]),
                    Sql(ids[3]),
                    Sql(ids[4]),
                    Sql(ids[5]),
                    Sql(ids[6])
                ],
            ))?;
            run(tx.execute(
                "INSERT INTO events (id, match_id, set_number, seq, side, timestamp,
                     event_type, player, eval)
                 VALUES (?1, ?2, 1, 2, 'b', ?3, 'P', ?4, '=')",
                params![
                    Sql(new_id()),
                    m.id,
                    Sql(crate::tests::clock::now()),
                    Sql(ids[1])
                ],
            ))
        })
        .unwrap()
    }

    fn video() -> VideoProfile {
        VideoProfile {
            files: vec![VideoFile {
                id: None,
                name: None,
                path: "videos/match.mp4".into(),
                start: None,
                size: None,
                sha256: None,
            }],
            ..Default::default()
        }
        .corrected(EventRef::of_a(1, 1), 500)
    }

    fn video_rows(db: &Database) -> (i64, i64, i64) {
        (
            count(db, "SELECT count(*) FROM match_videos"),
            count(db, "SELECT count(*) FROM match_video_files"),
            count(db, "SELECT count(*) FROM match_video_corrections"),
        )
    }

    async fn queue(p: &P, matches: &[&MatchEntry], team: &TeamEntry) {
        p.queue
            .save(&UploadQueue::of(
                matches
                    .iter()
                    .map(|m| PendingUpload {
                        team_id: team.id,
                        match_id: m.id.clone(),
                        queued_at: 1,
                        retry_count: 0,
                    })
                    .collect(),
            ))
            .await
            .unwrap();
    }

    /// The set as replayed: the events, the score, who served first.
    fn replayed(m: &MatchEntry) -> Vec<(Vec<EventTypeEnum>, u8, u8, TeamSideEnum)> {
        m.sets
            .iter()
            .map(|set| {
                let snapshot = set.compute_snapshot(m.max_substitutions).unwrap();
                (
                    set.events.iter().map(|e| e.event_type).collect(),
                    snapshot.score_us,
                    snapshot.score_them,
                    set.serving_team,
                )
            })
            .collect()
    }

    /// What a removal may change, table by table.
    fn state(db: &Database) -> Vec<String> {
        [
            "SELECT id, name, deleted FROM teams ORDER BY id",
            "SELECT id, name, birth_date, height_cm, notes, deleted FROM persons ORDER BY id",
            "SELECT team_id, person_id, deleted FROM team_members ORDER BY team_id, person_id",
            "SELECT id, team_a, team_b, team_b_name, home, scouting, deleted FROM matches
             ORDER BY id",
            "SELECT match_id, team_id, person_id, number FROM match_roster
             ORDER BY match_id, team_id, person_id",
            "SELECT match_id, number, serving, deleted FROM sets ORDER BY match_id, number",
            "SELECT match_id, set_number, side, p1 FROM set_lineups
             ORDER BY match_id, set_number, side",
            "SELECT id, side, deleted FROM events ORDER BY id",
            "SELECT match_id FROM upload_queue ORDER BY position",
            "SELECT match_id FROM match_videos ORDER BY match_id",
            "SELECT match_id FROM match_summary ORDER BY match_id",
        ]
        .iter()
        .map(|sql| {
            db.read(|tx| {
                let mut statement = tx.prepare(sql).map_err(sqlite)?;
                let columns = statement.column_count();
                statement
                    .query_map([], |row| {
                        (0..columns)
                            .map(|i| {
                                row.get::<_, rusqlite::types::Value>(i)
                                    .map(|v| format!("{v:?}"))
                            })
                            .collect::<Result<Vec<_>, _>>()
                            .map(|v| v.join("|"))
                    })
                    .and_then(|rows| rows.collect::<Result<Vec<_>, _>>())
                    .map(|rows| format!("{sql}\n{}", rows.join("\n")))
                    .map_err(sqlite)
            })
            .unwrap()
        })
        .collect()
    }

    fn ids(matches: &[crate::shapes::listed::Listed<MatchEntry>]) -> Vec<String> {
        matches
            .iter()
            .map(|m| m.as_ref().unwrap().id.clone())
            .collect()
    }

    /// The confirmation tells how many matches stay to the other team and
    /// how many go: those against a name (or a removed team), not those
    /// removed already, not those of other teams.
    #[tokio::test]
    async fn the_confirmation_counts_the_matches() {
        let p = providers();
        let a = team(&p, "A", players("a")).await;
        let b = team(&p, "B", players("b")).await;
        let c = team(&p, "C", players("c")).await;
        assert_eq!(p.teams.removal(&a.id).unwrap(), TeamRemoval::default());
        let _against_a_name = scouted(&p, &a).await;
        let removed_already = scouted(&p, &a).await;
        p.match_writer
            .remove(&a.id, &removed_already.id)
            .await
            .unwrap();
        let against_b = scouted(&p, &a).await;
        against(&p.db, &against_b, &b, false);
        let as_b = scouted(&p, &c).await;
        against(&p.db, &as_b, &a, true);
        let against_a_removed_team = scouted(&p, &a).await;
        let gone = team(&p, "gone", vec![]).await;
        against(&p.db, &against_a_removed_team, &gone, false);
        execute(
            &p.db,
            &format!("UPDATE teams SET deleted = 1 WHERE id = '{}'", gone.id),
        );
        let _of_c = scouted(&p, &c).await;

        assert_eq!(
            p.teams.removal(&a.id).unwrap(),
            TeamRemoval {
                kept: 2,
                removed: 2,
                ..TeamRemoval::default()
            }
        );
        assert_eq!(
            p.teams.removal(&b.id).unwrap(),
            TeamRemoval {
                kept: 1,
                removed: 0,
                ..TeamRemoval::default()
            }
        );
        assert_eq!(
            p.teams.removal(&c.id).unwrap(),
            TeamRemoval {
                kept: 1,
                removed: 1,
                ..TeamRemoval::default()
            }
        );
        assert_eq!(p.teams.removal(&new_id()).unwrap(), TeamRemoval::default());

        let going = p.teams.removed_matches(&a.id).unwrap();
        assert_eq!(going.len(), 2);

        // and the removal does what the confirmation said
        p.team_writer.remove(&a.id).await.unwrap();
        assert_eq!(p.teams.removal(&a.id).unwrap(), TeamRemoval::default());
        assert_eq!(p.matches.played(&a).await.unwrap().len(), 0);
        assert_eq!(p.matches.played(&b).await.unwrap().len(), 1);
        assert_eq!(p.matches.played(&c).await.unwrap().len(), 2);
        // b has now the match alone: it would go with it
        assert_eq!(p.teams.removal(&b.id).unwrap().removed, 1);
    }

    /// The matches against a name go with the team, their video no longer read;
    /// the queue lets them drop when uploading, as a match removed.
    #[tokio::test]
    async fn the_matches_against_a_name_go_with_the_team() {
        let p = providers();
        let a = team(&p, "A", players("a")).await;
        let other = team(&p, "other", players("o")).await;
        let m = scouted(&p, &a).await;
        let theirs = scouted(&p, &other).await;
        p.videos.write_now(&a.id, &m.id, &video()).await.unwrap();
        p.videos
            .write_now(&other.id, &theirs.id, &video())
            .await
            .unwrap();
        assert_eq!(video_rows(&p.db), (2, 2, 2));

        p.team_writer.remove(&a.id).await.unwrap();
        assert!(!p.teams.exists(&a.id).await.unwrap());
        assert!(p.matches.read_all(&a).await.unwrap().is_empty());
        assert!(p.matches.played(&a).await.unwrap().is_empty());
        assert!(!p.matches.exists(&a, &m.id).await.unwrap());
        assert_eq!(p.videos.uses().await.unwrap().len(), 1);
        // the match and its video stay as they are, to come back
        assert_eq!(
            count(
                &p.db,
                &format!("SELECT deleted FROM matches WHERE id = '{}'", m.id)
            ),
            0
        );
        assert_eq!(video_rows(&p.db), (2, 2, 2));
        assert!(p.videos.read(&a.id, &m.id).await.is_err());
        assert_eq!(
            count(
                &p.db,
                &format!(
                    "SELECT count(*) FROM match_summary WHERE match_id = '{}'",
                    m.id
                )
            ),
            0
        );
        let left = p.matches.read_all(&other).await.unwrap();
        assert_eq!(ids(&left), vec![theirs.id.clone()]);
        assert_eq!(
            without_ids(p.videos.read(&other.id, &theirs.id).await.unwrap()),
            StoredProfile::Profile(video())
        );
        // removed again, or a team that isn't there: nothing happens
        let before = state(&p.db);
        p.team_writer.remove(&a.id).await.unwrap();
        p.team_writer.remove(&new_id()).await.unwrap();
        assert_eq!(state(&p.db), before);
    }

    /// The rows of all the tables, but the caches and the flag of the teams:
    /// what a removal of a team leaves as it is.
    fn untouched(db: &Database) -> Vec<String> {
        state(db)
            .into_iter()
            .filter(|t| !t.contains("FROM teams") && !t.contains("FROM match_summary"))
            .collect()
    }

    fn bring_back(db: &Database, team: &TeamEntry) {
        execute(
            db,
            &format!("UPDATE teams SET deleted = 0 WHERE id = '{}'", team.id),
        );
    }

    /// Everything a team is told of its matches.
    async fn told(p: &P, team: &TeamEntry) -> (Vec<PlayedMatch>, Vec<MatchEntry>) {
        (
            p.matches
                .played(team)
                .await
                .unwrap()
                .into_iter()
                .map(Result::unwrap)
                .collect(),
            p.matches.read_scouted(team).await.unwrap(),
        )
    }

    /// Team B removed, only A scouted: for A it's a name, the match changes
    /// as any other, and the form saved as it is keeps the link.
    #[tokio::test]
    async fn a_team_b_removed_becomes_its_name() {
        let p = providers();
        let a = team(&p, "A", players("a")).await;
        let b = team(&p, "Volley Pisa", players("b")).await;
        let m = scouted(&p, &a).await;
        against(&p.db, &m, &b, false);
        p.videos.write_now(&a.id, &m.id, &video()).await.unwrap();
        queue(&p, &[&m], &a).await;
        let before = p.matches.read_single(&a, &m.id).await.unwrap();
        let seen = (told(&p, &a).await, told(&p, &b).await);
        let rows = untouched(&p.db);

        p.team_writer.remove(&b.id).await.unwrap();
        assert_eq!(untouched(&p.db), rows);
        assert_eq!(p.matches.read_single(&a, &m.id).await.unwrap(), before);
        let (listed, _) = told(&p, &a).await;
        assert_eq!(
            (
                listed[0].summary.opponent.as_str(),
                listed[0].summary.opponent_team
            ),
            ("Volley Pisa", None)
        );
        assert_eq!(p.queue.load().await.unwrap().pending().len(), 1);
        assert!(p.videos.read(&a.id, &m.id).await.is_ok());

        // the form tells a name; saved as it is, B is still linked
        let (row, _) = p.matches.details(&a, &m.id).unwrap();
        assert_eq!(row.team_b, TeamRef::Name("Volley Pisa".into()));
        let form = MatchForm::of(&before, &row, None);
        assert_eq!(form.opponent_team, None);
        let input = MatchForm {
            notes: "a note".into(),
            ..form
        }
        .validate(&a, Some(&before))
        .unwrap();
        p.match_writer.update(&m, input.clone()).await.unwrap();
        // the sets change as those of any match against a name
        p.set_writer
            .append_event_now(&m, 1, &their_error())
            .await
            .unwrap();
        p.set_writer.remove_last_event_now(&m, 1).await.unwrap();
        bring_back(&p.db, &b);
        assert_eq!(
            (told(&p, &a).await.0, told(&p, &b).await.0),
            (seen.0.0, seen.1.0)
        );

        // another name written instead: the link is lost
        p.team_writer.remove(&b.id).await.unwrap();
        let other = MatchInput {
            opponent: Opponent::Name("Arezzo".into()),
            ..input
        };
        p.match_writer.update(&m, other).await.unwrap();
        assert_eq!(
            count(&p.db, "SELECT count(*) FROM matches WHERE team_b IS NULL"),
            1
        );
    }

    /// Both scouted, a point told only by B's touch: with B removed A keeps
    /// its score, B's side isn't shown, and the sets can't change until B
    /// is back.
    #[tokio::test]
    async fn the_touches_of_a_removed_b_still_count() {
        let p = providers();
        let a = team(&p, "A", players("a")).await;
        let b = team(&p, "B", players("b")).await;
        let m = scouted(&p, &a).await;
        // B's touches: only they tell the point
        execute(&p.db, "UPDATE events SET deleted = 1 WHERE seq = 1");
        against(&p.db, &m, &b, true);
        let before = p.matches.read_single(&a, &m.id).await.unwrap();
        let score = |m: &MatchEntry| (replayed(m)[0].1, replayed(m)[0].2);
        assert_eq!(score(&before), (1, 0));
        let seen = (told(&p, &a).await, told(&p, &b).await);
        assert!(p.matches.read_of_b(&a, &m.id).unwrap().is_some());
        let rows = untouched(&p.db);
        let uploads = SqliteUploads::new(p.db.clone(), Language::default());
        let sent = async || uploads.read(&a.id, &m.id).await.unwrap();
        assert!(sent().await.side_b.is_some());

        p.team_writer.remove(&b.id).await.unwrap();
        assert_eq!(untouched(&p.db), rows);
        // the statistics sent are of A only
        assert!(sent().await.side_b.is_none());
        let after = p.matches.read_single(&a, &m.id).await.unwrap();
        assert_eq!(after, before);
        assert_eq!(p.matches.read_of_b(&a, &m.id).unwrap(), None);
        assert!(p.matches.both_matches(&a).unwrap().is_empty());
        assert!(p.matches.origins_of_b(&a, &m.id).unwrap().is_empty());
        let sets = SqliteSetReader::new(p.db.clone(), Language::default());
        assert!(sets.read_touches(&m, 1).unwrap().is_none());

        let set = after.sets[0].clone();
        let again = SetEntry {
            set_number: 2,
            ..set.clone()
        };
        let w = &p.set_writer;
        assert!(w.append_event_now(&m, 1, &their_error()).await.is_err());
        let touch = w.append_touch_now(&m, 1, Side::A, &their_error()).await;
        assert!(touch.is_err());
        assert!(w.remove_last_touch_now(&m, 1).await.is_err());
        assert!(w.update_now(&m, &set).await.is_err());
        assert!(w.update_sides_now(&m, &set, None, &[]).await.is_err());
        assert!(w.create_both(&m, &again, &again).await.is_err());
        assert!(w.remove(&m, 1).await.is_err());
        assert!(p.match_writer.save_roster_of_b(&m, &[]).await.is_err());
        assert_eq!(untouched(&p.db), rows);

        // its own data can, B staying who it is
        let (row, _) = p.matches.details(&a, &m.id).unwrap();
        let form = MatchForm::of(&after, &row, None);
        let input = MatchForm {
            notes: "a note".into(),
            ..form
        }
        .validate(&a, Some(&after))
        .unwrap();
        p.match_writer.update(&m, input.clone()).await.unwrap();
        let other = MatchInput {
            opponent: Opponent::Name("Arezzo".into()),
            ..input
        };
        assert!(p.match_writer.update(&m, other).await.is_err());

        bring_back(&p.db, &b);
        execute(&p.db, "UPDATE matches SET notes = ''");
        assert_eq!((told(&p, &a).await, told(&p, &b).await), seen);
        assert!(w.remove_last_touch_now(&m, 1).await.unwrap().is_some());
    }

    /// Team A removed: B sees the match as it was, its opponent a name; it
    /// removes it and nothing else. It all comes back with A.
    #[tokio::test]
    async fn b_only_sees_the_match_of_a_removed_a() {
        for both in [false, true] {
            let p = providers();
            let a = team(&p, "Cortona", players("a")).await;
            let b = team(&p, "B", players("b")).await;
            let m = scouted(&p, &a).await;
            let other = scouted(&p, &b).await;
            against(&p.db, &m, &b, both);
            p.videos.write_now(&a.id, &m.id, &video()).await.unwrap();
            queue(&p, &[&m, &other], &a).await;
            let seen = (told(&p, &a).await, told(&p, &b).await);
            let queued = p.queue.load().await.unwrap();
            let rows = untouched(&p.db);

            p.team_writer.remove(&a.id).await.unwrap();
            assert_eq!(untouched(&p.db), rows);
            assert_eq!(told(&p, &a).await, (vec![], vec![]));
            let (listed, scouted) = told(&p, &b).await;
            let of_a = listed.iter().find(|l| l.summary.id == m.id).unwrap();
            assert_eq!(of_a.scouted_by, Some(a.id));
            assert_eq!(of_a.summary.opponent, "Cortona");
            assert_eq!(of_a.summary.opponent_team, None);
            assert_eq!(of_a.summary.sets, 1);
            // the statistics of B, when it's scouted
            assert_eq!(scouted, seen.1.1);
            let of_b = p.matches.played_as_b(&b, &m.id).unwrap().unwrap();
            assert_eq!((of_b.a.id, of_b.a_removed, of_b.home), (a.id, true, false));
            // the other is still to be sent, that of A waits
            let left = p.queue.load().await.unwrap();
            assert_eq!(left.pending().len(), 1);
            p.queue.save(&left).await.unwrap();

            let input = MatchInput::against("Cortona", m.date, true, 6, "", m.roster.clone());
            assert!(p.match_writer.update(&m, input).await.is_err());
            let venue = p.match_writer.save_venue_named(&m, "Gym", "").await;
            assert!(venue.is_err());
            let w = &p.set_writer;
            assert!(w.append_event_now(&m, 1, &their_error()).await.is_err());
            assert!(w.update_now(&m, &m.sets[0]).await.is_err());
            assert!(p.videos.read(&a.id, &m.id).await.is_err());
            assert!(p.videos.write_now(&b.id, &m.id, &video()).await.is_err());
            // B may import its own file of that match
            let day = m.date.date_naive();
            let there = p.matches.played_on(&[b.id], day).await.unwrap();
            assert!(there.iter().all(|t| t.id != m.id));

            bring_back(&p.db, &a);
            assert_eq!((told(&p, &a).await, told(&p, &b).await), seen, "{both}");
            let back = p.queue.load().await.unwrap();
            assert_eq!(back.pending().len(), queued.pending().len());

            p.team_writer.remove(&a.id).await.unwrap();
            assert!(p.matches.removable(&b).unwrap().contains(&m.id));
            p.match_writer.remove(&b.id, &m.id).await.unwrap();
            assert!(told(&p, &b).await.0.iter().all(|l| l.summary.id != m.id));
        }
    }

    /// Both teams removed: nobody sees the match, until one is back.
    #[tokio::test]
    async fn a_match_of_two_removed_teams_is_hidden() {
        let p = providers();
        let a = team(&p, "A", players("a")).await;
        let b = team(&p, "B", players("b")).await;
        let m = scouted(&p, &a).await;
        against(&p.db, &m, &b, true);
        p.videos.write_now(&a.id, &m.id, &video()).await.unwrap();
        let id: Uuid = m.id.parse().unwrap();
        let now = crate::tests::clock::now;
        p.team_writer.remove(&a.id).await.unwrap();
        assert!(export(&p.db, Subject::Match(id), now()).is_ok());
        p.team_writer.remove(&b.id).await.unwrap();
        assert!(export(&p.db, Subject::Match(id), now()).is_err());
        assert!(p.videos.uses().await.unwrap().is_empty());
        assert!(p.videos.pending_identities().await.unwrap().is_empty());
        bring_back(&p.db, &b);
        assert_eq!(told(&p, &b).await.0.len(), 1);
        assert_eq!(told(&p, &b).await.1.len(), 1);
    }

    /// A set removed hides its touches, the last one only; made again, the
    /// old ones never come back.
    #[tokio::test]
    async fn a_set_removed_is_brought_back_or_made_again() {
        let p = providers();
        let a = team(&p, "A", players("a")).await;
        let m = scouted(&p, &a).await;
        let ids: Vec<Uuid> = a.players.iter().map(|p| p.id).collect();
        let make = async |number: u8, events: Vec<EventEntry>| {
            p.set_writer
                .create(
                    &m,
                    number,
                    TeamSideEnum::Us,
                    ids[..6].try_into().unwrap(),
                    ids[6],
                    None,
                    ids[0],
                    events,
                )
                .await
                .unwrap()
        };
        // the first over, or there's no second
        loop {
            let first = &p.matches.read_single(&a, &m.id).await.unwrap().sets[0];
            let now = first.compute_snapshot(m.max_substitutions).unwrap();
            if now.get_set_winner(1).is_some() {
                break;
            }
            let point = their_error();
            p.set_writer.append_event_now(&m, 1, &point).await.unwrap();
        }
        make(2, vec![serve(ids[0]), their_error()]).await;
        let whole = p.matches.read_single(&a, &m.id).await.unwrap();
        let before = untouched(&p.db);
        assert!(p.set_writer.remove(&m, 1).await.is_err());
        p.set_writer.remove(&m, 3).await.unwrap();
        assert_eq!(untouched(&p.db), before);
        p.set_writer.remove(&m, 2).await.unwrap();
        p.set_writer.remove(&m, 2).await.unwrap();
        let left = p.matches.read_single(&a, &m.id).await.unwrap();
        assert_eq!(left.sets.len(), 1);
        execute(&p.db, "UPDATE sets SET deleted = 0");
        assert_eq!(p.matches.read_single(&a, &m.id).await.unwrap(), whole);

        // made again by each write that can
        let touches = |m: &MatchEntry| m.sets[1].events.len();
        let set = SetEntry {
            events: vec![their_error()],
            ..whole.sets[1].clone()
        };
        p.set_writer.remove(&m, 2).await.unwrap();
        make(2, vec![]).await;
        assert_eq!(touches(&p.matches.read_single(&a, &m.id).await.unwrap()), 0);
        make_again(&p, &a, &m, &set).await;
        let rows = "SELECT count(*) FROM events WHERE set_number = 2 AND deleted = 0";
        assert_eq!(count(&p.db, rows), 1);
    }

    async fn make_again(p: &P, a: &TeamEntry, m: &MatchEntry, set: &SetEntry) {
        for sides in [false, true] {
            p.set_writer.remove(m, 2).await.unwrap();
            let old = count(&p.db, "SELECT count(*) FROM events");
            match sides {
                false => p.set_writer.update_now(m, set).await.unwrap(),
                true => {
                    let touches: Vec<_> = set.events.iter().map(|e| (Side::A, e.clone())).collect();
                    p.set_writer
                        .update_sides_now(m, set, None, &touches)
                        .await
                        .unwrap()
                }
            }
            let now = p.matches.read_single(a, &m.id).await.unwrap();
            assert_eq!(now.sets[1].events, set.events);
            // a row of its own, never an old one written over
            assert_eq!(count(&p.db, "SELECT count(*) FROM events"), old + 1);
        }
    }

    /// Who left the team, told only by a touch of a removed set: out of the
    /// list, of the archive, of the match read again elsewhere; back with
    /// the set, as its correction of the video.
    #[tokio::test]
    async fn who_only_a_removed_set_tells_of_is_not_listed() {
        let p = providers();
        let mut a = team(&p, "A", players("a")).await;
        let gone = PlayerEntry {
            name: "gone".into(),
            number: 20,
            ..players("x").remove(1)
        };
        p.team_writer
            .add_players(&a.id, std::slice::from_ref(&gone))
            .await
            .unwrap();
        let m = scouted(&p, &a).await;
        p.set_writer
            .append_event_now(&m, 1, &serve(a.players[0].id))
            .await
            .unwrap();
        // as an archive of before could have it: in a touch, not on the roster
        execute(
            &p.db,
            &format!("UPDATE events SET player = '{}' WHERE seq = 2; ", gone.id),
        );
        p.videos
            .write_now(&a.id, &m.id, &video().corrected(EventRef::of_a(1, 0), 300))
            .await
            .unwrap();
        let profile = p.videos.read(&a.id, &m.id).await.unwrap();
        p.team_writer.remove_player(gone.id, &mut a).await.unwrap();
        let listed = async |p: &P| {
            let team = p.teams.read_single(&a.id).await.unwrap();
            team.find_player(gone.id).is_some()
        };
        let exported = |p: &P| {
            let now = crate::tests::clock::now();
            let archive = export(&p.db, Subject::TeamWithMatches(a.id), now).unwrap();
            let persons = unzip(&archive)
                .unwrap()
                .into_iter()
                .find(|(name, _)| name == "persons.json")
                .map(|(_, data)| String::from_utf8(data).unwrap());
            (persons.unwrap().contains(&gone.id.to_string()), archive)
        };
        assert!(listed(&p).await);
        assert!(exported(&p).0);

        p.set_writer.remove(&m, 1).await.unwrap();
        assert!(!listed(&p).await);
        let (there, archive) = exported(&p);
        assert!(!there);
        let team_now = p.teams.read_single(&a.id).await.unwrap();
        let read = p.matches.read_single(&team_now, &m.id).await.unwrap();
        assert!(read.sets.is_empty());
        let elsewhere = providers();
        import(&elsewhere.db, &archive, &Language::default()).unwrap();
        assert!(!listed(&elsewhere).await);
        assert_eq!(
            import(&p.db, &archive, &Language::default())
                .unwrap()
                .matches,
            0
        );
        assert!(!listed(&p).await);

        execute(&p.db, "UPDATE sets SET deleted = 0");
        assert!(listed(&p).await);
        assert_eq!(p.videos.read(&a.id, &m.id).await.unwrap(), profile);
    }

    /// The archives with a removed team: whole, with its flag, its players
    /// only those the match tells of, by name; brought elsewhere it's seen
    /// alike. Importing a file that has it brings it back with all it hid.
    #[tokio::test]
    async fn a_removed_team_goes_and_comes_back_with_the_archives() {
        let now = crate::tests::clock::now;
        let language = Language::default();
        for both in [false, true] {
            let p = providers();
            let a = team(&p, "A", players("a")).await;
            let b = team(&p, "B", players("b")).await;
            let bench = PlayerEntry {
                number: 30,
                name: "never called".into(),
                ..players("x").remove(1)
            };
            p.team_writer
                .add_players(&a.id, std::slice::from_ref(&bench))
                .await
                .unwrap();
            let m = scouted(&p, &a).await;
            against(&p.db, &m, &b, both);
            let alone = scouted(&p, &a).await;
            let not_told = scouted(&p, &a).await;
            let archive = |subject| export(&p.db, subject, now()).unwrap();
            let (id, alone_id): (Uuid, Uuid) = (m.id.parse().unwrap(), alone.id.parse().unwrap());
            let of_m = archive(Subject::Match(id));
            let of_alone = archive(Subject::Match(alone_id));
            let seen = (told(&p, &a).await, told(&p, &b).await);

            p.team_writer.remove(&a.id).await.unwrap();
            let without_a = archive(Subject::TeamWithMatches(b.id));
            let text = |name: &str| {
                unzip(&without_a)
                    .unwrap()
                    .into_iter()
                    .find(|(file, _)| file == name)
                    .map(|(_, data)| String::from_utf8(data).unwrap())
                    .unwrap()
            };
            assert!(!text("persons.json").contains("never called"));
            assert!(text("persons.json").contains("a 1"));
            let persons: Json = serde_json::from_str(&text("persons.json")).unwrap();
            for person in persons.as_array().unwrap() {
                let of_a = person["name"].as_str().unwrap().starts_with("a ");
                assert_eq!(person["notes"] == "", of_a, "{person}");
            }
            assert!(!text("matches.json").contains(&alone.id));
            let elsewhere = providers();
            import(&elsewhere.db, &without_a, &language).unwrap();
            let there = elsewhere.teams.read_single(&b.id).await.unwrap();
            assert_eq!(told(&elsewhere, &there).await.0, told(&p, &b).await.0);
            assert_eq!(elsewhere.teams.read_all().await.unwrap().len(), 1);
            // here nothing changes: A is still removed
            import(&p.db, &without_a, &language).unwrap();
            assert!(!p.teams.exists(&a.id).await.unwrap());

            // the file of a match hidden with A: added, and the rest is back
            let imported = import(&p.db, &of_alone, &language).unwrap();
            assert_eq!((imported.matches, imported.matches_here), (1, 0));
            let back = Back {
                teams: 1,
                matches: 1,
                sessions: 0,
            };
            assert_eq!(imported.back, back);
            assert_eq!((told(&p, &a).await, told(&p, &b).await), seen);

            // the file of the match B still sees: it brings A back too
            p.team_writer.remove(&a.id).await.unwrap();
            let imported = import(&p.db, &of_m, &language).unwrap();
            assert_eq!((imported.back.teams, imported.back.matches), (1, 2));
            assert_eq!((told(&p, &a).await, told(&p, &b).await), seen);
            // and again: nothing to import
            assert!(import(&p.db, &of_m, &language).is_err());

            // B removed: the match of A is whole, elsewhere too
            p.team_writer.remove(&b.id).await.unwrap();
            let without_b = archive(Subject::TeamWithMatches(a.id));
            let elsewhere = providers();
            import(&elsewhere.db, &without_b, &language).unwrap();
            let there = elsewhere.teams.read_single(&a.id).await.unwrap();
            assert_eq!(told(&elsewhere, &there).await.0, told(&p, &a).await.0);

            // what was removed by itself stays so when its team comes back
            execute(
                &p.db,
                &format!(
                    "UPDATE matches SET deleted = 1 WHERE id = '{}'",
                    not_told.id
                ),
            );
            p.team_writer.remove(&a.id).await.unwrap();
            let imported = import(&p.db, &of_alone, &language).unwrap();
            assert_eq!(imported.back.teams, 1);
            let left = told(&p, &a).await.0;
            assert!(left.iter().all(|l| l.summary.id != not_told.id));
        }
    }

    /// The whole archive: what's seen, with what it takes to show it, and
    /// nothing hidden; what it says it holds is what it holds.
    #[tokio::test]
    async fn the_whole_archive_holds_what_is_seen() {
        let p = providers();
        let a = team(&p, "A", players("a")).await;
        let b = team(&p, "B", players("b")).await;
        let m = scouted(&p, &a).await;
        against(&p.db, &m, &b, true);
        let hidden = scouted(&p, &a).await;
        for m in [&m, &hidden] {
            p.videos.write_now(&a.id, &m.id, &video()).await.unwrap();
        }
        p.team_writer.remove(&a.id).await.unwrap();
        let folder = tempfile::tempdir().unwrap();
        let held = contents(&p.db, folder.path()).unwrap();
        assert_eq!((held.teams, held.matches, held.videos), (1, 1, 1));
        let archive = whole_archive::export(
            &p.db,
            folder.path(),
            &Default::default(),
            Contacts::Left,
            crate::tests::clock::now(),
        )
        .unwrap();
        // every match of it is read and replayed
        assert!(whole_archive::check(&archive, &Language::default()).is_ok());
        let rows = |name: &str| -> Vec<Json> {
            unzip(&archive)
                .unwrap()
                .into_iter()
                .find(|(file, _)| file == name)
                .map(|(_, data)| serde_json::from_slice(&data).unwrap())
                .unwrap()
        };
        let matches = rows("matches.json");
        assert_eq!(matches.len(), 1);
        assert_eq!(matches[0]["id"], m.id.as_str());
        assert_eq!(rows("match_videos.json").len(), 1);
        let removed: Vec<Json> = rows("teams.json")
            .into_iter()
            .filter(|t| t["deleted"] == 1)
            .collect();
        assert_eq!(removed.len(), 1);
        assert_eq!(removed[0]["id"], a.id.to_string());
        assert_eq!(rows("events.json").len(), 3);
    }

    /// Who played stays on the roster of A, whoever asks; the others may go.
    #[tokio::test]
    async fn who_played_stays_on_the_roster_of_a() {
        let p = providers();
        let a = team(&p, "A", players("a")).await;
        let bench = PlayerEntry {
            number: 30,
            ..players("x").remove(1)
        };
        let a = p
            .team_writer
            .add_players(&a.id, std::slice::from_ref(&bench))
            .await
            .unwrap();
        let m = scouted(&p, &a).await;
        let with = |roster: Vec<Uuid>| MatchInput::against("X", m.date, true, 6, "", roster);
        let all: Vec<Uuid> = a.players.iter().map(|p| p.id).collect();
        let but = |who: Uuid| {
            all.iter()
                .copied()
                .filter(|p| *p != who)
                .collect::<Vec<_>>()
        };
        let before = untouched(&p.db);
        for player in &all[..7] {
            let refused = p.match_writer.update(&m, with(but(*player))).await;
            assert!(refused.is_err(), "{player}");
        }
        assert_eq!(untouched(&p.db), before);
        p.match_writer
            .update(&m, with(but(bench.id)))
            .await
            .unwrap();
    }

    /// The first roster of a match played without one has whoever played;
    /// without one it can stay.
    #[tokio::test]
    async fn the_first_roster_has_who_played() {
        let p = providers();
        let a = team(&p, "A", players("a")).await;
        let m = scouted(&p, &a).await;
        execute(&p.db, "UPDATE match_roster SET deleted = 1");
        let with = |roster: Vec<Uuid>| MatchInput::against("X", m.date, true, 6, "", roster);
        let all: Vec<Uuid> = a.players.iter().map(|p| p.id).collect();
        p.match_writer.update(&m, with(vec![])).await.unwrap();
        let before = untouched(&p.db);
        let but_the_first = all[1..].to_vec();
        assert!(
            p.match_writer
                .update(&m, with(but_the_first))
                .await
                .is_err()
        );
        assert_eq!(untouched(&p.db), before);
        p.match_writer.update(&m, with(all)).await.unwrap();
        // chosen, it isn't emptied
        assert!(p.match_writer.update(&m, with(vec![])).await.is_err());
    }

    /// A queue read while the team was removed, saved once it's back:
    /// its matches still wait; those read and sent go.
    #[tokio::test]
    async fn a_queue_read_before_the_team_is_back_loses_nothing() {
        let p = providers();
        let a = team(&p, "A", players("a")).await;
        let c = team(&p, "C", players("c")).await;
        let (m, of_c) = (scouted(&p, &a).await, scouted(&p, &c).await);
        queue(&p, &[&m], &a).await;
        queue(&p, &[&of_c], &c).await;
        p.team_writer.remove(&a.id).await.unwrap();
        let mut read = p.queue.load().await.unwrap();
        assert_eq!(read.pending().len(), 1);
        execute(&p.db, "UPDATE teams SET deleted = 0");
        read.dequeue(&c.id, &of_c.id);
        p.queue.save(&read).await.unwrap();
        let left = p.queue.load().await.unwrap();
        let left: Vec<&str> = left.pending().iter().map(|q| q.match_id.as_str()).collect();
        assert_eq!(left, vec![m.id.as_str()]);
    }

    /// A removal fails as a whole: nothing changes.
    #[tokio::test]
    async fn a_removal_is_all_or_nothing() {
        let p = providers();
        let a = team(&p, "A", players("a")).await;
        let b = team(&p, "B", players("b")).await;
        let _against_a_name = scouted(&p, &a).await;
        let m = scouted(&p, &a).await;
        against(&p.db, &m, &b, true);
        let as_b = scouted(&p, &b).await;
        against(&p.db, &as_b, &a, false);
        p.videos.write_now(&a.id, &m.id, &video()).await.unwrap();
        queue(&p, &[&m], &a).await;
        p.matches.read_summaries(&a).await.unwrap();
        let before = state(&p.db);
        execute(
            &p.db,
            "CREATE TEMP TRIGGER no_removal BEFORE UPDATE OF deleted ON teams
             BEGIN SELECT RAISE(ABORT, 'no'); END;",
        );
        assert!(p.team_writer.remove(&a.id).await.is_err());
        assert_eq!(state(&p.db), before);
        execute(&p.db, "DROP TRIGGER no_removal");
        p.team_writer.remove(&a.id).await.unwrap();
        assert_ne!(state(&p.db), before);
    }

    /// A match is one for both teams (D2): either removes it, and
    /// its video is no longer read; a team that doesn't play it doesn't.
    #[tokio::test]
    async fn team_a_removes_a_match() {
        let p = providers();
        let a = team(&p, "A", players("a")).await;
        let b = team(&p, "B", players("b")).await;
        let c = team(&p, "C", players("c")).await;
        let m = scouted(&p, &a).await;
        against(&p.db, &m, &b, false);
        p.videos.write_now(&a.id, &m.id, &video()).await.unwrap();
        let before = state(&p.db);
        p.match_writer.remove(&c.id, &m.id).await.unwrap();
        assert_eq!(state(&p.db), before);
        // B leaves it to A, as long as A is there
        assert!(p.match_writer.remove(&b.id, &m.id).await.is_err());
        assert_eq!(state(&p.db), before);
        assert!(p.matches.removable(&b).unwrap().is_empty());
        assert!(p.matches.removable(&a).unwrap().contains(&m.id));
        p.match_writer.remove(&a.id, &m.id).await.unwrap();
        assert!(p.matches.read_all(&a).await.unwrap().is_empty());
        assert_eq!(video_rows(&p.db), (1, 1, 1), "it stays with the match");
        assert!(p.videos.read(&a.id, &m.id).await.is_err());
        // removed again: nothing more
        let before = state(&p.db);
        p.match_writer.remove(&a.id, &m.id).await.unwrap();
        assert_eq!(state(&p.db), before);
    }

    /// The persons of a removed team stay in the registry with their
    /// details, in the other teams too.
    #[tokio::test]
    async fn the_persons_stay_with_their_team_removed() {
        let p = providers();
        let a = team(&p, "A", players("a")).await;
        let c = team(&p, "C", a.players.clone()).await;
        scouted(&p, &a).await;
        let persons = state(&p.db)[1].clone();
        p.team_writer.remove(&a.id).await.unwrap();
        assert_eq!(state(&p.db)[1], persons);
        assert_eq!(p.teams.read_single(&c.id).await.unwrap(), c);
    }

    fn person_row(db: &Database, id: Uuid) -> String {
        db.read(|tx| {
            tx.query_row(
                "SELECT name, birth_date, height_cm, notes, deleted FROM persons WHERE id = ?1",
                [Sql(id)],
                |r| {
                    Ok(format!(
                        "{:?}|{:?}|{:?}|{:?}|{:?}",
                        r.get::<_, String>(0)?,
                        r.get::<_, Option<String>>(1)?,
                        r.get::<_, Option<i64>>(2)?,
                        r.get::<_, String>(3)?,
                        r.get::<_, i64>(4)?
                    ))
                },
            )
            .map_err(sqlite)
        })
        .unwrap()
    }

    /// A person removed from the registry: only id and flag are left, out
    /// of every team; a match keeps them as an anonymous player with the
    /// number of its roster, and its replay doesn't change.
    #[tokio::test]
    async fn a_person_removed_keeps_only_the_id() {
        let p = providers();
        let a = team(&p, "A", players("a")).await;
        let c = team(&p, "C", a.players.clone()).await;
        let m = scouted(&p, &a).await;
        let gone = a.players[1].id;
        execute(
            &p.db,
            &format!("UPDATE match_roster SET number = 77 WHERE person_id = '{gone}'"),
        );
        let before = p.matches.read_single(&a, &m.id).await.unwrap();
        let snapshots: Vec<String> = before
            .sets
            .iter()
            .map(|s| format!("{:?}", s.compute_snapshot(before.max_substitutions)))
            .collect();
        let summaries = p.matches.read_summaries(&a).await.unwrap();
        let persons = count(&p.db, "SELECT count(*) FROM persons");

        p.persons.remove(&gone).unwrap();
        assert_eq!(person_row(&p.db, gone), r#"""|None|None|""|1"#);
        assert_eq!(count(&p.db, "SELECT count(*) FROM persons"), persons);
        assert_eq!(
            count(
                &p.db,
                &format!(
                    "SELECT count(*) FROM team_members WHERE person_id = '{gone}' AND deleted = 1"
                )
            ),
            2
        );
        // the others keep their details
        assert_eq!(
            count(
                &p.db,
                "SELECT count(*) FROM persons WHERE deleted = 0 AND notes = 'notes'"
            ),
            6
        );
        // the lists read the match again
        assert_eq!(count(&p.db, "SELECT count(*) FROM match_summary"), 0);
        assert_eq!(p.matches.read_summaries(&a).await.unwrap(), summaries);

        // the team as it reads now: the match takes it from the caller
        let fresh = p.teams.read_single(&a.id).await.unwrap();
        let after = p.matches.read_single(&fresh, &m.id).await.unwrap();
        // in the roster of the match (`deleted` there is "out of the
        // roster"): anonymous, with the number of the match
        let player = after.team.find_player(gone).unwrap();
        assert_eq!(
            (
                player.deleted,
                player.name.as_str(),
                player.number,
                player.notes.as_str()
            ),
            (false, "", 77, "")
        );
        assert_eq!((player.birth_date, player.height_cm), (None, None));
        assert_eq!(after.sets, before.sets);
        assert_eq!(
            after
                .sets
                .iter()
                .map(|s| format!("{:?}", s.compute_snapshot(after.max_substitutions)))
                .collect::<Vec<_>>(),
            snapshots
        );
        // in the team the match tells of them, removed; not in the other
        let team_a = p.teams.read_single(&a.id).await.unwrap();
        let in_a = team_a.find_player(gone).unwrap();
        assert_eq!((in_a.deleted, in_a.name.as_str()), (true, ""));
        assert_eq!(team_a.active_players().len(), 6);
        let team_c = p.teams.read_single(&c.id).await.unwrap();
        assert!(team_c.find_player(gone).is_none());
        assert_eq!(team_c.players.len(), 6);
    }

    /// Removed again: nothing more; a person who isn't there: an error.
    #[tokio::test]
    async fn a_person_is_removed_once() {
        let p = providers();
        let a = team(&p, "A", players("a")).await;
        let gone = a.players[0].id;
        p.persons.remove(&gone).unwrap();
        let before = state(&p.db);
        p.persons.remove(&gone).unwrap();
        assert_eq!(state(&p.db), before);
        assert!(p.persons.remove(&new_id()).is_err());
        assert_eq!(state(&p.db), before);
    }

    /// A team saved as it was read before the removal doesn't bring the
    /// details back.
    #[tokio::test]
    async fn an_old_copy_of_the_team_doesnt_bring_them_back() {
        let p = providers();
        let a = team(&p, "A", players("a")).await;
        let m = scouted(&p, &a).await;
        let gone = a.players[1].id;
        p.persons.remove(&gone).unwrap();
        p.team_writer.put(a.clone()).await.unwrap();
        assert_eq!(person_row(&p.db, gone), r#"""|None|None|""|1"#);
        assert_eq!(
            count(
                &p.db,
                &format!("SELECT deleted FROM team_members WHERE person_id = '{gone}'")
            ),
            1
        );
        // the team as it reads now: the match takes it from the caller
        let fresh = p.teams.read_single(&a.id).await.unwrap();
        let read = p.matches.read_single(&fresh, &m.id).await.unwrap();
        let player = read.team.find_player(gone).unwrap();
        assert_eq!(player.name, "");
        let player = fresh.find_player(gone).unwrap();
        assert_eq!((player.deleted, player.name.as_str()), (true, ""));
    }

    /// An archive of the match carries the person without details.
    #[tokio::test]
    async fn an_archive_carries_only_the_id() {
        let p = providers();
        let a = team(&p, "A", players("a")).await;
        let m = scouted(&p, &a).await;
        let gone = a.players[1].id;
        p.persons.remove(&gone).unwrap();
        let zip = export(
            &p.db,
            Subject::Match(Uuid::parse_str(&m.id).unwrap()),
            crate::tests::clock::now(),
        )
        .unwrap();
        let (_, persons) = unzip(&zip)
            .unwrap()
            .into_iter()
            .find(|(name, _)| name == "persons.json")
            .unwrap();
        let persons: Vec<Json> = serde_json::from_slice(&persons).unwrap();
        let row = persons
            .iter()
            .find(|r| r["id"] == gone.to_string())
            .unwrap();
        assert_eq!(
            (
                &row["name"],
                &row["birth_date"],
                &row["height_cm"],
                &row["notes"],
                &row["deleted"]
            ),
            (
                &Json::from(""),
                &Json::Null,
                &Json::Null,
                &Json::from(""),
                &Json::from(1)
            )
        );
    }
}
