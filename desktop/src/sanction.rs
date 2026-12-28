//! The sanction panel of the scouting, in place of the choices: the team,
//! the card with what it does, who got it. By keys (F5 the team, 1 or 2
//! the card, then the shirt number, `s` the staff, Enter not told; Esc a
//! step back) or by the mouse.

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
    scout4all_core::{scouting::ScoutingError, shapes::enums::CardEnum},
    scout4all_keys::{
        BACK_KEY, KeyCombination, SWAP_SIDE_KEY, key,
        shirt::{self, Pick},
    },
    scout4all_mobile::{SanctionTeam, SanctionedTo},
};

const YELLOW_KEY: u8 = 1;
const RED_KEY: u8 = 2;
const STAFF_KEY: KeyCombination = key!(s);

#[derive(Debug, Clone)]
pub enum Message {
    Team(bool),
    Card(CardEnum),
    To(SanctionedTo),
}

/// What a message or a key leads to.
pub enum Step {
    Stay,
    Close,
    Give(bool, CardEnum, SanctionedTo),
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
}

impl SanctionPanel {
    /// None where no card can be given now: the ball is in play.
    pub fn open(teams: Vec<SanctionTeam>, side_b: bool) -> Option<Self> {
        teams.iter().any(|t| !t.cards.is_empty()).then(|| Self {
            teams,
            side_b,
            card: None,
            typed: String::new(),
        })
    }

    fn team(&self) -> Option<&SanctionTeam> {
        self.teams.iter().find(|t| t.side_b == self.side_b)
    }

    fn can(&self, card: CardEnum) -> bool {
        self.team().is_some_and(|t| t.cards.contains(&card))
    }

    pub fn update(&mut self, message: Message) -> Step {
        self.typed.clear();
        match message {
            Message::Team(side_b) => {
                self.side_b = side_b;
                self.card = None;
                Step::Stay
            }
            Message::Card(card) => {
                self.card = Some(card).filter(|c| self.can(*c));
                Step::Stay
            }
            Message::To(to) => match self.card {
                Some(card) => Step::Give(self.side_b, card, to),
                None => Step::Stay,
            },
        }
    }

    pub fn key(&mut self, ck: KeyCombination) -> Step {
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
        match self.card {
            None => match keymap::digit(&ck) {
                Some(YELLOW_KEY) => self.update(Message::Card(CardEnum::Yellow)),
                Some(RED_KEY) => self.update(Message::Card(CardEnum::Red)),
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
        let numbers: Vec<u8> = players.iter().map(|p| p.number).collect();
        let digit = keymap::digit(&ck);
        let typed = digit.map_or_else(|| self.typed.clone(), |d| format!("{}{d}", self.typed));
        let pick = match digit {
            Some(_) => shirt::after_digit(&numbers, &typed),
            None if ck == key!(enter) => shirt::after_enter(&numbers, &typed),
            None if ck == key!(backspace) => {
                self.typed.pop();
                return Step::Stay;
            }
            None => return Step::Stay,
        };
        match pick {
            Pick::Chosen(place) => match players.get(place) {
                Some(p) => self.update(Message::To(SanctionedTo::Player { id: p.id.clone() })),
                None => Step::Stay,
            },
            Pick::Waiting => {
                self.typed = typed;
                Step::Stay
            }
            Pick::Nobody => {
                self.typed.clear();
                Step::Error(ScoutingError::InvalidPlayerSelection)
            }
        }
    }

    pub fn view<'a>(&self, s: &'static Strings, c: Colors) -> Element<'a, Message> {
        let choice = |key: Option<String>, label: Element<'a, Message>, chosen, message| {
            ui::choice(key, label, chosen, Some(message), c)
        };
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
        for (key, card, name, says, tint) in [
            (
                YELLOW_KEY,
                CardEnum::Yellow,
                s.yellow_card,
                s.yellow_card_says.to_string(),
                Color::from_rgb8(0xF5, 0xC5, 0x18),
            ),
            (
                RED_KEY,
                CardEnum::Red,
                s.red_card,
                s.red_card_says.replacen("{}", &opponent, 1),
                Color::from_rgb8(0xD3, 0x2F, 0x2F),
            ),
        ] {
            if !self.can(card) {
                continue;
            }
            let shape = container(space::horizontal())
                .width(Length::Fixed(14.0))
                .height(Length::Fixed(20.0))
                .style(move |_| container::Style {
                    background: Some(tint.into()),
                    border: iced::Border {
                        radius: 2.0.into(),
                        ..iced::Border::default()
                    },
                    ..container::Style::default()
                });
            let label = row![
                shape,
                Column::new().push(ui::body(name)).push(small(says, c))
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
        list = list.push(ui::section(s.sanction_who, c));
        if !self.typed.is_empty() {
            list = list.push(
                text(format!("{}: {}…", s.number, self.typed))
                    .size(SIZE_BODY)
                    .color(c.accent),
            );
        } else {
            list = list.push(choice(
                Some(keymap::label(&key!(enter), s)),
                ui::body(s.sanction_not_told).into(),
                false,
                Message::To(SanctionedTo::Team),
            ));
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
                list = list.push(choice(
                    Some(p.number.to_string()),
                    ui::body(p.name.clone()).into(),
                    false,
                    Message::To(SanctionedTo::Player { id: p.id.clone() }),
                ));
            }
        }
        list.into()
    }
}
