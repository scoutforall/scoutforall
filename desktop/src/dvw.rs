//! The import of a DataVolley file, in the steps of the TUI and of the
//! app: the teams to import, the day when the file can't tell it, the
//! substitutions, then for each team ours (a similar one or a new one),
//! team B (a similar one, only its name, or a new one with the players of
//! the file), the check, the save; at the end what was imported. Each step is a form:
//! Enter goes on, Esc goes back; on the check Esc leaves the team as it
//! is.

use scout4all_mobile::clock::ClockExt;
use {
    crate::{
        countries,
        form::{self, Field, Form},
        notice::{self, Level},
        strings::Strings,
        theme::{self, Colors, SIZE_BODY, SIZE_SMALL},
        ui,
    },
    chrono::NaiveDate,
    iced::{
        Element, Length,
        widget::{Column, Id, column, container, row, text},
    },
    scout4all_core::shapes::country::CountryCode,
    scout4all_keys::{BACK_KEY, KeyCombination, key},
    scout4all_mobile::{
        ClassificationChoice, DvwChoice, DvwOpponent, DvwPreview, DvwReady, DvwSide,
        DvwSimilarTeam, DvwSimilarTeams, GenderChoice, MobileError, Scout4All, TeamField,
    },
    std::sync::Arc,
};

enum Step {
    Sides,
    Day,
    Substitutions,
    /// ours like the one of the file, and a new one last
    Team(DvwSimilarTeams),
    NewTeam(DvwSimilarTeams),
    /// team B: ours like it, then only its name, then a new team with the
    /// players of the file; team A as chosen
    Opponent(DvwSimilarTeams, DvwChoice),
    Ready(DvwReady, DvwChoice),
    Done,
}

#[derive(Debug, Clone)]
pub enum Message {
    Form(form::Message),
    Save,
    Skip,
    Open,
    Close,
}

pub enum Outcome {
    Stay,
    /// back to the home
    Back,
    Team(String),
}

/// What happened to a team of the file: imported (its id), left out by the
/// user, or refused and why, nothing saved.
#[derive(Debug, PartialEq)]
enum TeamResult {
    Imported { team: String, id: String },
    Cancelled { team: String },
    Refused { team: String, reason: String },
}

impl TeamResult {
    fn refused(team: String, why: &MobileError) -> Self {
        TeamResult::Refused {
            team,
            reason: why.to_string(),
        }
    }

    fn title(&self, s: &'static Strings) -> &'static str {
        match self {
            TeamResult::Imported { .. } => s.dvw_done,
            TeamResult::Cancelled { .. } => s.dvw_cancelled,
            TeamResult::Refused { .. } => s.dvw_failed,
        }
    }
}

// the fields of the new team
const CLASSIFICATION: usize = 0;
const GENDER: usize = 1;
const COUNTRY: usize = 2;

// the country of a new team B, after the teams it may be
const OPPONENT_COUNTRY: usize = 1;

/// The first option of a choice that can be left empty.
const EMPTY: &str = "–";

pub struct DvwScreen {
    core: Arc<Scout4All>,
    /// the team the import was asked from: offered first, back to it
    pub from: Option<String>,
    bytes: Arc<Vec<u8>>,
    name: String,
    preview: DvwPreview,
    step: Step,
    form: Form,
    /// the side of the file imported
    side: DvwSide,
    /// `YYYY-MM-DD`
    day: String,
    substitutions: u8,
    classifications: Vec<ClassificationChoice>,
    genders: Vec<GenderChoice>,
    /// the country of a new team: the one of the settings to start
    country: Option<CountryCode>,
    /// what happened to the team of the side, once done
    result: Option<TeamResult>,
}

impl DvwScreen {
    pub fn new(
        core: Arc<Scout4All>,
        s: &Strings,
        name: String,
        bytes: Arc<Vec<u8>>,
        from: Option<String>,
    ) -> Result<DvwScreen, MobileError> {
        let preview = core.preview_dvw(bytes.to_vec())?;
        let year = chrono::Datelike::year(&core.clock().today());
        let country = core
            .new_team_form(u16::try_from(year).unwrap_or(2026))
            .country;
        let mut screen = DvwScreen {
            classifications: core.classifications(),
            genders: core.genders(),
            core,
            from,
            bytes,
            name,
            day: preview.days.first().cloned().unwrap_or_default(),
            preview,
            step: Step::Sides,
            form: Form::new("", vec![]),
            side: DvwSide::Home,
            substitutions: 0,
            country,
            result: None,
        };
        screen.to(s, Step::Sides);
        Ok(screen)
    }

    pub fn focus_id(&self) -> Option<Id> {
        match self.step {
            Step::Ready(..) | Step::Done => None,
            _ => Some(self.form.focus_id()),
        }
    }

    fn team_name(&self) -> String {
        match self.side {
            DvwSide::Home => self.preview.home.clone(),
            DvwSide::Visiting => self.preview.visiting.clone(),
        }
    }

    /// The other team of the file: team B of the side imported.
    fn opponent_name(&self) -> String {
        match self.side {
            DvwSide::Home => self.preview.visiting.clone(),
            DvwSide::Visiting => self.preview.home.clone(),
        }
    }

