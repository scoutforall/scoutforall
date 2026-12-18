//! The zone an attack starts from (023 C): the sets of each zone, the set
//! proposed in it, the zone proposed by role and row or remembered by
//! rotation and phase, and the zone the statistics count.

#[cfg(test)]
mod tests {
    use crate::constants::DEFAULT_MAX_SUBSTITUTIONS;
    use crate::shapes::{
        attack::{AttackDetails, AttackZoneEnum},
        enums::{EvalEnum, EventTypeEnum, LineupRulesEnum, RoleEnum, TeamSideEnum, ZoneEnum},
        set::SetEntry,
        snapshot::{AttackZones, EventEntry, Snapshot},
        technique::{SetTypeEnum, TechniqueEnum},
    };
    use AttackZoneEnum as Z;
    use EvalEnum::*;
    use EventTypeEnum::*;
    use RoleEnum::*;
    use SetTypeEnum::{
        C, DoubleC, Eight, Fast, Five, Four, High, Nine, One, Overpass, Pipe, Quick, SecondTouch,
        SetterDump, Seven, Six, Super, Three, Two,
    };
    use uuid::Uuid;

    const ROLES: [RoleEnum; 5] = [Setter, OutsideHitter, MiddleBlocker, OppositeHitter, Libero];

    /// Every touch before an attack the set proposed depends on.
    fn previous() -> Vec<Option<(EventTypeEnum, Option<EvalEnum>)>> {
        let mut all = vec![None];
        for event in [S, P, D, A, EventTypeEnum::B, OF, FB] {
            all.push(Some((event, None)));
            for eval in EvalEnum::ALL {
                all.push(Some((event, Some(eval))));
            }
        }
        all
    }

    fn with_no_set(sets: &[SetTypeEnum]) -> Vec<SetTypeEnum> {
        sets.iter()
            .copied()
            .chain([SecondTouch, Overpass])
            .collect()
    }

    /// The wings get the sets of the zone (decision 7), whatever their role
    /// and row; with no zone the one their role and row tell.
    #[test]
    fn the_sets_of_the_wings_follow_the_zone() {
        let by_zone = [
            (Z::Four, with_no_set(&[High, Five, Super, Nine, Quick])),
            (Z::Three, with_no_set(&[High, Nine])),
            (Z::Two, with_no_set(&[High, Six, Super, Quick])),
            (Z::Eight, with_no_set(&[High, Super, Pipe])),
            (Z::Nine, with_no_set(&[High, Super, Eight])),
            (Z::Seven, with_no_set(&[High, Super])),
        ];
        for role in [OutsideHitter, OppositeHitter] {
            for back_row in [false, true] {
                for (zone, sets) in &by_zone {
                    assert_eq!(
                        SetTypeEnum::available_from(role, back_row, Some(*zone)),
                        *sets,
                        "{role:?} {back_row} {zone:?}"
                    );
                }
            }
        }
        let default = [
            (OutsideHitter, false, Z::Four),
            (OutsideHitter, true, Z::Eight),
            (OppositeHitter, false, Z::Two),
            (OppositeHitter, true, Z::Nine),
        ];
        for (role, back_row, zone) in default {
            assert_eq!(
                SetTypeEnum::available_from(role, back_row, None),
                SetTypeEnum::available_from(role, back_row, Some(zone)),
                "{role:?} {back_row}"
            );
            assert_eq!(
                SetTypeEnum::available(role, back_row),
                SetTypeEnum::available_from(role, back_row, None)
            );
        }
    }

    /// The middle blockers keep their quick sets, the setter their second
    /// touch and the ball coming back, the libero none, from any zone.
    #[test]
    fn the_others_keep_their_sets_from_any_zone() {
        let zones = std::iter::once(None).chain(Z::ALL.into_iter().map(Some));
        for zone in zones {
            for back_row in [false, true] {
                assert_eq!(
                    SetTypeEnum::available_from(MiddleBlocker, back_row, zone),
                    with_no_set(&[
                        One,
                        Two,
                        Three,
                        Four,
                        C,
                        DoubleC,
                        SetTypeEnum::B,
                        Seven,
                        Fast
                    ])
                );
                assert_eq!(
                    SetTypeEnum::available_from(Setter, back_row, zone),
                    vec![SetterDump, Overpass]
                );
                assert!(SetTypeEnum::available_from(Libero, back_row, zone).is_empty());
            }
        }
    }

