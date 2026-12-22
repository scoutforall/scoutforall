//! The files of a set, as the versions before the database saved them and
//! as the statistics upload sends them: the lineup in JSON (`SetEntry`),
//! the events in CSV without a header, a row each (`EventEntry`). What
//! their readers and their writer share; what each does of a row it
//! doesn't expect is its own.

use crate::{
    constants::MAX_SETS,
    domain::Side,
    errors::{AppError, IOError},
    shapes::{set::SetEntry, snapshot::EventEntry},
};
use csv::{ReaderBuilder, WriterBuilder};
use serde_json::from_slice;

/// The names of the files of a set in the archive of an upload: the lineup
/// and the events.
pub(crate) fn upload_names(set_number: u8, side: Side) -> (String, String) {
    let side = match side {
        Side::A => "",
        Side::B => "_b",
    };
    (
        format!("set_{set_number}{side}_descriptor.json"),
        format!("set_{set_number}{side}_events.csv"),
    )
}

/// A file of a set in the archive of an upload.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum UploadFile {
    Lineup,
    Events,
}

/// The set, the side and the kind of the file `name`, one of
/// `upload_names`: `None` for any other, the number of no set too.
pub(crate) fn upload_file(name: &str) -> Option<(u8, Side, UploadFile)> {
    (1..=MAX_SETS)
        .flat_map(|number| Side::ALL.map(|side| (number, side)))
        .find_map(|(number, side)| {
            let (lineup, events) = upload_names(number, side);
            match name {
                _ if name == lineup => Some((number, side, UploadFile::Lineup)),
                _ if name == events => Some((number, side, UploadFile::Events)),
                _ => None,
            }
        })
}

/// The lineup of set `set_number`, without its events.
pub(crate) fn read_lineup(set_number: u8, content: &[u8]) -> Option<SetEntry> {
    from_slice(content).ok().map(|entry: SetEntry| SetEntry {
        set_number,
        ..entry
    })
}

/// The events as the rows of their file.
pub(crate) fn events_csv(events: &[EventEntry]) -> Result<Vec<u8>, AppError> {
    let mut writer = WriterBuilder::new().has_headers(false).from_writer(vec![]);
    events
        .iter()
        .try_for_each(|event| writer.serialize(event))
        .map_err(|e| AppError::IO(IOError::from(e)))?;
    writer
        .into_inner()
        .map_err(|e| AppError::IO(IOError::Msg(e.to_string())))
}

/// A row of the events file.
#[derive(Debug)]
pub(crate) struct EventRow {
    /// how many columns it has: 5 up to v0.4.3, 7 up to v1.7.0, then 10
    pub columns: usize,
    /// its event as saved (not translated: `domain::rules`), or why it
    /// can't be read. The columns missing at the end are the ones its
    /// version didn't have yet
    pub event: Result<EventEntry, csv::Error>,
}

/// The rows of an events file, in order.
pub(crate) fn event_rows(csv: &[u8]) -> Vec<EventRow> {
    ReaderBuilder::new()
        .has_headers(false)
        .flexible(true)
        .from_reader(csv)
        .into_records()
        .map(|record| EventRow {
            columns: record.as_ref().map_or(0, |r| r.len()),
            event: record.and_then(|r| r.deserialize(None)),
        })
        .collect()
}

/// The rows that end with a line end: every event is saved with one.
pub(crate) fn whole_rows(csv: &[u8]) -> &[u8] {
    csv.iter()
        .rposition(|b| *b == b'\n')
        .and_then(|end| csv.get(..=end))
        .unwrap_or_default()
}