    /// The step, with the form to answer it.
    fn to(&mut self, s: &Strings, step: Step) {
        let team = self.team_name();
        let (fields, section) = match &step {
            Step::Sides => (
                vec![Field::choice(
                    s.dvw_which_team,
                    vec![
                        ui::fill(s.dvw_home, std::slice::from_ref(&self.preview.home)),
                        ui::fill(s.dvw_visiting, std::slice::from_ref(&self.preview.visiting)),
                    ],
                    self.side_of_from(),
                )],
                None,
            ),
            Step::Day => match self.preview.days.as_slice() {
                [_, _] => (
                    vec![Field::choice(
                        s.dvw_which_date,
                        self.preview.days.clone(),
                        0,
                    )],
                    None,
                ),
                _ => (
                    vec![Field::text(s.dvw_no_date, self.day.clone()).hint(s.dvw_day_hint)],
                    None,
                ),
            },
            Step::Substitutions => (
                vec![
                    Field::text(s.max_substitutions, self.substitutions.to_string())
                        .hint(s.dvw_substitutions),
                ],
                None,
            ),
            Step::Team(similar) => (
                vec![similar_field(
                    s,
                    &ui::fill(s.dvw_similar_found, &[team]),
                    similar,
                    vec![s.dvw_new_team.to_string()],
                )],
                None,
            ),
            Step::NewTeam(_) => {
                let season = self
                    .preview
                    .season
                    .map(|y| y.to_string())
                    .unwrap_or_default();
                (
                    vec![
                        Field::choice(
                            s.classification,
                            with_empty(self.classifications.iter().map(|c| c.name.clone())),
                            0,
                        ),
                        Field::choice(
                            s.gender,
                            with_empty(self.genders.iter().map(|g| g.name.clone())),
                            // the one of the file, when it tells it
                            self.genders
                                .iter()
                                .position(|g| Some(g.value) == self.preview.gender)
                                .map_or(0, |i| i + 1),
                        ),
                        countries::field(&self.core, s.country, self.country),
                    ],
                    Some(ui::fill(s.dvw_new_team_of, &[team, season])),
                )
            }
            Step::Opponent(similar, choice) => {
                let b = self.opponent_name();
                (
                    vec![
                        similar_field(
                            s,
                            &ui::fill(s.dvw_opponent_question, std::slice::from_ref(&b)),
                            similar,
                            vec![
                                ui::fill(s.dvw_opponent_name, std::slice::from_ref(&b)),
                                ui::fill(s.dvw_opponent_new, std::slice::from_ref(&b)),
                            ],
                        ),
                        countries::field(&self.core, s.opponent_country, self.country_of_a(choice)),
                    ],
                    None,
                )
            }
            Step::Ready(..) | Step::Done => (vec![], None),
        };
        let mut form = Form::new(s.import_dvw, fields);
        form.sections = section.map(|t| (0, t)).into_iter().collect();
        form.actions = Some((
            (theme::icons::BACK, s.back.to_string()),
            (theme::icons::FORWARD_ARROW, s.dvw_next.to_string()),
        ));
        self.form = form;
        self.step = step;
        self.show_country_of_b();
    }

    /// The country of team A as chosen: of a new team B, likely.
    fn country_of_a(&self, choice: &DvwChoice) -> Option<CountryCode> {
        match &choice.team_id {
            Some(id) => self.core.team(id.clone()).ok().and_then(|t| t.form.country),
            None => choice.country,
        }
    }

    /// The country of team B asked only for a new one.
    fn show_country_of_b(&mut self) {
        if let Step::Opponent(similar, _) = &self.step {
            let new = picked(similar, self.form.index(0)) == Some(similar.teams.len() + 1);
            self.form.hidden = (!new).then_some(OPPONENT_COUNTRY).into_iter().collect();
        }
    }

    fn changed(&mut self, field: usize) {
        if let (Step::Opponent(..), OPPONENT_COUNTRY) | (Step::NewTeam(_), COUNTRY) =
            (&self.step, field)
        {
            countries::offer(&self.core, &mut self.form, field);
        }
        self.show_country_of_b();
    }

    fn choice(&self, team_id: Option<String>) -> DvwChoice {
        let new = matches!(self.step, Step::NewTeam(_));
        let f = &self.form;
        DvwChoice {
            opponent: DvwOpponent::Name,
            side: self.side,
            day: self.day.clone(),
            max_substitutions: self.substitutions,
            team_id,
            classification: new
                .then(|| f.index(CLASSIFICATION).checked_sub(1))
                .flatten()
                .and_then(|i| self.classifications.get(i))
                .map(|c| c.value),
            gender: new
                .then(|| f.index(GENDER).checked_sub(1))
                .flatten()
                .and_then(|i| self.genders.get(i))
                .map(|g| g.value),
            country: new.then_some(self.country).flatten(),
        }
    }