    /// The set proposed in each zone: behind the one of the zone, in front
    /// by our touch before; always among the sets of the zone.
    #[test]
    fn the_set_proposed_follows_the_zone() {
        let reception = |eval| Some((P, Some(eval)));
        let cases = [
            (Z::Four, reception(Positive), Five),
            (Z::Two, reception(Positive), Six),
            (Z::Three, reception(Positive), Nine),
            (Z::Four, reception(Perfect), Super),
            (Z::Two, Some((OF, None)), Super),
            (Z::Four, Some((A, Some(Exclamative))), Super),
            (Z::Two, Some((EventTypeEnum::B, Some(Positive))), Super),
            (Z::Three, reception(Perfect), High),
            (Z::Three, Some((OF, None)), High),
            (Z::Four, reception(Negative), High),
            (Z::Two, reception(Exclamative), High),
            (Z::Four, None, High),
            (Z::Eight, reception(Positive), Pipe),
            (Z::Nine, reception(Perfect), Eight),
            (Z::Seven, reception(Positive), High),
        ];
        for role in [OutsideHitter, OppositeHitter] {
            for (zone, before, set) in cases {
                assert_eq!(
                    SetTypeEnum::preselected_from(role, zone.back_row(), Some(zone), before, None),
                    Some(set),
                    "{role:?} {zone:?} {before:?}"
                );
            }
            // the ball coming back, from any zone
            for zone in Z::ALL {
                assert_eq!(
                    SetTypeEnum::preselected_from(
                        role,
                        zone.back_row(),
                        Some(zone),
                        Some((S, Some(Over))),
                        None
                    ),
                    Some(Overpass)
                );
            }
        }
        // always one of the sets of the zone
        let theirs = [None, Some((P, Some(Over))), Some((D, Some(Over)))];
        let zones: Vec<Option<AttackZoneEnum>> = std::iter::once(None)
            .chain(Z::ALL.into_iter().map(Some))
            .collect();
        for role in ROLES {
            for back_row in [false, true] {
                for zone in &zones {
                    let sets = SetTypeEnum::available_from(role, back_row, *zone);
                    for before in previous() {
                        for their in theirs {
                            let set =
                                SetTypeEnum::preselected_from(role, back_row, *zone, before, their);
                            match set {
                                Some(set) => assert!(
                                    sets.contains(&set),
                                    "{role:?} {back_row} {zone:?} {before:?} {their:?}: {set:?}"
                                ),
                                None => assert_eq!(role, Libero),
                            }
                        }
                    }
                }
            }
        }
    }

    /// The zones of a row in the order the scout goes through them, and the
    /// zones of the court they are.
    #[test]
    fn the_zones_of_a_row_and_of_the_court() {
        assert_eq!(AttackZoneEnum::of_row(false), [Z::Four, Z::Three, Z::Two]);
        assert_eq!(AttackZoneEnum::of_row(true), [Z::Seven, Z::Eight, Z::Nine]);
        for zone in Z::ALL {
            assert_eq!(AttackZoneEnum::of_zone(zone.zone()), Some(zone));
            assert_eq!(zone.zone().to_string(), zone.number().to_string());
            assert_eq!(
                zone.back_row(),
                AttackZoneEnum::of_row(true).contains(&zone)
            );
        }
        for zone in [ZoneEnum::One, ZoneEnum::Five, ZoneEnum::Six] {
            assert_eq!(AttackZoneEnum::of_zone(zone), None);
        }
    }

    /// The quick sets of the middle blockers: theirs, but the attacks with
    /// no set.
    #[test]
    fn the_quick_sets_of_the_middle_blockers() {
        let quick: Vec<SetTypeEnum> = SetTypeEnum::ALL
            .into_iter()
            .filter(|s| s.of_middle_blockers())
            .collect();
        assert_eq!(
            quick,
            vec![
                One,
                Two,
                Three,
                Four,
                C,
                DoubleC,
                SetTypeEnum::B,
                Seven,
                Fast
            ]
        );
    }

    /// The team: setter, outside hitter 1, middle blocker 2, opposite,
    /// outside hitter 2, middle blocker 1 from position 1, the libero.
    struct Team {
        setter: Uuid,
        oh1: Uuid,
        mb2: Uuid,
        opposite: Uuid,
        oh2: Uuid,
        mb1: Uuid,
        libero: Uuid,
    }

    impl Team {
        fn new() -> Self {
            Team {
                setter: Uuid::new_v4(),
                oh1: Uuid::new_v4(),
                mb2: Uuid::new_v4(),
                opposite: Uuid::new_v4(),
                oh2: Uuid::new_v4(),
                mb1: Uuid::new_v4(),
                libero: Uuid::new_v4(),
            }
        }

