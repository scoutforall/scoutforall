//! The sets shown where a row can't show them all (023, combinations
//! decision 16): the most used in the match, then in the matches before,
//! then the ones of the gender of the team; the one chosen always; and how
//! many times a team used each set in its matches before this one.

#[cfg(test)]
mod tests {
    use crate::tests::ids::new_id;
    use crate::{
        constants::DEFAULT_MAX_SUBSTITUTIONS,
        domain::{Event, Side, sql::Sql},
        match_form::{MatchInput, Opponent},
        providers::{
            match_writer::MatchWriter,
            set_writer::SetWriter,
            sqlite::rows::{insert_event, next_seq},
            team_writer::{TeamInput, TeamWriter},
        },
        shapes::{
            enums::{EvalEnum, EventTypeEnum, GenderEnum, RoleEnum, TeamSideEnum},
            flags::EventFlags,
            r#match::MatchEntry,
            player::PlayerEntry,
            set::SetEntry,
            set_uses::{SetTypeCounts, SetTypeUses},
            snapshot::EventEntry,
            team::TeamEntry,
            technique::{ServeTypeEnum, SetTypeEnum, TechniqueEnum},
        },
        tests::Sqlite,
    };
    use RoleEnum::*;
    use SetTypeEnum::{
        B, C, DoubleC, Fast, Five, Four, High, Nine, One, Overpass, Pipe, Quick, SecondTouch,
        Seven, Super, Three, Two,
    };
    use chrono::{DateTime, Duration, FixedOffset, TimeZone, Utc};
    use rusqlite::params;
    use uuid::Uuid;

    /// The sets of a middle blocker in front: eleven, in the usual order.
    fn middle() -> Vec<SetTypeEnum> {
        SetTypeEnum::available_from(MiddleBlocker, false, None)
    }

    /// The sets of an outside hitter in 4: seven.
    fn wing() -> Vec<SetTypeEnum> {
        SetTypeEnum::available_from(OutsideHitter, false, None)
    }

    fn event(event_type: EventTypeEnum, technique: Option<TechniqueEnum>) -> EventEntry {
        EventEntry {
            timestamp: Utc.with_ymd_and_hms(2026, 11, 26, 12, 0, 0).unwrap(),
            event_type,
            player: None,
            eval: Some(EvalEnum::Positive),
            target_player: None,
            technique,
            flags: EventFlags::default(),
            attack: Default::default(),
        }
    }

    /// A set whose attacks use each set as many times as told.
    fn set_of(number: u8, attacks: &[(SetTypeEnum, usize)]) -> SetEntry {
        SetEntry {
            set_number: number,
            serving_team: TeamSideEnum::Us,
            initial_positions: [Uuid::nil(); 6],
            libero: Uuid::nil(),
            fallback_libero: None,
            setter: Uuid::nil(),
            lineup_rules: None,
            events: attacks
                .iter()
                .flat_map(|(set, n)| {
                    std::iter::repeat_n(event(EventTypeEnum::A, Some(TechniqueEnum::Set(*set))), *n)
                })
                .collect(),
        }
    }

    fn uses(in_match: &[(SetTypeEnum, usize)], gender: Option<GenderEnum>) -> SetTypeUses {
        SetTypeUses::of_sets([set_of(1, in_match)].iter(), gender)
    }

    fn counts(of: &[(SetTypeEnum, u32)]) -> SetTypeCounts {
        of.iter().copied().collect()
    }

    const MEN: Option<GenderEnum> = Some(GenderEnum::Men);
    const WOMEN: Option<GenderEnum> = Some(GenderEnum::Women);

    #[test]
    fn the_default_sets_of_each_gender() {
        assert_eq!(
            SetTypeUses::by_default(WOMEN),
            [One, Two, DoubleC, Seven, Fast]
        );
        // the fast only in the women's volleyball, C and CC in the men's
        assert_eq!(SetTypeUses::by_default(MEN), [One, Two, C, DoubleC, Seven]);
        // the gender not told: as the men's
        assert_eq!(SetTypeUses::by_default(None), SetTypeUses::by_default(MEN));
        for gender in [MEN, WOMEN] {
            assert!(
                SetTypeUses::by_default(gender)
                    .iter()
                    .all(|s| s.of_middle_blockers()),
                "{gender:?}"
            );
        }
    }

