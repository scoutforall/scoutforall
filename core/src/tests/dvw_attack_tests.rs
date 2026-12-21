//! What the attacks of the files of openvolley (MIT, see
//! `fixtures/dvw/LICENSE.md`) tell, line by line, against what the import
//! keeps of them (023 B, C, D, G): the set, the call of the setter, the
//! zone it started from, the hit. The lines are read here by hand, by
//! the positions of the DataVolley code, not by the parser.

#[cfg(test)]
mod tests {
    use crate::dvw::{
        model::{Code, DvwRole, MatchDate, Side, Skill},
        parse,
        translate::{Us, attack_details, set_type, setter_call, translate_lined},
    };
    use crate::shapes::{enums::EventTypeEnum, snapshot::EventEntry, technique::TechniqueEnum};
    use crate::tests::ids::new_id;
    use chrono::NaiveTime;
    use std::collections::HashMap;
    use uuid::Uuid;

    /// DataVolley 3.7.3: the combinations and calls DataVolley comes with
    /// (in English), attacks with every tempo, calls and hits.
    const EXAMPLE: &[u8] = include_bytes!("fixtures/dvw/example_data.dvw");
    /// Click&Scout: no combinations, the tempo and zone of the attack only.
    const CLICK_SCOUT: &[u8] = include_bytes!("fixtures/dvw/example-click-scout.dvw");
    /// DataVolley 4: attacks with no combinations.
    const DCUP: &[u8] = include_bytes!("fixtures/dvw/DCup-7.dvw");
    /// Three sets written for the tests of the import.
    const THREE_SETS: &[u8] = include_bytes!("fixtures/three_sets.dvw");

    /// The char of the code at `index`, none when missing or `~`.
    fn at(code: &str, index: usize) -> Option<char> {
        code.chars().nth(index).filter(|c| *c != '~')
    }

    /// The combination of the code, none when missing or `~~`.
    fn combination(code: &str) -> Option<String> {
        let text: String = code.chars().skip(6).take(2).collect();
        (text.len() == 2 && text != "~~").then_some(text)
    }

    /// A touch of a player: `*`/`a`, the number (or `$$`), the skill.
    fn touch(code: &str) -> Option<(char, char)> {
        let chars: Vec<char> = code.chars().collect();
        let player = chars.get(1..3)?;
        let played = player.iter().all(|c| c.is_ascii_digit()) || player == ['$', '$'];
        let skill = *chars.get(3)?;
        (played && "SREABDF".contains(skill)).then_some((chars[0], skill))
    }

