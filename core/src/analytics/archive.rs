//! The archive of an upload read back (`upload` writes it): the match as
//! the current scouting rules tell it, each event with the row it was
//! saved in. An archive that can't be read or replayed is refused whole,
//! with where and why: never a guess, and never the id of a player.
//!
//! The scouting rules are the ones the archive tells (since v1.8.0). The
//! archives before don't: they follow v4 (from v1.1.0) or v1 (up to
//! v1.0.0), told by the replay. v4 if every set replays as it is, else v1
//! if every set does once translated. When both do and give different
//! events, v4, and the rows that differ are told. What only v1.1.0 or
//! later writes (side B, the neutral ground, the details of the attacks)
//! leaves v1 out.
//!
//! With both sides scouted, what a side was told by the other one is read
//! with the P1 going on (`rally::with_p1_going_on`): the archives up to
//! v1.8.1 lost it there.
//!
//! What says whether a match is worth reading (complete, a duplicate, the
//! same points on both sides) is for who prepares the archives.

use crate::{
    analytics::upload::{MatchMetadata, UploadScouting},
    constants::MATCH_DESCRIPTOR_FILE_NAME,
    domain::{Side, rules::translate_rows},
    rally::with_p1_going_on,
    set_files::{UploadFile, event_rows, read_lineup, upload_file, upload_names, whole_rows},
    shapes::{
        enums::{LineupRulesEnum, ScoutingRulesEnum},
        set::{SetEntry, code},
        snapshot::EventEntry,
    },
    zipped::unzip_checked,
};
use serde::Serialize;
use serde_json::{Value, from_slice, from_value};
use std::collections::BTreeMap;

/// How many columns a row can have (`EventEntry`).
const EVENT_COLUMNS: [usize; 3] = [5, 7, 10];

/// The columns of a row with the details of the attacks.
const DETAILED_COLUMNS: usize = 10;

/// The columns of the rows with the technique and the flags.
const TECHNIQUE_COLUMNS: usize = 7;

/// The match of an archive.
#[derive(Debug)]
pub struct UploadedMatch {
    pub metadata: MatchMetadata,
    pub rules: FoundRules,
    /// by number
    pub a: Vec<UploadedSet>,
    /// team B's, when both teams were scouted
    pub b: Option<Vec<UploadedSet>>,
}

/// The scouting rules the events of an archive were saved with.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FoundRules {
    pub rules: ScoutingRulesEnum,
    pub source: RulesSource,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RulesSource {
    /// the archive tells them
    Declared,
    /// the only ones it replays with, or others give the same events
    Deduced,
    /// it replays with others too, with different events in these rows
    Ambiguous(Vec<RowPlace>),
}

/// A row of an events file.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RowPlace {
    pub side: Side,
    pub set: u8,
    /// from 1
    pub row: usize,
}

/// A set as one side scouted it: it replays.
#[derive(Debug, Clone, PartialEq)]
pub struct UploadedSet {
    /// the lineup, with the lineup rules it replays with; no events
    pub start: SetEntry,
    /// every row of its events file, in order
    pub rows: Vec<UploadedRow>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct UploadedRow {
    /// from 1
    pub row: usize,
    /// how many columns it has: the ones missing its version didn't have
    pub columns: usize,
    pub saved: EventEntry,
    /// as the current rules tell it, `None` when they leave it out
    pub told: Option<EventEntry>,
}

impl UploadedRow {
    /// Whether its version saved the technique and the flags.
    pub fn has_technique(&self) -> bool {
        self.columns >= TECHNIQUE_COLUMNS
    }

    /// Whether its version saved the details of an attack.
    pub fn has_attack_details(&self) -> bool {
        self.columns >= DETAILED_COLUMNS
    }
}

impl UploadedSet {
    /// The events of the current rules, each with its row.
    pub fn events(&self) -> impl Iterator<Item = (usize, &EventEntry)> {
        self.rows
            .iter()
            .filter_map(|r| r.told.as_ref().map(|told| (r.row, told)))
    }
}

/// Why an archive is refused, and where, as far as it's known.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ArchiveIssue {
    pub kind: IssueKind,
    /// the rules tried, when the set was being replayed
    pub rules: Option<ScoutingRulesEnum>,
    pub side: Option<Side>,
    pub set: Option<u8>,
    /// from 1, in the events file
    pub row: Option<usize>,
    /// the event refused and the one before it, as the scouts write them
    pub event: Option<String>,
    pub previous: Option<String>,
    /// in English
    pub message: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum IssueKind {
    /// not a zip, or two files with the same name
    InvalidZip,
    /// no `match.json`, or a set without its lineup or its events
    MissingFile,
    InvalidMetadata,
    /// rules this version doesn't know: a newer one wrote the archive
    UnknownScoutingRules,
    /// not numbered from 1 without gaps, or too many
    InvalidSets,
    /// team B's sets and what the metadata tell of them don't agree
    SideMismatch,
    InvalidLineup,
    /// an unexpected number of columns, or an event that can't be read
    InvalidRow,
    /// the last row, without its line end
    TruncatedRow,
    NotReplayed,
}

impl ArchiveIssue {
    pub(crate) fn new(kind: IssueKind, message: impl Into<String>) -> Self {
        ArchiveIssue {
            kind,
            rules: None,
            side: None,
            set: None,
            row: None,
            event: None,
            previous: None,
            message: message.into(),
        }
    }

