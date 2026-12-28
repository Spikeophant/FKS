//! Reports of keyboards that the app does not support. The user sees all of a report,
//! and sends it on GitHub. The app itself sends it nowhere.
use crate::{App, BG, ERROR, LILAC, MUTED, Message, ORCHID, SUCCESS};
use crate::{card, chip_button, heading, hint, panel, plain, primary};
use gk68::report::{self, Board};
use iced::widget::{column, container, row, scrollable, text};
use iced::{Center, Element, Fill, Font, Task, clipboard};
use std::process::{Command, Stdio};

const NEW: &str = concat!(env!("CARGO_PKG_REPOSITORY"), "/issues/new");
/// GitHub refuses longer addresses.
const LONGEST: usize = 7000;

#[derive(Clone, Debug)]
pub enum Edit {
    Open,
    Close,
    /// What is plugged in, every second.
    Seen(Vec<Board>),
    Pick(Board),
    /// Shows what asking the keyboard means.
    Ask,
    NotNow,
    Agree,
    Answered(Box<Board>, Result<String, String>),
    Copy,
    CopyCommand,
    Send,
    Opened(Result<(), String>),
}

#[derive(Default)]
pub struct Report {
    pub open: bool,
    boards: Vec<Board>,
    picked: Option<Board>,
    /// Waits for a yes.
    asked: bool,
    asking: bool,
    /// Only for the picked one.
    answer: Option<Result<String, String>>,
    copied: bool,
    problem: Option<String>,
}

impl Report {
    /// The first unsupported one that looks like one of ours.
    pub fn lookalike(&self) -> Option<&Board> {
        self.boards.iter().find(|board| board.resembles().is_some())
    }

    fn pick(&mut self, board: Option<Board>) {
        self.picked = board;
        self.answer = None;
        (self.asked, self.asking, self.copied) = (false, false, false);
        self.problem = None;
    }

    fn text(&self) -> Option<String> {
        self.picked
            .as_ref()
            .map(|board| board.text(self.answer.as_ref()))
    }

    pub fn update(&mut self, edit: Edit) -> Task<Message> {
        if !matches!(edit, Edit::Seen(_)) {
            self.copied = false;
        }
        match edit {
            Edit::Open => {
                self.open = true;
                let first = self.lookalike().cloned();
                // With only one there is nothing to choose.
                self.pick(first.or_else(|| {
                    self.boards
                        .first()
                        .filter(|_| self.boards.len() == 1)
                        .cloned()
                }));
            }
            Edit::Close => {
                self.open = false;
                self.pick(None);
            }
            Edit::Seen(boards) => {
                self.boards = boards;
                if self
                    .picked
                    .as_ref()
                    .is_some_and(|picked| !self.boards.contains(picked))
                {
                    self.pick(None);
                }
            }
            Edit::Pick(board) => self.pick(Some(board)),
            Edit::Ask => self.asked = true,
            Edit::NotNow => self.asked = false,
            Edit::Agree => {
                // One yes is for one try.
                if !std::mem::take(&mut self.asked) || self.asking {
                    return Task::none();
                }
                let Some(board) = self.picked.clone().filter(Board::askable) else {
                    return Task::none();
                };
                self.asking = true;
                // In a task, so tests never reach a keyboard.
                return Task::perform(
                    async move {
                        let answer = report::ask(&board).map_err(|e| e.to_string());
                        (Box::new(board), answer)
                    },
                    |(board, answer)| Message::Report(Edit::Answered(board, answer)),
                );
            }
            Edit::Answered(board, answer) => {
                if self.asking && self.picked.as_ref() == Some(&*board) {
                    self.asking = false;
                    self.answer = Some(answer);
                }
            }
            Edit::Copy => {
                self.copied = true;
                return self.text().map_or(Task::none(), clipboard::write);
            }
            Edit::CopyCommand => {
                return self
                    .picked
                    .as_ref()
                    .and_then(Board::command)
                    .map_or(Task::none(), clipboard::write);
            }
            Edit::Send => {
                let (Some(board), Some(text)) = (&self.picked, self.text()) else {
                    return Task::none();
                };
                let (address, whole) = address(&board.name(), &text);
                self.problem = (!whole).then(|| {
                    "The report is too long for a link. Copy it and paste it into the form.".into()
                });
                return Task::perform(async move { browse(&address) }, |result| {
                    Message::Report(Edit::Opened(result))
                });
            }
            Edit::Opened(Ok(())) => (),
            Edit::Opened(Err(e)) => self.problem = Some(e),
        }
        Task::none()
    }
}

