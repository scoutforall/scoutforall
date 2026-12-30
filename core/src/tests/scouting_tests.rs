//! Scouting a set without a user interface: the choices, the events saved
//! and the undo.

#[cfg(test)]
mod tests {
    use crate::clock::UtcNow;
    use crate::tests::ids::new_id;
    use crate::{
        constants::DEFAULT_MAX_SUBSTITUTIONS,
        localization::Language,
        providers::{
            match_reader::MatchReader,
            match_writer::MatchWriter,
            set_writer::SetWriter,
            sqlite::{Database, matches::SqliteMatchReader, sets::SqliteSetWriter},
            team_writer::{TeamInput, TeamWriter},
        },
        scouting::{ChoiceOrder, Progress, ScoutingError, ScoutingSession, ScoutingStep},
        shapes::{
            court_zone::{
                CourtCell, CourtSide, CourtTarget, CourtZoneEnum, ServeStartEnum, SubzoneEnum,
            },
            enums::{EvalEnum, EventTypeEnum, RoleEnum, TeamSideEnum},
            flags::ReceptionSchemeEnum,
            player::PlayerEntry,
            set_uses::SetTypeCounts,
            snapshot::EventEntry,
            stats::{Metric, StatsFilter},
            technique::{ServeTypeEnum, TechniqueEnum},
        },
        tests::{EN, Sqlite},
    };
    use EventTypeEnum::*;

    use std::sync::Arc;
    use uuid::Uuid;

    struct Scouting {
        session: ScoutingSession,
        db: Database,
        /// the starting six, then the libero and a player on the bench
        players: Vec<Uuid>,
    }

    /// The roles of the team: the starting six, the libero and a middle
    /// blocker on the bench.
    const ROLES: [RoleEnum; 8] = [
        RoleEnum::Setter,
        RoleEnum::OutsideHitter,
        RoleEnum::MiddleBlocker,
        RoleEnum::OppositeHitter,
        RoleEnum::OutsideHitter,
        RoleEnum::MiddleBlocker,
        RoleEnum::Libero,
        RoleEnum::MiddleBlocker,
    ];

    /// A set in memory where we serve.
    async fn scouting() -> Scouting {
        scouting_of(&ROLES, ROLES.len()).await
    }

    /// A set in memory where we serve, for a team with `roles` and a match
    /// with its first `roster` players on the roster: without a roster for
    /// the whole team.
    async fn scouting_of(roles: &[RoleEnum], roster: usize) -> Scouting {
        scouting_at(roles, roster, crate::tests::clock::utc_now()).await
    }

    /// As `scouting_of`, the touches at the time `now` tells.
    async fn scouting_at(roles: &[RoleEnum], roster: usize, now: UtcNow) -> Scouting {
        let p = Sqlite::new();
        let players: Vec<PlayerEntry> = roles
            .iter()
            .copied()
            .enumerate()
            .map(|(i, role)| PlayerEntry {
                id: new_id(),
                name: format!("player {}", i + 1),
                role: Some(role),
                number: i as u8 + 1,
                deleted: false,
                birth_date: None,
                height_cm: None,
                notes: String::new(),
                nationality: None,
                dominant_hand: None,
                federation_id: String::new(),
                email: String::new(),
                phone: String::new(),
                birth_place: String::new(),
            })
            .collect();
        let ids: Vec<Uuid> = players.iter().map(|p| p.id).collect();
        let team = p
            .team_writer
            .save(TeamInput::New {
                id: None,
                name: "Volley Club".into(),
                year: 2025,
                classification: None,
                gender: None,
                country: None,
                players,
            })
            .await
            .unwrap();
        let m = p
            .match_writer
            .create(
                &team,
                crate::match_form::MatchInput::against(
                    "Cortona Volley",
                    crate::tests::clock::now().fixed_offset(),
                    true,
                    DEFAULT_MAX_SUBSTITUTIONS,
                    "",
                    match roster == roles.len() {
                        true => vec![],
                        false => ids[..roster].to_vec(),
                    },
                ),
            )
            .await
            .unwrap();
        let set_writer = Arc::new(p.set_writer);
        let set = set_writer
            .create(
                &m,
                1,
                TeamSideEnum::Us,
                ids[..6].try_into().unwrap(),
                ids[6],
                None,
                ids[0],
                vec![],
            )
            .await
            .unwrap();
        let snapshot = set.compute_snapshot(m.max_substitutions).unwrap();
        Scouting {
            session: ScoutingSession::new(m, set, snapshot, set_writer, now),
            db: p.db,
            players: ids,
        }
    }

    /// The events as they load from the database.
    async fn saved_events(s: &Scouting) -> Vec<EventEntry> {
        let m = s.session.current_match();
        SqliteMatchReader::new(s.db.clone(), Language::default())
            .read_single(&m.team, &m.id)
            .await
            .unwrap()
            .sets
            .remove(0)
            .events
    }

    fn event_types(events: &[EventEntry]) -> Vec<EventTypeEnum> {
        events.iter().map(|e| e.event_type).collect()
    }

    /// The server is known: the serve goes straight to the evaluation,
    /// with the serve preselected.
    #[tokio::test]
    async fn a_serve_is_evaluated_with_its_serve_type() {
        let mut s = scouting().await;
        assert_eq!(s.session.choose_event(S).await, Ok(Progress::Choosing));
        assert_eq!(s.session.step(), ScoutingStep::Eval);
        assert!(s.session.player().is_some());
        let float = TechniqueEnum::Serve(ServeTypeEnum::Float);
        let spin = TechniqueEnum::Serve(ServeTypeEnum::Spin);
        assert_eq!(s.session.technique(), Some(float));
        assert_eq!(s.session.choose_technique(spin), Ok(()));
        assert_eq!(
            s.session.choose_eval(EvalEnum::Positive).await,
            Ok(Progress::Saved)
        );
        assert_eq!(s.session.step(), ScoutingStep::Event);
        assert_eq!(s.session.event(), None);
        let saved = saved_events(&s).await;
        assert_eq!(event_types(&saved), vec![S]);
        assert_eq!(saved[0].technique, Some(spin));
    }

    /// A touch is saved at the time the app tells, not the system's.
    #[tokio::test]
    async fn a_touch_is_saved_at_the_time_of_the_app() {
        let at = chrono::DateTime::parse_from_rfc3339("2041-03-09T00:30:00+01:00")
            .unwrap()
            .to_utc();
        let mut s = scouting_at(&ROLES, ROLES.len(), Arc::new(move || at)).await;
        s.session.choose_event(S).await.unwrap();
        s.session.choose_eval(EvalEnum::Positive).await.unwrap();
        let saved = saved_events(&s).await;
        assert_eq!(
            saved.iter().map(|e| e.timestamp).collect::<Vec<_>>(),
            vec![at]
        );
    }

    /// Where our serve went is told along with its evaluation, or not:
    fn cell(zone: u8, subzone: SubzoneEnum) -> CourtCell {
        CourtCell::new(zone, subzone).expect("a cell")
    }

    fn z43() -> CourtTarget {
        CourtTarget::pair(cell(3, SubzoneEnum::D), cell(4, SubzoneEnum::A)).expect("side by side")
    }

    /// saved in the flags, none when not told; on their court.
    #[tokio::test]
    async fn the_serve_target_is_optional() {
        let mut s = scouting().await;
        assert!(!s.session.targets_apply());
        assert_eq!(
            s.session.choose_target(Some(CourtTarget::Zone(1))),
            Err(ScoutingError::InvalidSelection)
        );
        s.session.choose_event(S).await.unwrap();
        assert!(s.session.targets_apply());
        assert_eq!(s.session.target_side(), Some(CourtSide::Theirs));
        assert_eq!(s.session.target(), None);
        // 3D and 4A: on the line between 3 and 4
        assert_eq!(s.session.touch_target(cell(3, SubzoneEnum::D)), Ok(()));
        assert_eq!(s.session.touch_target(cell(4, SubzoneEnum::A)), Ok(()));
        assert_eq!(s.session.target(), Some(z43()));
        s.session.choose_eval(EvalEnum::Positive).await.unwrap();
        // not told: their dig and their attack, our dig, our serve again
        s.session.choose_event(OE).await.ok();
        assert_eq!(s.session.target(), None);
        s.session.choose_event(S).await.unwrap();
        s.session.touch_target(cell(6, SubzoneEnum::A)).unwrap();
        s.session.choose_target(None).unwrap();
        s.session.choose_eval(EvalEnum::Error).await.unwrap();
        // their serve: our reception, not told
        s.session.choose_event(P).await.unwrap();
        s.session.choose_player(s.players[6]).await.unwrap();
        s.session.choose_eval(EvalEnum::Positive).await.unwrap();
        let saved = saved_events(&s).await;
        assert_eq!(
            saved.iter().map(|e| e.flags.target()).collect::<Vec<_>>(),
            vec![Some(z43()), None, None, None]
        );
    }