    /// Where they all fit, all of them as they are, used or not, the one
    /// chosen or not.
    #[test]
    fn all_the_sets_are_shown_where_they_fit() {
        let used = uses(&[(Fast, 3), (Pipe, 2)], WOMEN);
        for available in [middle(), wing()] {
            for slots in [available.len(), available.len() + 1, 20] {
                for chosen in [None, Some(Overpass), Some(B)] {
                    assert_eq!(
                        used.shown(&available, chosen, slots),
                        available,
                        "{available:?} {slots} {chosen:?}"
                    );
                }
            }
        }
        assert_eq!(used.shown(&[], Some(One), 0), []);
    }

    /// A new team, at 360dp (six buttons: five sets and the others): the
    /// sets of its gender, in the usual order.
    #[test]
    fn a_new_team_sees_the_sets_of_its_gender() {
        let none = SetTypeUses::default();
        assert_eq!(
            uses(&[], WOMEN).shown(&middle(), None, 6),
            [One, Two, DoubleC, Seven, Fast]
        );
        assert_eq!(
            uses(&[], MEN).shown(&middle(), None, 6),
            [One, Two, C, DoubleC, Seven]
        );
        assert_eq!(
            none.shown(&middle(), None, 6),
            [One, Two, C, DoubleC, Seven]
        );
        // fewer: the first of them in the usual order
        assert_eq!(
            uses(&[], WOMEN).shown(&middle(), None, 4),
            [One, Two, DoubleC]
        );
        // more: then the others in the usual order
        assert_eq!(
            uses(&[], WOMEN).shown(&middle(), None, 8),
            [One, Two, Three, Four, DoubleC, Seven, Fast]
        );
        // a wing, none of whose sets is a default: the usual order
        assert_eq!(
            uses(&[], MEN).shown(&wing(), None, 6),
            [High, Five, Super, Nine, Quick]
        );
    }

    /// The most used in the match first, whatever the gender; the order
    /// shown the usual one all the same.
    #[test]
    fn the_sets_of_the_match_come_first() {
        let used = uses(&[(B, 3), (Four, 1), (Pipe, 9)], MEN);
        assert_eq!(used.shown(&middle(), None, 6), [One, Two, Four, C, B]);
        let used = uses(
            &[(Seven, 5), (Fast, 4), (Three, 3), (B, 2), (Four, 1)],
            WOMEN,
        );
        assert_eq!(
            used.shown(&middle(), None, 6),
            [Three, Four, B, Seven, Fast]
        );
        // fewer room: the least used gone
        assert_eq!(used.shown(&middle(), None, 4), [Three, Seven, Fast]);
        // the wing by its own sets
        let used = uses(&[(Quick, 2), (Nine, 1)], MEN);
        assert_eq!(used.shown(&wing(), None, 4), [High, Nine, Quick]);
    }

    /// The matches before only between the sets used as many times in
    /// this one; this one first, however many the matches before tell.
    #[test]
    fn the_matches_before_break_the_ties_of_the_match() {
        let used = uses(&[(B, 2), (Three, 2)], MEN).with_before(counts(&[
            (Three, 10),
            (Fast, 5),
            (Seven, 1),
            (C, 100),
        ]));
        // Three (2, 10), B (2, 0), then C (0, 100): the match first
        assert_eq!(used.shown(&middle(), None, 5), [Three, C, B, Fast]);
        assert_eq!(used.shown(&middle(), None, 6), [Three, C, B, Seven, Fast]);
        // a new match: the matches before alone, then the gender
        let before = SetTypeUses::default().with_before(counts(&[(Four, 3), (B, 1)]));
        assert_eq!(before.shown(&middle(), None, 6), [One, Two, Four, C, B]);
    }

    /// The one chosen is always in the row: in place of the least used,
    /// the order the usual one; nothing changes if it's already there.
    #[test]
    fn the_set_chosen_is_always_shown() {
        let new = uses(&[], MEN);
        // the ball coming back, proposed after our serve `/`
        assert_eq!(
            new.shown(&middle(), Some(Overpass), 6),
            [One, Two, C, DoubleC, Overpass]
        );
        assert_eq!(new.shown(&middle(), Some(B), 6), [One, Two, C, DoubleC, B]);
        // already there
        assert_eq!(
            new.shown(&middle(), Some(Two), 6),
            new.shown(&middle(), None, 6)
        );
        // not one of the sets available: as none
        assert_eq!(
            new.shown(&middle(), Some(High), 6),
            new.shown(&middle(), None, 6)
        );
        // the least used by the counts, not by the order
        let used = uses(&[(Seven, 5), (Fast, 4), (One, 3), (Two, 2), (C, 1)], WOMEN);
        assert_eq!(
            used.shown(&middle(), Some(SecondTouch), 6),
            [One, Two, Seven, Fast, SecondTouch]
        );
        // the room of the others' button only for the one chosen
        assert_eq!(new.shown(&middle(), Some(B), 2), [B]);
        assert_eq!(new.shown(&middle(), Some(B), 1), [B]);
        assert_eq!(new.shown(&middle(), None, 1), []);
        assert_eq!(new.shown(&middle(), None, 0), []);
    }

