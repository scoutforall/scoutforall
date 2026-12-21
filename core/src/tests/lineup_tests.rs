#[cfg(test)]
mod tests {
    use crate::constants::DEFAULT_MAX_SUBSTITUTIONS;
    use crate::shapes::{
        enums::{RoleEnum, TeamSideEnum},
        set::SetEntry,
        snapshot::Snapshot,
    };
    use crate::tests::ids::new_id;
    use uuid::Uuid;

    fn make_empty_snapshot(
        set_number: u8,
        serving_team: TeamSideEnum,
        lineup: [Uuid; 6],
        setter: Uuid,
        libero: Uuid,
    ) -> Snapshot {
        let set = SetEntry::new(set_number, serving_team, lineup, libero, None, setter)
            .expect("expected a valid set");
        Snapshot::new(&set, DEFAULT_MAX_SUBSTITUTIONS).expect("expected a valid snapshot")
    }

    #[test]
    fn get_role_rotation_0() {
        let setter = new_id();
        let lineup: [Uuid; 6] = [setter, new_id(), new_id(), new_id(), new_id(), new_id()];
        let libero = new_id();
        let snapshot = make_empty_snapshot(1, TeamSideEnum::Them, lineup, setter, libero);
        assert_eq!(
            snapshot
                .current_lineup
                .get_role(&setter)
                .expect("expected a role"),
            RoleEnum::Setter
        );
        assert_eq!(
            snapshot
                .current_lineup
                .get_role(&snapshot.current_lineup.get(1).expect("expected a player"))
                .expect("expected a role"),
            RoleEnum::OutsideHitter
        );
        assert_eq!(
            snapshot
                .current_lineup
                .get_role(&snapshot.current_lineup.get(2).expect("expected a player"))
                .expect("expected a role"),
            RoleEnum::MiddleBlocker
        );
        assert_eq!(
            snapshot
                .current_lineup
                .get_role(&snapshot.current_lineup.get(3).expect("expected a player"))
                .expect("expected a role"),
            RoleEnum::OppositeHitter
        );
        assert_eq!(
            snapshot
                .current_lineup
                .get_role(&snapshot.current_lineup.get(4).expect("expected a player"))
                .expect("expected a role"),
            RoleEnum::OutsideHitter
        );
        assert_eq!(
            snapshot
                .current_lineup
                .get_role(&snapshot.current_lineup.get(5).expect("expected a player"))
                .expect("expected a role"),
            RoleEnum::Libero
        );
    }

    #[test]
    fn get_role_rotation_5() {
        let setter = new_id();
        let lineup: [Uuid; 6] = [new_id(), new_id(), new_id(), new_id(), new_id(), setter];
        let setter = lineup[5];
        let libero = new_id();
        let snapshot = make_empty_snapshot(1, TeamSideEnum::Them, lineup, setter, libero);
        assert_eq!(
            snapshot
                .current_lineup
                .get_role(&setter)
                .expect("expected a role"),
            RoleEnum::Setter
        );
        assert_eq!(
            snapshot
                .current_lineup
                .get_role(&snapshot.current_lineup.get(0).expect("expected a player"))
                .expect("expected a role"),
            RoleEnum::OutsideHitter
        );
        assert_eq!(
            snapshot
                .current_lineup
                .get_role(&snapshot.current_lineup.get(1).expect("expected a player"))
                .expect("expected a role"),
            RoleEnum::MiddleBlocker
        );
        assert_eq!(
            snapshot
                .current_lineup
                .get_role(&snapshot.current_lineup.get(2).expect("expected a player"))
                .expect("expected a role"),
            RoleEnum::OppositeHitter
        );
        assert_eq!(
            snapshot
                .current_lineup
                .get_role(&snapshot.current_lineup.get(3).expect("expected a player"))
                .expect("expected a role"),
            RoleEnum::OutsideHitter
        );
        assert_eq!(
            snapshot
                .current_lineup
                .get_role(&snapshot.current_lineup.get(4).expect("expected a player"))
                .expect("expected a role"),
            RoleEnum::Libero
        );
    }

    #[test]
    fn back_row_player_rotation_0() {
        let setter = new_id();
        let oh1 = new_id();
        let mb2 = new_id();
        let opposite = new_id();
        let oh2 = new_id();
        let mb1 = new_id();
        let libero = new_id();
        let lineup: [Uuid; 6] = [
            setter,   // br
            oh1,      // fr
            mb2,      // fr
            opposite, // fr
            oh2,      // br
            mb1,      // br
        ];
        let snapshot = make_empty_snapshot(1, TeamSideEnum::Them, lineup, setter, libero);
        assert!(snapshot.current_lineup.is_back_row_player(&setter));
        assert!(snapshot.current_lineup.is_back_row_player(&libero));
        assert!(snapshot.current_lineup.is_back_row_player(&oh2));
        assert!(!snapshot.current_lineup.is_back_row_player(&opposite));
        assert!(!snapshot.current_lineup.is_back_row_player(&mb2));
    }

    #[test]
    fn back_row_player_rotation_5() {
        let setter = new_id();
        let oh1 = new_id();
        let mb2 = new_id();
        let opposite = new_id();
        let oh2 = new_id();
        let mb1 = new_id();
        let libero = new_id();
        let lineup: [Uuid; 6] = [
            oh1,      // br
            mb2,      // fr
            opposite, // fr
            oh2,      // fr
            mb1,      // br
            setter,   // br
        ];
        let snapshot = make_empty_snapshot(1, TeamSideEnum::Them, lineup, setter, libero);
        assert!(snapshot.current_lineup.is_back_row_player(&setter));
        assert!(snapshot.current_lineup.is_back_row_player(&libero));
        assert!(!snapshot.current_lineup.is_back_row_player(&oh2));
        assert!(!snapshot.current_lineup.is_back_row_player(&opposite));
        assert!(!snapshot.current_lineup.is_back_row_player(&mb2));
        assert!(snapshot.current_lineup.is_back_row_player(&oh1));
    }
}
