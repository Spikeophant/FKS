//! What a new user meets first: a keyboard that Linux does not let the app open, and
//! the question before the first change to a keyboard.
use crate::writer::Order;
use crate::{App, BG, EDGE, ERROR, Keyboard, LILAC, MUTED, Message, ORCHID};
use crate::{card, heading, hint, panel, plain, primary};
use gk68::access;
use iced::widget::{center, column, container, opaque, row, text};
use iced::{Color, Element, Fill, Font, Task, clipboard};
use std::path::PathBuf;

#[derive(Clone, Debug)]
pub enum Edit {
    Allow,
    Ended(Result<(), String>),
    /// The commands for a terminal.
    Copy,
    /// These cannot be opened.
    Locked(Vec<Keyboard>),
    /// Nobody tested these versions yet, so they are only read.
    Untested(Vec<Keyboard>),
}

#[derive(Debug, Default)]
pub enum Setup {
    #[default]
    Idle,
    /// The desktop asks for the password.
    Asking,
    Failed(String),
    Done,
}

fn usb(keyboard: Keyboard) -> &'static gk68::Usb {
    match keyboard {
        Keyboard::Gk68 => &gk68::GK68,
        Keyboard::Gk64 => &gk68::semitek::SEMITEK,
        Keyboard::If68 => &gk68::if68::IF68.usb,
        Keyboard::Ut472 => &gk68::ut472::UT472.usb,
    }
}

/// Those that only an administrator may open. Only looks at the permissions.
pub fn locked(plugged: &[Keyboard]) -> Vec<Keyboard> {
    plugged
        .iter()
        .copied()
        .filter(|&keyboard| access::locked(usb(keyboard)))
        .collect()
}

/// Those that are only read, since nobody tested their version yet.
pub fn untested(plugged: &[Keyboard]) -> Vec<Keyboard> {
    plugged
        .iter()
        .copied()
        .filter(|&keyboard| gk68::boards::only_read(usb(keyboard)))
        .collect()
}

/// There once the user agreed to changes on this keyboard.
fn accepted_file(keyboard: Keyboard) -> std::io::Result<PathBuf> {
    let name = match keyboard {
        Keyboard::Gk68 => "gk68",
        Keyboard::If68 => "if68",
        Keyboard::Gk64 => "gk64",
        Keyboard::Ut472 => "ut472",
    };
    Ok(gk68::state_dir()?.join(format!("changes-accepted-{name}")))
}

pub fn accepted() -> Vec<Keyboard> {
    let there = |&keyboard: &Keyboard| accepted_file(keyboard).is_ok_and(|file| file.exists());
    Keyboard::ALL.into_iter().filter(there).collect()
}

impl App {
    /// Whether the keyboard on display cannot be opened.
    pub fn is_locked(&self) -> bool {
        self.plugged
            .first()
            .is_some_and(|keyboard| self.locked.contains(keyboard))
    }

    pub fn access(&mut self, edit: Edit) -> Task<Message> {
        match edit {
            Edit::Allow if matches!(self.setup, Setup::Asking) => (),
            Edit::Allow => {
                self.setup = Setup::Asking;
                // The dialog waits for the user, so not on a thread that others need.
                let (tell, told) = iced::futures::channel::oneshot::channel();
                return Task::future(async move {
                    std::thread::spawn(move || {
                        tell.send(access::install().map_err(|e| e.to_string()))
                    });
                    let result = told
                        .await
                        .unwrap_or_else(|_| Err("Asking for the password stopped early".into()));
                    Message::Access(Edit::Ended(result))
                });
            }
            Edit::Ended(Ok(())) => self.setup = Setup::Done,
            Edit::Ended(Err(e)) => self.setup = Setup::Failed(e),
            Edit::Copy => {
                self.copied = true;
                return clipboard::write(access::commands());
            }
            Edit::Untested(list) => self.untested = list,
            Edit::Locked(list) => {
                let opened = self.is_locked()
                    && self
                        .plugged
                        .first()
                        .is_some_and(|keyboard| !list.contains(keyboard));
                // Looked at again after the read that is about to fail. This comes every second.
                if opened && self.reading() {
                    return Task::none();
                }
                self.locked = list;
                if opened {
                    self.setup = Setup::Idle;
                    // Opening the window reads too.
                    if self.window.is_some() && self.job.is_none() {
                        return self.update(Message::Read);
                    }
                }
            }
        }
        Task::none()
    }