    /// Only the sets of the attacks count, over every set before.
    #[test]
    fn only_the_attacks_count() {
        let mut first = set_of(1, &[(Fast, 1)]);
        first.events.extend([
            event(
                EventTypeEnum::S,
                Some(TechniqueEnum::Serve(ServeTypeEnum::Float)),
            ),
            event(EventTypeEnum::A, None),
            event(EventTypeEnum::D, None),
        ]);
        let second = set_of(2, &[(Fast, 1), (Three, 1)]);
        let used = SetTypeUses::of_sets([first, second].iter(), MEN);
        assert_eq!(used.shown(&middle(), None, 6), [One, Two, Three, C, Fast]);
    }

    // ---- the matches before, from the database

    async fn team(p: &Sqlite, name: &str) -> TeamEntry {
        let players = (1..=7)
            .map(|n| PlayerEntry {
                id: new_id(),
                name: format!("{name} {n}"),
                number: n,
                role: Some(match n {
                    7 => Libero,
                    1 => Setter,
                    3 | 6 => MiddleBlocker,
                    _ => OutsideHitter,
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
                gender: MEN,
                country: None,
                players,
            })
            .await
            .unwrap()
    }

    /// A match of `a` started at `start`, against `b` (scouted on both
    /// sides) or a name, with its first set.
    async fn match_at(p: &Sqlite, a: &TeamEntry, b: Option<&TeamEntry>, start: &str) -> MatchEntry {
        let date = DateTime::<FixedOffset>::parse_from_rfc3339(start).unwrap();
        let input =
            MatchInput::against("Cascina", date, true, DEFAULT_MAX_SUBSTITUTIONS, "", vec![]);
        let m = p
            .match_writer
            .create(
                a,
                match b {
                    Some(b) => MatchInput {
                        opponent: Opponent::Team(b.id),
                        ..input
                    },
                    None => input,
                },
            )
            .await
            .unwrap();
        let ids = |t: &TeamEntry| -> [Uuid; 6] { std::array::from_fn(|i| t.players[i].id) };
        p.set_writer
            .create(
                &m,
                1,
                TeamSideEnum::Us,
                ids(a),
                a.players[6].id,
                None,
                a.players[0].id,
                vec![],
            )
            .await
            .unwrap();
        if let Some(b) = b {
            let id = Uuid::parse_str(&m.id).unwrap();
            let [p1, p2, p3, p4, p5, p6] = ids(b);
            p.db.write(|tx| {
                tx.execute(
                    "UPDATE matches SET scouting = 'both' WHERE id = ?1",
                    [Sql(id)],
                )
                .and_then(|_| {
                    tx.execute(
                        "INSERT INTO set_lineups (match_id, set_number, side, p1, p2, p3,
                             p4, p5, p6, libero, fallback_libero, setter)
                         VALUES (?1, 1, 'b', ?2, ?3, ?4, ?5, ?6, ?7, ?8, NULL, ?2)",
                        params![
                            Sql(id),
                            Sql(p1),
                            Sql(p2),
                            Sql(p3),
                            Sql(p4),
                            Sql(p5),
                            Sql(p6),
                            Sql(b.players[6].id)
                        ],
                    )
                })
                .map_err(crate::providers::sqlite::sqlite)
                .map(|_| ())
            })
            .unwrap();
        }
        m
    }

    /// Attacks of `side` appended to set 1 of `m`, each set as many times as
    /// told, removed (undone) or not; a serve of the side with them.
    fn attacks(
        p: &Sqlite,
        m: &MatchEntry,
        side: Side,
        sets: &[(SetTypeEnum, usize)],
        deleted: bool,
    ) {
        let match_id = Uuid::parse_str(&m.id).unwrap();
        let start = Utc.with_ymd_and_hms(2026, 11, 14, 17, 0, 0).unwrap();
        let techniques = sets
            .iter()
            .flat_map(|(set, n)| std::iter::repeat_n(TechniqueEnum::Set(*set), *n))
            .map(|t| (EventTypeEnum::A, Some(t)))
            .chain([
                (
                    EventTypeEnum::S,
                    Some(TechniqueEnum::Serve(ServeTypeEnum::Spin)),
                ),
                (EventTypeEnum::A, None),
            ]);
        p.db.write(|tx| {
            techniques
                .enumerate()
                .try_for_each(|(n, (event_type, technique))| {
                    insert_event(
                        tx,
                        &Event {
                            id: new_id(),
                            match_id,
                            set_number: 1,
                            seq: next_seq(tx, match_id, 1)?,
                            side,
                            entry: EventEntry {
                                timestamp: start + Duration::seconds(n as i64),
                                technique,
                                ..event(event_type, None)
                            },
                            deleted,
                        },
                    )
                })
        })
        .unwrap();
    }

    /// The matches started before this one, as A and as B scouted on both
    /// sides, by the instant they started (not as written); the removed
    /// matches, sets and events, the later matches, this one and the
    /// other side's attacks left out.
    #[tokio::test]
    async fn the_sets_of_the_matches_before() {
        let p = Sqlite::new();
        let (us, them) = (team(&p, "Cortona").await, team(&p, "Cascina").await);
        let this = match_at(&p, &us, None, "2026-11-20T18:00:00+01:00").await;
        attacks(&p, &this, Side::A, &[(One, 9)], false);
        let before = match_at(&p, &us, None, "2026-11-13T18:00:00+01:00").await;
        attacks(&p, &before, Side::A, &[(C, 2), (DoubleC, 1)], false);
        attacks(&p, &before, Side::A, &[(C, 5)], true);
        // 16:30 UTC, before 17:00 UTC though written after
        let earlier_offset = match_at(&p, &us, None, "2026-11-20T18:30:00+02:00").await;
        attacks(&p, &earlier_offset, Side::A, &[(Two, 4)], false);
        let later = match_at(&p, &us, None, "2026-11-27T18:00:00+01:00").await;
        attacks(&p, &later, Side::A, &[(Fast, 9)], false);
        let removed = match_at(&p, &us, None, "2026-11-06T18:00:00+01:00").await;
        attacks(&p, &removed, Side::A, &[(Seven, 9)], false);
        p.match_writer.remove(&us.id, &removed.id).await.unwrap();
        let set_removed = match_at(&p, &us, None, "2026-11-07T18:00:00+01:00").await;
        attacks(&p, &set_removed, Side::A, &[(B, 9)], false);
        p.set_writer.remove(&set_removed, 1).await.unwrap();
        // we are B of their match, scouted on both sides
        let as_b = match_at(&p, &them, Some(&us), "2026-11-10T18:00:00+01:00").await;
        attacks(&p, &as_b, Side::B, &[(Three, 3), (C, 1)], false);
        attacks(&p, &as_b, Side::A, &[(Four, 7)], false);
        let ours = p.match_reader.set_types_before(us.id, &this.id).unwrap();
        assert_eq!(ours, counts(&[(C, 3), (DoubleC, 1), (Two, 4), (Three, 3)]));
        // theirs, in the same match: as A of theirs
        let theirs = p.match_reader.set_types_before(them.id, &this.id).unwrap();
        assert_eq!(theirs, counts(&[(Four, 7)]));
        // the first match: none before
        let first = match_at(&p, &us, None, "2026-01-01T18:00:00+01:00").await;
        assert_eq!(
            p.match_reader.set_types_before(us.id, &first.id).unwrap(),
            SetTypeCounts::new()
        );
        // a match not saved: none
        assert_eq!(
            p.match_reader
                .set_types_before(us.id, &new_id().to_string())
                .unwrap(),
            SetTypeCounts::new()
        );
    }

    /// A set of a later version, which this one can't read, doesn't count
    /// and doesn't hide the others.
    #[tokio::test]
    async fn a_set_of_a_later_version_is_left_out() {
        let p = Sqlite::new();
        let us = team(&p, "Cortona").await;
        let this = match_at(&p, &us, None, "2026-11-20T18:00:00+01:00").await;
        let before = match_at(&p, &us, None, "2026-11-13T18:00:00+01:00").await;
        attacks(&p, &before, Side::A, &[(Seven, 2), (C, 1)], false);
        let id = Uuid::parse_str(&before.id).unwrap();
        p.db.write(|tx| {
            tx.execute(
                "UPDATE events SET technique = 'ZZ' WHERE match_id = ?1 AND technique = 'C'",
                [Sql(id)],
            )
            .map_err(crate::providers::sqlite::sqlite)
            .map(|_| ())
        })
        .unwrap();
        assert_eq!(
            p.match_reader.set_types_before(us.id, &this.id).unwrap(),
            counts(&[(Seven, 2)])
        );
    }
}