        /// The set from rotation 0, `serving` or receiving.
        fn set(&self, serving: TeamSideEnum, events: Vec<EventEntry>) -> SetEntry {
            SetEntry {
                set_number: 1,
                serving_team: serving,
                initial_positions: [
                    self.setter,
                    self.oh1,
                    self.mb2,
                    self.opposite,
                    self.oh2,
                    self.mb1,
                ],
                libero: self.libero,
                fallback_libero: None,
                setter: self.setter,
                lineup_rules: Some(LineupRulesEnum::CURRENT),
                events,
            }
        }

        /// Rotation 0, receiving.
        fn receiving(&self, events: Vec<EventEntry>) -> Snapshot {
            self.set(TeamSideEnum::Them, events)
                .compute_snapshot(DEFAULT_MAX_SUBSTITUTIONS)
                .unwrap_or_else(|e| panic!("the set: {e}"))
        }
    }

    fn touch(
        event_type: EventTypeEnum,
        player: Option<Uuid>,
        eval: Option<EvalEnum>,
    ) -> EventEntry {
        EventEntry {
            timestamp: crate::tests::clock::now(),
            event_type,
            player,
            eval,
            target_player: None,
            technique: None,
            flags: Default::default(),
            attack: Default::default(),
        }
    }

    fn attack(player: Uuid, eval: EvalEnum, zone: Option<AttackZoneEnum>) -> EventEntry {
        EventEntry {
            attack: AttackDetails {
                start_zone: zone,
                ..Default::default()
            },
            technique: Some(TechniqueEnum::Set(High)),
            ..touch(A, Some(player), Some(eval))
        }
    }

    fn inverted(event: EventEntry) -> EventEntry {
        EventEntry {
            flags: event.flags.with_inverted_p1(true),
            ..event
        }
    }

    /// With nothing remembered: the middle blockers and the setter from 3
    /// in the front row, none behind; the wings by role and row (the
    /// canonical P1 in side out: the outside hitter from 2, the opposite
    /// from 4); the libero and a player not on court none. Always a zone of
    /// the row.
    #[test]
    fn the_zone_proposed_by_role_and_row() {
        let t = Team::new();
        let none = AttackZones::default();
        let s = t.receiving(vec![touch(P, Some(t.libero), Some(Positive))]);
        let proposed = |p: &Uuid, inverted: bool| s.proposed_attack_zone(p, inverted, &none);
        assert_eq!(proposed(&t.oh1, false), Some(Z::Two));
        assert_eq!(proposed(&t.oh1, true), Some(Z::Four));
        assert_eq!(proposed(&t.opposite, false), Some(Z::Four));
        assert_eq!(proposed(&t.opposite, true), Some(Z::Two));
        assert_eq!(proposed(&t.mb2, false), Some(Z::Three));
        assert_eq!(proposed(&t.oh2, false), Some(Z::Eight));
        assert_eq!(proposed(&t.setter, false), None);
        assert_eq!(proposed(&t.libero, false), None);
        assert_eq!(proposed(&t.mb1, false), None);
        assert_eq!(s.attack_zones_of(&t.oh1), AttackZoneEnum::of_row(false));
        assert_eq!(s.attack_zones_of(&t.setter), AttackZoneEnum::of_row(true));
        assert!(s.attack_zones_of(&t.libero).is_empty());
        assert!(s.attack_zones_of(&t.mb1).is_empty());
        // we win the rally: rotation 1, the setter in 6, the opposite in
        // 3, outside hitter 1 in 1
        let s = t.receiving(vec![
            touch(P, Some(t.libero), Some(Positive)),
            attack(t.oh1, Perfect, Some(Z::Two)),
        ]);
        let proposed = |p: &Uuid| s.proposed_attack_zone(p, false, &none);
        assert_eq!(proposed(&t.opposite), Some(Z::Two));
        assert_eq!(proposed(&t.oh2), Some(Z::Four));
        assert_eq!(proposed(&t.mb2), Some(Z::Three));
        assert_eq!(proposed(&t.oh1), Some(Z::Eight));
        assert_eq!(proposed(&t.setter), None);
    }

