//! The archives of the uploads read back (`analytics::archive`): what the
//! app writes, what its older versions wrote, and what is refused, with
//! where and why.

#[cfg(test)]
pub(crate) mod tests {
    use crate::{
        analytics::{
            archive::{
                ArchiveIssue, FoundRules, IssueKind, RowPlace, RulesSource, UploadedMatch,
                read_uploaded,
            },
            upload::{
                MatchContext, SideB, match_archive_of, written_set_files, written_set_files_of_b,
            },
        },
        constants::LEGACY_MAX_SUBSTITUTIONS,
        domain::{CompetitionFormat, Side, Stage},
        legacy::archive::{Archive, read_archive},
        shapes::{
            country::CountryCode,
            enums::{LineupRulesEnum, ScoutingRulesEnum},
            r#match::{MatchEntry, MatchSource},
        },
        tests::{EN, ids::new_id},
        zipped::zip_files,
    };
    use ScoutingRulesEnum::{V1, V4};
    use serde_json::{Value, json};
    use uuid::Uuid;
    use zip::CompressionMethod::Stored;

    /// The setter serves in position 1, the outside hitter is in 2, the
    /// middle blocker in 3.
    pub(crate) struct Team {
        pub(crate) positions: [Uuid; 6],
        libero: Uuid,
    }

    impl Team {
        pub(crate) fn new() -> Self {
            Team {
                positions: [(); 6].map(|_| new_id()),
                libero: new_id(),
            }
        }

        fn lineup(&self) -> Value {
            json!({
                "serving_team": "Us",
                "initial_positions": self.positions,
                "libero": self.libero,
                "fallback_libero": null,
                "setter": self.positions[0],
                "lineup_rules": "v2",
            })
        }

        /// The row of an event written as `A#`, with the columns up to
        /// v0.4.3.
        pub(crate) fn row(&self, code: &str) -> String {
            let (event, eval) = match code.len() {
                2 if !code.ends_with(|c: char| c.is_alphabetic()) => code.split_at(1),
                _ => (code, ""),
            };
            let player = match event {
                "S" => self.positions[0].to_string(),
                "A" => self.positions[1].to_string(),
                "B" => self.positions[2].to_string(),
                "D" | "P" => self.libero.to_string(),
                _ => String::new(),
            };
            format!("2026-11-26T12:00:00Z,{event},{player},{eval},")
        }

        /// The files of a match of a set, `codes` its events.
        pub(crate) fn files(&self, codes: &[&str]) -> Vec<(String, Vec<u8>)> {
            let csv: String = codes
                .iter()
                .map(|code| format!("{},,\n", self.row(code)))
                .collect();
            vec![
                file("match.json", metadata(json!({})).to_string()),
                file("set_1_descriptor.json", self.lineup().to_string()),
                file("set_1_events.csv", csv),
            ]
        }
    }

    fn file(name: &str, content: impl Into<Vec<u8>>) -> (String, Vec<u8>) {
        (name.to_string(), content.into())
    }

    /// `match.json` as v0.12 to v1.7.0 wrote it, with `more`.
    fn metadata(more: Value) -> Value {
        let mut metadata = json!({
            "date": "2026-11-26 12:00:00 +01:00",
            "home": true,
            "team_id": new_id(),
            "gender": null,
            "year": 2026,
            "classification": null,
            "max_substitutions": 8,
            "source": "scout4all",
        });
        for (key, value) in more.as_object().unwrap() {
            metadata[key] = value.clone();
        }
        metadata
    }

    /// The files, the one called like `new` replaced (or added).
    fn with(mut files: Vec<(String, Vec<u8>)>, new: (String, Vec<u8>)) -> Vec<(String, Vec<u8>)> {
        files.retain(|(name, _)| *name != new.0);
        files.push(new);
        files
    }

    fn read(files: &[(String, Vec<u8>)]) -> Result<UploadedMatch, Vec<ArchiveIssue>> {
        read_uploaded(&zip_files(files, Stored).unwrap())
    }