    /// Where our serve starts from is told along with its evaluation, or
    /// not: at first where the server served from last in the match, none
    /// before they served or for another server; touched again, taken back;
    /// only for our serve.
    #[tokio::test]
    async fn the_serve_start_is_remembered_for_the_server() {
        use ServeStartEnum::*;
        let mut s = scouting().await;
        assert!(!s.session.serve_start_applies());
        assert_eq!(
            s.session.choose_serve_start(Some(Z1)),
            Err(ScoutingError::InvalidSelection)
        );
        s.session.choose_event(S).await.unwrap();
        let server = s.session.player();
        assert!(s.session.serve_start_applies());
        assert_eq!(s.session.serve_start(), None);
        s.session.touch_serve_start(Z1).unwrap();
        assert_eq!(s.session.serve_start(), Some(Z1));
        s.session.choose_eval(EvalEnum::Positive).await.unwrap();
        s.session.choose_event(OE).await.unwrap();
        // the same server again: from 1, as before
        s.session.choose_event(S).await.unwrap();
        assert_eq!(s.session.serve_start(), Some(Z1));
        s.session.touch_serve_start(Z1).unwrap();
        assert_eq!(s.session.serve_start(), None);
        s.session.choose_eval(EvalEnum::Positive).await.unwrap();
        s.session.choose_event(OE).await.unwrap();
        // the last one not told: the one told before
        s.session.choose_event(S).await.unwrap();
        assert_eq!(s.session.serve_start(), Some(Z1));
        s.session.touch_serve_start(Z7).unwrap();
        s.session.choose_eval(EvalEnum::Error).await.unwrap();
        // the undo gives it back, as it was saved
        s.session.undo().await.unwrap();
        assert_eq!(
            (s.session.event(), s.session.serve_start()),
            (Some(S), Some(Z7))
        );
        s.session.choose_eval(EvalEnum::Error).await.unwrap();
        // their serve: no start for our reception
        s.session.choose_event(P).await.unwrap();
        s.session.choose_player(s.players[6]).await.unwrap();
        assert!(!s.session.serve_start_applies());
        s.session.choose_eval(EvalEnum::Positive).await.unwrap();
        s.session.choose_event(A).await.unwrap();
        s.session.choose_player(s.players[1]).await.unwrap();
        s.session.choose_eval(EvalEnum::Perfect).await.unwrap();
        // another server: never served, nothing told
        s.session.choose_event(S).await.unwrap();
        assert_ne!(s.session.player(), server);
        assert_eq!(s.session.serve_start(), None);
        s.session.choose_eval(EvalEnum::Positive).await.unwrap();
        let saved = saved_events(&s).await;
        assert_eq!(
            saved
                .iter()
                .map(|e| (e.event_type, e.flags.serve_start()))
                .collect::<Vec<_>>(),
            vec![
                (S, Some(Z1)),
                (OE, None),
                (S, None),
                (OE, None),
                (S, Some(Z7)),
                (P, None),
                (A, None),
                (S, None),
            ]
        );
    }

    /// Where we received their serve is told along with the evaluation of
    /// the reception, on our court, with its formation; not before the
    /// receiver. The attack after it goes to their court.
    #[tokio::test]
    async fn the_reception_target_is_on_our_court() {
        let mut s = scouting().await;
        s.session.choose_event(S).await.unwrap();
        s.session.choose_eval(EvalEnum::Error).await.unwrap();
        s.session.next_reception().unwrap();
        s.session.choose_event(P).await.unwrap();
        assert!(!s.session.targets_apply());
        s.session.choose_player(s.players[6]).await.unwrap();
        assert_eq!(s.session.target_side(), Some(CourtSide::Ours));
        // 1D and 6A: on the line between 1 and 6
        s.session.touch_target(cell(1, SubzoneEnum::D)).unwrap();
        s.session.touch_target(cell(6, SubzoneEnum::A)).unwrap();
        s.session.choose_eval(EvalEnum::Positive).await.unwrap();
        s.session.choose_event(A).await.unwrap();
        s.session.choose_player(s.players[3]).await.unwrap();
        assert_eq!(s.session.target_side(), Some(CourtSide::Theirs));
        let saved = saved_events(&s).await;
        let reception = saved
            .iter()
            .find(|e| e.event_type == P)
            .expect("the reception");
        assert_eq!(
            (reception.flags.target(), reception.flags.reception()),
            (
                CourtTarget::pair(cell(1, SubzoneEnum::D), cell(6, SubzoneEnum::A)),
                ReceptionSchemeEnum::Four
            )
        );
        // undo resumes it with where it was received
        for _ in 0..3 {
            if s.session.event() != Some(P) {
                s.session.undo().await.unwrap();
            }
        }
        assert_eq!(
            (
                s.session.step(),
                s.session.target().and_then(|t| t.conflict())
            ),
            (ScoutingStep::Eval, Some(CourtZoneEnum::Z61))
        );
    }

    /// Our attack: where it went on their court, saved with its evaluation;
    /// not before the attacker.
    #[tokio::test]
    async fn the_attack_target_is_on_their_court() {
        let mut s = scouting().await;
        s.session.choose_event(S).await.unwrap();
        s.session.choose_eval(EvalEnum::Error).await.unwrap();
        s.session.choose_event(P).await.unwrap();
        s.session.choose_player(s.players[6]).await.unwrap();
        s.session.choose_eval(EvalEnum::Positive).await.unwrap();
        s.session.choose_event(A).await.unwrap();
        assert!(!s.session.targets_apply());
        s.session.choose_player(s.players[3]).await.unwrap();
        assert_eq!(s.session.target_side(), Some(CourtSide::Theirs));
        // 5A, then 5D next to it: one zone
        s.session.touch_target(cell(5, SubzoneEnum::A)).unwrap();
        s.session.touch_target(cell(5, SubzoneEnum::D)).unwrap();
        s.session.choose_eval(EvalEnum::Perfect).await.unwrap();
        let saved = saved_events(&s).await;
        let attack = saved
            .iter()
            .find(|e| e.event_type == A)
            .expect("the attack");
        assert_eq!(
            attack.flags.target(),
            CourtTarget::pair(cell(5, SubzoneEnum::A), cell(5, SubzoneEnum::D))
        );
    }

    /// Our dig: where we dug their attack, on our court, saved with its
    /// evaluation; not before the player.
    #[tokio::test]
    async fn the_dig_target_is_on_our_court() {
        let mut s = scouting().await;
        s.session.choose_event(S).await.unwrap();
        s.session.choose_eval(EvalEnum::Positive).await.unwrap();
        s.session.choose_event(D).await.unwrap();
        assert!(!s.session.targets_apply());
        s.session.choose_player(s.players[6]).await.unwrap();
        assert_eq!(s.session.target_side(), Some(CourtSide::Ours));
        // 1C and 6B: on the line between 1 and 6
        s.session.touch_target(cell(1, SubzoneEnum::C)).unwrap();
        s.session.touch_target(cell(6, SubzoneEnum::B)).unwrap();
        s.session.choose_eval(EvalEnum::Positive).await.unwrap();
        let saved = saved_events(&s).await;
        let dig = saved.iter().find(|e| e.event_type == D).expect("the dig");
        assert_eq!(
            dig.flags.target().and_then(|t| t.conflict()),
            Some(CourtZoneEnum::Z61)
        );
    }

    /// Our block: only a zone at the net, 4, 3 or 2, saved with its
    /// evaluation; touched again, taken back; no cell.
    #[tokio::test]
    async fn the_block_target_is_at_the_net() {
        use crate::shapes::court_zone::TargetKind;
        let mut s = scouting().await;
        s.session.choose_event(S).await.unwrap();
        s.session.choose_eval(EvalEnum::Positive).await.unwrap();
        s.session.choose_event(B).await.unwrap();
        assert_eq!(s.session.target_kind(), None);
        let blocker = s
            .session
            .player_choices()
            .first()
            .map(|c| c.id)
            .expect("a blocker");
        s.session.choose_player(blocker).await.unwrap();
        assert_eq!(
            (s.session.target_side(), s.session.target_kind()),
            (Some(CourtSide::Ours), Some(TargetKind::Net))
        );
        assert_eq!(
            s.session.touch_target(cell(4, SubzoneEnum::C)),
            Err(ScoutingError::InvalidSelection)
        );
        assert_eq!(
            s.session.touch_zone(CourtZoneEnum::Z8),
            Err(ScoutingError::InvalidSelection)
        );
        s.session.touch_zone(CourtZoneEnum::Z3).unwrap();
        s.session.touch_zone(CourtZoneEnum::Z3).unwrap();
        assert_eq!(s.session.target(), None);
        s.session.touch_zone(CourtZoneEnum::Z4).unwrap();
        s.session.touch_zone(CourtZoneEnum::Z2).unwrap();
        assert_eq!(s.session.target(), Some(CourtTarget::Zone(2)));
        s.session.choose_eval(EvalEnum::Positive).await.unwrap();
        let saved = saved_events(&s).await;
        let block = saved.iter().find(|e| e.event_type == B).expect("the block");
        assert_eq!(block.flags.target(), Some(CourtTarget::Zone(2)));
    }

