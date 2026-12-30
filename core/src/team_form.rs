//! Creating or editing a team, whatever the user interface: the form holds
//! what the user typed and chose, and turns into the input of the
//! `TeamWriter` once it's valid.

use crate::{
    localization::Labels,
    merge,
    providers::team_writer::TeamInput,
    shapes::{
        country::CountryCode,
        enums::{GenderEnum, TeamClassificationEnum},
        team::TeamEntry,
    },
};

/// A field of the form.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TeamPart {
    Name,
    Classification,
    Gender,
    Country,
    Year,
}

/// What the user filled in: the year is text, as typed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TeamForm {
    pub name: String,
    pub classification: Option<TeamClassificationEnum>,
    pub gender: Option<GenderEnum>,
    pub country: Option<CountryCode>,
    pub year: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TeamFormError {
    EmptyName,
    MissingClassification,
    MissingGender,
    MissingCountry,
    /// not a number of 4 digits
    InvalidYear,
    /// changed here and, since the form was read, elsewhere
    Changed(TeamPart),
}

impl TeamFormError {
    pub fn message(&self, labels: &Labels) -> String {
        use TeamFormError::*;
        match self {
            EmptyName => labels.name_cannot_be_empty,
            MissingClassification => labels.classification_is_required,
            MissingGender => labels.gender_is_required,
            MissingCountry => labels.country_is_required,
            InvalidYear => labels.year_must_be_a_four_digit_number,
            Changed(_) => labels.field_changed,
        }
        .to_string()
    }
}

impl TeamForm {
    /// The form of a team being edited.
    pub fn of(team: &TeamEntry) -> Self {
        Self {
            name: team.name.clone(),
            classification: team.classification,
            gender: team.gender,
            country: team.country,
            year: team.year.to_string(),
        }
    }

    /// What was changed in `mine` since the form was `read`, on the team as
    /// it's `now`; the first field changed in both to different values.
    pub fn merged<'a>(read: &Self, mine: &'a Self, now: &'a Self) -> Result<Self, TeamFormError> {
        let lost = TeamFormError::Changed;
        let name = |f: &Self| f.name.trim().to_string();
        let year = |f: &Self| parse_year(&f.year).ok_or_else(|| f.year.clone());
        let from = |part: Option<&'a Self>, field| part.ok_or(lost(field));
        Ok(Self {
            name: from(merge::from(read, mine, now, name), TeamPart::Name)?
                .name
                .clone(),
            year: from(merge::from(read, mine, now, year), TeamPart::Year)?
                .year
                .clone(),
            classification: from(
                merge::from(read, mine, now, |f| f.classification),
                TeamPart::Classification,
            )?
            .classification,
            gender: from(merge::from(read, mine, now, |f| f.gender), TeamPart::Gender)?.gender,
            country: from(
                merge::from(read, mine, now, |f| f.country),
                TeamPart::Country,
            )?
            .country,
        })
    }

    /// The input that creates a team, or updates `existing`, keeping its id
    /// and players. The name is trimmed. The first error, in the order of
    /// the fields, when the form isn't valid.
    pub fn validate(self, existing: Option<&TeamEntry>) -> Result<TeamInput, TeamFormError> {
        let name = self.name.trim().to_string();
        let year = parse_year(&self.year);
        match (
            name.is_empty(),
            self.classification,
            self.gender,
            self.country,
            year,
        ) {
            (true, _, _, _, _) => Err(TeamFormError::EmptyName),
            (_, None, _, _, _) => Err(TeamFormError::MissingClassification),
            (_, _, None, _, _) => Err(TeamFormError::MissingGender),
            (_, _, _, None, _) => Err(TeamFormError::MissingCountry),
            (_, _, _, _, None) => Err(TeamFormError::InvalidYear),
            (false, Some(classification), Some(gender), Some(country), Some(year)) => {
                Ok(match existing {
                    Some(team) => TeamInput::Existing(TeamEntry {
                        name,
                        year,
                        classification: Some(classification),
                        gender: Some(gender),
                        country: Some(country),
                        ..team.clone()
                    }),
                    None => TeamInput::New {
                        id: None,
                        name,
                        year,
                        classification: Some(classification),
                        gender: Some(gender),
                        country: Some(country),
                        players: vec![],
                    },
                })
            }
        }
    }
}

/// Exactly 4 digits, surrounding spaces aside.
fn parse_year(year: &str) -> Option<u16> {
    let year = year.trim();
    match (year.len(), year.chars().all(|c| c.is_ascii_digit())) {
        (4, true) => year.parse().ok(),
        _ => None,
    }
}