    /// On to the next step with what's chosen.
    fn next(&mut self, s: &Strings) {
        self.form.clear();
        let step = std::mem::replace(&mut self.step, Step::Done);
        match step {
            Step::Sides => {
                self.side = match self.form.index(0) {
                    1 => DvwSide::Visiting,
                    _ => DvwSide::Home,
                };
                self.result = None;
                match self.preview.days.as_slice() {
                    [day] => {
                        self.day = day.clone();
                        self.substitutions_of_the_day(s);
                    }
                    _ => self.to(s, Step::Day),
                }
            }
            Step::Day => {
                let day = match self.preview.days.as_slice() {
                    [_, _] => self.preview.days.get(self.form.index(0)).cloned(),
                    _ => Some(self.form.text(0).trim().to_string())
                        .filter(|d| NaiveDate::parse_from_str(d, "%Y-%m-%d").is_ok()),
                };
                match day {
                    Some(day) => {
                        self.day = day;
                        self.substitutions_of_the_day(s);
                    }
                    None => {
                        self.step = Step::Day;
                        self.form.reject(0, s.dvw_day_hint);
                    }
                }
            }
            Step::Substitutions => match self.form.text(0).trim().parse::<u8>() {
                Ok(n) if n > 0 => {
                    self.substitutions = n;
                    self.team(s);
                }
                _ => {
                    self.step = Step::Substitutions;
                    self.form.reject(0, s.dvw_substitutions);
                }
            },
            Step::Team(similar) => match picked(&similar, self.form.index(0)) {
                Some(option) => match similar.teams.get(option) {
                    Some(team) => {
                        let id = team.id.clone();
                        self.step = Step::Team(similar);
                        self.plan(s, Some(id));
                    }
                    None => self.to(s, Step::NewTeam(similar)),
                },
                None => {
                    self.step = Step::Team(similar);
                    self.form.reject(0, s.dvw_choose_team);
                }
            },
            Step::NewTeam(similar) => {
                self.step = Step::NewTeam(similar);
                match countries::chosen(&self.core, &self.form.text(COUNTRY)) {
                    Ok(country) => {
                        self.country = country;
                        self.plan(s, None);
                    }
                    Err(()) => self.form.reject(COUNTRY, s.no_country_found),
                }
            }
            Step::Opponent(similar, choice) => {
                let Some(option) = picked(&similar, self.form.index(0)) else {
                    self.step = Step::Opponent(similar, choice);
                    self.form.reject(0, s.dvw_choose_team);
                    return;
                };
                let opponent = match similar.teams.get(option) {
                    Some(team) => DvwOpponent::Team {
                        id: team.id.clone(),
                    },
                    None if option == similar.teams.len() => DvwOpponent::Name,
                    None => {
                        let written = self.form.text(OPPONENT_COUNTRY);
                        let Ok(Some(country)) = countries::chosen(&self.core, &written) else {
                            self.step = Step::Opponent(similar, choice);
                            self.form.reject(OPPONENT_COUNTRY, s.no_country_found);
                            return;
                        };
                        DvwOpponent::NewTeam {
                            country: Some(country),
                        }
                    }
                };
                let choice = DvwChoice { opponent, ..choice };
                match self.core.plan_dvw(self.bytes.to_vec(), choice.clone()) {
                    Ok(ready) => self.to(s, Step::Ready(ready, choice)),
                    // another team B may do
                    Err(e) => {
                        self.step = Step::Opponent(similar, choice);
                        self.form.reject(0, e.to_string());
                    }
                }
            }
            Step::Ready(ready, choice) => self.save(s, &ready, &choice),
            Step::Done => {}
        }
    }

    /// Back a step: false before the first one.
    fn back(&mut self, s: &Strings) -> bool {
        let step = std::mem::replace(&mut self.step, Step::Done);
        match step {
            Step::Sides => {
                self.step = Step::Sides;
                return false;
            }
            Step::Done => return false,
            Step::Day => self.to(s, Step::Sides),
            Step::Substitutions => match self.preview.days.len() {
                1 => self.to(s, Step::Sides),
                _ => self.to(s, Step::Day),
            },
            Step::Team(_) => self.to(s, Step::Substitutions),
            Step::NewTeam(similar) => match similar.teams.is_empty() {
                true => self.to(s, Step::Substitutions),
                false => self.to(s, Step::Team(similar)),
            },
            Step::Opponent(..) => self.team(s),
            Step::Ready(ready, _) => {
                self.done(s, TeamResult::Cancelled { team: ready.team });
            }
        }
        true
    }

    fn substitutions_of_the_day(&mut self, s: &Strings) {
        self.substitutions = self.core.dvw_max_substitutions(Some(self.day.clone()));
        self.to(s, Step::Substitutions);
    }

    /// The side whose team is like the one the import was asked from, of
    /// the choices of the sides: the home one when neither.
    fn side_of_from(&self) -> usize {
        let like = |side| {
            self.from.as_ref().is_some_and(|from| {
                self.core
                    .dvw_similar_teams(self.bytes.to_vec(), side, None)
                    .is_ok_and(|similar| similar.teams.iter().any(|t| t.id == *from))
            })
        };
        match (like(DvwSide::Home), like(DvwSide::Visiting)) {
            (false, true) => 1,
            _ => 0,
        }
    }

    /// The team of the side imported: a similar one or a new one, the
    /// team the import was asked from first.
    fn team(&mut self, s: &Strings) {
        match self
            .core
            .dvw_similar_teams(self.bytes.to_vec(), self.side, self.from.clone())
        {
            Ok(similar) if similar.teams.is_empty() => self.to(s, Step::NewTeam(similar)),
            Ok(similar) => self.to(s, Step::Team(similar)),
            Err(e) => {
                let team = self.team_name();
                self.done(s, TeamResult::refused(team, &e));
            }
        }
    }

    /// Team A as chosen, checked against B only a name: on to team B.
    fn plan(&mut self, s: &Strings, team_id: Option<String>) {
        let choice = self.choice(team_id);
        match self.core.plan_dvw(self.bytes.to_vec(), choice.clone()) {
            Ok(_) => self.opponent(s, choice),
            // the new team still to fill in, as in the form
            Err(MobileError::InvalidTeam { field, reason }) => {
                self.form.focused = match field {
                    TeamField::Gender => GENDER,
                    TeamField::Country => COUNTRY,
                    _ => CLASSIFICATION,
                };
                self.form.fail(reason);
            }
            Err(e) => {
                let team = self.team_name();
                self.done(s, TeamResult::refused(team, &e));
            }
        }
    }

    /// Team B: ours like the other team of the file, team A left out; the
    /// one the import was asked from first.
    fn opponent(&mut self, s: &Strings, choice: DvwChoice) {
        let first = self
            .from
            .clone()
            .filter(|id| choice.team_id.as_ref() != Some(id));
        let similar = self
            .core
            .dvw_similar_opponents(self.bytes.to_vec(), choice.clone(), first)
            .unwrap_or_default();
        self.to(s, Step::Opponent(similar, choice));
    }

