//! The tables of the dataset (`dataset`): what the rows tell, against the
//! events it's made of and against the statistics of the app.

#[cfg(test)]
mod tests {
    use crate::{
        analytics::upload::{
            MatchContext, SideB, match_archive_of, written_set_files, written_set_files_of_b,
        },
        dataset::{
            Dataset, LINEUPS, LineupRow, RALLIES, RallyRow, Source, Status, TOUCHES, TouchRow,
            extract,
        },
        shapes::{
            enums::{
                EventTypeEnum::{A, B, D, P, S},
                PhaseEnum,
            },
            stats::{Metric, Stats, StatsFilter},
        },
        tests::{
            ids::new_id,
            uploaded_archive_tests::tests::{Team, a_match},
        },
        zipped::zip_files,
    };
    use serde_json::json;
    use std::collections::{BTreeMap, HashSet};
    use uuid::Uuid;
    use zip::CompressionMethod::Stored;

    type Row = BTreeMap<String, String>;

    fn rows(dataset: &Dataset, table: &str) -> Vec<Row> {
        let (_, csv) = dataset.tables.iter().find(|(n, _)| *n == table).unwrap();
        csv::Reader::from_reader(csv.as_slice())
            .deserialize()
            .map(|row| row.unwrap())
            .collect()
    }

    fn dataset_of(files: Vec<(String, Vec<u8>)>) -> Dataset {
        let dataset = extract(&[Source {
            name: "m".into(),
            content: zip_files(&files, Stored).unwrap(),
        }])
        .unwrap();
        let archive = &dataset.report.archives[0];
        assert_eq!(archive.status, Status::Extracted, "{:?}", archive.errors);
        dataset
    }