    /// How many blocked: told along with the evaluation of our attack and
    /// of our block, saved with it, resumed by undo; not for the serve.
    #[tokio::test]
    async fn how_many_blocked_is_told_with_the_evaluation() {
        use crate::shapes::flags::BlockersEnum;
        let mut s = scouting().await;
        s.session.choose_event(S).await.unwrap();
        // not for the serve
        assert!(s.session.available_blockers().is_empty());
        assert_eq!(
            s.session.next_blockers(),
            Err(ScoutingError::InvalidSelection)
        );
        s.session.choose_eval(EvalEnum::Positive).await.unwrap();
        s.session.choose_event(B).await.unwrap();
        assert!(s.session.available_blockers().is_empty());
        let blocker = s
            .session
            .player_choices()
            .first()
            .map(|c| c.id)
            .expect("a blocker");
        s.session.choose_player(blocker).await.unwrap();
        assert_eq!(
            s.session.choose_blockers(Some(BlockersEnum::NoBlock)),
            Err(ScoutingError::InvalidSelection)
        );
        assert_eq!(s.session.next_blockers(), Ok(Some(BlockersEnum::One)));
        assert_eq!(s.session.next_blockers(), Ok(Some(BlockersEnum::Two)));
        s.session.choose_eval(EvalEnum::Positive).await.unwrap();
        let saved = saved_events(&s).await;
        let block = saved.iter().find(|e| e.event_type == B).expect("the block");
        assert_eq!(block.flags.blockers(), Some(BlockersEnum::Two));
        // undo: the block again, with how many
        s.session.undo().await.unwrap();
        assert_eq!(
            (s.session.event(), s.session.blockers()),
            (Some(B), Some(BlockersEnum::Two))
        );
        s.session.choose_blockers(None).unwrap();
        s.session.choose_eval(EvalEnum::Positive).await.unwrap();
        // our attack against none of theirs
        s.session.choose_event(A).await.unwrap();
        let attacker = s
            .session
            .player_choices()
            .first()
            .map(|c| c.id)
            .expect("an attacker");
        s.session.choose_player(attacker).await.unwrap();
        s.session
            .choose_blockers(Some(BlockersEnum::NoBlock))
            .unwrap();
        s.session.choose_eval(EvalEnum::Perfect).await.unwrap();
        let saved = saved_events(&s).await;
        let told: Vec<_> = saved
            .iter()
            .filter(|e| matches!(e.event_type, A | B))
            .map(|e| (e.event_type, e.flags.blockers()))
            .collect();
        assert_eq!(told, vec![(B, None), (A, Some(BlockersEnum::NoBlock))]);
    }

    /// The cells are not for the block, nor the zone at the net for the
    /// dig.
    #[tokio::test]
    async fn the_dig_has_no_zone_at_the_net() {
        let mut s = scouting().await;
        s.session.choose_event(S).await.unwrap();
        s.session.choose_eval(EvalEnum::Positive).await.unwrap();
        s.session.choose_event(D).await.unwrap();
        s.session.choose_player(s.players[6]).await.unwrap();
        assert_eq!(
            s.session.touch_zone(CourtZoneEnum::Z3),
            Err(ScoutingError::InvalidSelection)
        );
    }

    /// Our dig after our block: only the evaluations the block leaves us,
    /// offered and accepted (TODO/001, §4.2).
    #[tokio::test]
    async fn the_dig_after_our_block_is_evaluated_as_the_block_left_it() {
        let mut s = scouting().await;
        s.session.choose_event(S).await.unwrap();
        s.session.choose_eval(EvalEnum::Positive).await.unwrap();
        s.session.choose_event(B).await.unwrap();
        let blocker = s
            .session
            .player_choices()
            .first()
            .map(|c| c.id)
            .expect("a blocker");
        s.session.choose_player(blocker).await.unwrap();
        s.session.choose_eval(EvalEnum::Negative).await.unwrap();
        s.session.choose_event(D).await.unwrap();
        s.session.choose_player(s.players[6]).await.unwrap();
        assert_eq!(
            s.session.available_evals(),
            vec![EvalEnum::Over, EvalEnum::Negative]
        );
        assert_eq!(
            s.session.choose_eval(EvalEnum::Positive).await,
            Err(ScoutingError::EvalNotAllowed(D))
        );
        s.session.choose_eval(EvalEnum::Over).await.unwrap();
        let saved = saved_events(&s).await;
        assert_eq!(event_types(&saved), vec![S, B, D]);
    }

    /// Our block after our serve `/` (their reception straight back): the
    /// block answers an attack (scouting rules v4), so only the invasion
    /// is offered and accepted.
    #[tokio::test]
    async fn the_block_of_no_attack_is_only_the_invasion() {
        let mut s = scouting().await;
        s.session.choose_event(S).await.unwrap();
        s.session.choose_eval(EvalEnum::Over).await.unwrap();
        s.session.choose_event(B).await.unwrap();
        let blocker = s
            .session
            .player_choices()
            .first()
            .map(|c| c.id)
            .expect("a blocker");
        s.session.choose_player(blocker).await.unwrap();
        assert_eq!(s.session.available_evals(), vec![EvalEnum::Over]);
        for eval in [
            EvalEnum::Perfect,
            EvalEnum::Positive,
            EvalEnum::Exclamative,
            EvalEnum::Negative,
            EvalEnum::Error,
        ] {
            assert_eq!(
                s.session.choose_eval(eval).await,
                Err(ScoutingError::EvalNotAllowed(B)),
                "{eval}"
            );
        }
        s.session.choose_eval(EvalEnum::Over).await.unwrap();
        let saved = saved_events(&s).await;
        assert_eq!(event_types(&saved), vec![S, B]);
    }

    /// Undo resumes the serve with where it went; going back from the
    /// evaluation forgets it.
    #[tokio::test]
    async fn undo_resumes_the_serve_with_its_target() {
        let mut s = scouting().await;
        s.session.choose_event(S).await.unwrap();
        s.session.touch_target(cell(1, SubzoneEnum::B)).unwrap();
        s.session.choose_eval(EvalEnum::Positive).await.unwrap();
        assert_eq!(s.session.target(), None);
        s.session.undo().await.unwrap();
        assert_eq!(
            (s.session.step(), s.session.target()),
            (
                ScoutingStep::Eval,
                Some(CourtTarget::Cell(cell(1, SubzoneEnum::B)))
            )
        );
        s.session.undo().await.unwrap();
        assert_eq!(s.session.target(), None);
    }

    /// The reception is told before their serve, for that serve only: it
    /// goes on the reception, or on their ace, then it's three again.
    #[tokio::test]
    async fn the_reception_is_told_for_their_next_serve() {
        use ReceptionSchemeEnum::*;
        let mut s = scouting().await;
        // we serve
        assert_eq!(
            s.session.next_reception(),
            Err(ScoutingError::ReceptionNotNow)
        );
        s.session.choose_event(S).await.unwrap();
        s.session.choose_eval(EvalEnum::Error).await.unwrap();
        // they serve: three, four, two
        assert!(s.session.can_tell_reception());
        assert_eq!(s.session.reception(), Three);
        assert_eq!(s.session.next_reception(), Ok(Four));
        assert_eq!(s.session.next_reception(), Ok(Two));
        s.session.choose_event(P).await.unwrap();
        s.session.choose_player(s.players[6]).await.unwrap();
        s.session.choose_eval(EvalEnum::Positive).await.unwrap();
        // the rally goes on: three, and not to be told
        assert_eq!(s.session.reception(), Three);
        assert!(!s.session.can_tell_reception());
        s.session.choose_event(OE).await.unwrap();
        // their ace, with four
        s.session.choose_event(S).await.unwrap();
        s.session.choose_eval(EvalEnum::Error).await.unwrap();
        assert_eq!(s.session.next_reception(), Ok(Four));
        s.session.choose_event(OS).await.unwrap();
        assert_eq!(s.session.reception(), Three);
        // their serve error: not written, three again
        assert_eq!(s.session.next_reception(), Ok(Four));
        s.session.choose_event(OE).await.unwrap();
        assert_eq!(s.session.reception(), Three);
        let receptions: Vec<_> = saved_events(&s)
            .await
            .iter()
            .map(|e| (e.event_type, e.flags.reception()))
            .collect();
        assert_eq!(
            receptions,
            [
                (S, Three),
                (P, Two),
                (OE, Three),
                (S, Three),
                (OS, Four),
                (OE, Three),
            ]
        );
        assert_eq!(saved_events(&s).await[4].flags.to_string(), "2");
        // undone, their ace gives back its reception
        s.session.undo().await.unwrap();
        assert_eq!(s.session.reception(), Three);
        s.session.undo().await.unwrap();
        assert_eq!(s.session.reception(), Four);
    }

    /// The inverted P1 is a state: every event saved from when it's set
    /// says so, until it's unset; a session opened again on the set, or on
    /// the next one, goes on as the last event says.
    #[tokio::test]
    async fn the_inverted_p1_goes_on_until_changed() {
        let mut s = scouting().await;
        assert!(!s.session.inverted_p1());
        s.session.choose_event(S).await.unwrap();
        s.session.choose_eval(EvalEnum::Positive).await.unwrap();
        s.session.set_inverted_p1(true);
        // our libero digs their attack, they err
        s.session.choose_event(D).await.unwrap();
        s.session.choose_player(s.players[6]).await.unwrap();
        s.session.choose_eval(EvalEnum::Positive).await.unwrap();
        s.session.choose_event(OE).await.unwrap();
        let inverted = |events: &[EventEntry]| {
            events
                .iter()
                .map(|e| e.flags.inverted_p1())
                .collect::<Vec<_>>()
        };
        assert_eq!(inverted(&saved_events(&s).await), [false, true, true]);
        // opened again: still inverted
        let mut m = s.session.current_match().clone();
        let set = s.session.set().clone();
        let snapshot = set.compute_snapshot(m.max_substitutions).unwrap();
        let set_writer = Arc::new(SqliteSetWriter::new(s.db.clone(), Language::default()));
        let mut again = ScoutingSession::new(
            m.clone(),
            set.clone(),
            snapshot,
            set_writer.clone(),
            crate::tests::clock::utc_now(),
        );
        assert!(again.inverted_p1());
        again.set_inverted_p1(false);
        again.choose_event(OE).await.unwrap();
        assert_eq!(
            inverted(&saved_events(&s).await),
            [false, true, true, false]
        );
        // the next set as the last event of the one before
        m.sets.push(again.set().clone());
        let next = set_writer
            .create(
                &m,
                2,
                TeamSideEnum::Us,
                s.players[..6].try_into().unwrap(),
                s.players[6],
                None,
                s.players[0],
                vec![],
            )
            .await
            .unwrap();
        let snapshot = next.compute_snapshot(m.max_substitutions).unwrap();
        assert!(
            !ScoutingSession::new(
                m.clone(),
                next.clone(),
                snapshot.clone(),
                set_writer.clone(),
                crate::tests::clock::utc_now()
            )
            .inverted_p1()
        );
        if let Some(last) = m.sets[0].events.last_mut() {
            last.flags = last.flags.with_inverted_p1(true);
        }
        assert!(
            ScoutingSession::new(
                m,
                next,
                snapshot,
                set_writer,
                crate::tests::clock::utc_now()
            )
            .inverted_p1()
        );
    }