    /// The only issue of the archive.
    fn issue(files: &[(String, Vec<u8>)]) -> ArchiveIssue {
        let mut issues = read(files).unwrap_err();
        assert_eq!(issues.len(), 1, "{issues:?}");
        issues.remove(0)
    }

    fn deduced(rules: ScoutingRulesEnum) -> FoundRules {
        FoundRules {
            rules,
            source: RulesSource::Deduced,
        }
    }

    const RALLY: [&str; 3] = ["S+", "D+", "A#"];

    /// A match exported before the database, as the app reads it today.
    pub(crate) fn a_match() -> MatchEntry {
        match read_archive(include_bytes!("fixtures/2025-09-20_club_arezzo.zip"), EN).unwrap() {
            Archive::Match(m) => m,
            other => unreachable!("{other:?}"),
        }
    }

    #[test]
    fn what_the_app_writes_is_read_back() {
        let m = a_match();
        let side_b = SideB {
            team_id: new_id(),
            set_files: written_set_files_of_b(&m).unwrap(),
        };
        let files = written_set_files(&m).unwrap();
        let context = MatchContext {
            friendly: Some(false),
            competition_format: Some(CompetitionFormat::Cup),
            competition_season: Some(2026),
            competition_stage: Some(Stage::FinalRound),
        };
        let one = match_archive_of(
            &m,
            files.clone(),
            None,
            None,
            false,
            MatchContext::default(),
            None,
        )
        .unwrap();
        let abroad = CountryCode::parse("SI");
        let both = match_archive_of(&m, files, None, abroad, true, context, Some(side_b)).unwrap();
        for (archive, has_b) in [(one, false), (both, true)] {
            let read = read_uploaded(&archive).unwrap();
            assert_eq!(read.rules.rules, ScoutingRulesEnum::CURRENT);
            assert_eq!(read.rules.source, RulesSource::Declared);
            assert_eq!(read.b.is_some(), has_b);
            // the archives before v1.9 tell nothing of it
            let told = if has_b {
                context
            } else {
                MatchContext::default()
            };
            assert_eq!(read.metadata.context, told);
            // nor those before v1.11 of the country of B
            assert_eq!(read.metadata.opponent_country, abroad.filter(|_| has_b));
            for sets in [Some(&read.a), read.b.as_ref()].into_iter().flatten() {
                assert_eq!(sets.len(), m.sets.len());
                for (read, set) in sets.iter().zip(&m.sets) {
                    assert_eq!(read.start.set_number, set.set_number);
                    assert_eq!(read.start.initial_positions, set.initial_positions);
                    let events: Vec<_> = read.events().map(|(_, e)| e.clone()).collect();
                    assert_eq!(events, set.events);
                    let rows: Vec<usize> = read.events().map(|(row, _)| row).collect();
                    assert_eq!(rows, (1..=set.events.len()).collect::<Vec<_>>());
                }
            }
        }
    }

    /// Rows of 5, 7 and 10 columns, also in the same file.
    #[test]
    fn the_columns_of_every_version_are_read() {
        let team = Team::new();
        let csv = format!(
            "{}\n{},,\n{},,,4,E,H\n",
            team.row("S+"),
            team.row("D+"),
            team.row("A#")
        );
        let read = read(&with(team.files(&RALLY), file("set_1_events.csv", csv))).unwrap();
        let details: Vec<bool> = read.a[0]
            .rows
            .iter()
            .map(|r| r.saved.attack != Default::default())
            .collect();
        assert_eq!(details, [false, false, true]);
    }

    /// Before v0.12 without the source, before v0.3 without the
    /// substitutions and the lineup rules too.
    #[test]
    fn the_metadata_of_the_older_versions_are_read() {
        let team = Team::new();
        let mut old = metadata(json!({}));
        let mut lineup = team.lineup();
        for key in ["source", "max_substitutions"] {
            old.as_object_mut().unwrap().remove(key);
        }
        lineup.as_object_mut().unwrap().remove("lineup_rules");
        let read_with = |descriptor: &Value| {
            let files = with(
                team.files(&RALLY),
                file("match.json", descriptor.to_string()),
            );
            read(&with(
                files,
                file("set_1_descriptor.json", lineup.to_string()),
            ))
            .unwrap()
        };
        let before_v0_3 = read_with(&old);
        assert_eq!(before_v0_3.metadata.source, MatchSource::Scout4all);
        assert_eq!(
            before_v0_3.metadata.max_substitutions,
            LEGACY_MAX_SUBSTITUTIONS
        );
        // the substitutions are of the version sending the match: they tell
        // nothing of the lineup rules
        old["max_substitutions"] = json!(6);
        for read in [before_v0_3, read_with(&old)] {
            assert_eq!(read.a[0].start.lineup_rules, Some(LineupRulesEnum::V1));
        }
    }

