use crate::{
    errors::{AppError, MatchError},
    localization::Labels,
    shapes::{
        enums::{LineupRulesEnum, PhaseEnum, TeamSideEnum},
        snapshot::{EventEntry, Snapshot},
        stats::EventKey,
    },
};
use serde::{Deserialize, Serialize};
use uuid::Uuid;

#[derive(Debug, Serialize, Deserialize, Clone, PartialEq)]
pub struct SetEntry {
    #[serde(skip_serializing, skip_deserializing)]
    pub set_number: u8,
    pub serving_team: TeamSideEnum,
    pub initial_positions: [Uuid; 6],
    pub libero: Uuid,
    pub fallback_libero: Option<Uuid>,
    pub setter: Uuid,
    // missing in the sets saved up to v0.3.0
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub lineup_rules: Option<LineupRulesEnum>,
    #[serde(skip_serializing, skip_deserializing)]
    pub events: Vec<EventEntry>,
}

/// How a set stands after an event (see `SetEntry::states`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SetState {
    pub score_us: u8,
    pub score_them: u8,
    pub rotation: Option<u8>,
    pub phase: PhaseEnum,
}

/// The first event of a set that doesn't replay: saved by a version whose
/// scouting allowed it, and no more.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReplayIssue {
    pub set_number: u8,
    /// the row of the event in the file of the set, from 1
    pub row: usize,
    /// the event and the one before it, as the scouts write them, e.g.
    /// `OF` and `A-`
    pub event: String,
    pub previous: Option<String>,
}

impl ReplayIssue {
    pub fn describe(&self, labels: &Labels) -> String {
        let template = match self.previous {
            Some(_) => labels.set_event_not_valid,
            None => labels.set_first_event_not_valid,
        };
        template
            .replace("{set}", &self.set_number.to_string())
            .replace("{row}", &self.row.to_string())
            .replace("{event}", &self.event)
            .replace("{previous}", self.previous.as_deref().unwrap_or_default())
    }
}

/// An event that can't be added while a set is replayed.
#[derive(Debug)]
pub struct Refused {
    /// the place of the event among the ones replayed, `None` when the set
    /// can't even start (its lineup)
    pub index: Option<usize>,
    pub error: AppError,
}

impl From<Refused> for AppError {
    fn from(refused: Refused) -> Self {
        refused.error
    }
}

/// An event as the scouts write it: its code and its evaluation.
pub(crate) fn code(event: &EventEntry) -> String {
    format!(
        "{}{}",
        event.event_type,
        event.eval.map(|e| e.to_string()).unwrap_or_default()
    )
}

impl SetEntry {
    pub fn new(
        set_number: u8,
        serving_team: TeamSideEnum,
        initial_positions: [Uuid; 6],
        libero: Uuid,
        fallback_libero: Option<Uuid>,
        setter: Uuid,
    ) -> Result<Self, AppError> {
        if !(1..=5).contains(&set_number) {
            Err(AppError::Match(MatchError::SetEntryError(format!(
                "{} is not a valid set number",
                set_number
            ))))
        } else {
            match initial_positions.iter().find(|p| **p == setter) {
                None => Err(AppError::Match(MatchError::SetEntryError(format!(
                    "setter {} is not into the lineup",
                    setter
                )))),
                Some(s) => Ok(SetEntry {
                    set_number,
                    serving_team,
                    initial_positions,
                    libero,
                    fallback_libero,
                    setter: *s,
                    lineup_rules: Some(LineupRulesEnum::CURRENT),
                    events: vec![],
                }),
            }
        }
    }

    /// Replays the events of the set; `max_substitutions` comes from the
    /// match.
    pub fn compute_snapshot(&self, max_substitutions: u8) -> Result<Snapshot, AppError> {
        match self.lineup_rules {
            Some(rules) => self.replay(max_substitutions, rules),
            // saved without the rules: scouted up to v0.2.0, unless only the
            // rules of v0.3.0 (which didn't save them) replay the set
            None => self
                .replay(max_substitutions, LineupRulesEnum::V1)
                .or_else(|_| self.replay(max_substitutions, LineupRulesEnum::V2)),
        }
    }

    /// The first event that doesn't replay, if any: with the rules of the
    /// set, the current ones if none replays it.
    pub fn replay_issue(&self, max_substitutions: u8) -> Option<ReplayIssue> {
        let rules = self
            .find_lineup_rules(max_substitutions)
            .unwrap_or(LineupRulesEnum::CURRENT);
        let issue = self
            .replay_each(&self.events, max_substitutions, rules, |_| ())
            .err()?
            .index?;
        Some(ReplayIssue {
            set_number: self.set_number,
            row: issue + 1,
            event: self.events.get(issue).map(code)?,
            previous: issue
                .checked_sub(1)
                .and_then(|previous| self.events.get(previous))
                .map(code),
        })
    }