    /// A dig needs the player, then the evaluation; a fault the player only.
    #[tokio::test]
    async fn the_player_comes_before_the_evaluation() {
        let mut s = scouting().await;
        s.session.choose_event(S).await.unwrap();
        s.session.choose_eval(EvalEnum::Positive).await.unwrap();
        assert_eq!(s.session.choose_event(D).await, Ok(Progress::Choosing));
        assert_eq!(s.session.step(), ScoutingStep::Player);
        let digger = s.session.player_choices()[0].id;
        assert_eq!(
            s.session.choose_player(digger).await,
            Ok(Progress::Choosing)
        );
        assert_eq!(s.session.step(), ScoutingStep::Eval);
        // not a serve: no technique
        assert_eq!(s.session.available_techniques(), vec![]);
        s.session.choose_eval(EvalEnum::Positive).await.unwrap();
        s.session.choose_event(F).await.unwrap();
        let player = s.session.player_choices()[0].id;
        assert_eq!(s.session.choose_player(player).await, Ok(Progress::Saved));
        assert_eq!(event_types(&saved_events(&s).await), vec![S, D, F]);
        assert_eq!(s.session.snapshot().score_them, 1);
    }

    /// Our fault: the player making it (e.g. a setter's double), or the
    /// team, no player (e.g. a rotation fault). Only the fault can be the
    /// team's: the events requiring the player refuse it.
    #[tokio::test]
    async fn a_fault_is_a_players_or_the_teams() {
        let mut s = scouting().await;
        let refused = Err(ScoutingError::InvalidPlayerSelection);
        // nothing chosen yet, and the serve: no team
        assert!(!s.session.team_choice());
        assert_eq!(s.session.choose_team().await, refused);
        s.session.choose_event(S).await.unwrap();
        assert!(!s.session.team_choice());
        assert_eq!(s.session.choose_team().await, refused);
        s.session.choose_eval(EvalEnum::Positive).await.unwrap();
        for event in [D, B, A] {
            s.session.choose_event(event).await.unwrap();
            assert_eq!(s.session.step(), ScoutingStep::Player, "{event}");
            assert!(!s.session.team_choice(), "{event}");
            assert_eq!(s.session.choose_team().await, refused, "{event}");
            s.session.undo().await.unwrap();
        }
        assert_eq!(event_types(&saved_events(&s).await), vec![S]);
        // the fault: the team, or the players on court
        s.session.choose_event(F).await.unwrap();
        assert_eq!(s.session.step(), ScoutingStep::Player);
        assert!(s.session.team_choice());
        assert_eq!(s.session.player_choices().len(), 6);
        assert_eq!(s.session.choose_team().await, Ok(Progress::Saved));
        assert!(!s.session.team_choice());
        assert_eq!(s.session.step(), ScoutingStep::Event);
        // they serve: a fault of the setter, named
        s.session.choose_event(F).await.unwrap();
        assert!(s.session.team_choice());
        let setter = s.players[0];
        assert_eq!(s.session.choose_player(setter).await, Ok(Progress::Saved));
        let saved = saved_events(&s).await;
        assert_eq!(event_types(&saved), vec![S, F, F]);
        assert_eq!(
            saved.iter().map(|e| e.player).collect::<Vec<_>>(),
            vec![Some(setter), None, Some(setter)]
        );
        assert_eq!(s.session.snapshot().score_them, 2);
        // the team's fault undone, back to the team choice
        s.session.choose_event(F).await.unwrap();
        s.session.undo().await.unwrap();
        assert_eq!(s.session.step(), ScoutingStep::Event);
        assert!(!s.session.team_choice());
    }

    /// The point without a cause, ours or theirs: no player, no
    /// evaluation, saved at once and read back as it was, in any state of
    /// the rally.
    #[tokio::test]
    async fn the_point_without_a_cause_is_saved_at_once() {
        let mut s = scouting().await;
        // before our serve: theirs; before theirs: ours
        assert_eq!(s.session.choose_event(PL).await, Ok(Progress::Saved));
        assert_eq!(s.session.choose_event(PW).await, Ok(Progress::Saved));
        // our serve in play: theirs
        s.session.choose_event(S).await.unwrap();
        s.session.choose_eval(EvalEnum::Positive).await.unwrap();
        assert_eq!(s.session.choose_event(PL).await, Ok(Progress::Saved));
        let saved = saved_events(&s).await;
        assert_eq!(event_types(&saved), vec![PL, PW, S, PL]);
        assert!(
            saved
                .iter()
                .filter(|e| e.event_type != S)
                .all(|e| e.player.is_none() && e.eval.is_none())
        );
        let snapshot = s.session.snapshot();
        assert_eq!((snapshot.score_us, snapshot.score_them), (1, 2));
    }

    /// A card to either team at a dead ball: the red one gives the point,
    /// the staff is told, undo takes it back.
    #[tokio::test]
    async fn a_sanction_is_given_at_a_dead_ball() {
        use crate::domain::Side;
        use crate::scouting::Sanctioned;
        use crate::shapes::enums::CardEnum::{Red, Yellow};
        let mut s = scouting().await;
        let score = |s: &Scouting| {
            (
                s.session.snapshot().score_us,
                s.session.snapshot().score_them,
            )
        };
        // on court first, then the bench
        let players = s.session.sanction_players(Side::A);
        assert_eq!(players.len(), ROLES.len());
        assert!(players[..7].iter().all(|p| p.on_court) && !players[7].on_court);
        // nobody to choose for the opponent, its players not scouted
        assert!(s.session.sanction_players(Side::B).is_empty());
        let bench = players[7].id;
        s.session
            .give_sanction(Side::A, Yellow, Sanctioned::Player(bench), None)
            .await
            .unwrap();
        assert_eq!(score(&s), (0, 0));
        s.session
            .give_sanction(Side::A, Red, Sanctioned::Staff, None)
            .await
            .unwrap();
        assert_eq!(score(&s), (0, 1));
        s.session
            .give_sanction(Side::B, Red, Sanctioned::Team, None)
            .await
            .unwrap();
        assert_eq!(score(&s), (1, 1));
        let saved = saved_events(&s).await;
        assert_eq!(event_types(&saved), vec![YC, RC, ORC]);
        assert_eq!(saved[0].player, Some(bench));
        assert_eq!(saved[1].technique, Some(TechniqueEnum::Staff));
        assert_eq!(saved[2].technique, None);
        s.session.undo().await.unwrap();
        assert_eq!(score(&s), (0, 1));
        // not with the ball in play
        let mut s = scouting().await;
        s.session.choose_event(S).await.unwrap();
        s.session.choose_eval(EvalEnum::Positive).await.unwrap();
        assert!(!s.session.can_sanction(Side::A, Red));
        assert!(
            s.session
                .give_sanction(Side::A, Red, Sanctioned::Team, None)
                .await
                .is_err()
        );
    }

    /// An expulsion brings in a substitute, regular while the rules allow
    /// one, exceptional after; undo takes the card and the change back
    /// together.
    #[tokio::test]
    async fn a_player_sent_off_is_replaced() {
        use crate::domain::Side;
        use crate::scouting::{Sanctioned, SendOffKind};
        use crate::shapes::enums::CardEnum::{Expulsion, Yellow};
        let mut roles = ROLES.to_vec();
        roles.extend([RoleEnum::OutsideHitter, RoleEnum::Setter]);
        let mut s = scouting_of(&roles, roles.len()).await;
        let players = s.session.sanction_players(Side::A);
        let libero = s.session.snapshot().current_lineup.get_current_libero();
        let starter = players
            .iter()
            .find(|p| p.on_court && p.id != libero)
            .unwrap()
            .id;
        let takes = s.session.send_off(Side::A, starter);
        assert_eq!(takes.kind, SendOffKind::Substitution);
        let bench = takes.choices[0].id;
        // somebody has to be told, and somebody to come in
        for (to, replacement) in [
            (Sanctioned::Team, None),
            (Sanctioned::Player(starter), None),
        ] {
            assert!(
                s.session
                    .give_sanction(Side::A, Expulsion, to, replacement)
                    .await
                    .is_err()
            );
        }
        s.session
            .give_sanction(Side::A, Expulsion, Sanctioned::Player(starter), Some(bench))
            .await
            .unwrap();
        let lineup = &s.session.snapshot().current_lineup;
        assert!(lineup.is_in_the_game(&bench) && !lineup.is_in_the_game(&starter));
        assert_eq!(lineup.get_substitutions().len(), 1);
        assert_eq!(s.session.snapshot().score_them, 0);
        let out = s.session.sanction_players(Side::A);
        let told = out.iter().find(|p| p.id == starter).unwrap();
        assert_eq!(told.sent_off, Some(Expulsion));
        // the substitute sent off too: only the starter is paired with them,
        // and the starter is out
        let takes = s.session.send_off(Side::A, bench);
        assert_eq!(takes.kind, SendOffKind::Exceptional);
        assert!(
            takes
                .choices
                .iter()
                .all(|p| p.id != starter && p.id != bench)
        );
        let other = takes.choices[0].id;
        s.session
            .give_sanction(Side::A, Expulsion, Sanctioned::Player(bench), Some(other))
            .await
            .unwrap();
        let lineup = &s.session.snapshot().current_lineup;
        assert!(lineup.is_in_the_game(&other));
        // it doesn't count
        assert_eq!(lineup.get_substitutions().len(), 1);
        assert!(
            lineup
                .get_sent_off()
                .iter()
                .any(|p| p.player == bench && p.for_the_match)
        );
        s.session.undo().await.unwrap();
        assert_eq!(s.session.step(), ScoutingStep::Event);
        assert!(s.session.snapshot().current_lineup.is_in_the_game(&bench));
        // a card to a player undone leaves nothing half chosen
        s.session
            .give_sanction(Side::A, Yellow, Sanctioned::Player(other), None)
            .await
            .unwrap();
        s.session.undo().await.unwrap();
        assert_eq!(s.session.step(), ScoutingStep::Event);
    }