    /// The block of a freeball, and the dig after it, are no events any
    /// more: the rows after them keep their numbers.
    #[test]
    fn an_archive_of_v1_is_translated_and_keeps_its_rows() {
        let read = read(&Team::new().files(&["S+", "OF", "B+", "D+", "A#"])).unwrap();
        assert_eq!(read.rules, deduced(V1));
        let rows: Vec<usize> = read.a[0].events().map(|(row, _)| row).collect();
        assert_eq!(rows, [1, 2, 5]);
        assert_eq!(read.a[0].rows.len(), 5);
    }

    #[test]
    fn the_rows_that_differ_are_told_when_the_rules_are_ambiguous() {
        let team = Team::new();
        let of = |more: Value| {
            read(&with(
                team.files(&["S+", "B-", "A#"]),
                file("match.json", metadata(more).to_string()),
            ))
            .unwrap()
            .rules
        };
        assert_eq!(
            of(json!({})),
            FoundRules {
                rules: V4,
                source: RulesSource::Ambiguous(vec![RowPlace {
                    side: Side::A,
                    set: 1,
                    row: 2
                }]),
            }
        );
        // only v1.1.0 or later writes it
        assert_eq!(of(json!({ "neutral": true })), deduced(V4));
        assert_eq!(
            of(json!({ "scouting_rules": "v1" })),
            FoundRules {
                rules: V1,
                source: RulesSource::Declared
            }
        );
        // the same events either way
        assert_eq!(read(&team.files(&RALLY)).unwrap().rules, deduced(V4));
    }

    /// One issue for each of the rules, the row of the file in both even
    /// after the rows left out, and no ids.
    #[test]
    fn a_set_that_does_not_replay_is_told_with_its_row() {
        let team = Team::new();
        let issues = read(&team.files(&["S+", "OF", "B+", "D+", "A#", "A#"])).unwrap_err();
        let told: Vec<_> = issues
            .iter()
            .map(|i| {
                assert_eq!(i.kind, IssueKind::NotReplayed);
                assert_eq!((i.side, i.set), (Some(Side::A), Some(1)));
                (i.rules, i.row, i.event.as_deref(), i.previous.as_deref())
            })
            .collect();
        assert_eq!(
            told,
            [
                (Some(V4), Some(3), Some("B+"), Some("OF")),
                (Some(V1), Some(6), Some("A#"), Some("A#")),
            ]
        );
        // a player who can't play it
        let serve = team.row("S+").replace(
            &team.positions[0].to_string(),
            &team.positions[1].to_string(),
        );
        let files = with(
            team.files(&RALLY),
            file("set_1_events.csv", format!("{serve}\n")),
        );
        for issue in read(&files).unwrap_err() {
            assert_eq!(issue.message, "player (hidden) can't play it");
        }
    }

    #[test]
    fn a_lineup_that_can_not_start_is_refused() {
        let team = Team::new();
        let mut lineup = team.lineup();
        lineup["setter"] = json!(new_id());
        for content in [lineup.to_string(), "{}".to_string()] {
            let files = with(team.files(&RALLY), file("set_1_descriptor.json", content));
            for issue in read(&files).unwrap_err() {
                assert_eq!(issue.kind, IssueKind::InvalidLineup);
                assert_eq!((issue.side, issue.set), (Some(Side::A), Some(1)));
            }
        }
    }