    /// The rules the set replays with, found as `compute_snapshot` does: to
    /// save them with the sets saved without.
    pub fn find_lineup_rules(&self, max_substitutions: u8) -> Result<LineupRulesEnum, AppError> {
        match self.lineup_rules {
            Some(rules) => Ok(rules),
            None => self
                .replay(max_substitutions, LineupRulesEnum::V1)
                .map(|_| LineupRulesEnum::V1)
                .or_else(|_| {
                    self.replay(max_substitutions, LineupRulesEnum::V2)
                        .map(|_| LineupRulesEnum::V2)
                }),
        }
    }

    /// The snapshot before the event at `index`: the one the event was
    /// scouted in.
    pub fn snapshot_before(
        &self,
        index: usize,
        max_substitutions: u8,
    ) -> Result<Snapshot, AppError> {
        let rules = self.find_lineup_rules(max_substitutions)?;
        let before = self.events.iter().take(index);
        Ok(self.replay_each(before, max_substitutions, rules, |_| ())?)
    }

    /// The score after each event, ours first: to find an event in the set.
    pub fn scores(&self, max_substitutions: u8) -> Result<Vec<(u8, u8)>, AppError> {
        self.after_each(max_substitutions, |s| (s.score_us, s.score_them))
    }

    /// How the set stands after each event: the score, the rotation (none
    /// when the setter isn't on the court) and the phase of the rally to
    /// come; to show over the video.
    pub fn states(&self, max_substitutions: u8) -> Result<Vec<SetState>, AppError> {
        self.after_each(max_substitutions, |s| SetState {
            score_us: s.score_us,
            score_them: s.score_them,
            rotation: s.current_lineup.get_current_rotation().ok(),
            phase: s.current_lineup.get_current_phase(),
        })
    }

    /// What the statistics counted of each event, in order (see
    /// `Snapshot::last_key`): to find the events behind a statistic.
    pub fn event_keys(&self, max_substitutions: u8) -> Result<Vec<Option<EventKey>>, AppError> {
        self.after_each(max_substitutions, |s| s.last_key.clone())
    }

    /// What `told` tells of the snapshot after each event of the set.
    fn after_each<T>(
        &self,
        max_substitutions: u8,
        told: impl Fn(&Snapshot) -> T,
    ) -> Result<Vec<T>, AppError> {
        let rules = self.find_lineup_rules(max_substitutions)?;
        let mut after = Vec::with_capacity(self.events.len());
        self.replay_each(&self.events, max_substitutions, rules, |snapshot| {
            after.push(told(snapshot));
        })?;
        Ok(after)
    }

    /// The set with the event at `index` in place of the one scouted, if
    /// all the events still replay with the rules of the set and the set
    /// ends as it did: won by the same team, or still in progress. The set
    /// gets the rules it replays with, to save them with the sets saved
    /// without.
    pub fn with_event(
        &self,
        index: usize,
        event: EventEntry,
        max_substitutions: u8,
    ) -> Result<SetEntry, AppError> {
        let rules = self.find_lineup_rules(max_substitutions)?;
        let winner = self
            .replay(max_substitutions, rules)?
            .get_set_winner(self.set_number);
        let events: Vec<EventEntry> = self
            .events
            .iter()
            .enumerate()
            .map(|(i, e)| match i == index {
                true => event.clone(),
                false => e.clone(),
            })
            .collect();
        let edited = SetEntry {
            lineup_rules: Some(rules),
            events,
            ..self.clone()
        };
        let edited_winner = edited
            .replay(max_substitutions, rules)?
            .get_set_winner(self.set_number);
        match (index < self.events.len(), winner == edited_winner) {
            (false, _) => Err(AppError::Match(MatchError::SetEntryError(format!(
                "no event {index} in set {}",
                self.set_number
            )))),
            (true, false) => Err(AppError::Match(MatchError::SetOutcomeChanged(format!(
                "set {}: {winner:?} becomes {edited_winner:?}",
                self.set_number
            )))),
            (true, true) => Ok(edited),
        }
    }

    /// Replays the events of the set with the lineup rules.
    fn replay(&self, max_substitutions: u8, rules: LineupRulesEnum) -> Result<Snapshot, AppError> {
        Ok(self.replay_each(&self.events, max_substitutions, rules, |_| ())?)
    }

    /// Replays `events` from the start of the set (its own events aside)
    /// with the lineup rules, up to the first refused: every event is
    /// validated, as when it's scouted. `each` sees the snapshot after each
    /// event; the one before it is the one seen last, or the start.
    pub fn replay_each<'a>(
        &self,
        events: impl IntoIterator<Item = &'a EventEntry>,
        max_substitutions: u8,
        rules: LineupRulesEnum,
        mut each: impl FnMut(&Snapshot),
    ) -> Result<Snapshot, Refused> {
        let mut snapshot = Snapshot::with_rules(self, max_substitutions, rules)
            .map_err(|error| Refused { index: None, error })?;
        for (i, event) in events.into_iter().enumerate() {
            snapshot.add_event(event).map_err(|error| Refused {
                index: Some(i),
                error,
            })?;
            each(&snapshot);
        }
        Ok(snapshot)
    }
}