    /// The only libero sent off: the player they replaced comes back, and
    /// another is designated, or the team plays without one.
    #[tokio::test]
    async fn a_libero_sent_off_can_be_designated_again() {
        use crate::domain::Side;
        use crate::scouting::{Sanctioned, SendOffKind};
        use crate::shapes::enums::CardEnum::Disqualification;
        for designate in [true, false] {
            let mut s = scouting().await;
            let libero = s.session.snapshot().current_lineup.get_current_libero();
            let takes = s.session.send_off(Side::A, libero);
            assert_eq!(takes.kind, SendOffKind::NewLibero);
            let new = designate.then(|| takes.choices[0].id);
            s.session
                .give_sanction(Side::A, Disqualification, Sanctioned::Player(libero), new)
                .await
                .unwrap();
            let lineup = &s.session.snapshot().current_lineup;
            assert!(!lineup.is_in_the_game(&libero));
            assert_eq!(lineup.has_no_libero(), !designate);
            assert_eq!(lineup.is_acting_libero(&takes.choices[0].id), designate);
            assert!(lineup.get_substitutions().is_empty());
            let options = s.session.snapshot().get_available_options();
            assert_eq!(options.contains(&LR), designate);
            // the rallies go on, the new libero in by the rules
            for _ in 0..4 {
                assert_eq!(s.session.choose_event(PL).await, Ok(Progress::Saved));
                assert_eq!(s.session.choose_event(PW).await, Ok(Progress::Saved));
            }
            let lineup = &s.session.snapshot().current_lineup;
            assert!(!lineup.is_in_the_game(&libero));
            if let Some(new) = new {
                assert!(lineup.is_in_the_game(&new));
            }
        }
    }

    /// Nobody can come in for the player expelled: the team is incomplete
    /// and the other one gets the points to win the set, which no rally
    /// played.
    #[tokio::test]
    async fn an_incomplete_team_loses_the_set() {
        use crate::domain::Side;
        use crate::scouting::{Sanctioned, SendOffKind};
        use crate::shapes::enums::{CardEnum::Expulsion, TeamSideEnum};
        let mut s = scouting().await;
        for _ in 0..24 {
            assert_eq!(s.session.choose_event(PW).await, Ok(Progress::Saved));
        }
        // send the same place off until nobody is left
        let libero = s.session.snapshot().current_lineup.get_current_libero();
        let mut leaving = s
            .session
            .sanction_players(Side::A)
            .iter()
            .find(|p| p.on_court && p.id != libero)
            .unwrap()
            .id;
        let takes = loop {
            let takes = s.session.send_off(Side::A, leaving);
            if takes.kind == SendOffKind::Incomplete {
                break takes;
            }
            let next = takes.choices[0].id;
            s.session
                .give_sanction(Side::A, Expulsion, Sanctioned::Player(leaving), Some(next))
                .await
                .unwrap();
            leaving = next;
        };
        assert_eq!(takes.set_ends, Some((26, 24)));
        let given = s
            .session
            .give_sanction(Side::A, Expulsion, Sanctioned::Player(leaving), None)
            .await;
        assert_eq!(given, Ok(Progress::SetOver));
        let snapshot = s.session.snapshot();
        assert_eq!((snapshot.score_us, snapshot.score_them), (24, 26));
        assert_eq!(snapshot.get_set_winner(1), Some(TeamSideEnum::Them));
        assert_eq!(snapshot.awarded, 26);
        assert_eq!(snapshot.played_points().len(), 24);
        // taken back: the set goes on, the player still to be expelled
        s.session.undo().await.unwrap();
        let snapshot = s.session.snapshot();
        assert_eq!((snapshot.score_us, snapshot.score_them), (24, 0));
        assert_eq!(snapshot.awarded, 0);
        assert!(snapshot.current_lineup.is_in_the_game(&leaving));
        assert_eq!(s.session.step(), ScoutingStep::Event);
    }

    /// With the player first, the fault comes before its player: the team
    /// can make it too.
    #[tokio::test]
    async fn with_the_player_first_the_fault_can_be_the_teams() {
        let mut s = player_first().await;
        assert!(
            s.session
                .other_events()
                .into_iter()
                .map(|(_, e)| e)
                .collect::<Vec<_>>()
                .contains(&F)
        );
        s.session.choose_event(F).await.unwrap();
        assert!(s.session.team_choice());
        assert_eq!(s.session.choose_team().await, Ok(Progress::Saved));
        let saved = saved_events(&s).await;
        assert_eq!(
            saved
                .iter()
                .map(|e| (e.event_type, e.player))
                .collect::<Vec<_>>(),
            vec![(F, None)]
        );
        assert_eq!(s.session.snapshot().score_them, 1);
    }

    /// A substitution: the player who leaves, then the one who comes in.
    #[tokio::test]
    async fn a_substitution_needs_the_replacement() {
        let mut s = scouting().await;
        s.session.choose_event(R).await.unwrap();
        let replaced = s.session.player_choices()[0].id;
        s.session.choose_player(replaced).await.unwrap();
        assert_eq!(s.session.step(), ScoutingStep::Replacement);
        let bench = s.players[7];
        assert_eq!(
            s.session
                .replacement_choices()
                .iter()
                .map(|p| p.id)
                .collect::<Vec<_>>(),
            vec![bench]
        );
        assert_eq!(
            s.session.choose_replacement(new_id()).await,
            Err(ScoutingError::InvalidPlayerSelection)
        );
        assert_eq!(
            s.session.choose_replacement(bench).await,
            Ok(Progress::Saved)
        );
        let saved = saved_events(&s).await;
        assert_eq!(saved[0].player, Some(replaced));
        assert_eq!(saved[0].target_player, Some(bench));
    }

    /// The libero out, then back in: saved at once, no player, the scout
    /// still choosing the event; the middle blocker back on court meanwhile.
    #[tokio::test]
    async fn the_libero_goes_out_and_back_in() {
        let mut s = scouting().await;
        let (middle, libero) = (s.players[5], s.players[6]);
        let on_court = |s: &Scouting, id: Uuid| {
            s.session
                .snapshot()
                .current_lineup
                .find_position(&id)
                .is_some()
        };
        assert!(on_court(&s, libero) && !on_court(&s, middle));
        assert_eq!(s.session.choose_event(LR).await, Ok(Progress::Saved));
        assert_eq!(s.session.step(), ScoutingStep::Event);
        assert!(!on_court(&s, libero) && on_court(&s, middle));
        assert!(s.session.available_events().contains(&LR));
        assert_eq!(s.session.choose_event(LR).await, Ok(Progress::Saved));
        assert!(on_court(&s, libero) && !on_court(&s, middle));
        let saved = saved_events(&s).await;
        assert_eq!(event_types(&saved), vec![LR, LR]);
        assert!(saved.iter().all(|e| e.player.is_none() && e.eval.is_none()));
        // within the rally, never
        s.session.choose_event(S).await.unwrap();
        s.session.choose_eval(EvalEnum::Positive).await.unwrap();
        assert_eq!(
            s.session.choose_event(LR).await,
            Err(ScoutingError::EventNotAvailable(LR))
        );
    }

    /// A player of the team who isn't on the roster of the match can't come
    /// in: the score sheet is the roster.
    #[tokio::test]
    async fn only_the_roster_comes_in() {
        let roles = [&ROLES[..], &[RoleEnum::OutsideHitter]].concat();
        let mut s = scouting_of(&roles, ROLES.len()).await;
        let off_the_sheet = s.players[8];
        s.session.choose_event(R).await.unwrap();
        let replaced = s.session.player_choices()[0].id;
        s.session.choose_player(replaced).await.unwrap();
        assert_eq!(
            s.session
                .replacement_choices()
                .iter()
                .map(|p| p.id)
                .collect::<Vec<_>>(),
            vec![s.players[7]]
        );
        assert_eq!(
            s.session.choose_replacement(off_the_sheet).await,
            Err(ScoutingError::InvalidPlayerSelection)
        );
        assert!(saved_events(&s).await.is_empty());
    }