    #[test]
    fn a_row_with_other_columns_or_cut_refuses_the_archive() {
        let team = Team::new();
        let refused = |last: String| {
            let csv = format!("{},,\n{last}", team.row("S+"));
            let issue = issue(&with(team.files(&RALLY), file("set_1_events.csv", csv)));
            assert_eq!((issue.side, issue.set), (Some(Side::A), Some(1)));
            (issue.kind, issue.row)
        };
        let row = team.row("D+");
        for commas in [1, 3, 4, 6] {
            assert_eq!(
                refused(format!("{row}{}\n", ",".repeat(commas))),
                (IssueKind::InvalidRow, Some(2)),
                "{} columns",
                5 + commas
            );
        }
        assert_eq!(
            refused("yesterday,S,,,,,\n".into()),
            (IssueKind::InvalidRow, Some(2))
        );
        assert_eq!(refused(row), (IssueKind::TruncatedRow, Some(2)));
    }

    #[test]
    fn files_that_do_not_fit_together_refuse_the_archive() {
        let team = Team::new();
        let files = || team.files(&RALLY);
        let without = |name: &str| {
            let mut files = files();
            files.retain(|(n, _)| n != name);
            issue(&files).kind
        };
        assert_eq!(without("match.json"), IssueKind::MissingFile);
        assert_eq!(without("set_1_events.csv"), IssueKind::MissingFile);
        assert_eq!(without("set_1_descriptor.json"), IssueKind::MissingFile);

        let and = |name: &str| issue(&with(files(), file(name, ""))).kind;
        assert_eq!(and("set_3_events.csv"), IssueKind::InvalidSets);
        assert_eq!(and("set_6_events.csv"), IssueKind::InvalidSets);
        assert_eq!(and("set_1_b_events.csv"), IssueKind::SideMismatch);

        let told = |content: String| issue(&with(files(), file("match.json", content))).kind;
        let both = metadata(json!({ "scouting": "both", "team_id_b": new_id() }));
        assert_eq!(told(both.to_string()), IssueKind::SideMismatch);
        let newer = metadata(json!({ "scouting_rules": "v5" }));
        assert_eq!(told(newer.to_string()), IssueKind::UnknownScoutingRules);
        assert_eq!(told("{}".into()), IssueKind::InvalidMetadata);
    }

    #[test]
    fn a_zip_with_two_files_of_the_same_name_is_refused() {
        let refused = |zip: &[u8]| read_uploaded(zip).unwrap_err()[0].kind;
        assert_eq!(refused(b"not a zip"), IssueKind::InvalidZip);
        let files = with(Team::new().files(&RALLY), file("set_2_events.csv", ""));
        let mut zip = zip_files(&files, Stored).unwrap();
        // the writer refuses the same name twice
        let (from, to) = (b"set_2_events.csv", b"set_1_events.csv");
        for i in 0..zip.len() - from.len() {
            if &zip[i..i + from.len()] == from {
                zip[i..i + from.len()].copy_from_slice(to);
            }
        }
        assert_eq!(refused(&zip), IssueKind::InvalidZip);
    }

    /// The archives of a folder (`UPLOADED_ARCHIVES`), e.g. a copy of the
    /// bucket: how each is read.
    #[test]
    #[ignore = "reads the archives of a folder"]
    fn the_archives_of_a_folder() {
        let dir = std::env::var("UPLOADED_ARCHIVES").unwrap();
        let mut paths: Vec<_> = std::fs::read_dir(dir)
            .unwrap()
            .map(|e| e.unwrap().path())
            .filter(|p| p.extension().is_some_and(|e| e == "zip"))
            .collect();
        paths.sort();
        for path in paths {
            let name = path.file_stem().unwrap().to_string_lossy().to_string();
            match read_uploaded(&std::fs::read(&path).unwrap()) {
                Ok(m) => {
                    let sets = || m.a.iter().chain(m.b.iter().flatten());
                    let left_out: Vec<_> = sets()
                        .flat_map(|s| s.rows.iter().map(|r| (s.start.set_number, r)))
                        .filter(|(_, r)| r.told.is_none())
                        .map(|(set, r)| (set, r.row))
                        .collect();
                    println!("{name} {:?} left out {left_out:?}", m.rules);
                }
                Err(issues) => println!("{name} REFUSED {issues:?}"),
            }
        }
    }
}