    fn save(&mut self, s: &Strings, ready: &DvwReady, choice: &DvwChoice) {
        let imported = self.core.import_dvw(self.bytes.to_vec(), choice.clone());
        let team = ready.team.clone();
        match imported {
            Ok(imported) => {
                let id = imported.team_id;
                self.done(s, TeamResult::Imported { team, id });
            }
            Err(e) => self.done(s, TeamResult::refused(team, &e)),
        }
    }

    /// The side imported or not: why, and its team.
    fn done(&mut self, s: &Strings, result: TeamResult) {
        self.result = Some(result);
        self.to(s, Step::Done);
    }

    /// The team of the result, once imported; back when nothing was.
    fn open(&self) -> Outcome {
        match &self.result {
            Some(TeamResult::Imported { id, .. }) => Outcome::Team(id.clone()),
            _ => Outcome::Back,
        }
    }

    fn form_outcome(&mut self, s: &Strings, outcome: form::Outcome) -> Outcome {
        match outcome {
            form::Outcome::Stay => Outcome::Stay,
            form::Outcome::Changed(field) => {
                self.changed(field);
                Outcome::Stay
            }
            form::Outcome::Save => {
                self.next(s);
                Outcome::Stay
            }
            form::Outcome::Cancel => match self.back(s) {
                true => Outcome::Stay,
                false => Outcome::Back,
            },
        }
    }

    pub fn key(&mut self, s: &Strings, ck: KeyCombination) -> Outcome {
        match (&self.step, ck) {
            (Step::Ready(..), k) if k == key!(enter) => {
                self.next(s);
                Outcome::Stay
            }
            (Step::Ready(..), k) if k == BACK_KEY => {
                self.back(s);
                Outcome::Stay
            }
            (Step::Ready(..), _) => Outcome::Stay,
            (Step::Done, k) if k == BACK_KEY => Outcome::Back,
            (Step::Done, k) if k == key!(enter) => self.open(),
            (Step::Done, _) => Outcome::Stay,
            (_, ck) => {
                let outcome = self.form.key(ck);
                self.form_outcome(s, outcome)
            }
        }
    }

    pub fn update(&mut self, s: &Strings, message: Message) -> Outcome {
        match message {
            Message::Form(m) => {
                let outcome = self.form.update(m);
                self.form_outcome(s, outcome)
            }
            Message::Save => {
                self.next(s);
                Outcome::Stay
            }
            Message::Skip => {
                self.back(s);
                Outcome::Stay
            }
            Message::Open => self.open(),
            Message::Close => Outcome::Back,
        }
    }

    pub fn hints(&self, s: &Strings) -> Vec<(String, String)> {
        match &self.step {
            Step::Ready(..) => vec![
                ("Enter".to_string(), s.save.to_string()),
                ("Esc".to_string(), s.dvw_dont_import.to_string()),
            ],
            Step::Done => match &self.result {
                Some(TeamResult::Imported { .. }) => vec![
                    ("↑ ↓".to_string(), String::new()),
                    ("Enter".to_string(), s.open.to_string()),
                    ("Esc".to_string(), s.back.to_string()),
                ],
                _ => vec![("Enter".to_string(), s.ok.to_string())],
            },
            _ => vec![
                ("↑ ⇧⇥".to_string(), s.previous.to_string()),
                ("↓ ⇥".to_string(), s.next.to_string()),
                ("← →".to_string(), s.change.to_string()),
                ("Enter".to_string(), s.dvw_next.to_string()),
                ("Esc".to_string(), s.back.to_string()),
            ],
        }
    }

    pub fn view<'a>(&'a self, s: &'static Strings, c: Colors) -> Element<'a, Message> {
        let summary = self.summary(s, c);
        match &self.step {
            Step::Ready(ready, _) => {
                let warnings = [&ready.shared_numbers, &ready.one_side]
                    .into_iter()
                    .flatten()
                    .map(|why| notice::banner(Level::Warning, why, c));
                side_by_side(
                    ui::tall_panel(
                        Some(s.import_dvw),
                        column![
                            ui::body(ui::fill(
                                s.dvw_ready,
                                &[
                                    ready.team.clone(),
                                    ready.sets.to_string(),
                                    ready.new_players.to_string()
                                ]
                            )),
                            Column::with_children(
                                ready_details(s, ready)
                                    .into_iter()
                                    .map(|line| ui::body(line).color(c.muted).into())
                            )
                            .spacing(6),
                            Column::with_children(warnings).spacing(8),
                        ]
                        .spacing(16),
                        Some(ui::answers(
                            Some((theme::icons::CLOSE, s.dvw_dont_import, Message::Skip)),
                            theme::icons::IMPORT,
                            s.save,
                            Some(Message::Save),
                            c,
                        )),
                        c,
                    ),
                    summary,
                )
            }
            Step::Done => {
                let nothing_saved = |team: &String| {
                    ui::body(ui::fill(s.dvw_nothing_saved, std::slice::from_ref(team)))
                };
                let told: Option<Element<'a, Message>> =
                    self.result.as_ref().map(|result| match result {
                        TeamResult::Imported { team, .. } => ui::list_row(
                            ui::body(ui::fill(s.dvw_imported, std::slice::from_ref(team))),
                            true,
                            Some(Message::Open),
                            c,
                        ),
                        TeamResult::Cancelled { team } => nothing_saved(team).into(),
                        TeamResult::Refused { team, reason } => {
                            column![notice::banner(Level::Error, reason, c), nothing_saved(team),]
                                .spacing(12)
                                .into()
                        }
                    });
                side_by_side(
                    ui::tall_panel(
                        self.result.as_ref().map(|r| r.title(s)),
                        Column::with_children(told),
                        Some(ui::answers(
                            None,
                            theme::icons::CHECK,
                            s.ok,
                            Some(Message::Close),
                            c,
                        )),
                        c,
                    ),
                    summary,
                )
            }
            _ => self.form.view(s, c, Message::Form, Some(summary)),
        }
    }