    /// The choices that don't fit are refused, and nothing is saved.
    #[tokio::test]
    async fn choices_that_dont_fit_are_refused() {
        let mut s = scouting().await;
        // we serve: no reception
        assert_eq!(
            s.session.choose_event(P).await,
            Err(ScoutingError::EventNotAvailable(P))
        );
        assert_eq!(
            s.session.choose_player(s.players[0]).await,
            Err(ScoutingError::InvalidPlayerSelection)
        );
        assert_eq!(
            s.session.choose_eval(EvalEnum::Perfect).await,
            Err(ScoutingError::InvalidSelection)
        );
        s.session.choose_event(S).await.unwrap();
        assert_eq!(
            s.session.choose_technique(TechniqueEnum::Set(
                crate::shapes::technique::SetTypeEnum::High
            )),
            Err(ScoutingError::InvalidSelection)
        );
        assert!(saved_events(&s).await.is_empty());
        assert_eq!(
            ScoutingError::EventNotAvailable(P).message(EN),
            "event P is not available"
        );
    }

    /// An event that doesn't apply isn't saved: up to v0.3.0 it was, and the
    /// set didn't open anymore.
    #[tokio::test]
    async fn event_that_does_not_apply_is_not_saved() {
        let mut s = scouting().await;
        let event = |event_type, player, target_player| EventEntry {
            timestamp: crate::tests::clock::now(),
            event_type,
            player,
            eval: None,
            target_player,
            technique: None,
            flags: Default::default(),
            attack: Default::default(),
        };
        // a player who isn't on court is substituted
        assert_eq!(
            s.session
                .save(event(R, Some(new_id()), Some(new_id())))
                .await,
            Err(ScoutingError::CouldNotAddEvent)
        );
        assert!(s.session.set().events.is_empty());
        s.session.save(event(OE, None, None)).await.unwrap();
        assert_eq!(s.session.snapshot().score_us, 1);
        // the set opens with the event that applied only
        assert_eq!(event_types(&saved_events(&s).await), vec![OE]);
    }

    /// Undo goes back a choice; before the first one it removes the last
    /// event and resumes it, with its serve type.
    #[tokio::test]
    async fn undo_goes_back_a_choice_then_an_event() {
        let mut s = scouting().await;
        s.session.choose_event(S).await.unwrap();
        let spin = TechniqueEnum::Serve(ServeTypeEnum::Spin);
        s.session.choose_technique(spin).unwrap();
        s.session.choose_eval(EvalEnum::Positive).await.unwrap();
        s.session.choose_event(D).await.unwrap();
        let digger = s.session.player_choices()[0].id;
        s.session.choose_player(digger).await.unwrap();

        s.session.undo().await.unwrap();
        assert_eq!(
            (s.session.step(), s.session.player()),
            (ScoutingStep::Player, None)
        );
        s.session.undo().await.unwrap();
        assert_eq!(
            (s.session.step(), s.session.event()),
            (ScoutingStep::Event, None)
        );
        // the serve again, to evaluate
        s.session.undo().await.unwrap();
        assert_eq!(
            (s.session.step(), s.session.event(), s.session.technique()),
            (ScoutingStep::Eval, Some(S), Some(spin))
        );
        assert!(s.session.set().events.is_empty());
        assert!(saved_events(&s).await.is_empty());
        // the server isn't chosen: back to the events
        s.session.undo().await.unwrap();
        assert_eq!(
            (s.session.step(), s.session.event()),
            (ScoutingStep::Event, None)
        );
        // nothing left to undo
        assert_eq!(s.session.undo().await, Ok(()));
    }

    /// The point that wins the set ends it: the set joins the match.
    #[tokio::test]
    async fn the_winning_point_ends_the_set() {
        let mut s = scouting().await;
        for _ in 0..24 {
            assert_eq!(s.session.choose_event(OE).await, Ok(Progress::Saved));
        }
        assert!(s.session.current_match().sets.is_empty());
        assert_eq!(s.session.choose_event(OE).await, Ok(Progress::SetOver));
        assert_eq!(s.session.current_match().sets.len(), 1);
        assert_eq!(s.session.current_match().sets[0].events.len(), 25);
        // undone, the set is open again
        s.session.undo().await.unwrap();
        assert_eq!(s.session.current_match().sets[0].events.len(), 24);
        assert!(
            s.session
                .current_match()
                .get_status()
                .is_ok_and(|status| status.us_wins == 0)
        );
    }

    /// A set where we serve, the player chosen first.
    async fn player_first() -> Scouting {
        let s = scouting().await;
        Scouting {
            session: s.session.with_order(ChoiceOrder::PlayerFirst),
            ..s
        }
    }

    /// With the player first, our serve waits for its evaluation: the
    /// server is known. The other events are there too.
    #[tokio::test]
    async fn with_the_player_first_the_serve_needs_its_evaluation_only() {
        let mut s = player_first().await;
        assert_eq!(
            (s.session.step(), s.session.event(), s.session.player()),
            (ScoutingStep::Eval, Some(S), Some(s.players[0]))
        );
        assert_eq!(
            s.session
                .other_events()
                .into_iter()
                .map(|(_, e)| e)
                .collect::<Vec<_>>(),
            vec![OE, F, PW, PL, R, LR, CS, LF]
        );
        assert_eq!(s.session.player_events(&s.players[0]), vec![]);
        assert_eq!(
            s.session.choose_eval(EvalEnum::Perfect).await,
            Ok(Progress::Saved)
        );
        // still serving, again to evaluate
        assert_eq!(
            (s.session.step(), s.session.event()),
            (ScoutingStep::Eval, Some(S))
        );
        // another event takes the place of the serve
        assert_eq!(s.session.choose_event(OE).await, Ok(Progress::Saved));
        assert_eq!(s.session.snapshot().score_us, 2);
        assert_eq!(s.session.choose_event(F).await, Ok(Progress::Choosing));
        assert_eq!(s.session.step(), ScoutingStep::Player);
        // back to the serve
        s.session.undo().await.unwrap();
        assert_eq!(
            (s.session.step(), s.session.event()),
            (ScoutingStep::Eval, Some(S))
        );
        // an event not possible leaves the serve as it was
        assert_eq!(
            s.session.choose_event(P).await,
            Err(ScoutingError::EventNotAvailable(P))
        );
        assert_eq!(s.session.event(), Some(S));
        // nothing to go back to: the undo removes the last event, and we
        // serve again
        s.session.undo().await.unwrap();
        assert_eq!(event_types(&saved_events(&s).await), vec![S]);
        assert_eq!(
            (s.session.step(), s.session.event()),
            (ScoutingStep::Eval, Some(S))
        );
        // the ace is removed, to evaluate again
        s.session.undo().await.unwrap();
        assert!(saved_events(&s).await.is_empty());
        assert_eq!(
            (s.session.step(), s.session.event()),
            (ScoutingStep::Eval, Some(S))
        );
        // nothing left to undo
        assert_eq!(s.session.undo().await, Ok(()));
    }

    /// Undoes, checking that it removes a saved event only when the session
    /// isn't halfway.
    async fn undo_as_said(s: &mut Scouting) {
        let halfway = s.session.is_halfway();
        let before = s.session.set().events.len();
        s.session.undo().await.unwrap();
        assert_eq!(
            s.session.set().events.len() < before,
            !halfway && before > 0,
            "halfway {halfway}, {before} events before"
        );
    }

    /// The serve chosen by itself isn't halfway: undoing it removes the last
    /// event (up to v0.10 the back of the app undid the saved substitutions
    /// one after another, see `is_halfway`); a choice of the scout is.
    #[tokio::test]
    async fn halfway_only_after_a_choice_of_the_scout() {
        let mut s = player_first().await;
        assert!(!s.session.is_halfway());
        // a substitution: the player out, then the one in
        s.session.choose_event(R).await.unwrap();
        assert!(s.session.is_halfway());
        let out = s.players[1];
        s.session.choose_player(out).await.unwrap();
        assert!(s.session.is_halfway());
        let replacement = s.session.replacement_choices()[0].id;
        assert_eq!(
            s.session.choose_replacement(replacement).await,
            Ok(Progress::Saved)
        );
        // serving again, by itself
        assert_eq!(
            (s.session.step(), s.session.event()),
            (ScoutingStep::Eval, Some(S))
        );
        assert!(!s.session.is_halfway());
        // the substitution undone, back to its last choice
        undo_as_said(&mut s).await;
        assert_eq!(s.session.step(), ScoutingStep::Replacement);
        undo_as_said(&mut s).await;
        undo_as_said(&mut s).await;
        assert!(!s.session.is_halfway());
        // a serve, then a player chosen first
        s.session.choose_eval(EvalEnum::Positive).await.unwrap();
        s.session.choose_player_first(s.players[2]).await.unwrap();
        assert!(s.session.is_halfway());
        for _ in 0..3 {
            undo_as_said(&mut s).await;
        }
        assert!(saved_events(&s).await.is_empty());
    }

    /// The middle blocker out for the libero can be substituted, and the
    /// choice says so: the scout doesn't see them on court. The libero is
    /// never offered; who comes in comes from the bench.
    #[tokio::test]
    async fn the_one_out_for_the_libero_is_offered_as_such() {
        let mut s = scouting().await;
        let libero = s.players[6];
        let out = s
            .session
            .snapshot()
            .current_lineup
            .get_lineup_choices()
            .into_iter()
            .filter_map(|(_, (_, id))| id)
            .find(|id| {
                s.session
                    .snapshot()
                    .current_lineup
                    .is_out_for_the_libero(id)
            })
            .unwrap();
        s.session.choose_event(R).await.unwrap();
        let choices = s.session.player_choices();
        assert!(choices.iter().all(|c| c.id != libero));
        assert_eq!(
            choices
                .iter()
                .filter(|c| c.out_for_the_libero)
                .map(|c| c.id)
                .collect::<Vec<_>>(),
            vec![out]
        );
        s.session.choose_player(out).await.unwrap();
        assert!(
            s.session
                .replacement_choices()
                .iter()
                .all(|c| !c.out_for_the_libero)
        );
    }