fn encode(text: &str) -> String {
    let plain = |b: u8| b.is_ascii_alphanumeric() || b"-_.~".contains(&b);
    text.bytes()
        .map(|b| {
            if plain(b) {
                char::from(b).to_string()
            } else {
                format!("%{b:02X}")
            }
        })
        .collect()
}

/// The form with the report filled in, and whether it fit.
fn address(name: &str, text: &str) -> (String, bool) {
    let form = format!(
        "{NEW}?template=keyboard.yml&title={}",
        encode(&format!("Keyboard: {name}"))
    );
    let full = format!("{form}&report={}", encode(text));
    if full.len() <= LONGEST {
        (full, true)
    } else {
        (form, false)
    }
}

/// Opens the browser of the user.
fn browse(address: &str) -> Result<(), String> {
    let failed = || {
        format!(
            "The browser could not be opened. Copy the report, and paste it into a new issue at {NEW}/choose"
        )
    };
    let mut child = Command::new("xdg-open")
        .arg(address)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .map_err(|_| failed())?;
    // Some wait until the browser is closed, so only a quick failure is told.
    for _ in 0..20 {
        match child.try_wait() {
            Ok(Some(status)) => {
                return if status.success() {
                    Ok(())
                } else {
                    Err(failed())
                };
            }
            Ok(None) => std::thread::sleep(std::time::Duration::from_millis(100)),
            Err(_) => return Err(failed()),
        }
    }
    std::thread::spawn(move || child.wait());
    Ok(())
}

/// A line on other pages, when it may help.
pub fn offer(app: &App, failed: bool) -> Option<Element<'_, Message>> {
    let words = match app.report.lookalike() {
        Some(board) => format!(
            "{} is not supported yet, but it looks like a {}, which the app knows.",
            board.name(),
            board.resembles().unwrap_or_default()
        ),
        None if app.plugged.is_empty() => "Is your keyboard plugged in, but not found?".into(),
        None if failed => {
            "Does it still not work after reading again? Yours may be another version.".into()
        }
        None => return None,
    };
    let button = plain("Report a keyboard", Some(Message::Report(Edit::Open)));
    Some(
        row![text(words).size(13).color(MUTED), button]
            .spacing(12)
            .align_y(Center)
            .into(),
    )
}