    /// The file: its teams, the day, the season and the sets.
    fn summary<'a>(&self, s: &'static Strings, c: Colors) -> Element<'a, Message> {
        let p = &self.preview;
        let days = match p.days.is_empty() {
            true => "?".to_string(),
            false => p.days.join(" / "),
        };
        let season = p.season.map_or("?".to_string(), |y| y.to_string());
        let sets = p
            .sets
            .iter()
            .map(|set| format!("{}–{}", set.home, set.visiting))
            .collect::<Vec<_>>()
            .join("  ");
        ui::tall_panel(
            Some(&self.name),
            column![
                text(format!("{} – {}", p.home, p.visiting))
                    .size(SIZE_BODY)
                    .font(theme::fonts().bold),
                text(format!("{days} · {} {season}", s.dvw_season))
                    .size(SIZE_SMALL)
                    .color(c.muted),
                text(format!("{}: {sets}", ui::capitalized(s.dvw_sets)))
                    .size(SIZE_SMALL)
                    .color(c.muted),
            ]
            .spacing(6),
            None,
            c,
        )
    }
}

/// What else the import saves: team B, the numbers of the match, the
/// competition.
fn ready_details(s: &Strings, ready: &DvwReady) -> Vec<String> {
    let opponent = std::slice::from_ref(&ready.opponent);
    [
        Some(match ready.opponent_new_players {
            Some(n) => ui::fill(s.dvw_against_team, &[ready.opponent.clone(), n.to_string()]),
            None => ui::fill(s.dvw_against_name, opponent),
        }),
        (ready.match_numbers > 0)
            .then(|| ui::fill(s.dvw_match_numbers, &[ready.match_numbers.to_string()])),
        ready
            .competition
            .as_ref()
            .map(|c| ui::fill(s.dvw_competition, std::slice::from_ref(c))),
    ]
    .into_iter()
    .flatten()
    .collect()
}

fn with_empty(names: impl Iterator<Item = String>) -> Vec<String> {
    std::iter::once(EMPTY.to_string()).chain(names).collect()
}

/// The teams like the one of the file, then the `others`: when none is
/// proposed, an empty option first and what to do under it.
fn similar_field(
    s: &Strings,
    label: &str,
    similar: &DvwSimilarTeams,
    others: Vec<String>,
) -> Field {
    let options = similar
        .teams
        .iter()
        .map(|t| similar_label(s, t))
        .chain(others);
    match similar.proposed {
        Some(proposed) => Field::choice(
            label,
            options.collect(),
            usize::try_from(proposed).unwrap_or_default(),
        ),
        None => Field::choice(label, with_empty(options), 0).hint(s.dvw_choose_team),
    }
}

/// The option chosen in a `similar_field`: none on the empty one.
fn picked(similar: &DvwSimilarTeams, index: usize) -> Option<usize> {
    match similar.proposed {
        Some(_) => Some(index),
        None => index.checked_sub(1),
    }
}

/// A similar team, its gender and level when known, and why.
fn similar_label(s: &Strings, team: &DvwSimilarTeam) -> String {
    let why = [
        team.same_name.then(|| s.dvw_same_name.to_string()),
        (team.same_players > 0).then(|| {
            ui::fill(
                s.dvw_same_players,
                &[team.same_players.to_string(), team.players.to_string()],
            )
        }),
    ]
    .into_iter()
    .flatten()
    .collect::<Vec<_>>()
    .join(", ");
    let team = [
        Some(format!("{} {}", team.name, team.year)),
        team.gender.clone(),
        team.classification.clone(),
    ]
    .into_iter()
    .flatten()
    .collect::<Vec<_>>()
    .join(" · ");
    match why.is_empty() {
        true => team,
        false => format!("{team} ({why})"),
    }
}

/// The step, the file beside it, as the forms with an aside.
fn side_by_side<'a>(
    main: Element<'a, Message>,
    aside: Element<'a, Message>,
) -> Element<'a, Message> {
    row![
        container(main).width(Length::FillPortion(3)),
        container(aside).width(Length::FillPortion(2)),
    ]
    .spacing(14)
    .height(Length::Fill)
    .into()
}

#[cfg(test)]
#[allow(clippy::unreachable)]
mod tests {
    use {
        super::*,
        crate::{
            strings::strings,
            transfer::{self, Export, Imported, Importing, Picked},
        },
        scout4all_core::shapes::enums::LanguageEnum,
    };

    /// Three sets won by the home team (`Home`), on 2015-01-25: the file
    /// of the tests of the TUI.
    const THREE_SETS: &[u8] = include_bytes!("../../core/src/tests/fixtures/three_sets.dvw");

    fn app(dir: &tempfile::TempDir) -> Arc<Scout4All> {
        Scout4All::for_tests(dir.path().to_string_lossy().into_owned(), "it".into()).unwrap()
    }

    fn screen(core: &Arc<Scout4All>) -> DvwScreen {
        let s = strings(LanguageEnum::It);
        let bytes = Arc::new(THREE_SETS.to_vec());
        DvwScreen::new(core.clone(), s, "match.dvw".into(), bytes, None).unwrap()
    }

    /// The new team: its level, its gender and its country.
    fn new_team(dvw: &mut DvwScreen) {
        let s = strings(LanguageEnum::It);
        for m in [
            form::Message::Choose(CLASSIFICATION, 1),
            form::Message::Choose(GENDER, 1),
            form::Message::Input(COUNTRY, "Italia".into()),
        ] {
            dvw.update(s, Message::Form(m));
        }
    }

