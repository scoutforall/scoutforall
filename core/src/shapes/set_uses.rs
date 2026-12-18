use crate::shapes::{
    enums::{EventTypeEnum, GenderEnum},
    set::SetEntry,
    technique::{SetTypeEnum, TechniqueEnum},
};
use std::{cmp::Reverse, collections::HashMap};

/// How many times a team attacked with each set.
pub type SetTypeCounts = HashMap<SetTypeEnum, u32>;

/// The sets a team uses the most, to show first where the row of the sets
/// can't show them all (023, combinations decision 16): those of this
/// match, then those of the matches before it, then the ones of its gender
/// (a new team), in the usual order at last. Told before the set starts:
/// what is shown doesn't move while scouting it.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct SetTypeUses {
    /// in the sets before this one of the match
    in_match: SetTypeCounts,
    /// in the matches of the team before this one
    before: SetTypeCounts,
    gender: Option<GenderEnum>,
}

impl SetTypeUses {
    /// The uses in `sets`, the ones before this one of the match, of a team
    /// of `gender`.
    pub fn of_sets<'a>(
        sets: impl Iterator<Item = &'a SetEntry>,
        gender: Option<GenderEnum>,
    ) -> Self {
        Self {
            in_match: counts(sets),
            before: SetTypeCounts::new(),
            gender,
        }
    }

    /// The same with the uses in the matches before this one.
    pub fn with_before(self, before: SetTypeCounts) -> Self {
        Self { before, ..self }
    }

    /// The sets a team of `gender` uses the most, as far as the scout
    /// knows: the fast only in the women's volleyball (Nic, 2026-12-18).
    pub fn by_default(gender: Option<GenderEnum>) -> &'static [SetTypeEnum] {
        use SetTypeEnum::*;
        match gender {
            Some(GenderEnum::Women) => &[One, Two, DoubleC, Seven, Fast],
            Some(GenderEnum::Men) | None => &[One, Two, C, DoubleC, Seven],
        }
    }

    /// The sets of `available` shown in a row of `slots`, in their order:
    /// all where they fit; else the most used, as many as fit with the
    /// button to the others, and `chosen` always (in place of the least
    /// used of them).
    pub fn shown(
        &self,
        available: &[SetTypeEnum],
        chosen: Option<SetTypeEnum>,
        slots: usize,
    ) -> Vec<SetTypeEnum> {
        if available.len() <= slots {
            return available.to_vec();
        }
        let by_default = Self::by_default(self.gender);
        let mut ranked: Vec<(usize, SetTypeEnum)> = available.iter().copied().enumerate().collect();
        ranked.sort_by_key(|(index, set)| {
            (
                Reverse(self.in_match.get(set).copied().unwrap_or_default()),
                Reverse(self.before.get(set).copied().unwrap_or_default()),
                !by_default.contains(set),
                *index,
            )
        });
        let mut most_used: Vec<SetTypeEnum> = ranked
            .into_iter()
            .map(|(_, set)| set)
            .take(slots.saturating_sub(1))
            .collect();
        if let Some(chosen) = chosen.filter(|c| available.contains(c) && !most_used.contains(c)) {
            most_used.pop();
            most_used.push(chosen);
        }
        available
            .iter()
            .copied()
            .filter(|set| most_used.contains(set))
            .collect()
    }
}

/// How many times each set was used in the attacks of `sets`.
fn counts<'a>(sets: impl Iterator<Item = &'a SetEntry>) -> SetTypeCounts {
    sets.flat_map(|s| s.events.iter())
        .filter(|e| e.event_type == EventTypeEnum::A)
        .filter_map(|e| match e.technique {
            Some(TechniqueEnum::Set(set)) => Some(set),
            _ => None,
        })
        .fold(SetTypeCounts::new(), |mut counts, set| {
            *counts.entry(set).or_default() += 1;
            counts
        })
}
