//! The tables of the dataset (`scoutforall-data`), from the archives of
//! the uploads: each side of each match replayed, a row for what the
//! replay tells. No names, no ids of the players, no times of the events.
//!
//! An archive refused gives no rows and is told in the report: the others
//! go on. The same archives always give the same tables.

mod rallies;
mod report;

pub use rallies::RallyRow;
pub use report::{
    ArchiveReport, IssueReport, Report, RowReport, Rows, RulesReport, Status, Summary,
};

use crate::{
    analytics::archive::{ArchiveIssue, UploadedMatch, read_uploaded},
    domain::Side,
    errors::{AppError, IOError},
};
use csv::WriterBuilder;
use serde::Serialize;

/// The version of the tables and of the report: it changes when who reads
/// them has to.
pub const SCHEMA_VERSION: u32 = 1;

/// The table of the rallies.
pub const RALLIES: &str = "rallies.csv";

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

/// The tables of the archives, in their order.
pub fn extract(sources: &[Source]) -> Result<Dataset, AppError> {
    let mut rallies = vec![];
    let mut archives = vec![];
    for source in sources {
        let read = read_uploaded(&source.content).and_then(|m| {
            rallies_of(&source.name, &m)
                .map(|rows| (m, rows))
                .map_err(|issue| vec![issue])
        });
        archives.push(match read {
            Ok((m, rows)) => {
                let report = ArchiveReport::extracted(
                    source,
                    &m,
                    Rows {
                        rallies: rows.len(),
                    },
                );
                rallies.extend(rows);
                report
            }
            Err(issues) => ArchiveReport::discarded(source, &issues),
        });
    }
    Ok(Dataset {
        tables: vec![(RALLIES, table(&RallyRow::COLUMNS, &rallies)?)],
        report: Report::new(archives),
    })
}

fn rallies_of(archive: &str, m: &UploadedMatch) -> Result<Vec<RallyRow>, ArchiveIssue> {
    let subs = m.metadata.max_substitutions;
    let a = rallies::rows(archive, Side::A, &m.a, subs)?;
    let b = rallies::rows(archive, Side::B, m.b.as_deref().unwrap_or_default(), subs)?;
    Ok(a.into_iter().chain(b).collect())
}

/// A table in CSV: the names of the columns, also with no rows.
fn table<T: Serialize>(columns: &[&str], rows: &[T]) -> Result<Vec<u8>, AppError> {
    let mut writer = WriterBuilder::new().has_headers(false).from_writer(vec![]);
    writer
        .write_record(columns)
        .and_then(|()| rows.iter().try_for_each(|row| writer.serialize(row)))
        .map_err(|e| AppError::IO(IOError::from(e)))?;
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