    /// The zone told is proposed again for the wing in the same rotation
    /// and phase (with the same P1 in rotation 0 in side out), in this set
    /// or in the ones before (this set first); not for the middle blockers,
    /// not in another phase.
    #[test]
    fn the_zone_told_is_remembered_by_rotation_and_phase() {
        let t = Team::new();
        let none = AttackZones::default();
        // rotation 0 in side out: outside hitter 1 from 3, covered
        let s = t.receiving(vec![
            touch(P, Some(t.libero), Some(Positive)),
            attack(t.oh1, Exclamative, Some(Z::Three)),
            attack(t.mb2, Exclamative, Some(Z::Two)),
        ]);
        assert_eq!(s.proposed_attack_zone(&t.oh1, false, &none), Some(Z::Three));
        // the other P1: another memory, the rule
        assert_eq!(s.proposed_attack_zone(&t.oh1, true, &none), Some(Z::Four));
        // the others as before
        assert_eq!(
            s.proposed_attack_zone(&t.opposite, false, &none),
            Some(Z::Four)
        );
        assert_eq!(s.proposed_attack_zone(&t.mb2, false, &none), Some(Z::Three));
        // the inverted P1 told: remembered with it
        let s = t.receiving(vec![
            touch(P, Some(t.libero), Some(Positive)),
            inverted(attack(t.oh1, Exclamative, Some(Z::Two))),
        ]);
        assert_eq!(s.proposed_attack_zone(&t.oh1, true, &none), Some(Z::Two));
        assert_eq!(s.proposed_attack_zone(&t.oh1, false, &none), Some(Z::Two));
        // a set before: remembered, this set over it
        let before = t.receiving(vec![
            touch(P, Some(t.libero), Some(Positive)),
            attack(t.oh1, Exclamative, Some(Z::Three)),
        ]);
        let fresh = t.receiving(vec![touch(P, Some(t.libero), Some(Positive))]);
        assert_eq!(
            fresh.proposed_attack_zone(&t.oh1, false, &before.attack_zones),
            Some(Z::Three)
        );
        let told = t.receiving(vec![
            touch(P, Some(t.libero), Some(Positive)),
            attack(t.oh1, Exclamative, Some(Z::Four)),
        ]);
        assert_eq!(
            told.proposed_attack_zone(&t.oh1, false, &before.attack_zones),
            Some(Z::Four)
        );
        // the later set over the earlier one
        let mut earlier = before.attack_zones.clone();
        earlier.merge(&told.attack_zones);
        assert_eq!(
            fresh.proposed_attack_zone(&t.oh1, false, &earlier),
            Some(Z::Four)
        );
        // the attacks saved before 0012, with no zone: nothing remembered
        let s = t.receiving(vec![
            touch(P, Some(t.libero), Some(Positive)),
            attack(t.oh1, Exclamative, None),
        ]);
        assert_eq!(s.attack_zones, AttackZones::default());
    }

    /// The phase: the zone told in break isn't the one of side out in the
    /// same rotation.
    #[test]
    fn the_zone_of_a_phase_is_not_the_other_s() {
        let t = Team::new();
        let none = AttackZones::default();
        // rotation 1 in break: outside hitter 1 serves, the opposite in 3
        // attacks from 3, covered
        let won = vec![
            touch(P, Some(t.libero), Some(Positive)),
            attack(t.oh1, Perfect, Some(Z::Two)),
            touch(S, Some(t.oh1), Some(Positive)),
            attack(t.opposite, Exclamative, Some(Z::Three)),
        ];
        let s = t.receiving(won.clone());
        assert_eq!(
            s.proposed_attack_zone(&t.opposite, false, &none),
            Some(Z::Three)
        );
        // their point: side out in the same rotation, the rule
        let mut lost = won;
        lost.push(touch(PL, None, None));
        let s = t.receiving(lost);
        assert_eq!(
            s.proposed_attack_zone(&t.opposite, false, &none),
            Some(Z::Two)
        );
    }

    /// The statistics count an attack in the zone saved with it, else in
    /// the one the role tells.
    #[test]
    fn the_statistics_count_the_zone_saved() {
        let t = Team::new();
        let zones = |events: Vec<EventEntry>| -> Vec<ZoneEnum> {
            t.receiving(events)
                .stats
                .attacks
                .iter(|_| true)
                .map(|(k, _)| k.zone)
                .collect()
        };
        let told = zones(vec![
            touch(P, Some(t.libero), Some(Positive)),
            attack(t.oh1, Perfect, Some(Z::Three)),
        ]);
        assert_eq!(told, vec![ZoneEnum::Three]);
        // saved before 0012: the canonical P1, from 2
        let ruled = zones(vec![
            touch(P, Some(t.libero), Some(Positive)),
            attack(t.oh1, Perfect, None),
        ]);
        assert_eq!(ruled, vec![ZoneEnum::Two]);
        // the setter behind, a zone told: counted
        let setter = zones(vec![
            touch(P, Some(t.libero), Some(Positive)),
            EventEntry {
                technique: Some(TechniqueEnum::Set(Overpass)),
                ..attack(t.setter, Perfect, Some(Z::Eight))
            },
        ]);
        assert_eq!(setter, vec![ZoneEnum::Eight]);
    }
}
