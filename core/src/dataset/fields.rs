//! `field_status`: what a cell of a row can't tell alone, in JSON by
//! column. The rest is left out, so an empty `field_status` is a row that
//! speaks for itself:
//!
//! | cell  | status          | what it means                               |
//! |-------|-----------------|---------------------------------------------|
//! | full  | none            | told by the scout                           |
//! | full  | `default`       | what's saved also when the scout says       |
//! |       |                 | nothing: chosen or not, it's the same       |
//! | empty | none            | it doesn't apply to the row                 |
//! | empty | `not_told`      | it could be told, and it isn't              |
//! | empty | `not_in_format` | the version saving the row didn't have it   |
//! | empty | `unknown_code`  | a code this version doesn't know, or not    |
//! |       |                 | of this event                               |
//! | empty | `ambiguous`     | the two sides of the rally can't be put in  |
//! |       |                 | one order, or can in more than one          |
//!
//! Only the columns of the row tell its version: `not_in_format` is sure
//! for the technique and the flags (rows of 5 columns) and for the details
//! of an attack (rows of 5 or 7). The target, the blockers and the start of
//! the serve came one after the other in the bits of the flags, and no
//! archive says which ones its version knew: there it's `not_told`.
//!
//! Not here, by their own columns: what the replay works out (always so,
//! e.g. `conventional_attack_zone`, beside the `attack_start_zone` told)
//! and the codes the translation of the old rules changed
//! (`saved_event_type`, `saved_evaluation`).

use super::replay::Played;
use crate::shapes::enums::EventTypeEnum;
use serde_json::{Map, Value};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum FieldState {
    Default,
    NotTold,
    NotInFormat,
    UnknownCode,
    Ambiguous,
}

impl FieldState {
    fn code(&self) -> &'static str {
        match self {
            FieldState::Default => "default",
            FieldState::NotTold => "not_told",
            FieldState::NotInFormat => "not_in_format",
            FieldState::UnknownCode => "unknown_code",
            FieldState::Ambiguous => "ambiguous",
        }
    }
}

/// The states of the fields of a row, as they're met.
#[derive(Default)]
pub(super) struct FieldStatus(Map<String, Value>);

impl FieldStatus {
    pub fn add(&mut self, field: &str, state: FieldState) {
        self.0.insert(field.to_string(), state.code().into());
    }

    /// The value of a field that applies to the row, noting why when there
    /// is none: `in_format` if the version of the row had it, `written` if
    /// there is a code.
    pub fn told<T>(
        &mut self,
        field: &str,
        value: Option<T>,
        in_format: bool,
        written: bool,
    ) -> Option<T> {
        if value.is_none() {
            self.add(
                field,
                match (in_format, written) {
                    (false, _) => FieldState::NotInFormat,
                    (true, true) => FieldState::UnknownCode,
                    (true, false) => FieldState::NotTold,
                },
            );
        }
        value
    }

    /// How many received, after these events of a rally: told on the
    /// reception, or on their ace.
    pub fn reception_scheme(&mut self, touches: &[Played]) -> Option<u8> {
        use EventTypeEnum::{OS, P};
        let scheme = touches.last()?.key.as_ref()?.situation.scheme?;
        let flags = touches
            .iter()
            .find(|t| matches!(t.event.event_type, P | OS))?
            .event
            .flags;
        match (flags.has_reception_code(), flags.written_reception()) {
            (true, None) => {
                self.add("reception_scheme", FieldState::UnknownCode);
                return None;
            }
            (false, _) => self.add("reception_scheme", FieldState::Default),
            (true, Some(_)) => (),
        }
        Some(scheme.players())
    }

    /// The P1 inverted or not, on the last of these events: only in
    /// rotation 1 in side out.
    pub fn inverted_p1(&mut self, touches: &[Played]) -> Option<bool> {
        let inverted = touches.last()?.key.as_ref()?.situation.inverted_p1?;
        if !inverted {
            self.add("inverted_p1", FieldState::Default);
        }
        Some(inverted)
    }

    /// The cell: empty with nothing to tell.
    pub fn cell(self) -> Option<String> {
        (!self.0.is_empty()).then(|| Value::Object(self.0).to_string())
    }
}