    /// The set the decisions of 023 B (7, 10-14) and G give an attack: by
    /// the code DataVolley comes with, the others by tempo and zone (the
    /// table's or the attack's) and, in 3, by the side.
    fn expected_set(
        tempo: char,
        code: Option<&str>,
        zone: Option<char>,
        table: &HashMap<String, (Option<char>, Option<char>, char)>,
    ) -> Option<&'static str> {
        let by_code = match code {
            Some("X1") => Some(Some("1")),
            Some("X2") => Some(Some("2")),
            Some("X7") => Some(Some("7")),
            Some("XM") => Some(Some("C")),
            Some("XC" | "XD") => Some(Some("CC")),
            Some("XF" | "XS" | "CB" | "CD" | "CF") => Some(Some("F")),
            Some("PP") => Some(Some("PP")),
            Some("P2") => Some(Some("P2")),
            Some("PR") => Some(Some("PR")),
            Some("V3") => Some(Some("A")),
            Some("XG" | "XO" | "X3" | "X0") => Some(None),
            _ => None,
        };
        if let Some(set) = by_code {
            return set;
        }
        let defined = code.and_then(|c| table.get(c));
        let tempo = defined.map(|d| d.2).unwrap_or(tempo);
        let zone = defined.and_then(|d| d.0).or(zone);
        let side = defined.and_then(|d| d.1);
        match (tempo, zone, side) {
            ('H', _, _) => Some("A"),
            ('U', _, _) => Some("S"),
            ('N', _, _) => Some("F"),
            ('T', Some('4' | '2'), _) => Some("Q"),
            ('T', Some('9'), _) => Some("8"),
            ('T' | 'M', Some('8'), _) => Some("0"),
            ('M', Some('4'), _) => Some("5"),
            ('M', Some('2'), _) => Some("6"),
            ('M', Some('3'), Some('R')) => Some("9"),
            _ => None,
        }
    }

    /// The call DataVolley comes with on a set (023 B, decisions 5, 11,
    /// 12), as the call is shown: the quick, or `E` for none.
    fn expected_call(set: &str) -> Option<&'static str> {
        match combination(set).as_deref() {
            Some("K1") => Some("1"),
            Some("KC") => Some("C"),
            Some("KP") => Some("CC"),
            Some("K7") => Some("7"),
            Some("K2") => Some("2"),
            Some("KM") => Some("B"),
            Some("KE") => Some("E"),
            _ => None,
        }
    }

    /// The attack combinations of the file: zone, side, tempo by code.
    fn table(text: &str) -> HashMap<String, (Option<char>, Option<char>, char)> {
        text.lines()
            .skip_while(|l| !l.starts_with("[3ATTACKCOMBINATION]"))
            .skip(1)
            .take_while(|l| !l.starts_with('['))
            .filter_map(|l| {
                let fields: Vec<&str> = l.split(';').collect();
                let tempo = fields.get(3)?.chars().next()?;
                Some((
                    fields.first()?.to_string(),
                    (
                        fields.get(1)?.chars().next(),
                        fields.get(2)?.chars().next(),
                        tempo,
                    ),
                ))
            })
            .collect()
    }

    /// What was checked in a file.
    #[derive(Default, Debug)]
    struct Checked {
        sets_imported: usize,
        attacks: usize,
        sets: HashMap<String, usize>,
        calls: HashMap<String, usize>,
        zones: HashMap<u8, usize>,
        hits: HashMap<String, usize>,
    }

    /// Each attack of ours in the sets of the file, on both sides: its set,
    /// call, start zone and hit as its line and the line of the touch
    /// before it say.
    fn check(bytes: &[u8]) -> Checked {
        let file = parse(bytes).expect("the file");
        let text = String::from_utf8_lossy(bytes);
        let lines: Vec<&str> = text.lines().collect();
        let table = table(&text);
        let day = match file.match_info.date {
            MatchDate::Known(d) | MatchDate::Ambiguous(d, _) => d,
            MatchDate::Missing => panic!("no date"),
        };
        let date = day.and_time(NaiveTime::MIN).and_utc().fixed_offset();
        let code_at = |line: usize| lines[line - 1].split(';').next().unwrap_or_default();
        let mut checked = Checked::default();
        for side in [Side::Home, Side::Visiting] {
            let players: HashMap<u8, Uuid> = file
                .players(side)
                .iter()
                .map(|p| (p.number, new_id()))
                .collect();
            let liberos: Vec<u8> = file
                .players(side)
                .iter()
                .filter(|p| p.libero || p.role == Some(DvwRole::Libero))
                .map(|p| p.number)
                .collect();
            let us = Us {
                side,
                players: &players,
                liberos: &liberos,
            };
            let ours = match side {
                Side::Home => '*',
                Side::Visiting => 'a',
            };
            for set in &file.sets {
                // the sets the import takes, whole
                let Ok((entry, _, at)) = translate_lined(&file, &us, set.set_number, date, 6)
                else {
                    continue;
                };
                checked.sets_imported += 1;
                for (event, (line, _)) in entry.events.iter().zip(&at) {
                    check_event(event, *line, ours, &code_at, &table, &mut checked);
                }
            }
        }
        checked
    }

    fn check_event<'a>(
        event: &EventEntry,
        line: usize,
        ours: char,
        code_at: &impl Fn(usize) -> &'a str,
        table: &HashMap<String, (Option<char>, Option<char>, char)>,
        checked: &mut Checked,
    ) {
        let code = code_at(line);
        let attack = event.event_type == EventTypeEnum::A && touch(code) == Some((ours, 'A'));
        if !attack {
            assert!(event.attack.is_empty(), "line {line} {code}: {event:?}");
            return;
        }
        checked.attacks += 1;
        let tempo = at(code, 4).expect("the tempo");
        let set = expected_set(tempo, combination(code).as_deref(), at(code, 9), table);
        let told = event.technique.map(|t| match t {
            TechniqueEnum::Set(set) => set.to_string(),
            other => panic!("line {line} {code}: {other:?}"),
        });
        assert_eq!(told.as_deref(), set, "line {line} {code}");
        if let Some(set) = told {
            *checked.sets.entry(set).or_default() += 1;
        }
        // the touch before: our set, with its call
        let before = (1..line)
            .rev()
            .map(code_at)
            .find(|c| touch(c).is_some())
            .expect("a touch before");
        let call = match touch(before) {
            Some((side, 'E')) if side == ours => expected_call(before),
            _ => None,
        };
        let told = event.attack.call.map(|c| c.to_string());
        assert_eq!(told.as_deref(), call, "line {line} {code} after {before}");
        if let Some(call) = told {
            *checked.calls.entry(call).or_default() += 1;
        }
        let zone = expected_zone(code, set);
        assert_eq!(
            event.attack.start_zone.map(|z| z.number()),
            zone,
            "line {line} {code}"
        );
        if let Some(zone) = zone {
            *checked.zones.entry(zone).or_default() += 1;
        }
        let hit = at(code, 12)
            .filter(|h| "HPT".contains(*h))
            .map(String::from);
        assert_eq!(
            event.attack.hit.map(|h| h.to_string()),
            hit,
            "line {line} {code}"
        );
        if let Some(hit) = hit {
            *checked.hits.entry(hit).or_default() += 1;
        }
    }

    /// Every line of the file, as the import translates it: each attack its
    /// set, zone and hit, each set its call, as the line says read by hand
    /// (the sets of a file may not import whole: the lines all the same).
    fn check_lines(bytes: &[u8]) -> Checked {
        let file = parse(bytes).expect("the file");
        let text = String::from_utf8_lossy(bytes);
        let lines: Vec<&str> = text.lines().collect();
        let table = table(&text);
        let mut checked = Checked::default();
        for scout in &file.scout {
            let Code::Skill(_, skill) = &scout.code else {
                continue;
            };
            let code = lines[scout.line - 1].split(';').next().unwrap_or_default();
            match skill.skill {
                Skill::Set => {
                    let told = setter_call(skill).map(|c| c.to_string());
                    assert_eq!(
                        told.as_deref(),
                        expected_call(code),
                        "line {} {code}",
                        scout.line
                    );
                    if let Some(call) = told {
                        *checked.calls.entry(call).or_default() += 1;
                    }
                }
                Skill::Attack => {
                    checked.attacks += 1;
                    let tempo = at(code, 4).expect("the tempo");
                    let set =
                        expected_set(tempo, combination(code).as_deref(), at(code, 9), &table);
                    let told = set_type(skill, &file.attack_combinations).map(|s| s.to_string());
                    assert_eq!(told.as_deref(), set, "line {} {code}", scout.line);
                    if let Some(set) = told {
                        *checked.sets.entry(set).or_default() += 1;
                    }
                    let set_told = set_type(skill, &file.attack_combinations);
                    let details = attack_details(skill, None, set_told);
                    let zone = expected_zone(code, set);
                    assert_eq!(
                        details.start_zone.map(|z| z.number()),
                        zone,
                        "line {} {code}",
                        scout.line
                    );
                    if let Some(zone) = zone {
                        *checked.zones.entry(zone).or_default() += 1;
                    }
                    let hit = expected_hit(code);
                    assert_eq!(
                        details.hit.map(|h| h.to_string()),
                        hit,
                        "line {} {code}",
                        scout.line
                    );
                    if let Some(hit) = hit {
                        *checked.hits.entry(hit).or_default() += 1;
                    }
                }
                _ => {}
            }
        }
        checked
    }

    /// The zone an attack starts from, by the line: 4, 3, 2, 7, 8, 9; 3
    /// for a quick set of the middle blockers (023 C, decision 8).
    fn expected_zone(code: &str, set: Option<&str>) -> Option<u8> {
        if matches!(
            set,
            Some("1" | "2" | "3" | "4" | "C" | "CC" | "B" | "7" | "F")
        ) {
            return Some(3);
        }
        at(code, 9)
            .and_then(|z| z.to_digit(10))
            .and_then(|z| u8::try_from(z).ok())
            .filter(|z| matches!(z, 2..=4 | 7..=9))
    }

    /// The hit of an attack, by the line: `H`, `P`, `T`.
    fn expected_hit(code: &str) -> Option<String> {
        at(code, 12)
            .filter(|h| "HPT".contains(*h))
            .map(String::from)
    }

    /// The example of DataVolley, line by line: every attack and set of
    /// both teams, with every set, call, zone and hit DataVolley has among
    /// them.
    #[test]
    fn the_lines_of_the_example() {
        let checked = check_lines(EXAMPLE);
        assert!(checked.attacks > 200, "{checked:?}");
        for set in ["1", "CC", "Q", "8", "0", "5", "6", "A", "F", "PP", "PR"] {
            assert!(checked.sets.contains_key(set), "{set}: {checked:?}");
        }
        for call in ["1", "C", "B", "E"] {
            assert!(checked.calls.contains_key(call), "{call}: {checked:?}");
        }
        for zone in [2, 3, 4, 7, 8, 9] {
            assert!(checked.zones.contains_key(&zone), "{zone}: {checked:?}");
        }
        for hit in ["H", "P", "T"] {
            assert!(checked.hits.contains_key(hit), "{hit}: {checked:?}");
        }
    }

    /// Click&Scout, line by line: no combinations, no calls, no hits; the
    /// set by the tempo and zone of the attack, the zone it started from.
    #[test]
    fn the_lines_of_click_and_scout() {
        let checked = check_lines(CLICK_SCOUT);
        assert!(checked.attacks > 200, "{checked:?}");
        assert!(checked.calls.is_empty(), "{checked:?}");
        assert!(checked.hits.is_empty(), "{checked:?}");
        for zone in [2, 3, 4, 7, 8, 9] {
            assert!(checked.zones.contains_key(&zone), "{zone}: {checked:?}");
        }
        for set in ["A", "S"] {
            assert!(checked.sets.contains_key(set), "{set}: {checked:?}");
        }
    }

    /// The sets imported whole, on both sides: each event as its line and
    /// the touch before it say (the details only on our attacks).
    #[test]
    fn the_sets_imported_event_by_event() {
        for bytes in [EXAMPLE, CLICK_SCOUT, DCUP, THREE_SETS] {
            check(bytes);
        }
        let checked = check(DCUP);
        assert!(checked.sets_imported > 0, "{checked:?}");
        assert!(checked.attacks > 50, "{checked:?}");
    }

    /// The files of a folder imported event by event, e.g. the ones of a
    /// club, not in the repository:
    /// `DVW_DIR=... cargo test -p scout4all-core dvw_attack_probe -- --ignored --nocapture`
    #[test]
    #[ignore]
    fn dvw_attack_probe() {
        let dir = std::env::var("DVW_DIR").expect("DVW_DIR");
        let mut paths: Vec<_> = std::fs::read_dir(dir)
            .expect("the folder")
            .filter_map(|e| e.ok().map(|e| e.path()))
            .filter(|p| p.extension().is_some_and(|e| e == "dvw"))
            .collect();
        paths.sort();
        for path in paths {
            let bytes = std::fs::read(&path).expect("the file");
            let lines = check_lines(&bytes);
            let imported = check(&bytes);
            println!("{}", path.display());
            println!("  lines: {lines:?}");
            println!("  imported: {imported:?}");
        }
    }
}