    fn at(self, side: Side, set: u8) -> Self {
        ArchiveIssue {
            side: Some(side),
            set: Some(set),
            ..self
        }
    }

    fn row(self, row: usize) -> Self {
        ArchiveIssue {
            row: Some(row),
            ..self
        }
    }
}

/// A set as its files are, not replayed yet.
struct SavedSet {
    side: Side,
    start: SetEntry,
    events: Vec<SavedEvent>,
}

/// An event as saved, with the columns of its row.
struct SavedEvent {
    columns: usize,
    event: EventEntry,
}

/// The match of an archive, or why it's refused: more than one reason when
/// it replays with none of the rules it could follow, one for each.
pub fn read_uploaded(archive: &[u8]) -> Result<UploadedMatch, Vec<ArchiveIssue>> {
    let files: BTreeMap<String, Vec<u8>> = unzip_checked(archive)
        .map_err(|e| vec![ArchiveIssue::new(IssueKind::InvalidZip, e.to_string())])?
        .into_iter()
        .collect();
    let metadata = metadata(&files).map_err(|e| vec![e])?;
    let (sets, detailed) = saved_sets(&files, &metadata).map_err(|e| vec![e])?;
    let subs = metadata.max_substitutions;
    let both = metadata.scouting == Some(UploadScouting::Both);
    let (rules, sets) = match metadata.scouting_rules {
        Some(rules) => (
            FoundRules {
                rules,
                source: RulesSource::Declared,
            },
            replayed(&sets, subs, rules).map_err(|e| vec![e])?,
        ),
        None => {
            let since_v1_1 = detailed || metadata.neutral || metadata.scouting.is_some();
            deduced(&sets, subs, since_v1_1)?
        }
    };
    // the P1 changes nothing of what replays
    let sets = sets.into_iter().map(|(side, mut set)| {
        if both {
            with_p1_going_on(set.rows.iter_mut().filter_map(|r| r.told.as_mut()));
        }
        (side, set)
    });
    let (a, b): (Vec<_>, Vec<_>) = sets.partition(|(side, _)| *side == Side::A);
    let of_side = |sets: Vec<(Side, UploadedSet)>| sets.into_iter().map(|(_, set)| set).collect();
    Ok(UploadedMatch {
        b: both.then(|| of_side(b)),
        a: of_side(a),
        rules,
        metadata,
    })
}

/// `match.json`.
fn metadata(files: &BTreeMap<String, Vec<u8>>) -> Result<MatchMetadata, ArchiveIssue> {
    let invalid =
        |e: serde_json::Error| ArchiveIssue::new(IssueKind::InvalidMetadata, e.to_string());
    let content = files.get(MATCH_DESCRIPTOR_FILE_NAME).ok_or_else(|| {
        ArchiveIssue::new(
            IssueKind::MissingFile,
            format!("missing {MATCH_DESCRIPTOR_FILE_NAME}"),
        )
    })?;
    let descriptor: Value = from_slice(content).map_err(invalid)?;
    if let Some(rules) = descriptor.get("scouting_rules") {
        from_value::<Option<ScoutingRulesEnum>>(rules.clone())
            .map_err(|e| ArchiveIssue::new(IssueKind::UnknownScoutingRules, e.to_string()))?;
    }
    from_value(descriptor).map_err(invalid)
}

/// The sets of the files, A's first, by number; and whether a row has the
/// details of the attacks.
fn saved_sets(
    files: &BTreeMap<String, Vec<u8>>,
    metadata: &MatchMetadata,
) -> Result<(Vec<SavedSet>, bool), ArchiveIssue> {
    let numbers = |side: Side| -> Result<Vec<u8>, ArchiveIssue> {
        let mut numbers: Vec<u8> = files
            .keys()
            .filter_map(|name| upload_file(name))
            .filter(|(_, s, _)| *s == side)
            .map(|(number, _, _)| number)
            .collect();
        numbers.sort();
        numbers.dedup();
        match numbers.iter().zip(1..).all(|(found, n)| *found == n) {
            true => Ok(numbers),
            false => Err(ArchiveIssue {
                side: Some(side),
                ..ArchiveIssue::new(
                    IssueKind::InvalidSets,
                    format!("the sets are {numbers:?}, not from 1 without gaps"),
                )
            }),
        }
    };
    // e.g. the files of a sixth set
    if let Some(name) = files
        .keys()
        .find(|name| name.starts_with("set_") && upload_file(name).is_none())
    {
        return Err(ArchiveIssue::new(
            IssueKind::InvalidSets,
            format!("{name:?} is not the file of a set"),
        ));
    }
    let (a, b) = (numbers(Side::A)?, numbers(Side::B)?);
    let both = metadata.scouting == Some(UploadScouting::Both);
    match (a.is_empty(), both) {
        (true, _) => Err(ArchiveIssue {
            side: Some(Side::A),
            ..ArchiveIssue::new(IssueKind::InvalidSets, "no sets")
        }),
        (false, true) if a != b => Err(ArchiveIssue::new(
            IssueKind::SideMismatch,
            format!("the sets of A are {a:?}, those of B {b:?}"),
        )),
        (false, false) if !b.is_empty() => Err(ArchiveIssue::new(
            IssueKind::SideMismatch,
            "sets of B in a match scouted on one side",
        )),
        _ => Ok(()),
    }?;
    let mut detailed = false;
    let mut sets = vec![];
    for (side, number) in a
        .into_iter()
        .map(|n| (Side::A, n))
        .chain(b.into_iter().map(|n| (Side::B, n)))
    {
        let (lineup_name, events_name) = upload_names(number, side);
        let file = |name: &str, kind: UploadFile| {
            files.get(name).ok_or_else(|| {
                let what = match kind {
                    UploadFile::Lineup => "lineup",
                    UploadFile::Events => "events",
                };
                ArchiveIssue::new(
                    IssueKind::MissingFile,
                    format!("the file of the {what} is missing"),
                )
                .at(side, number)
            })
        };
        let lineup = file(&lineup_name, UploadFile::Lineup)?;
        let csv = file(&events_name, UploadFile::Events)?;
        let start = read_lineup(number, lineup).ok_or_else(|| {
            ArchiveIssue::new(IssueKind::InvalidLineup, "the lineup can't be read").at(side, number)
        })?;
        let (events, with_details) = saved_events(csv).map_err(|e| e.at(side, number))?;
        detailed |= with_details;
        sets.push(SavedSet {
            side,
            start,
            events,
        });
    }
    Ok((sets, detailed))
}

/// The events of a file, one a row, and whether a row has the details of
/// the attacks.
fn saved_events(csv: &[u8]) -> Result<(Vec<SavedEvent>, bool), ArchiveIssue> {
    let whole = whole_rows(csv);
    let rows = event_rows(whole);
    if whole.len() < csv.len() {
        return Err(
            ArchiveIssue::new(IssueKind::TruncatedRow, "the last row is cut").row(rows.len() + 1),
        );
    }
    let detailed = rows.iter().any(|row| row.columns == DETAILED_COLUMNS);
    let events = rows
        .into_iter()
        .zip(1..)
        .map(|(row, number)| {
            let issue = |message| ArchiveIssue::new(IssueKind::InvalidRow, message).row(number);
            match row.event {
                Ok(_) if !EVENT_COLUMNS.contains(&row.columns) => Err(issue(format!(
                    "{} columns, expected 5, 7 or 10",
                    row.columns
                ))),
                Ok(event) => Ok(SavedEvent {
                    columns: row.columns,
                    event,
                }),
                Err(e) => Err(issue(e.to_string())),
            }
        })
        .collect::<Result<_, _>>()?;
    Ok((events, detailed))
}

type Replayed = Vec<(Side, UploadedSet)>;

/// The rules of an archive that doesn't tell them (see the module), and
/// its sets.
fn deduced(
    sets: &[SavedSet],
    max_substitutions: u8,
    since_v1_1: bool,
) -> Result<(FoundRules, Replayed), Vec<ArchiveIssue>> {
    use ScoutingRulesEnum::{V1, V4};
    let found = |rules, source| FoundRules { rules, source };
    let as_v4 = replayed(sets, max_substitutions, V4);
    let as_v1 = (!since_v1_1).then(|| replayed(sets, max_substitutions, V1));
    match (as_v4, as_v1) {
        (Ok(v4), Some(Ok(v1))) => {
            let source = match differing(&v4, &v1) {
                rows if rows.is_empty() => RulesSource::Deduced,
                rows => RulesSource::Ambiguous(rows),
            };
            Ok((found(V4, source), v4))
        }
        (Ok(v4), _) => Ok((found(V4, RulesSource::Deduced), v4)),
        (Err(_), Some(Ok(v1))) => Ok((found(V1, RulesSource::Deduced), v1)),
        (Err(v4), Some(Err(v1))) => Err(vec![v4, v1]),
        (Err(v4), None) => Err(vec![v4]),
    }
}

/// The rows the same sets tell differently.
fn differing(one: &Replayed, other: &Replayed) -> Vec<RowPlace> {
    one.iter()
        .zip(other)
        .flat_map(|((side, a), (_, b))| {
            a.rows
                .iter()
                .zip(&b.rows)
                .filter(|(a, b)| a.told != b.told)
                .map(|(a, _)| RowPlace {
                    side: *side,
                    set: b.start.set_number,
                    row: a.row,
                })
        })
        .collect()
}

/// The sets as the current rules tell them, saved with `rules`: the first
/// issue when one doesn't replay.
fn replayed(
    sets: &[SavedSet],
    max_substitutions: u8,
    rules: ScoutingRulesEnum,
) -> Result<Replayed, ArchiveIssue> {
    sets.iter()
        .map(|set| {
            replayed_set(set, max_substitutions, rules)
                .map(|replayed| (set.side, replayed))
                .map_err(|issue| ArchiveIssue {
                    rules: Some(rules),
                    ..issue.at(set.side, set.start.set_number)
                })
        })
        .collect()
}

fn replayed_set(
    set: &SavedSet,
    max_substitutions: u8,
    rules: ScoutingRulesEnum,
) -> Result<UploadedSet, ArchiveIssue> {
    let touches: Vec<(Side, EventEntry)> = set
        .events
        .iter()
        .map(|e| (set.side, e.event.clone()))
        .collect();
    let rows: Vec<UploadedRow> = translate_rows(Some(rules), &touches)
        .into_iter()
        .zip(&set.events)
        .zip(1..)
        .map(|((told, saved), row)| UploadedRow {
            row,
            columns: saved.columns,
            saved: saved.event.clone(),
            told: told.map(|(_, event)| event),
        })
        .collect();
    let with_events = SetEntry {
        events: rows.iter().filter_map(|r| r.told.clone()).collect(),
        ..set.start.clone()
    };
    // a set saved without them (up to v0.3.0): the replay tells, whatever
    // `match.json` has, written by the version sending it
    let lineup_rules = with_events
        .find_lineup_rules(max_substitutions)
        .unwrap_or(LineupRulesEnum::CURRENT);
    let read = UploadedSet {
        start: SetEntry {
            lineup_rules: Some(lineup_rules),
            ..set.start.clone()
        },
        rows,
    };
    let events = || read.events().map(|(_, event)| event);
    match read
        .start
        .replay_each(events(), max_substitutions, lineup_rules, |_| ())
    {
        Ok(_) => Ok(read),
        Err(refused) => Err(match refused.index {
            None => ArchiveIssue::new(IssueKind::InvalidLineup, "the set can't start from it"),
            Some(index) => not_replayed(&read, index, max_substitutions, lineup_rules),
        }),
    }
}

/// The issue of the event at `index` among the ones told, refused. The
/// error of the replay has the ids of the players: here only the reason.
fn not_replayed(
    set: &UploadedSet,
    index: usize,
    max_substitutions: u8,
    rules: LineupRulesEnum,
) -> ArchiveIssue {
    let event = set.events().nth(index);
    let previous = index.checked_sub(1).and_then(|i| set.events().nth(i));
    let before = set.events().take(index).map(|(_, event)| event);
    let reason = set
        .start
        .replay_each(before, max_substitutions, rules, |_| ())
        .ok()
        .zip(event)
        .and_then(|(snapshot, (_, event))| snapshot.refusal(event))
        .map_or_else(
            || "the lineup doesn't allow it".to_string(),
            |refusal| refusal.map(|_| "(hidden)").to_string(),
        );
    ArchiveIssue {
        row: event.map(|(row, _)| row),
        event: event.map(|(_, event)| code(event)),
        previous: previous.map(|(_, event)| code(event)),
        ..ArchiveIssue::new(IssueKind::NotReplayed, reason)
    }
}
