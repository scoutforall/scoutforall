//! The tables of the dataset (`dataset`): what a rally tells, against the
//! events it's made of and against the statistics of the app.

#[cfg(test)]
mod tests {
    use crate::{
        analytics::upload::{SideB, match_archive_of, written_set_files, written_set_files_of_b},
        dataset::{Dataset, RALLIES, RallyRow, Source, Status, extract},
        shapes::enums::PhaseEnum,
        tests::{
            ids::new_id,
            uploaded_archive_tests::tests::{Team, a_match},
        },
        zipped::zip_files,
    };
    use std::collections::BTreeMap;
    use zip::CompressionMethod::Stored;

    type Row = BTreeMap<String, String>;

    fn rallies(dataset: &Dataset) -> Vec<Row> {
        let (name, csv) = &dataset.tables[0];
        assert_eq!(*name, RALLIES);
        csv::Reader::from_reader(csv.as_slice())
            .deserialize()
            .map(|row| row.unwrap())
            .collect()
    }

    /// The rallies of a set of these events, we serve first.
    fn of(codes: &[&str]) -> Vec<Row> {
        let content = zip_files(&Team::new().files(codes), Stored).unwrap();
        let dataset = extract(&[Source {
            name: "m".into(),
            content,
        }])
        .unwrap();
        assert_eq!(
            dataset.report.archives[0].status,
            Status::Extracted,
            "{:?}",
            dataset.report.archives[0].errors
        );
        rallies(&dataset)
    }

    /// The values of the columns, separated by a space.
    fn told(row: &Row, columns: &str) -> String {
        columns
            .split(' ')
            .map(|c| match row[c].as_str() {
                "" => "none",
                value => value,
            })
            .collect::<Vec<_>>()
            .join(" ")
    }

    #[test]
    fn a_rally_tells_how_it_started_and_how_it_ended() {
        let rows = of(&["S+", "D+", "A#", "S=", "OE", "PL"]);
        let all =
            |columns: &str| -> Vec<String> { rows.iter().map(|r| told(r, columns)).collect() };
        assert_eq!(
            all("rally state_before state_after score_us score_them score_diff"),
            ["1 0 3 0 0 0", "2 3 4 1 0 1", "3 4 5 1 1 0", "4 5 6 2 1 1"]
        );
        // our point in side out rotates us: the setter goes to 6
        assert_eq!(
            all("phase rotation setter_front_row"),
            [
                "break 1 false",
                "break 1 false",
                "side_out 1 false",
                "break 6 false"
            ]
        );
        assert_eq!(
            all("point_streak_us point_streak_them late close"),
            [
                "0 0 false true",
                "1 0 false true",
                "0 1 false true",
                "1 0 false true"
            ]
        );
        assert_eq!(
            all("recorded_playing_events evaluated_fundamentals recorded_attacks covered"),
            ["3 3 1 true", "1 1 0 true", "1 0 0 false", "1 0 0 false"]
        );
        assert_eq!(
            all("won terminal_event_type terminal_evaluation point_attribution"),
            [
                "true A # our_point",
                "false S = our_error",
                "true OE none their_error",
                "false PL none unattributed",
            ]
        );
        assert_eq!(
            all("first_rally_ending first_rally_ending_eval side_out_possessions"),
            [
                "none none none",
                "none none none",
                "OE none none",
                "none none none"
            ]
        );
        assert_eq!(all("score_us_after score_them_after")[3], "2 2");
    }

    /// The app counts the same: each side of a match, set by set.
    #[test]
    fn the_rallies_agree_with_the_statistics() {
        let m = a_match();
        let side_b = SideB {
            team_id: new_id(),
            set_files: written_set_files_of_b(&m).unwrap(),
        };
        let files = written_set_files(&m).unwrap();
        let content = match_archive_of(&m, files, None, false, Some(side_b)).unwrap();
        let sources = [
            Source {
                name: "bad".into(),
                content: vec![],
            },
            Source {
                name: "good".into(),
                content,
            },
        ];
        let dataset = extract(&sources).unwrap();
        let rows = rallies(&dataset);
        assert_eq!(dataset.report.summary.discarded, 1);
        assert_eq!(dataset.report.summary.rows.rallies, rows.len());
        for side in ["a", "b"] {
            for set in &m.sets {
                let snapshot = set.compute_snapshot(m.max_substitutions).unwrap();
                let number = set.set_number.to_string();
                let rows: Vec<&Row> = rows
                    .iter()
                    .filter(|r| r["side"] == side && r["set"] == number)
                    .collect();
                assert_eq!(rows.len(), snapshot.points.len());
                let count =
                    |column: &str, value: &str| rows.iter().filter(|r| r[column] == value).count();
                let phase = |phase: PhaseEnum| {
                    let played = snapshot.stats.rallies.iter(|key| key.phase == phase);
                    played.map(|(_, n)| n as usize).sum::<usize>()
                };
                assert_eq!(count("phase", "side_out"), phase(PhaseEnum::SideOut));
                assert_eq!(count("phase", "break"), phase(PhaseEnum::Break));
                assert_eq!(count("won", "true"), usize::from(snapshot.score_us));
                let possessions: usize = rows
                    .iter()
                    .filter_map(|r| r["side_out_possessions"].parse::<usize>().ok())
                    .sum();
                let counted: u32 = snapshot
                    .stats
                    .possessions
                    .iter(|_| true)
                    .map(|(_, n)| n)
                    .sum();
                assert_eq!(possessions, counted as usize);
                let first = rows
                    .iter()
                    .filter(|r| !r["first_rally_ending"].is_empty())
                    .count();
                let counted: u32 = snapshot
                    .stats
                    .first_rallies
                    .iter(|_| true)
                    .map(|(_, n)| n)
                    .sum();
                assert_eq!(first, counted as usize);
            }
        }
    }

    /// The header is written by hand: the rows have its columns.
    #[test]
    fn the_columns_are_the_fields_in_order() {
        let mut writer = csv::Writer::from_writer(vec![]);
        let row = RallyRow {
            archive: String::new(),
            side: "a",
            set: 1,
            rally: 1,
            state_before: 0,
            state_after: 1,
            sets_won_us: 0,
            sets_won_them: 0,
            score_us: 0,
            score_them: 0,
            score_diff: 0,
            late: false,
            close: true,
            point_streak_us: 0,
            point_streak_them: 0,
            phase: "break",
            rotation: 1,
            setter_front_row: false,
            reception_evaluation: None,
            reception_scheme: None,
            inverted_p1: None,
            recorded_playing_events: 1,
            evaluated_fundamentals: 0,
            recorded_attacks: 0,
            covered: false,
            first_rally_ending: None,
            first_rally_ending_eval: None,
            side_out_possessions: None,
            won: true,
            terminal_event_type: crate::shapes::enums::EventTypeEnum::OE,
            terminal_evaluation: None,
            point_attribution: "their_error",
            score_us_after: 1,
            score_them_after: 0,
        };
        writer.serialize(row).unwrap();
        let csv = String::from_utf8(writer.into_inner().unwrap()).unwrap();
        assert_eq!(csv.lines().next().unwrap(), RallyRow::COLUMNS.join(","));
        // with no rows too
        let none = extract(&[]).unwrap();
        assert_eq!(
            String::from_utf8(none.tables[0].1.clone()).unwrap(),
            RallyRow::COLUMNS.join(",") + "\n"
        );
    }
}
