//! Editing a competition (D12), whatever the user interface: the form
//! holds what the user typed and chose, and turns into the competition to
//! save once it's valid. Competitions are created in the form of a match,
//! not here.

use crate::{
    domain::{Competition, CompetitionFormat},
    localization::Labels,
    merge,
    shapes::{country::CountryCode, enums::GenderEnum},
};

/// What the user filled in: the season is text, as typed ("2026/2027").
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CompetitionForm {
    pub name: String,
    pub format: CompetitionFormat,
    pub season: String,
    pub gender: Option<GenderEnum>,
    pub country: Option<CountryCode>,
    /// the default of its matches: the ones saved keep theirs
    pub friendly: bool,
}

/// What of the form changed elsewhere since it was read, to something else
/// than here.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CompetitionPart {
    Name,
    Format,
    Season,
    Gender,
    Country,
    Friendly,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CompetitionFormError {
    EmptyName,
    /// another competition has the name and the season: the form of a
    /// match couldn't tell them apart
    AlreadyThere,
    /// it changed elsewhere since it was read
    Changed(CompetitionPart),
}

impl CompetitionFormError {
    pub fn message(&self, labels: &Labels) -> String {
        match self {
            CompetitionFormError::EmptyName => labels.name_cannot_be_empty,
            CompetitionFormError::AlreadyThere => labels.competition_already_there,
            CompetitionFormError::Changed(_) => labels.field_changed,
        }
        .to_string()
    }
}

/// A name or a season as written, to compare.
fn same(a: &str, b: &str) -> bool {
    a.trim().to_lowercase() == b.trim().to_lowercase()
}

impl CompetitionForm {
    /// The form of a competition being edited.
    pub fn of(c: &Competition) -> Self {
        Self {
            name: c.name.clone(),
            format: c.format,
            season: c.season.clone().unwrap_or_default(),
            gender: c.gender,
            country: c.country,
            friendly: c.friendly,
        }
    }

    /// What was changed in `mine` since it was `read`, on the competition as
    /// it's `now`; the first part changed in both, if any.
    pub fn merged(read: &Self, mine: &Self, now: &Self) -> Result<Self, CompetitionFormError> {
        use CompetitionPart::*;
        fn part<'a, K: PartialEq>(
            (read, mine, now): (&CompetitionForm, &'a CompetitionForm, &'a CompetitionForm),
            part: CompetitionPart,
            key: impl Fn(&CompetitionForm) -> K,
        ) -> Result<&'a CompetitionForm, CompetitionFormError> {
            merge::from(read, mine, now, key).ok_or(CompetitionFormError::Changed(part))
        }
        let all = (read, mine, now);
        Ok(Self {
            name: part(all, Name, |f| f.name.trim().to_string())?.name.clone(),
            format: part(all, Format, |f| f.format)?.format,
            season: part(all, Season, |f| f.season.trim().to_string())?
                .season
                .clone(),
            gender: part(all, Gender, |f| f.gender)?.gender,
            country: part(all, Country, |f| f.country)?.country,
            friendly: part(all, Friendly, |f| f.friendly)?.friendly,
        })
    }

    /// `existing` as the form has it, name and season trimmed (an empty
    /// season is none), or the first error in the order of the fields.
    /// `others`: the competitions not removed, `existing` among them or
    /// not.
    pub fn validate(
        self,
        existing: &Competition,
        others: &[Competition],
    ) -> Result<Competition, CompetitionFormError> {
        let name = self.name.trim().to_string();
        let season = Some(self.season.trim().to_string()).filter(|s| !s.is_empty());
        let taken = others.iter().any(|c| {
            c.id != existing.id
                && !c.deleted
                && same(&c.name, &name)
                && same(
                    c.season.as_deref().unwrap_or_default(),
                    season.as_deref().unwrap_or_default(),
                )
        });
        match (name.is_empty(), taken) {
            (true, _) => Err(CompetitionFormError::EmptyName),
            (false, true) => Err(CompetitionFormError::AlreadyThere),
            (false, false) => Ok(Competition {
                name,
                format: self.format,
                season,
                gender: self.gender,
                country: self.country,
                friendly: self.friendly,
                ..existing.clone()
            }),
        }
    }
}