    /// The rallies of a set of these events, we serve first.
    fn of(codes: &[&str]) -> Vec<Row> {
        rows(&dataset_of(Team::new().files(codes)), RALLIES)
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
        let content = match_archive_of(
            &m,
            files,
            None,
            None,
            false,
            MatchContext::default(),
            Some(side_b),
        )
        .unwrap();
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
        let touches = rows(&dataset, TOUCHES);
        let rows = rows(&dataset, RALLIES);
        assert_eq!(dataset.report.summary.discarded, 1);
        assert_eq!(dataset.report.summary.rows.rallies, rows.len());
        assert_eq!(dataset.report.summary.rows.touches, touches.len());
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
                let touches: Vec<&Row> = touches
                    .iter()
                    .filter(|t| t["side"] == side && t["set"] == number)
                    .collect();
                let events = snapshot.stats.events.iter(|_| true).map(|(_, n)| n);
                assert_eq!(touches.len(), events.sum::<u32>() as usize);
                let firsts = touches.iter().filter(|t| t["first_attack"] == "true");
                let counted = snapshot.stats.first_rallies.iter(|k| k.ending == A);
                assert_eq!(
                    firsts.count(),
                    counted.map(|(_, n)| n as usize).sum::<usize>()
                );
                assert_scores(&touches, &snapshot.stats);
            }
        }
    }

    /// The scores of the rows, summed by player and fundamental, are the
    /// metrics of the app: with them there is no table of the profiles.
    fn assert_scores(touches: &[&Row], stats: &Stats) {
        let players: HashSet<Uuid> = stats
            .events
            .iter(|_| true)
            .filter_map(|(k, _)| k.player)
            .collect();
        let mut scored = 0;
        for (column, metric) in [
            ("positive_score", Metric::Positive),
            ("efficiency_score", Metric::Efficiency),
        ] {
            for event_type in [S, P, A, D, B] {
                let mut summed: BTreeMap<&str, (i32, u32)> = BTreeMap::new();
                let code = event_type.to_string();
                for touch in touches.iter().filter(|t| t["event_type"] == code) {
                    let sum = summed.entry(&touch["player_ref"]).or_default();
                    sum.0 += touch[column].parse::<i32>().unwrap();
                    sum.1 += 1;
                    scored += 1;
                }
                // the players have a number in the rows: by their figures
                let mut summed: Vec<(i32, u32)> = summed.into_values().collect();
                let mut counted: Vec<(i32, u32)> = players
                    .iter()
                    .map(|p| {
                        let filter = StatsFilter::new(None, None, Some(*p));
                        stats.metric_score(event_type, metric, &filter)
                    })
                    .filter(|(_, total)| *total > 0)
                    .collect();
                summed.sort_unstable();
                counted.sort_unstable();
                assert_eq!(summed, counted, "{column} {event_type}");
            }
        }
        assert!(scored > 0);
        // nothing to score in the others
        let others = touches.iter().filter(|t| t["evaluation"].is_empty());
        assert!(others.into_iter().all(|t| t["efficiency_score"].is_empty()));
    }

    /// The names written with no rows are the fields of the rows.
    #[test]
    fn the_columns_are_the_fields_in_order() {
        let headers = |dataset: Dataset| -> Vec<String> {
            let tables = dataset.tables.into_iter();
            tables
                .map(|(_, csv)| String::from_utf8(csv).unwrap())
                .map(|csv| csv.lines().next().unwrap().to_string())
                .collect()
        };
        let none = headers(extract(&[]).unwrap());
        assert_eq!(
            none,
            [
                RallyRow::COLUMNS.join(","),
                TouchRow::COLUMNS.join(","),
                LineupRow::COLUMNS.join(",")
            ]
        );
        assert_eq!(headers(dataset_of(Team::new().files(&["S#"]))), none);
    }

    fn touches_of(codes: &[&str]) -> Vec<Row> {
        rows(&dataset_of(Team::new().files(codes)), TOUCHES)
    }

    #[test]
    fn a_touch_tells_who_played_it_and_what_came_before() {
        let touches = touches_of(&["S+", "D-", "A!", "D!", "A#", "S=", "OE"]);
        let all =
            |columns: &str| -> Vec<String> { touches.iter().map(|t| told(t, columns)).collect() };
        assert_eq!(
            all("rally event_index source_row state_before state_after terminal")[3..6],
            ["1 4 4 3 4 false", "1 5 5 4 5 true", "2 1 6 5 6 true"]
        );
        // the setter serves, the outside hitter attacks from 4 in break
        assert_eq!(
            all("role lineup_role rotational_position back_row conventional_attack_zone")[..3],
            [
                "setter setter 1 true none",
                "libero libero 6 true none",
                "outside-hitter oh1 2 false 4",
            ]
        );
        // where they play, once the serve is made
        assert_eq!(all("playing_position")[..3], ["none", "5", "4"]);
        assert_eq!(all("player_ref")[1], all("player_ref")[3]);
        assert_eq!(
            all("previous_event_type previous_evaluation recorded_attacks_before")[..5],
            ["none none 0", "S + 0", "D - 0", "A ! 1", "D ! 1"]
        );
        assert_eq!(
            all("cover counter_attack first_attack")[1..5],
            [
                "false none none",
                "none true false",
                "true none none",
                "none true false"
            ]
        );
        assert_eq!(
            all("ball_side_before ball_side_after point_winner won")[..6],
            [
                "us them none true",
                "them us none true",
                "us us none true",
                "us us none true",
                "us none us true",
                "us none them false",
            ]
        );
        assert_eq!(
            all("score_us score_them score_us_after score_them_after")[3..6],
            ["0 0 0 0", "0 0 1 0", "1 0 1 1"]
        );
    }

    /// Why a cell is empty, by the columns of its row.
    #[test]
    fn an_empty_field_tells_why() {
        let team = Team::new();
        // the same serve, dig and attack, then what each version saved
        let status = |serve: &str, attack: &str| -> Vec<Row> {
            let mut files = team.files(&["S+", "D+", "A#"]);
            let csv = files.iter_mut().find(|(n, _)| n.ends_with("events.csv"));
            let (_, csv) = csv.unwrap();
            let lines = [("S+", serve), ("D+", serve), ("A#", attack)];
            *csv = lines
                .map(|(code, more)| format!("{}{more}\n", team.row(code)))
                .concat()
                .into_bytes();
            rows(&dataset_of(files), TOUCHES)
        };
        let of = |row: &Row| -> serde_json::Value {
            serde_json::from_str(&row["field_status"]).unwrap_or_default()
        };
        // up to v0.4.3
        let old = status("", "");
        assert_eq!(
            of(&old[0]),
            json!({
                "serve_type": "not_in_format",
                "serve_start": "not_in_format",
                "target": "not_in_format"
            })
        );
        // up to v1.7.0: a high set; 127 is no target, 7 no blockers
        let unknown = (127 << 3) | (7 << 10);
        let seven = status(",,", &format!(",A,{unknown}"));
        assert_eq!(of(&seven[1]), json!({ "target": "not_told" }));
        assert_eq!(
            of(&seven[2]),
            json!({
                "target": "unknown_code",
                "blockers": "unknown_code",
                "attack_start_zone": "not_in_format",
                "setter_call": "not_in_format",
                "attack_hit": "not_in_format"
            })
        );
        assert_eq!(told(&seven[2], "set_type attack_without_set"), "A false");
        // since then: from 9, the hit told, to the whole zone 6
        let ten = status(",,,,,", &format!(",A,{},9,,T", 6 << 3));
        assert_eq!(
            of(&ten[2]),
            json!({ "blockers": "not_told", "setter_call": "not_told" })
        );
        let columns = "target target_kind target_zones attack_start_zone conventional_attack_zone";
        assert_eq!(told(&ten[2], columns), "6 zone {\"6\":1.0} 9 4");
    }

    /// Three receiving and the canonical P1 are saved also by who tells
    /// nothing: the rally says so, and only where they apply.
    #[test]
    fn a_rally_tells_its_defaults() {
        let team = Team::new();
        let status = |flags: u16| -> Vec<String> {
            let mut files = team.files(&["S=", "OS"]);
            let csv = files.iter_mut().find(|(n, _)| n.ends_with("events.csv"));
            let (_, csv) = csv.unwrap();
            *csv = format!("{},,\n{},,{flags}\n", team.row("S="), team.row("OS")).into_bytes();
            rows(&dataset_of(files), RALLIES)
                .iter()
                .map(|r| told(r, "reception_scheme inverted_p1 field_status"))
                .collect()
        };
        let default = r#"{"inverted_p1":"default","reception_scheme":"default"}"#;
        assert_eq!(
            status(0),
            ["none none none".to_string(), format!("3 false {default}")]
        );
        // inverted, with four receiving
        assert_eq!(status(0b011)[1], "4 true none");
        assert_eq!(
            status(0b111)[1],
            r#"none true {"reception_scheme":"unknown_code"}"#
        );
    }

    /// The six and who is out for the libero, or the libero; the same
    /// lineup has the same number when it comes back.
    #[test]
    fn a_lineup_keeps_its_number() {
        // ours, theirs, ours: we rotate; then theirs, and ours again five
        // more times bring us back to the first one
        let codes = ["S#", "PL", "OE"].into_iter();
        let turns = ["PL", "OE"].repeat(5);
        let codes: Vec<&str> = codes.chain(turns).chain(["PW"]).collect();
        let dataset = dataset_of(Team::new().files(&codes));
        let played: Vec<String> = rows(&dataset, RALLIES)
            .iter()
            .map(|r| told(r, "phase rotation lineup_id opponent_lineup_id"))
            .collect();
        assert_eq!(
            played[..4],
            [
                "break 1 1 none",
                "break 1 1 none",
                "side_out 1 2 none",
                "break 6 3 none"
            ]
        );
        assert_eq!(played.last().unwrap(), "break 1 1 none");
        let lineups = rows(&dataset, LINEUPS);
        assert_eq!(lineups.len(), 12 * 7);
        let of = |id: &str, columns: &str| -> Vec<String> {
            let of = lineups.iter().filter(|l| l["lineup_id"] == id);
            of.map(|l| told(l, columns)).collect()
        };
        // the setter in 1 in side out: the outside hitter and the opposite
        // stay on the side they received on, unless inverted
        assert_eq!(
            of(
                "2",
                "lineup_role rotational_position playing_position playing_position_inverted on_court"
            ),
            [
                "setter 1 1 1 true",
                "oh1 2 2 4 true",
                "mb2 3 3 3 true",
                "opposite 4 4 2 true",
                "oh2 5 6 6 true",
                "libero 6 5 5 true",
                "mb1 none none none false",
            ]
        );
        assert!(
            of("1", "playing_position_inverted")
                .iter()
                .all(|p| p == "none")
        );
    }

    /// The files of a set of both sides from those of each: B's, written as
    /// if it served first, with the other team serving.
    fn on_both_sides(
        a: Vec<(String, Vec<u8>)>,
        b: Vec<(String, Vec<u8>)>,
    ) -> Vec<(String, Vec<u8>)> {
        let with = |content: &[u8], key: &str, value: &str| {
            let mut told: serde_json::Value = serde_json::from_slice(content).unwrap();
            told[key] = json!(value);
            told.to_string().into_bytes()
        };
        a.into_iter()
            .map(|(name, content)| match name.as_str() {
                "match.json" => (name, with(&content, "scouting", "both")),
                _ => (name, content),
            })
            .chain(b.into_iter().filter_map(|(name, content)| {
                let name = name.strip_prefix("set_1_")?;
                let content = match name {
                    "descriptor.json" => with(&content, "serving_team", "Them"),
                    _ => content,
                };
                Some((format!("set_1_b_{name}"), content))
            }))
            .collect()
    }

    /// What a side was told, sent without flags up to v1.8.1, goes on with
    /// its inverted P1; scouted on one side, the point is as saved.
    #[test]
    fn the_inverted_p1_goes_on_to_the_end_of_the_rally() {
        let a = || {
            let mut files = Team::new().files(&["S=", "P+", "A-", "PL", "OE"]);
            let (_, csv) = files.last_mut().unwrap();
            let text = String::from_utf8(csv.clone()).unwrap();
            let rows = text.lines().enumerate().map(|(i, row)| match i {
                1 | 2 => format!("{}1\n", row),
                _ => format!("{row}\n"),
            });
            *csv = rows.collect::<String>().into_bytes();
            files
        };
        let p1 = |dataset: &Dataset, table: &str| -> Vec<String> {
            let rows = rows(dataset, table).into_iter();
            rows.filter(|r| r["side"] == "a")
                .map(|r| r["inverted_p1"].clone())
                .collect()
        };
        let b = Team::new().files(&["OE", "PW", "F"]);
        let both = dataset_of(on_both_sides(a(), b));
        assert!(both.report.archives[0].unpaired_sets.is_empty());
        assert_eq!(p1(&both, TOUCHES), ["", "true", "true", "true", "true"]);
        assert_eq!(p1(&both, RALLIES), ["", "true", "true"]);
        let one = dataset_of(a());
        assert_eq!(p1(&one, TOUCHES), ["", "true", "true", "false", "false"]);
    }

    /// The two sides of the same rallies, each the opponent of the other;
    /// a set they don't tell the same way has none.
    #[test]
    fn the_sides_are_paired_only_when_they_agree() {
        let extracted = |b: &[&str]| {
            let a = Team::new().files(&["S#", "S-", "OS", "OE"]);
            dataset_of(on_both_sides(a, Team::new().files(b)))
        };
        let opponents = |dataset: &Dataset, side: &str| -> Vec<String> {
            let rows = rows(dataset, RALLIES).into_iter();
            rows.filter(|r| r["side"] == side)
                .map(|r| told(&r, "rotation opponent_rotation opponent_lineup_id"))
                .collect()
        };
        let agree = extracted(&["OS", "P+", "A#", "PL"]);
        assert!(agree.report.archives[0].unpaired_sets.is_empty());
        assert_eq!(opponents(&agree, "a"), ["1 1 1", "1 1 1", "1 6 2"]);
        assert_eq!(opponents(&agree, "b"), ["1 1 1", "1 1 1", "6 1 2"]);
        // the two sequences are one: the ace is told to B, B receives the
        // second serve and its attack is the point told to A
        let order = |side: &str| -> Vec<String> {
            let columns = "event_type rally_order opponent_event_index opponent_event_type opponent_evaluation";
            let rows = rows(&agree, TOUCHES).into_iter();
            rows.filter(|t| t["side"] == side)
                .map(|t| told(&t, columns))
                .collect()
        };
        assert_eq!(
            order("a")[..3],
            ["S 1 none none none", "S 1 none none none", "OS 3 1 P +"]
        );
        assert_eq!(
            order("b")[..3],
            ["OS 1 none none none", "P 2 1 S -", "A 3 1 S -"]
        );
        // B tells another winner of the third
        let disagree = extracted(&["OS", "P+", "A#", "PW"]);
        assert_eq!(disagree.report.archives[0].unpaired_sets, [1]);
        assert!(
            opponents(&disagree, "a")
                .iter()
                .all(|r| r.ends_with("none none"))
        );
    }

    /// A rally cut by the end of the file is in no table, and it's told.
    #[test]
    fn a_rally_not_finished_is_told() {
        let dataset = dataset_of(Team::new().files(&["S#", "S+", "D+"]));
        assert_eq!(rows(&dataset, TOUCHES).len(), 1);
        let left: Vec<usize> = dataset.report.archives[0]
            .unfinished_rows
            .iter()
            .map(|r| r.row)
            .collect();
        assert_eq!(left, [2, 3]);
    }
}
