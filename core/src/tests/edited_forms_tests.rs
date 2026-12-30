//! The forms of the competitions, the gyms and the training saved on what
//! another window changed meanwhile: only what was changed in the form is
//! written, the same part changed in both is told and nothing is written.

#[cfg(test)]
mod tests {
    use crate::{
        competition_form::{CompetitionForm, CompetitionFormError, CompetitionPart},
        domain::{Competition, CompetitionFormat},
        errors::{AppError, FormError},
        localization::{Labels, labels},
        providers::{
            sqlite::{
                competitions::{SqliteCompetitions, insert_competition},
                training::SqliteTraining,
                venues::SqliteVenues,
            },
            team_writer::{PlayerDetails, PlayerInput, TeamInput, TeamWriter},
            training_cycles::TrainingCycles,
            training_reader::TrainingReader,
            training_writer::TrainingWriter,
        },
        shapes::{
            country::CountryCode,
            enums::{GenderEnum, LanguageEnum, RoleEnum, TeamClassificationEnum},
            team::TeamEntry,
        },
        tests::{Sqlite, ids::new_id},
        training::{
            ActivityStatus, AttendanceInput, AttendanceStatus, SessionStatus,
            cycles::{CycleForm, CycleFormError, Level},
            form::{ActivityForm, ActivityFormError, SessionForm, SessionFormError, TrainingPart},
            series::{Band, SeriesInput, SeriesScope},
            venue::{VenueForm, VenueFormError},
        },
    };
    use chrono::{NaiveDate, NaiveDateTime, NaiveTime, Weekday};
    use uuid::Uuid;

    const IT: &Labels = labels(LanguageEnum::It);

    fn day(d: u32) -> NaiveDate {
        NaiveDate::from_ymd_opt(2026, 12, d).unwrap()
    }

    fn at(d: u32, hour: u32) -> NaiveDateTime {
        day(d).and_hms_opt(hour, 0, 0).unwrap()
    }

    async fn team(p: &Sqlite) -> TeamEntry {
        p.team_writer
            .save(TeamInput::New {
                id: None,
                name: "Cortona Volley".into(),
                year: 2026,
                classification: Some(TeamClassificationEnum::Regional),
                gender: Some(GenderEnum::Women),
                country: CountryCode::known("IT"),
                players: vec![],
            })
            .await
            .unwrap()
    }

    async fn player(p: &Sqlite, team: &mut TeamEntry, name: &str, number: u8) -> Uuid {
        p.team_writer
            .save_player(
                PlayerInput::New {
                    name: name.into(),
                    role: RoleEnum::Setter,
                    number,
                    details: PlayerDetails::default(),
                },
                team,
            )
            .await
            .unwrap()
            .id
    }

    fn refusal<T: std::fmt::Debug>(saved: Result<T, AppError>) -> FormError {
        match saved {
            Err(AppError::Form(e)) => e,
            other => panic!("not refused by its form: {other:?}"),
        }
    }

    fn training(p: &Sqlite) -> SqliteTraining {
        SqliteTraining::new(p.db.clone())
    }

    #[test]
    fn a_competition_keeps_what_the_other_window_changed() {
        let p = Sqlite::new();
        let competitions = SqliteCompetitions::new(p.db.clone());
        let make = |name: &str| {
            let id = new_id();
            let c = Competition {
                id,
                name: name.into(),
                format: CompetitionFormat::Cup,
                season: Some("2026/2027".into()),
                gender: None,
                country: None,
                friendly: false,
                deleted: false,
            };
            p.db.write(|tx| insert_competition(tx, &c)).unwrap();
            id
        };
        let (coppa, torneo) = (make("Coppa"), make("Torneo"));
        let form = |id: Uuid| {
            let all = competitions.read_all().unwrap();
            CompetitionForm::of(all.iter().find(|c| c.id == id).unwrap())
        };
        let read = form(coppa);
        let with = |edit: fn(&mut CompetitionForm)| {
            let mut mine = read.clone();
            edit(&mut mine);
            competitions.edit(coppa, &read, &mine)
        };
        with(|f| f.name = "Girone".into()).unwrap();
        with(|f| f.friendly = true).unwrap();
        let both = CompetitionForm {
            name: "Girone".into(),
            friendly: true,
            ..read.clone()
        };
        assert_eq!(form(coppa), both);
        // the same name twice is no conflict, another one is
        with(|f| f.name = " Girone ".into()).unwrap();
        assert_eq!(
            refusal(with(|f| {
                f.name = "Finale".into();
                f.format = CompetitionFormat::League;
            })),
            FormError::Competition(CompetitionFormError::Changed(CompetitionPart::Name))
        );
        assert_eq!(form(coppa), both);
        // the name another one took meanwhile
        let read = form(torneo);
        let mine = CompetitionForm {
            name: "girone".into(),
            ..read.clone()
        };
        assert_eq!(
            refusal(competitions.edit(torneo, &read, &mine)),
            FormError::Competition(CompetitionFormError::AlreadyThere)
        );
    }

