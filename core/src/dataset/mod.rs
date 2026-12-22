//! The tables of the dataset (`scoutforall-data`), from the archives of
//! the uploads: each side of each match replayed, a row for what the
//! replay tells. No names, no ids of the players, no times of the events.
//!
//! An archive refused gives no rows and is told in the report: the others
//! go on. The same archives always give the same tables.

mod fields;
mod lineups;
mod rallies;
mod replay;
mod report;
mod touches;

pub use lineups::LineupRow;
pub use rallies::RallyRow;
pub use report::{
    ArchiveReport, IssueReport, Report, RowReport, Rows, RulesReport, Status, Summary,
};
pub use touches::TouchRow;

use crate::{
    analytics::archive::{ArchiveIssue, UploadedMatch, read_uploaded},
    domain::Side,
    errors::{AppError, IOError},
    shapes::enums::PhaseEnum,
};
use csv::WriterBuilder;
use replay::Rally;
use serde::Serialize;
use std::collections::BTreeMap;

/// The version of the tables and of the report: it changes when who reads
/// them has to.
pub const SCHEMA_VERSION: u32 = 1;

/// The table of the rallies.
pub const RALLIES: &str = "rallies.csv";

/// The table of the events of the rallies.
pub const TOUCHES: &str = "touches.csv";

/// The table of the players of the lineups.
pub const LINEUPS: &str = "lineups.csv";

/// An archive to extract.
pub struct Source {
    /// what the tables and the report call it
    pub name: String,
    pub content: Vec<u8>,
}

pub struct Dataset {
    /// the files of the tables: the name and the content
    pub tables: Vec<(&'static str, Vec<u8>)>,
    pub report: Report,
}

/// The rows of an archive.
#[derive(Default)]
struct Extracted {
    rallies: Vec<RallyRow>,
    touches: Vec<TouchRow>,
    lineups: Vec<LineupRow>,
    unpaired_sets: Vec<u8>,
    /// the rows of the rallies not finished, in no table
    unfinished: Vec<RowReport>,
}

/// The tables of the archives, in their order.
pub fn extract(sources: &[Source]) -> Result<Dataset, AppError> {
    let mut rallies = vec![];
    let mut touches = vec![];
    let mut lineups = vec![];
    let mut archives = vec![];
    for source in sources {
        let read = read_uploaded(&source.content).and_then(|m| {
            rows_of(&source.name, &m)
                .map(|rows| (m, rows))
                .map_err(|issue| vec![issue])
        });
        archives.push(match read {
            Ok((m, rows)) => {
                let counted = Rows {
                    rallies: rows.rallies.len(),
                    touches: rows.touches.len(),
                    lineups: rows.lineups.len(),
                };
                let report = ArchiveReport::extracted(source, &m, &rows, counted);
                rallies.extend(rows.rallies);
                touches.extend(rows.touches);
                lineups.extend(rows.lineups);
                report
            }
            Err(issues) => ArchiveReport::discarded(source, &issues),
        });
    }
    Ok(Dataset {
        tables: vec![
            (RALLIES, table(&RallyRow::COLUMNS, &rallies)?),
            (TOUCHES, table(&TouchRow::COLUMNS, &touches)?),
            (LINEUPS, table(&LineupRow::COLUMNS, &lineups)?),
        ],
        report: Report::new(archives),
    })
}

fn rows_of(archive: &str, m: &UploadedMatch) -> Result<Extracted, ArchiveIssue> {
    let of = |side, sets| replay::replay(side, sets, m.metadata.max_substitutions);
    let a = of(Side::A, &m.a)?;
    let b = m.b.as_deref().map(|sets| of(Side::B, sets)).transpose()?;
    let unpaired = b
        .as_ref()
        .map(|b| replay::unpaired_sets(&a.rallies, &b.rallies))
        .unwrap_or_default();
    let mut rows = Extracted::default();
    let sides = [
        (Side::A, Some(&a), b.as_ref()),
        (Side::B, b.as_ref(), Some(&a)),
    ];
    for (side, own, other) in sides {
        let Some(own) = own else { continue };
        // the rallies of the sets that pair are as many, in the same order
        let opponents: BTreeMap<(u8, usize), &Rally> = other
            .iter()
            .flat_map(|other| &other.rallies)
            .filter(|r| !unpaired.contains(&r.set))
            .map(|r| ((r.set, r.number), r))
            .collect();
        for rally in &own.rallies {
            let opponent = opponents.get(&(rally.set, rally.number)).copied();
            rows.rallies
                .extend(rallies::row(archive, side, rally, opponent));
            rows.touches
                .extend(touches::rows(archive, side, rally, opponent, &own.players));
        }
        rows.lineups.extend(own.lineups.rows(archive, side));
        rows.unfinished.extend(&own.unfinished);
    }
    rows.unpaired_sets = unpaired.into_iter().collect();
    Ok(rows)
}

/// A table in CSV: the names of the columns, also with no rows.
fn table<T: Serialize>(columns: &[&str], rows: &[T]) -> Result<Vec<u8>, AppError> {
    // with rows the names are the fields of the first
    let mut writer = WriterBuilder::new().from_writer(vec![]);
    let written = match rows {
        [] => writer.write_record(columns),
        rows => rows.iter().try_for_each(|row| writer.serialize(row)),
    };
    written.map_err(|e| AppError::IO(IOError::from(e)))?;
    writer
        .into_inner()
        .map_err(|e| AppError::IO(IOError::Msg(e.to_string())))
}

/// The side as the tables and the report write it.
fn side_code(side: Side) -> &'static str {
    match side {
        Side::A => "a",
        Side::B => "b",
    }
}

fn phase_code(phase: PhaseEnum) -> &'static str {
    match phase {
        PhaseEnum::Break => "break",
        PhaseEnum::SideOut => "side_out",
    }
}