    #[test]
    fn the_home_team_imported_as_a_new_one_then_refused_again() {
        let s = strings(LanguageEnum::It);
        let dir = tempfile::tempdir().unwrap();
        let core = app(&dir);
        let mut dvw = screen(&core);
        // the home team; the day is the file's: on to the substitutions
        dvw.key(s, key!(enter));
        assert!(matches!(dvw.step, Step::Substitutions));
        assert!(dvw.substitutions > 0);
        // no team like it: a new one, its level and gender still to say
        dvw.key(s, key!(enter));
        assert!(matches!(dvw.step, Step::NewTeam(_)));
        dvw.key(s, key!(enter));
        assert!(matches!(dvw.step, Step::NewTeam(_)));
        assert!(dvw.form.notice.is_some());
        // the dialog closed first
        dvw.key(s, key!(enter));
        assert!(dvw.form.notice.is_none());
        new_team(&mut dvw);
        dvw.key(s, key!(enter));
        // team B: no team like it, only its name to start
        let Step::Opponent(similar, _) = &dvw.step else {
            unreachable!("team B to choose: {:?}", dvw.form.told())
        };
        assert!(similar.teams.is_empty());
        assert_eq!(dvw.form.index(0), 0);
        dvw.key(s, key!(enter));
        let Step::Ready(ready, _) = &dvw.step else {
            unreachable!("the import is checked: {:?}", dvw.form.told())
        };
        assert_eq!(
            ready_details(s, ready),
            vec![
                "Contro Visiting (solo il nome)".to_string(),
                "Competizione: Test".to_string()
            ]
        );
        dvw.key(s, key!(enter));
        assert!(matches!(dvw.step, Step::Done));
        let Outcome::Team(team_id) = dvw.key(s, key!(enter)) else {
            unreachable!("the team imported opens")
        };
        assert_eq!(core.matches(team_id.clone()).unwrap().len(), 1);

        // again: the team is found, the match is there already: refused
        let mut dvw = screen(&core);
        dvw.key(s, key!(enter));
        dvw.key(s, key!(enter));
        assert!(matches!(dvw.step, Step::Team(_)));
        // refused as soon as team A is chosen: to delete it first
        dvw.key(s, key!(enter));
        assert!(matches!(dvw.step, Step::Done));
        assert_eq!(
            dvw.result,
            Some(TeamResult::Refused {
                team: "Home".into(),
                reason: "Home – Visiting è già salvata, giocata lo stesso giorno con gli \
                         stessi set: per importarla di nuovo, eliminala prima"
                    .into()
            })
        );
        assert_eq!(
            dvw.result.as_ref().map(|r| r.title(s)),
            Some("Importazione non riuscita")
        );
        // no team to open: Enter leaves
        assert!(matches!(dvw.key(s, key!(enter)), Outcome::Back));
        assert_eq!(core.matches(team_id).unwrap().len(), 1);
    }

    /// Asked from a team: the team offered first, even if not like the
    /// one of the file; asked again, the side like it chosen to start.
    #[test]
    fn imported_from_a_team_into_it() {
        let s = strings(LanguageEnum::It);
        let dir = tempfile::tempdir().unwrap();
        let core = app(&dir);
        let form = scout4all_core::team_form::TeamForm {
            name: "Cortona".into(),
            classification: Some(scout4all_core::shapes::enums::TeamClassificationEnum::Regional),
            gender: Some(scout4all_core::shapes::enums::GenderEnum::Women),
            country: CountryCode::known("IT"),
            year: "2014".into(),
        };
        let cortona = core.save_team(None, form).unwrap();
        let from = |core: &Arc<Scout4All>| {
            let bytes = Arc::new(THREE_SETS.to_vec());
            DvwScreen::new(
                core.clone(),
                s,
                "m.dvw".into(),
                bytes,
                Some(cortona.clone()),
            )
            .unwrap()
        };
        let mut dvw = from(&core);
        assert_eq!(dvw.form.index(0), 0, "no side like it: the home one");
        // the visiting team, into ours
        dvw.update(s, Message::Form(form::Message::Choose(0, 1)));
        dvw.key(s, key!(enter));
        dvw.key(s, key!(enter));
        let Step::Team(similar) = &dvw.step else {
            unreachable!("the team asked from is offered")
        };
        assert_eq!(
            similar.teams.first().map(|t| t.id.clone()),
            Some(cortona.clone())
        );
        assert_eq!(
            similar_label(s, &similar.teams[0]),
            "Cortona 2014 · femminile · regionale"
        );
        dvw.key(s, key!(enter));
        // team B: Cortona left out
        let Step::Opponent(similar, _) = &dvw.step else {
            unreachable!("team B to choose")
        };
        assert!(similar.teams.is_empty());
        dvw.key(s, key!(enter));
        assert!(matches!(dvw.step, Step::Ready(..)));
        dvw.key(s, key!(enter));
        assert!(matches!(dvw.step, Step::Done));
        assert!(matches!(dvw.key(s, BACK_KEY), Outcome::Back));
        assert_eq!(core.matches(cortona.clone()).unwrap().len(), 1);
        // now with the players of the visiting team
        assert_eq!(from(&core).form.index(0), 1);
    }

