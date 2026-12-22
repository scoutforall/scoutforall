//! The tables of the dataset (`scoutforall-data`), from the archives of
//! the uploads: each side of each match replayed, a row for what the
//! replay tells. No names, no ids of the players, no times of the events.
//!
//! An archive refused gives no rows and is told in the report: the others
//! go on. The same archives always give the same tables.

mod fields;
mod rallies;
mod replay;
mod report;
mod touches;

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
use serde::Serialize;

/// The version of the tables and of the report: it changes when who reads
/// them has to.
pub const SCHEMA_VERSION: u32 = 1;

/// The table of the rallies.
pub const RALLIES: &str = "rallies.csv";

/// The table of the events of the rallies.
pub const TOUCHES: &str = "touches.csv";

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
    /// the rows of the rallies not finished, in no table
    unfinished: Vec<RowReport>,
}

/// The tables of the archives, in their order.
pub fn extract(sources: &[Source]) -> Result<Dataset, AppError> {
    let mut rallies = vec![];
    let mut touches = vec![];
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
                };
                rallies.extend(rows.rallies);
                touches.extend(rows.touches);
                ArchiveReport::extracted(source, &m, rows.unfinished, counted)
            }
            Err(issues) => ArchiveReport::discarded(source, &issues),
        });
    }
    Ok(Dataset {
        tables: vec![
            (RALLIES, table(&RallyRow::COLUMNS, &rallies)?),
            (TOUCHES, table(&TouchRow::COLUMNS, &touches)?),
        ],
        report: Report::new(archives),
    })
}

fn rows_of(archive: &str, m: &UploadedMatch) -> Result<Extracted, ArchiveIssue> {
    let mut rows = Extracted::default();
    let b = m.b.as_deref().unwrap_or_default();
    for (side, sets) in [(Side::A, m.a.as_slice()), (Side::B, b)] {
        let replayed = replay::replay(side, sets, m.metadata.max_substitutions)?;
        for rally in &replayed.rallies {
            rows.rallies.extend(rallies::row(archive, side, rally));
            rows.touches
                .extend(touches::rows(archive, side, rally, &replayed.players));
        }
        rows.unfinished.extend(replayed.unfinished);
    }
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