    #[test]
    fn a_gym_keeps_what_the_other_window_changed() {
        let p = Sqlite::new();
        let venues = SqliteVenues::new(p.db.clone());
        let read = VenueForm {
            name: "Palasport".into(),
            ..VenueForm::default()
        };
        let id = venues.create(read.clone().validate().unwrap()).unwrap().id;
        let there = VenueForm {
            address: "Via Roma 1".into(),
            latitude: "43.2".into(),
            longitude: "12".into(),
            ..read.clone()
        };
        venues.edit(&id, &read, &there).unwrap();
        let pinned = VenueForm {
            pinned: true,
            ..read.clone()
        };
        let saved = venues.edit(&id, &read, &pinned).unwrap();
        assert_eq!(
            (saved.address.as_str(), saved.coordinates, saved.pinned),
            ("Via Roma 1", Some((43.2, 12.0)), true)
        );
        // the two coordinates are one: never one of each
        let moved = VenueForm {
            latitude: "43.2".into(),
            longitude: "11".into(),
            notes: "Chiavi al bar".into(),
            ..read.clone()
        };
        assert_eq!(
            refusal(venues.edit(&id, &read, &moved)),
            FormError::Venue(VenueFormError::Changed(TrainingPart::Coordinates))
        );
        assert_eq!(VenueForm::of(&venues.venue(&id).unwrap()).notes, "");
    }

    #[tokio::test]
    async fn a_session_keeps_what_the_other_window_changed() {
        let p = Sqlite::new();
        let t = training(&p);
        let team = team(&p).await;
        let read = SessionForm {
            start: Some(at(1, 18)),
            ..SessionForm::default()
        };
        let id = t
            .create_session(&team.id, read.clone().validate().unwrap())
            .await
            .unwrap()
            .id;
        let there = SessionForm {
            title: "Battuta".into(),
            status: SessionStatus::Completed,
            ..read.clone()
        };
        let notes = SessionForm {
            notes: "Palloni nuovi".into(),
            ..read.clone()
        };
        t.edit_session(&id, &read, &there, SeriesScope::This)
            .await
            .unwrap();
        let saved = t
            .edit_session(&id, &read, &notes, SeriesScope::This)
            .await
            .unwrap();
        assert_eq!(saved.len(), 1);
        assert_eq!(
            (
                saved[0].title.as_str(),
                saved[0].notes.as_str(),
                saved[0].status
            ),
            ("Battuta", "Palloni nuovi", SessionStatus::Completed)
        );
        let other = SessionForm {
            title: "Ricezione".into(),
            objectives: "Piedi".into(),
            ..read.clone()
        };
        let refused = refusal(t.edit_session(&id, &read, &other, SeriesScope::This).await);
        assert_eq!(
            refused,
            FormError::Session(SessionFormError::Changed(TrainingPart::Title))
        );
        assert_eq!(refused.message(IT), IT.field_changed);
        assert_eq!(t.session(&id).await.unwrap(), saved[0]);
    }

    /// The session moved to another gym there, longer here for the whole
    /// series: the others get only the minutes.
    #[tokio::test]
    async fn a_series_gets_only_what_was_changed_here() {
        let p = Sqlite::new();
        let t = training(&p);
        let team = team(&p).await;
        let gym = SqliteVenues::new(p.db.clone())
            .create(
                VenueForm {
                    name: "Palasport".into(),
                    ..VenueForm::default()
                }
                .validate()
                .unwrap(),
            )
            .unwrap()
            .id;
        let series = SeriesInput {
            from: day(1),
            to: day(14),
            bands: vec![Band {
                weekday: Weekday::Tue,
                time: NaiveTime::from_hms_opt(18, 0, 0).unwrap(),
                duration_min: 90,
                venue_id: None,
            }],
        };
        t.create_series(&team.id, vec![series], false)
            .await
            .unwrap();
        let sessions = t.sessions(&team.id).await.unwrap();
        let first = sessions.iter().min_by_key(|s| s.start).unwrap();
        let read = SessionForm::of(first);
        let there = SessionForm {
            venue: Some(gym),
            ..read.clone()
        };
        let longer = SessionForm {
            duration: "120".into(),
            ..read.clone()
        };
        t.edit_session(&first.id, &read, &there, SeriesScope::This)
            .await
            .unwrap();
        let saved = t
            .edit_session(&first.id, &read, &longer, SeriesScope::All)
            .await
            .unwrap();
        let mut all: Vec<_> = saved
            .iter()
            .map(|s| (s.start, s.duration_min, s.venue_id))
            .collect();
        all.sort();
        assert_eq!(all, [(at(1, 18), 120, Some(gym)), (at(8, 18), 120, None)]);
    }

