//! What an extraction did: `report.json`, and the same to read.

use super::{Extracted, SCHEMA_VERSION, Source, side_code};
use crate::{
    analytics::archive::{ArchiveIssue, IssueKind, RulesSource, UploadedMatch, UploadedSet},
    domain::Side,
    shapes::enums::ScoutingRulesEnum,
};
use serde::Serialize;
use sha2::{Digest, Sha256};

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Report {
    pub schema_version: u32,
    /// the version of the app extracting
    pub app_version: &'static str,
    pub summary: Summary,
    /// in the order given
    pub archives: Vec<ArchiveReport>,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Summary {
    pub archives: usize,
    pub extracted: usize,
    pub discarded: usize,
    pub rows: Rows,
}

/// The rows written in each table.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize)]
pub struct Rows {
    pub rallies: usize,
    pub touches: usize,
    /// a player of a lineup each
    pub lineups: usize,
}

impl Rows {
    fn text(&self) -> String {
        format!(
            "{}, {}, {} of lineups",
            counted(self.rallies, "rally", "rallies"),
            counted(self.touches, "touch", "touches"),
            counted(self.lineups, "row", "rows")
        )
    }
}

impl std::iter::Sum for Rows {
    fn sum<I: Iterator<Item = Rows>>(rows: I) -> Rows {
        rows.fold(Rows::default(), |a, b| Rows {
            rallies: a.rallies + b.rallies,
            touches: a.touches + b.touches,
            lineups: a.lineups + b.lineups,
        })
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Status {
    Extracted,
    Discarded,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct ArchiveReport {
    pub archive: String,
    pub sha256: String,
    pub status: Status,
    pub scouting_rules: Option<RulesReport>,
    /// the rows of the events today's rules leave out
    pub left_out_rows: Vec<RowReport>,
    /// the rows of the rallies not finished (a set interrupted): in no table
    pub unfinished_rows: Vec<RowReport>,
    /// the sets whose two sides don't tell the same rallies: no opponent
    pub unpaired_sets: Vec<u8>,
    pub rows: Option<Rows>,
    pub errors: Vec<IssueReport>,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct RulesReport {
    pub version: ScoutingRulesEnum,
    pub source: &'static str,
    pub differing_rows: Vec<RowReport>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub struct RowReport {
    pub side: &'static str,
    pub set: u8,
    pub row: usize,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct IssueReport {
    pub kind: IssueKind,
    pub scouting_rules: Option<ScoutingRulesEnum>,
    pub side: Option<&'static str>,
    pub set: Option<u8>,
    pub row: Option<usize>,
    pub event: Option<String>,
    pub previous: Option<String>,
    pub message: String,
}

impl IssueReport {
    fn of(issue: &ArchiveIssue) -> Self {
        IssueReport {
            kind: issue.kind,
            scouting_rules: issue.rules,
            side: issue.side.map(side_code),
            set: issue.set,
            row: issue.row,
            event: issue.event.clone(),
            previous: issue.previous.clone(),
            message: issue.message.clone(),
        }
    }

    /// E.g. `as v4: side a, set 1, row 14: D! after B+: not allowed`.
    fn text(&self) -> String {
        let place: Vec<String> = [
            self.side.map(|side| format!("side {side}")),
            self.set.map(|set| format!("set {set}")),
            self.row.map(|row| format!("row {row}")),
        ]
        .into_iter()
        .flatten()
        .collect();
        let event = match (&self.event, &self.previous) {
            (Some(event), Some(previous)) => Some(format!("{event} after {previous}")),
            (event, _) => event.clone(),
        };
        [
            self.scouting_rules.map(|v| format!("as {}", version(v))),
            (!place.is_empty()).then(|| place.join(", ")),
            event,
            Some(self.message.clone()),
        ]
        .into_iter()
        .flatten()
        .collect::<Vec<_>>()
        .join(": ")
    }
}

fn version(rules: ScoutingRulesEnum) -> &'static str {
    match rules {
        ScoutingRulesEnum::V1 => "v1",
        ScoutingRulesEnum::V2 => "v2",
        ScoutingRulesEnum::V3 => "v3",
        ScoutingRulesEnum::V4 => "v4",
    }
}

fn left_out(side: Side, sets: &[UploadedSet]) -> impl Iterator<Item = RowReport> {
    sets.iter().flat_map(move |set| {
        set.rows
            .iter()
            .filter(|row| row.told.is_none())
            .map(move |row| RowReport {
                side: side_code(side),
                set: set.start.set_number,
                row: row.row,
            })
    })
}

impl ArchiveReport {
    pub(super) fn extracted(
        source: &Source,
        m: &UploadedMatch,
        extracted: &Extracted,
        rows: Rows,
    ) -> Self {
        let (told, differing) = match &m.rules.source {
            RulesSource::Declared => ("declared", &[][..]),
            RulesSource::Deduced => ("deduced", &[][..]),
            RulesSource::Ambiguous(rows) => ("ambiguous", rows.as_slice()),
        };
        ArchiveReport {
            archive: source.name.clone(),
            sha256: sha256(&source.content),
            status: Status::Extracted,
            scouting_rules: Some(RulesReport {
                version: m.rules.rules,
                source: told,
                differing_rows: differing
                    .iter()
                    .map(|place| RowReport {
                        side: side_code(place.side),
                        set: place.set,
                        row: place.row,
                    })
                    .collect(),
            }),
            left_out_rows: left_out(Side::A, &m.a)
                .chain(left_out(Side::B, m.b.as_deref().unwrap_or_default()))
                .collect(),
            unfinished_rows: extracted.unfinished.clone(),
            unpaired_sets: extracted.unpaired_sets.clone(),
            rows: Some(rows),
            errors: vec![],
        }
    }

    pub(super) fn discarded(source: &Source, issues: &[ArchiveIssue]) -> Self {
        ArchiveReport {
            archive: source.name.clone(),
            sha256: sha256(&source.content),
            status: Status::Discarded,
            scouting_rules: None,
            left_out_rows: vec![],
            unfinished_rows: vec![],
            unpaired_sets: vec![],
            rows: None,
            errors: issues.iter().map(IssueReport::of).collect(),
        }
    }

    fn text(&self, width: usize) -> String {
        let name = &self.archive;
        let mut lines = vec![];
        if let (Some(rules), Some(rows)) = (&self.scouting_rules, self.rows) {
            lines.push(format!(
                "EXTRACTED  {name:width$}  rules {} ({}), {}",
                version(rules.version),
                rules.source,
                rows.text(),
            ));
            if !rules.differing_rows.is_empty() {
                lines.push(format!(
                    "           v1 replays too, {}: {}",
                    counted(rules.differing_rows.len(), "row differs", "rows differ"),
                    places(&rules.differing_rows)
                ));
            }
            if !self.left_out_rows.is_empty() {
                lines.push(format!(
                    "           {} left out by today's rules: {}",
                    counted(self.left_out_rows.len(), "row", "rows"),
                    places(&self.left_out_rows)
                ));
            }
            if !self.unfinished_rows.is_empty() {
                lines.push(format!(
                    "           {} of a rally not finished: {}",
                    counted(self.unfinished_rows.len(), "row", "rows"),
                    places(&self.unfinished_rows)
                ));
            }
            if !self.unpaired_sets.is_empty() {
                let sets: Vec<String> = self.unpaired_sets.iter().map(u8::to_string).collect();
                lines.push(format!(
                    "           no opponent, the two sides don't agree: set {}",
                    sets.join(", ")
                ));
            }
        } else {
            let reasons: Vec<String> = self.errors.iter().map(IssueReport::text).collect();
            lines.push(format!(
                "DISCARDED  {name:width$}  {}",
                reasons.join("\n             ")
            ));
        }
        lines.join("\n")
    }
}

fn counted(n: usize, one: &str, more: &str) -> String {
    format!("{n} {}", if n == 1 { one } else { more })
}

/// E.g. `side a, set 1, row 4; side a, set 2, row 62`.
fn places(rows: &[RowReport]) -> String {
    rows.iter()
        .map(|r| format!("side {}, set {}, row {}", r.side, r.set, r.row))
        .collect::<Vec<_>>()
        .join("; ")
}

fn sha256(content: &[u8]) -> String {
    Sha256::digest(content)
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect()
}

impl Report {
    pub(super) fn new(archives: Vec<ArchiveReport>) -> Self {
        let extracted = archives
            .iter()
            .filter(|a| a.status == Status::Extracted)
            .count();
        Report {
            schema_version: SCHEMA_VERSION,
            app_version: env!("CARGO_PKG_VERSION"),
            summary: Summary {
                archives: archives.len(),
                extracted,
                discarded: archives.len() - extracted,
                rows: archives.iter().filter_map(|a| a.rows).sum(),
            },
            archives,
        }
    }

    /// The report to read, an archive a line and more for what is to know
    /// of it.
    pub fn text(&self) -> String {
        let width = self
            .archives
            .iter()
            .map(|a| a.archive.chars().count())
            .max()
            .unwrap_or_default();
        let archives: Vec<String> = self.archives.iter().map(|a| a.text(width)).collect();
        format!(
            "scout4all {}, dataset schema {}\n\n{}\n\n{}: {} extracted, {} discarded; {}\n",
            self.app_version,
            self.schema_version,
            archives.join("\n"),
            counted(self.summary.archives, "archive", "archives"),
            self.summary.extracted,
            self.summary.discarded,
            self.summary.rows.text(),
        )
    }
}