    /// Only the player on the diagonal of the setter can become the setter:
    /// anyone else would move the libero. Up to v0.10 any player on court
    /// but the libero could.
    #[tokio::test]
    async fn only_the_diagonal_becomes_the_setter() {
        let mut s = scouting().await;
        let ids = |choices: Vec<crate::scouting::PlayerChoice>| -> Vec<Uuid> {
            choices.iter().map(|c| c.id).collect()
        };
        s.session.choose_event(CS).await.unwrap();
        // the setter in position 1, the opposite in 4
        assert_eq!(ids(s.session.player_choices()), vec![s.players[3]]);
        s.session.choose_player(s.players[3]).await.unwrap();
        assert_eq!(event_types(&saved_events(&s).await), vec![CS]);
        // and back
        s.session.choose_event(CS).await.unwrap();
        assert_eq!(ids(s.session.player_choices()), vec![s.players[0]]);
    }

    /// With the player first, the event is chosen only when the player can
    /// play more than one.
    #[tokio::test]
    async fn with_the_player_first_the_event_comes_if_more_than_one() {
        let mut s = player_first().await;
        s.session.choose_eval(EvalEnum::Positive).await.unwrap();
        // they receive and attack: the setter is in the back row, a middle
        // blocker in the front row, both can attack (our dig not scouted);
        // the libero only digs. Their freeball after their reception, a
        // team event; ours too, after our dig not scouted
        let setter = s.players[0];
        let blocker = s.players[2];
        let libero = s.players[6];
        assert_eq!(s.session.player_events(&setter), vec![A, D]);
        assert_eq!(s.session.player_events(&blocker), vec![A, D, B]);
        assert_eq!(s.session.player_events(&libero), vec![D]);
        assert_eq!(
            s.session
                .other_events()
                .into_iter()
                .map(|(_, e)| e)
                .collect::<Vec<_>>(),
            vec![OS, OE, F, FB, OF, PW, PL]
        );

        assert_eq!(
            s.session.choose_player_first(blocker).await,
            Ok(Progress::Choosing)
        );
        assert_eq!(
            (s.session.step(), s.session.player()),
            (ScoutingStep::Event, Some(blocker))
        );
        assert_eq!(
            s.session
                .other_events()
                .into_iter()
                .map(|(_, e)| e)
                .collect::<Vec<_>>(),
            vec![]
        );
        s.session.choose_event(B).await.unwrap();
        assert_eq!(
            (s.session.step(), s.session.event()),
            (ScoutingStep::Eval, Some(B))
        );
        // back to the events of the player, then to the players
        s.session.undo().await.unwrap();
        assert_eq!(
            (s.session.step(), s.session.event(), s.session.player()),
            (ScoutingStep::Event, None, Some(blocker))
        );
        s.session.undo().await.unwrap();
        assert_eq!(s.session.player(), None);

        // one event: straight to the evaluation
        assert_eq!(
            s.session.choose_player_first(libero).await,
            Ok(Progress::Choosing)
        );
        assert_eq!(
            (s.session.step(), s.session.event()),
            (ScoutingStep::Eval, Some(D))
        );
        s.session.undo().await.unwrap();
        assert_eq!(
            (s.session.step(), s.session.player()),
            (ScoutingStep::Event, None)
        );
        s.session.choose_player_first(libero).await.unwrap();
        s.session.choose_eval(EvalEnum::Positive).await.unwrap();

        // a player not on court plays nothing
        assert_eq!(
            s.session.choose_player_first(s.players[7]).await,
            Err(ScoutingError::InvalidPlayerSelection)
        );
        // the setter can attack; our freeball is a team event, among the
        // other events, saved at once with no player
        assert_eq!(s.session.player_events(&setter), vec![A]);
        assert_eq!(
            s.session
                .other_events()
                .into_iter()
                .map(|(_, e)| e)
                .collect::<Vec<_>>(),
            vec![OE, F, FB, PW, PL]
        );
        assert_eq!(s.session.choose_event(FB).await, Ok(Progress::Saved));
        let saved = saved_events(&s).await;
        assert_eq!(event_types(&saved), vec![S, D, FB]);
        assert_eq!(saved.last().and_then(|e| e.player), None);
        // undone, back to the choice of the player
        s.session.undo().await.unwrap();
        assert_eq!(
            (s.session.step(), s.session.event(), s.session.player()),
            (ScoutingStep::Event, None, None)
        );
        assert_eq!(s.session.choose_event(OE).await, Ok(Progress::Saved));
        assert_eq!(event_types(&saved_events(&s).await), vec![S, D, OE]);
    }

    /// The statistics of the match count the sets before and this one so
    /// far.
    #[tokio::test]
    async fn the_statistics_of_the_match_count_every_set() {
        let mut s = player_first().await;
        let server = s.players[0];
        // an ace in set 1
        assert_eq!(
            s.session.choose_eval(EvalEnum::Perfect).await,
            Ok(Progress::Saved)
        );
        let mut m = s.session.current_match().clone();
        m.sets.push(s.session.set().clone());
        // set 2, we serve again: a serve error
        let set_writer = Arc::new(SqliteSetWriter::new(s.db.clone(), Language::default()));
        let set = set_writer
            .create(
                &m,
                2,
                TeamSideEnum::Us,
                s.players[..6].try_into().unwrap(),
                s.players[6],
                None,
                server,
                vec![],
            )
            .await
            .unwrap();
        let snapshot = set.compute_snapshot(m.max_substitutions).unwrap();
        let mut session =
            ScoutingSession::new(m, set, snapshot, set_writer, crate::tests::clock::utc_now())
                .with_order(ChoiceOrder::PlayerFirst);
        let efficiency = |session: &ScoutingSession| {
            session.match_stats().metric_percentage(
                S,
                Metric::Efficiency,
                &StatsFilter::new(None, None, Some(server)),
            )
        };
        assert_eq!(efficiency(&session), Some(100.0));
        assert_eq!(
            session.choose_eval(EvalEnum::Error).await,
            Ok(Progress::Saved)
        );
        assert_eq!(efficiency(&session), Some(0.0));
        // the sets up to this one, this one as scouted so far
        let sets: Vec<_> = session
            .sets()
            .iter()
            .map(|s| (s.set_number, s.events.len()))
            .collect();
        assert_eq!(sets, vec![(1, 1), (2, 1)]);
    }

    /// Our attack (023 C): the zone proposed by the role and row, the key
    /// going through the zones of the row and changing the set when the
    /// zone hasn't it, the zone saved with the attack and given back by the
    /// undo, then proposed again in the same rotation and phase.
    #[tokio::test]
    async fn the_zone_of_our_attack() {
        use crate::shapes::attack::AttackZoneEnum as Z;
        use crate::shapes::technique::SetTypeEnum::*;
        let set = |s: &Scouting| match s.session.technique() {
            Some(TechniqueEnum::Set(set)) => Some(set),
            _ => None,
        };
        let mut s = scouting().await;
        s.session.choose_event(S).await.unwrap();
        // not an attack: no zone
        assert!(!s.session.attack_zone_applies());
        assert_eq!(s.session.attack_zone(), None);
        assert_eq!(
            s.session.next_attack_zone(),
            Err(ScoutingError::InvalidSelection)
        );
        s.session.choose_eval(EvalEnum::Error).await.unwrap();
        s.session.choose_event(P).await.unwrap();
        s.session.choose_player(s.players[6]).await.unwrap();
        s.session.choose_eval(EvalEnum::Positive).await.unwrap();
        // outside hitter 1, in 2 in rotation 0 in side out: from 2 with
        // the canonical P1, 6 after a reception +
        s.session.choose_event(A).await.unwrap();
        s.session.choose_player(s.players[1]).await.unwrap();
        assert!(!s.session.inverted_p1());
        assert!(s.session.attack_zone_applies());
        assert_eq!(s.session.attack_zones(), vec![Z::Four, Z::Three, Z::Two]);
        assert_eq!(s.session.attack_zone(), Some(Z::Two));
        assert_eq!(set(&s), Some(Six));
        // the key: 4, 3, 2, the set changing with the zone
        let mut went = vec![];
        for _ in 0..3 {
            s.session.next_attack_zone().unwrap();
            went.push((s.session.attack_zone(), set(&s)));
        }
        assert_eq!(
            went,
            vec![
                (Some(Z::Four), Some(Five)),
                (Some(Z::Three), Some(Nine)),
                (Some(Z::Two), Some(Six)),
            ]
        );
        // a set every zone has: it stays
        s.session
            .choose_technique(TechniqueEnum::Set(High))
            .unwrap();
        s.session.next_attack_zone().unwrap();
        assert_eq!(
            (s.session.attack_zone(), set(&s)),
            (Some(Z::Four), Some(High))
        );
        s.session.next_attack_zone().unwrap();
        assert_eq!(
            (s.session.attack_zone(), set(&s)),
            (Some(Z::Three), Some(High))
        );
        // super, not in 3: the one proposed in 3
        s.session.next_attack_zone().unwrap();
        s.session
            .choose_technique(TechniqueEnum::Set(Super))
            .unwrap();
        s.session.next_attack_zone().unwrap();
        assert_eq!(
            (s.session.attack_zone(), set(&s)),
            (Some(Z::Four), Some(Super))
        );
        s.session.next_attack_zone().unwrap();
        assert_eq!(
            (s.session.attack_zone(), set(&s)),
            (Some(Z::Three), Some(Nine))
        );
        s.session.next_attack_zone().unwrap();
        s.session.next_attack_zone().unwrap();
        s.session
            .choose_technique(TechniqueEnum::Set(High))
            .unwrap();
        assert_eq!(
            (s.session.attack_zone(), set(&s)),
            (Some(Z::Four), Some(High))
        );
        s.session.choose_eval(EvalEnum::Positive).await.unwrap();
        let saved = saved_events(&s).await;
        let attack = saved.last().unwrap();
        assert_eq!(
            (
                attack.event_type,
                attack.attack.start_zone,
                attack.technique
            ),
            (A, Some(Z::Four), Some(TechniqueEnum::Set(High)))
        );
        // the other events: no zone
        assert!(
            saved[..saved.len() - 1]
                .iter()
                .all(|e| e.attack.start_zone.is_none())
        );
        // the undo gives it back
        s.session.undo().await.unwrap();
        assert_eq!(s.session.attack_zone(), Some(Z::Four));
        s.session.choose_eval(EvalEnum::Positive).await.unwrap();
        // their attack back, our dig +: from 4 again, 5
        s.session.choose_event(D).await.unwrap();
        s.session.choose_player(s.players[6]).await.unwrap();
        s.session.choose_eval(EvalEnum::Positive).await.unwrap();
        s.session.choose_event(A).await.unwrap();
        s.session.choose_player(s.players[1]).await.unwrap();
        assert_eq!(
            (s.session.attack_zone(), set(&s)),
            (Some(Z::Four), Some(Five))
        );
        s.session.choose_eval(EvalEnum::Positive).await.unwrap();
        s.session.choose_event(D).await.unwrap();
        s.session.choose_player(s.players[6]).await.unwrap();
        s.session.choose_eval(EvalEnum::Positive).await.unwrap();
        // the middle blocker: from 3 with 1, the key too
        s.session.choose_event(A).await.unwrap();
        s.session.choose_player(s.players[2]).await.unwrap();
        assert_eq!(
            (s.session.attack_zone(), set(&s)),
            (Some(Z::Three), Some(One))
        );
        s.session.next_attack_zone().unwrap();
        assert_eq!(
            (s.session.attack_zone(), set(&s)),
            (Some(Z::Two), Some(One))
        );
        s.session.choose_eval(EvalEnum::Perfect).await.unwrap();
        let attack = saved_events(&s).await.pop().unwrap();
        assert_eq!(attack.attack.start_zone, Some(Z::Two));
    }

