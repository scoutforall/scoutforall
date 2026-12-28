//! The sanction panel of the scouting, in place of the choices: the team,
//! the card with what it does, who got it. By keys (F5 the team, 1 or 2
//! the card (1 to 4), then the shirt number, `s` the staff, Enter not told;
//! Esc a step back) or by the mouse. A player expelled or disqualified who
//! leaves a place takes one more step: who comes in, by the shirt number
//! (Enter for no libero, or to go on with the second one).

use {
    crate::{
        keymap,
        strings::Strings,
        theme::{Colors, SIZE_BODY, SIZE_SMALL},
        ui,
    },
    iced::{
        Alignment, Color, Element, Length, Padding,
        widget::{Column, container, row, space, text},
    },
    scout4all_core::{
        scouting::{ScoutingError, SendOffKind},
        shapes::enums::CardEnum,
    },
    scout4all_keys::{
        BACK_KEY, KeyCombination, SWAP_SIDE_KEY, key,
        shirt::{self, Pick},
    },
    scout4all_mobile::{SanctionPlayerRow, SanctionTeam, SanctionedTo, SendOffRow},
};

const YELLOW_KEY: u8 = 1;
const RED_KEY: u8 = 2;
const EXPULSION_KEY: u8 = 3;
const DISQUALIFICATION_KEY: u8 = 4;
const STAFF_KEY: KeyCombination = key!(s);

#[derive(Debug, Clone)]
pub enum Message {
    Team(bool),
    Card(CardEnum),
    To(SanctionedTo),
    /// who takes the place of the player sent off, none for no libero (or
    /// for the second one, who takes over by themselves)
    ComesIn(Option<String>),
}

/// What a message or a key leads to.
pub enum Step {
    Stay,
    Close,
    Give(bool, CardEnum, SanctionedTo, Option<String>),
    /// what sending the player off takes, to be told with `takes`
    Ask(bool, String),
    Error(ScoutingError),
}

fn small<'a>(t: String, c: Colors) -> iced::widget::Text<'a> {
    text(t).size(SIZE_SMALL).color(c.muted)
}

pub struct SanctionPanel {
    teams: Vec<SanctionTeam>,
    side_b: bool,
    card: Option<CardEnum>,
    /// the digits of the shirt number typed so far
    typed: String,
    /// the player sent off who leaves a place, and who can take it
    leaving: Option<(SanctionPlayerRow, SendOffRow)>,
}

impl SanctionPanel {
    /// None where no card can be given now: the ball is in play.
    pub fn open(teams: Vec<SanctionTeam>, side_b: bool) -> Option<Self> {
        teams.iter().any(|t| !t.cards.is_empty()).then(|| Self {
            teams,
            side_b,
            card: None,
            typed: String::new(),
            leaving: None,
        })
    }

    fn team(&self) -> Option<&SanctionTeam> {
        self.teams.iter().find(|t| t.side_b == self.side_b)
    }

    fn can(&self, card: CardEnum) -> bool {
        self.team().is_some_and(|t| t.cards.contains(&card))
    }

    fn sends_off(&self) -> bool {
        matches!(
            self.card,
            Some(CardEnum::Expulsion | CardEnum::Disqualification)
        )
    }

    /// Who the card can be given to: the team, only for one without players
    /// when it sends off; a player not sent off yet.
    fn can_go_to(&self, to: &SanctionedTo) -> bool {
        let players = self
            .team()
            .map(|t| t.players.as_slice())
            .unwrap_or_default();
        match to {
            SanctionedTo::Team => !self.sends_off() || players.is_empty(),
            SanctionedTo::Player { id } => {
                players.iter().any(|p| p.id == *id && p.sent_off.is_none())
            }
            SanctionedTo::Staff => true,
        }
    }

    /// The answer to `Step::Ask`: gives the card, or goes on to who comes
    /// in.
    pub fn takes(&mut self, player: &str, takes: SendOffRow) -> Step {
        let leaving = self
            .team()
            .and_then(|t| t.players.iter().find(|p| p.id == player))
            .cloned();
        match (self.card, leaving, takes.kind) {
            (Some(card), _, SendOffKind::Nothing) => Step::Give(
                self.side_b,
                card,
                SanctionedTo::Player {
                    id: player.to_string(),
                },
                None,
            ),
            (Some(_), Some(leaving), _) => {
                self.leaving = Some((leaving, takes));
                Step::Stay
            }
            _ => Step::Stay,
        }
    }