pub fn view(app: &App) -> Element<'_, Message> {
    let state = &app.report;
    let mut pick = column![
        heading("Report a keyboard"),
        text(
            "This helps to add support for a keyboard, or for another version of a supported one. Plug it in by \
             USB and choose it here."
        )
        .size(14),
    ];
    if state.boards.is_empty() {
        pick = pick.push(hint("No keyboard is plugged in by USB."));
    }
    for board in &state.boards {
        let note = match (board.supported(), board.resembles()) {
            (Some(_), _) if board.untested() => "Only read until it is tested".to_string(),
            (Some(_), _) => "Supported".into(),
            (_, Some(family)) => format!("Looks like: {family}"),
            _ => "Not supported".into(),
        };
        pick = pick.push(
            row![
                chip_button(
                    board.name(),
                    state.picked.as_ref() == Some(board),
                    Message::Report(Edit::Pick(board.clone()))
                ),
                text(note).size(13).color(MUTED),
            ]
            .spacing(12)
            .align_y(Center),
        );
    }
    let mut page = column![card(
        pick.push(row![plain("Close", Some(Message::Report(Edit::Close)))])
    )]
    .spacing(18);
    let Some((board, report)) = state.picked.as_ref().zip(state.text()) else {
        return scrollable(page).into();
    };
    if board.askable() {
        page = page.push(card(question(state, board)));
    }
    let shown = container(text(report).size(12).font(Font::MONOSPACE))
        .padding(12)
        .width(Fill)
        .style(|_| panel(BG));
    let mut send = column![
        heading("This is all of the report"),
        shown,
        hint(
            "It has no serial number, keys or macros. The button opens a form on GitHub in your browser, with this \
             text in the address. You can change it there, and it is public once you submit it. That needs a \
             GitHub account."
        ),
        row![
            primary("Open the form on GitHub", Message::Report(Edit::Send)),
            plain(
                if state.copied {
                    "Copied"
                } else {
                    "Copy the report"
                },
                Some(Message::Report(Edit::Copy))
            ),
        ]
        .spacing(10)
        .align_y(Center),
    ];
    if let Some(problem) = &state.problem {
        send = send.push(text(problem).size(13).color(ERROR));
    }
    scrollable(page.push(card(send))).into()
}

/// Whether to ask the keyboard itself.
fn question<'a>(state: &'a Report, board: &'a Board) -> iced::widget::Column<'a, Message> {
    let family = board.resembles().unwrap_or_default();
    let out = column![heading("Model and firmware (optional)")];
    match &state.answer {
        Some(Ok(said)) => {
            return out.push(text(format!("It answered: {said}")).size(14).color(SUCCESS));
        }
        Some(Err(e)) => {
            return out.push(
                text(format!(
                    "No usable answer: {e}. Nothing more is sent to it."
                ))
                .size(14)
                .color(ORCHID),
            );
        }
        None if state.asking => {
            return out.push(text("Asking the keyboard...").size(14).color(LILAC));
        }
        None => (),
    }
    let out = out.push(
        text(format!(
            "The rest comes from what Linux knows. The app can also ask the keyboard for its model and firmware \
             numbers, which helps most. It would ask the way it asks a {family}."
        ))
        .size(14),
    );
    if board.locked()
        && let Some(command) = board.command()
    {
        return out
            .push(hint("Linux does not let the app open it. This command allows it until the keyboard is unplugged."))
            .push(
                row![
                    text(command).size(12).font(Font::MONOSPACE),
                    plain("Copy command", Some(Message::Report(Edit::CopyCommand))),
                ]
                .spacing(12)
                .align_y(Center),
            );
    }
    if !state.asked {
        return out.push(row![plain(
            "Ask the keyboard",
            Some(Message::Report(Edit::Ask))
        )]);
    }
    out.push(
        text(
            "Nobody has tried this on your keyboard. It only asks and changes no settings, but a keyboard that \
             understands the question differently could do anything, even stop working. The app stops at the first \
             odd answer. Do not type on it meanwhile.",
        )
        .size(13)
        .color(ORCHID),
    )
    .push(
        row![
            primary("I understand, ask it once", Message::Report(Edit::Agree)),
            plain("Cancel", Some(Message::Report(Edit::NotNow))),
        ]
        .spacing(10)
        .align_y(Center),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_form_gets_the_report() {
        let (link, whole) = address("A & B", "USB ID: 1234:5678\nä");
        assert!(whole && link.starts_with("https://github.com/"));
        assert!(link.ends_with("/issues/new?template=keyboard.yml&title=Keyboard%3A%20A%20%26%20B&report=USB%20ID%3A%201234%3A5678%0A%C3%A4"));
        let (link, whole) = address("A", &"x".repeat(LONGEST));
        assert!(!whole && link.ends_with("title=Keyboard%3A%20A"));
        // The form has the box that the link fills.
        assert!(
            include_str!("../../.github/ISSUE_TEMPLATE/keyboard.yml")
                .contains("\n    id: report\n")
        );
    }
}