    /// The user agreed to what was asked before the first change.
    pub fn accept(&mut self) -> Task<Message> {
        let Some(order) = self.asked_write.take() else {
            return Task::none();
        };
        let keyboard = order.kind().keyboard();
        self.accepted.push(keyboard);
        // In a task, so tests leave no file. If it fails, they are asked once more.
        let remember = async move { _ = accepted_file(keyboard).and_then(std::fs::File::create) };
        Task::batch([
            Task::perform(remember, |()| Message::Nothing),
            self.write(order),
        ])
    }
}

/// In place of the keyboard, while it cannot be opened.
pub fn view(app: &App) -> Element<'_, Message> {
    let who = if access::by_seat() {
        "whoever is logged in at this computer"
    } else {
        "your user account"
    };
    let mut ask = column![
        heading(format!("Allow access to the {}", app.keyboard.name())),
        text(format!(
            "Linux lets only administrators change this keyboard. The app can add a rule that lets {who} open the \
             keyboards it supports, and no other devices. This is needed once, with an administrator's password. \
             Your system asks for it, and the app never sees it."
        ))
        .size(14),
    ];
    ask = match &app.setup {
        Setup::Asking => ask.push(text("Waiting for the password...").size(14).color(LILAC)),
        Setup::Done => ask.push(
            text("The rule is in place. If this does not go away in a few seconds, unplug the keyboard and plug it in again.")
                .size(14)
                .color(LILAC),
        ),
        Setup::Idle => ask.push(row![primary("Allow access", Message::Access(Edit::Allow))]),
        Setup::Failed(e) => ask
            .push(text(e.as_str()).size(14).color(ERROR))
            .push(row![primary("Try again", Message::Access(Edit::Allow))]),
    };
    let commands = container(text(access::commands()).size(12).font(Font::MONOSPACE))
        .padding(12)
        .width(Fill)
        .style(|_| panel(BG));
    let terminal = column![
        heading("Or do it in a terminal"),
        commands,
        row![plain(
            if app.copied { "Copied" } else { "Copy" },
            Some(Message::Access(Edit::Copy))
        )],
        text(format!(
            "To take the access back, delete {} and restart.",
            access::PATH
        ))
        .size(13)
        .color(MUTED),
    ];
    iced::widget::scrollable(column![card(ask), card(terminal)].spacing(18)).into()
}

/// Over the page, before the first change to a keyboard.
pub fn question(app: &App) -> Option<Element<'_, Message>> {
    let order: &Order = app.asked_write.as_ref()?;
    let keyboard = order.kind().keyboard();
    let undo = match keyboard {
        Keyboard::Gk64 => {
            "What is on its layer 3 now cannot be read, so there is no backup of it. If another program stored \
             something there, it is lost. The app only keeps what it stored itself."
        }
        _ => {
            "Before each change the app saves the old settings to a file, and afterwards it reads back what the \
             keyboard holds. Leave the keyboard plugged in, and do not type on it, until a change is done."
        }
    };
    let window = container(
        column![
            heading(format!("Before the first change to your {}", keyboard.name())),
            text(
                "This app does not come from the maker of the keyboard. It was tested on one keyboard of this \
                 model, and yours may behave differently. Changes go into the keyboard's own memory. In the worst \
                 case it stops working, and nobody can promise a way back."
            )
            .size(14),
            text(undo).size(14).color(ORCHID),
            hint("You are asked once for each model."),
            row![primary("I understand, change it", Message::Accept), plain("Cancel", Some(Message::Decline))].spacing(10),
        ]
        .spacing(14),
    )
    .padding(24)
    .max_width(520)
    .style(|_| panel(EDGE));
    let shade = Color { a: 0.75, ..BG };
    Some(opaque(
        center(window).style(move |_| container::background(shade)),
    ))
}