    /// The country of a new team, as everywhere: a drop-down with the flags;
    /// what is no country is told under it, nothing goes on.
    #[test]
    fn the_country_of_a_new_team_is_chosen_among_the_flags() {
        let s = strings(LanguageEnum::It);
        let dir = tempfile::tempdir().unwrap();
        let core = app(&dir);
        let mut dvw = screen(&core);
        dvw.key(s, key!(enter));
        dvw.key(s, key!(enter));
        new_team(&mut dvw);
        dvw.update(s, Message::Form(form::Message::Open(COUNTRY)));
        let offered = dvw.form.suggested(COUNTRY);
        assert!(offered.len() > 100);
        assert!(offered.iter().any(|o| o.label == "🇮🇹  Italia"));
        let write = |dvw: &mut DvwScreen, country: &str| {
            let input = form::Message::Input(COUNTRY, country.into());
            dvw.update(s, Message::Form(input));
            dvw.key(s, key!(enter));
        };
        write(&mut dvw, "Atlantis");
        assert!(matches!(dvw.step, Step::NewTeam(_)));
        assert_eq!(dvw.form.told().as_deref(), Some(s.no_country_found));
        write(&mut dvw, "SI");
        let Step::Opponent(_, choice) = &dvw.step else {
            unreachable!("team B to choose: {:?}", dvw.form.told())
        };
        assert_eq!(choice.country, CountryCode::known("SI"));
        // back on it: still the one chosen
        dvw.key(s, BACK_KEY);
        assert_eq!(dvw.form.text(COUNTRY), "Slovenia");
    }

    #[test]
    fn esc_goes_back_a_step_then_leaves() {
        let s = strings(LanguageEnum::It);
        let dir = tempfile::tempdir().unwrap();
        let core = app(&dir);
        let mut dvw = screen(&core);
        dvw.key(s, key!(enter));
        dvw.key(s, key!(enter));
        assert!(matches!(dvw.step, Step::NewTeam(_)));
        assert!(matches!(dvw.key(s, BACK_KEY), Outcome::Stay));
        assert!(matches!(dvw.step, Step::Substitutions));
        // a number of substitutions that isn't one: said, not on
        dvw.update(s, Message::Form(form::Message::Input(0, "x".into())));
        dvw.key(s, key!(enter));
        assert!(matches!(dvw.step, Step::Substitutions));
        assert!(dvw.form.told().is_some());
        assert!(matches!(dvw.key(s, BACK_KEY), Outcome::Stay));
        assert!(matches!(dvw.step, Step::Sides));
        assert!(matches!(dvw.key(s, BACK_KEY), Outcome::Back));
    }

    #[test]
    fn a_team_and_its_match_exported_then_imported_elsewhere() {
        let s = strings(LanguageEnum::It);
        let here = tempfile::tempdir().unwrap();
        let core = app(&here);
        let mut dvw = screen(&core);
        dvw.key(s, key!(enter));
        dvw.key(s, key!(enter));
        new_team(&mut dvw);
        dvw.key(s, key!(enter));
        dvw.key(s, key!(enter));
        dvw.key(s, key!(enter));
        let Outcome::Team(team_id) = dvw.key(s, key!(enter)) else {
            unreachable!("the team imported opens")
        };
        let scout4all_mobile::MatchListing::Match { id: match_id, .. } =
            core.matches(team_id.clone()).unwrap().remove(0)
        else {
            unreachable!("the match is readable")
        };
        let picked = |export: Export| {
            let (name, bytes) = transfer::archive(&core, &export).unwrap();
            Picked {
                name,
                bytes: Arc::new(bytes),
            }
        };
        let team = picked(Export::Team(team_id.clone()));
        let game = picked(Export::Match(team_id.clone(), match_id.clone()));
        // the report: a PDF named after the match
        let report = picked(Export::Report(team_id.clone(), match_id.clone()));
        assert_eq!(report.name, format!("{match_id}.pdf"));
        assert!(report.bytes.starts_with(b"%PDF"));

        // elsewhere: the team, then its match from the home
        let there = tempfile::tempdir().unwrap();
        let other = app(&there);
        let mut importing = Importing::new(&other, team, None).unwrap();
        assert!(matches!(importing.key(key!(down)), transfer::Outcome::Stay));
        assert!(matches!(
            importing.key(key!(enter)),
            transfer::Outcome::Import
        ));
        let Ok(Imported::Team(imported, None)) = importing.import(&other) else {
            unreachable!("the team is imported")
        };
        assert_eq!(imported, team_id);
        // the team to choose with its picture
        let importing = Importing::new(&other, game, None).unwrap();
        assert!(matches!(
            importing.pictures(),
            [crate::ui::TeamPicture::Initials(_)]
        ));
        let Ok(Imported::Match(into, m, None)) = importing.import(&other) else {
            unreachable!("the match is imported")
        };
        assert_eq!((into, m), (team_id.clone(), match_id));
        assert_eq!(other.matches(team_id).unwrap().len(), 1);
        assert!(transfer::is_dvw("Partita.DVW"));
        assert!(!transfer::is_dvw("partita.zip"));
    }