    pub fn update(&mut self, message: Message) -> Step {
        self.typed.clear();
        match message {
            Message::Team(side_b) => {
                self.side_b = side_b;
                self.card = None;
                self.leaving = None;
                Step::Stay
            }
            Message::Card(card) => {
                self.card = Some(card).filter(|c| self.can(*c));
                Step::Stay
            }
            Message::To(to) => match (self.card, self.can_go_to(&to), to) {
                (Some(_), true, SanctionedTo::Player { id }) if self.sends_off() => {
                    Step::Ask(self.side_b, id)
                }
                (Some(card), true, to) => Step::Give(self.side_b, card, to, None),
                _ => Step::Stay,
            },
            Message::ComesIn(replacement) => match (self.card, &self.leaving) {
                (Some(card), Some((leaving, _))) => Step::Give(
                    self.side_b,
                    card,
                    SanctionedTo::Player {
                        id: leaving.id.clone(),
                    },
                    replacement,
                ),
                _ => Step::Stay,
            },
        }
    }

    pub fn key(&mut self, ck: KeyCombination) -> Step {
        if ck == BACK_KEY && self.leaving.is_some() && self.typed.is_empty() {
            self.leaving = None;
            return Step::Stay;
        }
        if ck == BACK_KEY {
            // the digits typed first, then the card, then the panel
            return match (self.typed.is_empty(), self.card.take()) {
                (false, card) => {
                    self.card = card;
                    self.typed.clear();
                    Step::Stay
                }
                (true, Some(_)) => Step::Stay,
                (true, None) => Step::Close,
            };
        }
        if ck == SWAP_SIDE_KEY {
            return self.update(Message::Team(!self.side_b));
        }
        if self.leaving.is_some() {
            return self.comes_in_key(ck);
        }
        match self.card {
            None => match keymap::digit(&ck) {
                Some(YELLOW_KEY) => self.update(Message::Card(CardEnum::Yellow)),
                Some(RED_KEY) => self.update(Message::Card(CardEnum::Red)),
                Some(EXPULSION_KEY) => self.update(Message::Card(CardEnum::Expulsion)),
                Some(DISQUALIFICATION_KEY) => {
                    self.update(Message::Card(CardEnum::Disqualification))
                }
                _ => Step::Stay,
            },
            Some(_) => self.who_key(ck),
        }
    }

    fn who_key(&mut self, ck: KeyCombination) -> Step {
        if ck == STAFF_KEY {
            return self.update(Message::To(SanctionedTo::Staff));
        }
        if ck == key!(enter) && self.typed.is_empty() {
            return self.update(Message::To(SanctionedTo::Team));
        }
        let players = self.team().map(|t| t.players.clone()).unwrap_or_default();
        match self.shirt(ck, &players) {
            Ok(Some(id)) => self.update(Message::To(SanctionedTo::Player { id })),
            Ok(None) => Step::Stay,
            Err(e) => Step::Error(e),
        }
    }

    fn comes_in_key(&mut self, ck: KeyCombination) -> Step {
        let Some((_, takes)) = self.leaving.clone() else {
            return Step::Stay;
        };
        let enter = ck == key!(enter) && self.typed.is_empty();
        match takes.kind {
            SendOffKind::NewLibero | SendOffKind::SecondLibero if enter => {
                self.update(Message::ComesIn(None))
            }
            SendOffKind::Substitution | SendOffKind::Exceptional | SendOffKind::NewLibero => {
                match self.shirt(ck, &takes.players) {
                    Ok(Some(id)) => self.update(Message::ComesIn(Some(id))),
                    Ok(None) => Step::Stay,
                    Err(e) => Step::Error(e),
                }
            }
            SendOffKind::Incomplete if enter => self.update(Message::ComesIn(None)),
            SendOffKind::SecondLibero | SendOffKind::Nothing | SendOffKind::Incomplete => {
                Step::Stay
            }
        }
    }

    /// A digit, Enter or Backspace on the shirt numbers of `players`: the
    /// id of the one chosen, none while waiting for more.
    fn shirt(
        &mut self,
        ck: KeyCombination,
        players: &[SanctionPlayerRow],
    ) -> Result<Option<String>, ScoutingError> {
        let numbers: Vec<u8> = players.iter().map(|p| p.number).collect();
        let digit = keymap::digit(&ck);
        let typed = digit.map_or_else(|| self.typed.clone(), |d| format!("{}{d}", self.typed));
        let pick = match digit {
            Some(_) => shirt::after_digit(&numbers, &typed),
            None if ck == key!(enter) => shirt::after_enter(&numbers, &typed),
            None if ck == key!(backspace) => {
                self.typed.pop();
                return Ok(None);
            }
            None => return Ok(None),
        };
        match pick {
            Pick::Chosen(place) => {
                self.typed.clear();
                Ok(players.get(place).map(|p| p.id.clone()))
            }
            Pick::Waiting => {
                self.typed = typed;
                Ok(None)
            }
            Pick::Nobody => {
                self.typed.clear();
                Err(ScoutingError::InvalidPlayerSelection)
            }
        }
    }

