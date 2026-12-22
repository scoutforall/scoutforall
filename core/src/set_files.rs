//! The files of a set, as the versions before the database saved them and
//! as the statistics upload sends them: the lineup in JSON (`SetEntry`),
//! the events in CSV without a header, a row each (`EventEntry`). What
//! their readers and their writer share; what each does of a row it
//! doesn't expect is its own.

use crate::{
    domain::Side,
    errors::{AppError, IOError},
    shapes::{enums::LineupRulesEnum, set::SetEntry, snapshot::EventEntry},
};
use csv::{ReaderBuilder, WriterBuilder};
use serde_json::Value;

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

/// The event of each row, in order, as saved (not translated:
/// `domain::rules`), or why it can't be read. The columns missing at the
/// end of a row are the ones its version didn't have yet.
pub(crate) fn event_rows(csv: &[u8]) -> Vec<Result<EventEntry, csv::Error>> {
    ReaderBuilder::new()
        .has_headers(false)
        .flexible(true)
        .from_reader(csv)
        .into_deserialize()
        .collect()
}

/// The rows that end with a line end: every event is saved with one.
pub(crate) fn whole_rows(csv: &[u8]) -> &[u8] {
    csv.iter()
        .rposition(|b| *b == b'\n')
        .and_then(|end| csv.get(..=end))
        .unwrap_or_default()
}

/// The lineup rules of the sets saved without them, from the descriptor of
/// their match: only matches created since v0.3.0 save the substitutions,
/// and v0.3.0 didn't save the rules of its sets, but scouted them with V2.
pub(crate) fn missing_lineup_rules(descriptor: &Value) -> Option<LineupRulesEnum> {
    descriptor
        .get("max_substitutions")
        .map(|_| LineupRulesEnum::V2)
}

/// The sets saved without their rules get `rules`, from
/// `missing_lineup_rules`.
pub(crate) fn fill_lineup_rules(sets: &mut [SetEntry], rules: Option<LineupRulesEnum>) {
    for set in sets.iter_mut() {
        set.lineup_rules = set.lineup_rules.or(rules);
    }
}