    /// Two sides only, no "both": the home team new, B created with the
    /// players of the file, one match; Esc on team B goes back to team A.
    /// Then the visiting side into that team B: the same match, refused.
    #[test]
    fn the_other_side_after_is_the_same_match() {
        let s = strings(LanguageEnum::It);
        let dir = tempfile::tempdir().unwrap();
        let core = app(&dir);
        let mut dvw = screen(&core);
        assert!(matches!(
            &dvw.form.fields[0].value,
            form::Value::Choice { options, .. } if options.len() == 2
        ));
        dvw.key(s, key!(enter));
        dvw.key(s, key!(enter));
        new_team(&mut dvw);
        dvw.key(s, key!(enter));
        assert!(matches!(dvw.step, Step::Opponent(..)));
        assert!(matches!(dvw.key(s, BACK_KEY), Outcome::Stay));
        assert!(matches!(dvw.step, Step::NewTeam(_)));
        new_team(&mut dvw);
        dvw.key(s, key!(enter));
        // a new team with the players of the file: the last option
        assert_eq!(dvw.form.hidden, vec![OPPONENT_COUNTRY]);
        dvw.update(s, Message::Form(form::Message::Choose(0, 1)));
        // its country: the one of A, until another is written
        assert!(dvw.form.hidden.is_empty());
        assert_eq!(dvw.form.text(OPPONENT_COUNTRY), "Italia");
        let write = |dvw: &mut DvwScreen, country: &str| {
            let input = form::Message::Input(OPPONENT_COUNTRY, country.into());
            dvw.update(s, Message::Form(input));
        };
        write(&mut dvw, "Atlantis");
        dvw.key(s, key!(enter));
        assert!(matches!(dvw.step, Step::Opponent(..)));
        assert_eq!(dvw.form.told().as_deref(), Some(s.no_country_found));
        write(&mut dvw, "Slovenia");
        dvw.key(s, key!(enter));
        let Step::Ready(ready, _) = &dvw.step else {
            unreachable!("the import is checked: {:?}", dvw.form.told())
        };
        assert_eq!(
            ready_details(s, ready)[0],
            "Contro Visiting: giocatori nuovi 7"
        );
        dvw.key(s, key!(enter));
        assert!(matches!(dvw.step, Step::Done));
        let mut countries: Vec<_> = core
            .teams()
            .unwrap()
            .into_iter()
            .filter_map(|t| match t {
                scout4all_mobile::TeamListing::Team { id, name, .. } => {
                    Some((name, core.team(id).unwrap().form.country))
                }
                scout4all_mobile::TeamListing::Unreadable { .. } => None,
            })
            .collect();
        countries.sort_by(|a, b| a.0.cmp(&b.0));
        assert_eq!(
            countries,
            vec![
                ("Home".to_string(), CountryCode::known("IT")),
                ("Visiting".to_string(), CountryCode::known("SI")),
            ]
        );

        let mut dvw = screen(&core);
        dvw.update(s, Message::Form(form::Message::Choose(0, 1)));
        dvw.key(s, key!(enter));
        dvw.key(s, key!(enter));
        let Step::Team(similar) = &dvw.step else {
            unreachable!("the visiting team is like team B")
        };
        assert_eq!(similar.teams.len(), 1);
        dvw.key(s, key!(enter));
        assert!(matches!(dvw.step, Step::Done));
        assert_eq!(
            dvw.result,
            Some(TeamResult::Refused {
                team: "Visiting".into(),
                reason: "Home – Visiting è già salvata, giocata lo stesso giorno con gli \
                         stessi set: per importarla di nuovo, eliminala prima"
                    .into()
            })
        );
    }

    #[test]
    fn a_similar_team_says_why() {
        let s = crate::strings::strings(scout4all_core::shapes::enums::LanguageEnum::It);
        let team = |same_name, same_players| DvwSimilarTeam {
            id: "t".to_string(),
            name: "Cortona".to_string(),
            year: 2026,
            gender: Some("femminile".to_string()),
            classification: Some("regionale".to_string()),
            same_name,
            same_players,
            players: 12,
        };
        assert_eq!(
            similar_label(s, &team(true, 9)),
            "Cortona 2026 · femminile · regionale (stesso nome, 9 giocatori su 12 uguali)"
        );
        assert_eq!(
            similar_label(s, &team(true, 0)),
            "Cortona 2026 · femminile · regionale (stesso nome)"
        );
        let unknown = DvwSimilarTeam {
            gender: None,
            classification: None,
            ..team(false, 0)
        };
        assert_eq!(similar_label(s, &unknown), "Cortona 2026");
    }

    /// Two teams with the name of the file, of two levels: none chosen, the
    /// user has to; the gender of the file in a new team.
    #[test]
    fn two_teams_with_the_name_are_left_to_the_user() {
        let s = strings(LanguageEnum::It);
        let dir = tempfile::tempdir().unwrap();
        let core = app(&dir);
        use scout4all_core::shapes::enums::{GenderEnum, TeamClassificationEnum};
        for level in [
            TeamClassificationEnum::TopInternational,
            TeamClassificationEnum::Regional,
        ] {
            let form = scout4all_core::team_form::TeamForm {
                name: "Home".into(),
                classification: Some(level),
                gender: Some(GenderEnum::Women),
                country: CountryCode::known("IT"),
                year: "2014".into(),
            };
            core.save_team(None, form).unwrap();
        }
        let bytes = String::from_utf8_lossy(THREE_SETS)
            .replacen(";Test;", ";Serie B1 Femminile;", 1)
            .into_bytes();
        let open = || {
            let mut dvw = DvwScreen::new(
                core.clone(),
                s,
                "m.dvw".into(),
                Arc::new(bytes.clone()),
                None,
            )
            .unwrap();
            dvw.key(s, key!(enter));
            dvw.key(s, key!(enter));
            assert!(matches!(dvw.step, Step::Team(_)));
            dvw
        };
        let mut dvw = open();
        dvw.key(s, key!(enter));
        assert!(matches!(dvw.step, Step::Team(_)));
        assert_eq!(dvw.form.told().as_deref(), Some(s.dvw_choose_team));
        // the second one, after the empty option
        let Step::Team(similar) = &dvw.step else {
            unreachable!("still on the team")
        };
        let second = similar.teams[1].id.clone();
        dvw.update(s, Message::Form(form::Message::Choose(0, 2)));
        dvw.key(s, key!(enter));
        let Step::Opponent(_, choice) = &dvw.step else {
            unreachable!("team B to choose: {:?}", dvw.form.told())
        };
        assert_eq!(choice.team_id, Some(second));
        // a new team, the last option
        let mut dvw = open();
        dvw.update(s, Message::Form(form::Message::Choose(0, 3)));
        dvw.key(s, key!(enter));
        assert!(matches!(dvw.step, Step::NewTeam(_)));
        let gender = dvw.form.index(GENDER) - 1;
        assert_eq!(dvw.genders[gender].value, GenderEnum::Women);
    }
}