    pub fn view<'a>(&self, s: &'static Strings, c: Colors) -> Element<'a, Message> {
        let choice = |key: Option<String>, label: Element<'a, Message>, chosen, message| {
            ui::choice(key, label, chosen, Some(message), c)
        };
        if let Some((leaving, takes)) = &self.leaving {
            return self.comes_in_view(leaving, takes, s, c);
        }
        let mut list = Column::new().spacing(2);
        list = list.push(ui::section(s.sanction, c));
        list = list.push(
            row(self.teams.iter().map(|t| {
                ui::pill(
                    &t.name,
                    t.side_b == self.side_b,
                    Some(Message::Team(t.side_b)),
                    c,
                )
            }))
            .push(ui::keycap(&keymap::label(&SWAP_SIDE_KEY, s), c))
            .spacing(6)
            .align_y(Alignment::Center)
            .wrap(),
        );
        list = list.push(space::vertical().height(8));
        let opponent = self
            .teams
            .iter()
            .find(|t| t.side_b != self.side_b)
            .map(|t| t.name.clone())
            .unwrap_or_default();
        for (key, card, name, says, shown) in [
            (
                YELLOW_KEY,
                CardEnum::Yellow,
                s.yellow_card,
                s.yellow_card_says.to_string(),
                &[(YELLOW, 0.0)][..],
            ),
            (
                RED_KEY,
                CardEnum::Red,
                s.red_card,
                s.red_card_says.replacen("{}", &opponent, 1),
                &[(RED, 0.0)][..],
            ),
            // together in one hand, or apart in two
            (
                EXPULSION_KEY,
                CardEnum::Expulsion,
                s.expulsion,
                s.expulsion_says.to_string(),
                &[(YELLOW, 0.0), (RED, 0.0)][..],
            ),
            (
                DISQUALIFICATION_KEY,
                CardEnum::Disqualification,
                s.disqualification,
                s.disqualification_says.to_string(),
                &[(YELLOW, 0.0), (RED, 6.0)][..],
            ),
        ] {
            if !self.can(card) {
                continue;
            }
            let shapes = row(shown.iter().map(|&(tint, gap)| {
                container(shape(tint))
                    .padding(Padding::ZERO.left(gap))
                    .into()
            }));
            let label = row![
                container(shapes).width(Length::Fixed(30.0)),
                Column::new()
                    .push(ui::body(name))
                    .push(small(says, c))
                    .width(Length::Fill)
            ]
            .spacing(10)
            .align_y(Alignment::Center);
            list = list.push(choice(
                Some(key.to_string()),
                label.into(),
                self.card == Some(card),
                Message::Card(card),
            ));
        }
        if self.card.is_none() {
            return list.into();
        }
        list = list.push(space::vertical().height(8));
        list = list.push(ui::section(
            match self.sends_off() {
                true => s.sanction_who_told,
                false => s.sanction_who,
            },
            c,
        ));
        if !self.typed.is_empty() {
            list = list.push(
                text(format!("{}: {}…", s.number, self.typed))
                    .size(SIZE_BODY)
                    .color(c.accent),
            );
        } else {
            if self.can_go_to(&SanctionedTo::Team) {
                list = list.push(choice(
                    Some(keymap::label(&key!(enter), s)),
                    ui::body(s.sanction_not_told).into(),
                    false,
                    Message::To(SanctionedTo::Team),
                ));
            }
            list = list.push(choice(
                Some(keymap::label(&STAFF_KEY, s)),
                ui::body(s.sanction_staff).into(),
                false,
                Message::To(SanctionedTo::Staff),
            ));
        }
        let players = self
            .team()
            .map(|t| t.players.as_slice())
            .unwrap_or_default();
        for (on_court, title) in [(true, s.sanction_on_court), (false, s.sanction_bench)] {
            let mut offered = players
                .iter()
                .filter(|p| p.on_court == on_court)
                .filter(|p| self.typed.is_empty() || shirt::matches(p.number, &self.typed))
                .peekable();
            if offered.peek().is_none() {
                continue;
            }
            list = list.push(container(small(title.to_string(), c)).padding(Padding::from([4, 6])));
            for p in offered {
                list = list.push(match p.sent_off {
                    None => choice(
                        Some(p.number.to_string()),
                        ui::body(p.name.clone()).into(),
                        false,
                        Message::To(SanctionedTo::Player { id: p.id.clone() }),
                    ),
                    // greyed, with why, and not chosen
                    Some(card) => {
                        let why = match card {
                            CardEnum::Disqualification => s.disqualification,
                            CardEnum::Expulsion | CardEnum::Yellow | CardEnum::Red => s.expulsion,
                        };
                        ui::choice(
                            Some(p.number.to_string()),
                            small(format!("{} · {why}", p.name), c),
                            false,
                            None,
                            c,
                        )
                    }
                });
            }
        }
        list.into()
    }

    fn comes_in_view<'a>(
        &self,
        leaving: &SanctionPlayerRow,
        takes: &SendOffRow,
        s: &'static Strings,
        c: Colors,
    ) -> Element<'a, Message> {
        let card = match self.card {
            Some(CardEnum::Disqualification) => s.disqualification,
            _ => s.expulsion,
        };
        let mut list = Column::new().spacing(2);
        list = list.push(ui::section(
            &format!("{card} · {} {}", leaving.number, leaving.name),
            c,
        ));
        let second = takes
            .players
            .first()
            .map(|p| format!("{} {}", p.number, p.name))
            .unwrap_or_default();
        let title = match takes.kind {
            SendOffKind::Substitution => s.sanction_substitution.to_string(),
            SendOffKind::Exceptional => s.sanction_exceptional.to_string(),
            SendOffKind::NewLibero => s.sanction_new_libero.to_string(),
            SendOffKind::SecondLibero => s.sanction_second_libero.replacen("{}", &second, 1),
            // the other team, and the score giving it the set
            SendOffKind::Incomplete => {
                let other = self
                    .teams
                    .iter()
                    .find(|t| t.side_b != self.side_b)
                    .map(|t| t.name.as_str())
                    .unwrap_or_default();
                let ends = takes
                    .set_ends
                    .map(|e| format!("{}-{}", e.winner, e.loser))
                    .unwrap_or_default();
                s.sanction_incomplete
                    .replacen("{}", other, 1)
                    .replacen("{}", &ends, 1)
            }
            SendOffKind::Nothing => String::new(),
        };
        list = list.push(container(ui::body(title)).padding(Padding::from([4, 6])));
        if takes.kind == SendOffKind::Exceptional {
            list = list.push(
                container(small(s.sanction_exceptional_says.to_string(), c))
                    .padding(Padding::from([0, 6])),
            );
        }
        if !self.typed.is_empty() {
            list = list.push(
                text(format!("{}: {}…", s.number, self.typed))
                    .size(SIZE_BODY)
                    .color(c.accent),
            );
        }
        let enter = Some(keymap::label(&key!(enter), s));
        match takes.kind {
            SendOffKind::SecondLibero => {
                list = list.push(ui::choice(
                    enter.clone(),
                    ui::body(s.sanction_give),
                    false,
                    Some(Message::ComesIn(None)),
                    c,
                ));
            }
            SendOffKind::Substitution | SendOffKind::Exceptional | SendOffKind::NewLibero => {
                for p in takes
                    .players
                    .iter()
                    .filter(|p| self.typed.is_empty() || shirt::matches(p.number, &self.typed))
                {
                    list = list.push(ui::choice(
                        Some(p.number.to_string()),
                        ui::body(p.name.clone()),
                        false,
                        Some(Message::ComesIn(Some(p.id.clone()))),
                        c,
                    ));
                }
            }
            SendOffKind::Incomplete => {
                list = list.push(ui::choice(
                    enter.clone(),
                    ui::body(s.sanction_close_set),
                    false,
                    Some(Message::ComesIn(None)),
                    c,
                ));
            }
            SendOffKind::Nothing => {}
        }
        if takes.kind == SendOffKind::NewLibero && self.typed.is_empty() {
            list = list.push(ui::choice(
                enter,
                ui::body(s.sanction_no_libero),
                false,
                Some(Message::ComesIn(None)),
                c,
            ));
        }
        list.into()
    }
}

const YELLOW: Color = Color::from_rgb8(0xF5, 0xC5, 0x18);
const RED: Color = Color::from_rgb8(0xD3, 0x2F, 0x2F);

/// A card, as the referee shows it.
fn shape<'a>(tint: Color) -> Element<'a, Message> {
    container(space::horizontal())
        .width(Length::Fixed(12.0))
        .height(Length::Fixed(18.0))
        .style(move |_| container::Style {
            background: Some(tint.into()),
            border: iced::Border {
                radius: 2.0.into(),
                ..iced::Border::default()
            },
            ..container::Style::default()
        })
        .into()
}