    #[tokio::test]
    async fn an_activity_keeps_what_the_other_window_changed() {
        let p = Sqlite::new();
        let t = training(&p);
        let team = team(&p).await;
        let session = SessionForm {
            start: Some(at(1, 18)),
            ..SessionForm::default()
        };
        let session = t
            .create_session(&team.id, session.validate().unwrap())
            .await
            .unwrap()
            .id;
        let read = ActivityForm {
            name: "Battuta".into(),
            ..ActivityForm::default()
        };
        let id = t
            .add_activity(&session, read.clone().validate().unwrap())
            .await
            .unwrap()
            .id;
        let there = ActivityForm {
            planned: "20".into(),
            ..read.clone()
        };
        let done = ActivityForm {
            status: ActivityStatus::Completed,
            ..read.clone()
        };
        t.edit_activity(&id, &read, &there).await.unwrap();
        let saved = t.edit_activity(&id, &read, &done).await.unwrap();
        assert_eq!(
            (saved.planned_min, saved.status),
            (Some(20), ActivityStatus::Completed)
        );
        let other = ActivityForm {
            planned: "30".into(),
            ..read.clone()
        };
        assert_eq!(
            refusal(t.edit_activity(&id, &read, &other).await),
            FormError::Activity(ActivityFormError::Changed(TrainingPart::Planned))
        );
    }

    #[tokio::test]
    async fn a_cycle_keeps_what_the_other_window_changed() {
        let p = Sqlite::new();
        let t = training(&p);
        let team = team(&p).await;
        let read = CycleForm {
            start: Some(day(7)),
            weeks: "2".into(),
            ..CycleForm::default()
        };
        let level = Level::Mesocycle;
        let id = t
            .create_cycle(
                &team.id,
                level,
                read.clone().validate(level).unwrap(),
                vec![],
            )
            .await
            .unwrap()
            .id;
        let moved = CycleForm {
            start: Some(day(14)),
            ..read.clone()
        };
        let titled = CycleForm {
            title: "Carico".into(),
            ..read.clone()
        };
        t.edit_cycle(level, &id, &read, &moved, false)
            .await
            .unwrap();
        let saved = t
            .edit_cycle(level, &id, &read, &titled, false)
            .await
            .unwrap();
        assert_eq!(
            CycleForm::of(&saved),
            CycleForm {
                title: "Carico".into(),
                ..moved
            }
        );
        // the start there and the length here: days nobody chose
        let longer = CycleForm {
            weeks: "3".into(),
            ..read.clone()
        };
        assert_eq!(
            refusal(t.edit_cycle(level, &id, &read, &longer, false).await),
            FormError::Cycle(CycleFormError::Changed(TrainingPart::Window))
        );
    }

    #[tokio::test]
    async fn an_attendance_keeps_the_players_the_other_window_changed() {
        let p = Sqlite::new();
        let t = training(&p);
        let mut team = team(&p).await;
        let ada = player(&p, &mut team, "Ada", 1).await;
        let bea = player(&p, &mut team, "Bea", 2).await;
        let session = SessionForm {
            start: Some(at(1, 18)),
            ..SessionForm::default()
        };
        let session = t
            .create_session(&team.id, session.validate().unwrap())
            .await
            .unwrap()
            .id;
        // both opened the roster proposed, nothing written yet
        let read = t.attendance(&session).await.unwrap();
        assert!(!read.recorded);
        let with = |id: Uuid, status: AttendanceStatus| -> Vec<AttendanceInput> {
            read.rows
                .iter()
                .map(AttendanceInput::from)
                .map(|row| match row.person_id == id {
                    true => AttendanceInput { status, ..row },
                    false => row,
                })
                .collect()
        };
        let edit = |rows: Vec<AttendanceInput>| {
            let (t, read) = (&t, &read);
            async move { t.edit_attendance(&session, read, &rows).await }
        };
        edit(with(ada, AttendanceStatus::Late)).await.unwrap();
        edit(with(bea, AttendanceStatus::Absent)).await.unwrap();
        let statuses = || async {
            let mut rows: Vec<_> = t
                .attendance(&session)
                .await
                .unwrap()
                .rows
                .into_iter()
                .map(|r| (r.name, r.status))
                .collect();
            rows.sort_by(|a, b| a.0.cmp(&b.0));
            rows
        };
        let both = [
            ("Ada".to_string(), AttendanceStatus::Late),
            ("Bea".to_string(), AttendanceStatus::Absent),
        ];
        assert_eq!(statuses().await, both);
        // Ada in both: told by name, Bea stays too
        let refused = refusal(edit(with(ada, AttendanceStatus::Absent)).await);
        assert_eq!(refused.message(IT), format!("Ada: {}", IT.field_changed));
        // taken off here, changed there: told as well
        let without: Vec<AttendanceInput> = with(ada, AttendanceStatus::Present)
            .into_iter()
            .filter(|row| row.person_id != ada)
            .collect();
        assert_eq!(
            refusal(edit(without).await),
            FormError::Attendance { name: "Ada".into() }
        );
        assert_eq!(statuses().await, both);
    }
}