    /// The zone told in a set is proposed in the next one, in the same
    /// rotation and phase (023 C, decision 2).
    #[tokio::test]
    async fn the_zone_told_is_remembered_in_the_next_set() {
        use crate::shapes::attack::AttackZoneEnum as Z;
        let side_out = async |session: &mut ScoutingSession, players: &[Uuid]| {
            session.choose_event(S).await.unwrap();
            session.choose_eval(EvalEnum::Error).await.unwrap();
            session.choose_event(P).await.unwrap();
            session.choose_player(players[6]).await.unwrap();
            session.choose_eval(EvalEnum::Positive).await.unwrap();
            session.choose_event(A).await.unwrap();
            session.choose_player(players[1]).await.unwrap();
        };
        let mut s = scouting().await;
        side_out(&mut s.session, &s.players).await;
        assert_eq!(s.session.attack_zone(), Some(Z::Two));
        s.session.next_attack_zone().unwrap();
        s.session.next_attack_zone().unwrap();
        assert_eq!(s.session.attack_zone(), Some(Z::Three));
        s.session.choose_eval(EvalEnum::Exclamative).await.unwrap();
        let mut m = s.session.current_match().clone();
        m.sets.push(s.session.set().clone());
        let set_writer = Arc::new(SqliteSetWriter::new(s.db.clone(), Language::default()));
        let set = set_writer
            .create(
                &m,
                2,
                TeamSideEnum::Us,
                s.players[..6].try_into().unwrap(),
                s.players[6],
                None,
                s.players[0],
                vec![],
            )
            .await
            .unwrap();
        let snapshot = set.compute_snapshot(m.max_substitutions).unwrap();
        let mut session =
            ScoutingSession::new(m, set, snapshot, set_writer, crate::tests::clock::utc_now());
        side_out(&mut session, &s.players).await;
        assert_eq!(session.attack_zone(), Some(Z::Three));
        // the other P1: not remembered, the rule
        session.set_inverted_p1(true);
        assert_eq!(session.attack_zone(), Some(Z::Four));
    }

    /// The sets of a middle blocker in a row of six buttons (023,
    /// combinations decision 16): the most used before this set, the one
    /// chosen always; the attacks of this set don't move the row, those of
    /// the sets before and of the matches before do. The serves all.
    #[tokio::test]
    async fn the_sets_shown_of_a_middle_blocker() {
        use crate::shapes::technique::SetTypeEnum::{self, *};
        let shown = |session: &ScoutingSession, slots: usize| -> Vec<SetTypeEnum> {
            session
                .shown_techniques(slots)
                .into_iter()
                .filter_map(|t| match t {
                    TechniqueEnum::Set(set) => Some(set),
                    TechniqueEnum::Serve(_) | TechniqueEnum::Staff | TechniqueEnum::Incomplete => {
                        None
                    }
                })
                .collect()
        };
        // they serve, we receive and the middle blocker in 3 attacks
        let middle_attacks = async |session: &mut ScoutingSession, players: &[Uuid]| {
            session.choose_event(P).await.unwrap();
            session.choose_player(players[6]).await.unwrap();
            session.choose_eval(EvalEnum::Positive).await.unwrap();
            session.choose_event(A).await.unwrap();
            session.choose_player(players[2]).await.unwrap();
        };
        // nothing used: the gender not told, as the men's
        let by_default = vec![One, Two, C, DoubleC, Seven];
        let mut s = scouting().await;
        s.session.choose_event(S).await.unwrap();
        let serves = s.session.available_techniques();
        assert_eq!(s.session.shown_techniques(1), serves);
        assert_eq!(s.session.shown_techniques(0), serves);
        // our serve coming back: the middle attacks it, the ball coming
        // back proposed and shown
        s.session.choose_eval(EvalEnum::Over).await.unwrap();
        s.session.choose_event(A).await.unwrap();
        s.session.choose_player(s.players[2]).await.unwrap();
        assert_eq!(s.session.technique(), Some(TechniqueEnum::Set(Overpass)));
        assert_eq!(shown(&s.session, 6), [One, Two, C, DoubleC, Overpass]);
        assert_eq!(s.session.available_techniques().len(), 11);
        assert_eq!(
            s.session.shown_techniques(11),
            s.session.available_techniques()
        );
        // saved as a 1, the point to them
        s.session.choose_technique(TechniqueEnum::Set(One)).unwrap();
        s.session.choose_eval(EvalEnum::Error).await.unwrap();
        middle_attacks(&mut s.session, &s.players).await;
        assert_eq!(s.session.technique(), Some(TechniqueEnum::Set(One)));
        assert_eq!(shown(&s.session, 6), by_default);
        // the fast chosen: in place of the least used
        s.session
            .choose_technique(TechniqueEnum::Set(Fast))
            .unwrap();
        assert_eq!(shown(&s.session, 6), [One, Two, C, DoubleC, Fast]);
        for _ in 0..2 {
            s.session.choose_eval(EvalEnum::Error).await.unwrap();
            middle_attacks(&mut s.session, &s.players).await;
            s.session
                .choose_technique(TechniqueEnum::Set(Fast))
                .unwrap();
        }
        s.session.choose_eval(EvalEnum::Error).await.unwrap();
        // three fast attacks in this set: the row as it started
        middle_attacks(&mut s.session, &s.players).await;
        assert_eq!(shown(&s.session, 6), by_default);
        s.session.choose_eval(EvalEnum::Error).await.unwrap();
        // the next set: the fast first, then the 1
        let mut m = s.session.current_match().clone();
        m.sets.push(s.session.set().clone());
        let set_writer = Arc::new(SqliteSetWriter::new(s.db.clone(), Language::default()));
        let set = set_writer
            .create(
                &m,
                2,
                TeamSideEnum::Them,
                s.players[..6].try_into().unwrap(),
                s.players[6],
                None,
                s.players[0],
                vec![],
            )
            .await
            .unwrap();
        let snapshot = set.compute_snapshot(m.max_substitutions).unwrap();
        let next = |before: SetTypeCounts| {
            ScoutingSession::new(
                m.clone(),
                set.clone(),
                snapshot.clone(),
                set_writer.clone(),
                crate::tests::clock::utc_now(),
            )
            .with_set_types_before(before, SetTypeCounts::new())
        };
        let mut session = next(SetTypeCounts::new());
        middle_attacks(&mut session, &s.players).await;
        assert_eq!(shown(&session, 6), [One, Two, C, DoubleC, Fast]);
        // and the matches before, after them: B and 7, then the default;
        // the set as it started
        while set_writer
            .remove_last_event_now(&m, 2)
            .await
            .unwrap()
            .is_some()
        {}
        let mut session = next([(B, 5), (Seven, 1)].into_iter().collect());
        middle_attacks(&mut session, &s.players).await;
        assert_eq!(shown(&session, 6), [One, Two, B, Seven, Fast]);
    }
}
