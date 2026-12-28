//! Lists what earlier changes saved, says what going back would change, and does that
//! as a change like any other.
use crate::writer::{self, Kind, Order};
use crate::{App, Board, ERROR, Keyboard, LILAC, MUTED, Message, ORCHID, SUCCESS, Status};
use crate::{board, card, gk64, heading, hint, plain, primary, via};
use gk68::backups::{self, Backup, Content, Found};
use gk68::decode::{binding, position};
use gk68::keymap::phrase;
use gk68::live_switch::Switches;
use gk68::live_via::must_type;
use gk68::rgb::Lights;
use gk68::semitek::layer::{Keys, Layer};
use iced::widget::{column, row, scrollable, text};
use iced::{Center, Element, Fill, Task};

/// Backups listed at first, and more with each click.
const STEP: usize = 20;
/// Differences spelled out for one backup.
const LINES: usize = 12;

#[derive(Clone, Debug)]
pub enum Edit {
    Open,
    Found(Result<Found, String>),
    /// By path. Again to close it.
    Pick(String),
    More,
    Restore(Kind),
}

#[derive(Default)]
pub struct Backups {
    pub open: bool,
    found: Option<Result<Found, String>>,
    picked: Option<String>,
    more: usize,
}

impl Backups {
    pub fn label(&self) -> &'static str {
        if self.open {
            "Close backups"
        } else {
            "Backups"
        }
    }

    /// Reads the list again, if it is on display. In a task, so tests see no real files.
    pub fn refresh(&self) -> Task<Message> {
        if !self.open {
            return Task::none();
        }
        let list = async { backups::list().map_err(|e| e.to_string()) };
        Task::perform(list, |found| Message::Backups(Edit::Found(found)))
    }

    fn picked(&self) -> Option<&Backup> {
        let found = self.found.as_ref()?.as_ref().ok()?;
        found
            .backups
            .iter()
            .find(|backup| Some(&backup.path) == self.picked.as_ref())
    }
}

/// Returns what is to be written, if that was asked.
pub fn update(app: &mut App, edit: Edit) -> (Option<Order>, Task<Message>) {
    let state = &mut app.backups;
    match edit {
        Edit::Open => {
            *state = Backups {
                open: !state.open,
                ..Backups::default()
            };
            return (None, state.refresh());
        }
        Edit::Found(found) => state.found = Some(found),
        Edit::Pick(path) => {
            state.picked = Some(path).filter(|path| state.picked.as_ref() != Some(path))
        }
        Edit::More => state.more += 1,
        Edit::Restore(kind) => {
            let picked = app
                .backups
                .picked()
                .filter(|backup| keyboard(&backup.content) == app.keyboard);
            let part = picked.and_then(|backup| {
                let parts = parts(app, &backup.content);
                parts
                    .into_iter()
                    .find(|part| part.kind == kind && part.possible())
                    .map(|_| backup.path.clone())
            });
            return (
                part.map(|path| Order::Earlier(writer::Backup { kind, path })),
                Task::none(),
            );
        }
    }
    (None, Task::none())
}

fn keyboard(content: &Content) -> Keyboard {
    match content {
        Content::Via(board, _) if board.usb.name == gk68::ut472::UT472.usb.name => Keyboard::Ut472,
        Content::Via(..) => Keyboard::If68,
        Content::Layer(_) => Keyboard::Gk64,
        _ => Keyboard::Gk68,
    }
}

fn title(content: &Content) -> &'static str {
    match content {
        Content::Keys(_) => "Keys and Fn combos",
        Content::Lights(_) => "Lighting",
        Content::Theme(..) => "Lighting and theme picture",
        Content::Debounce(_) => "Debounce",
        Content::Option(_) => "Polling, sleep or layout",
        Content::Switches(_) => "Switch type",
        Content::Via(board, _) if board.knob.is_some() => "Keys, knob and lighting",
        Content::Via(..) => "Keys and lighting",
        Content::Layer(_) => "Layer 3",
    }
}

/// What can be put back at once from a backup.
struct Part {
    kind: Kind,
    button: &'static str,
    /// What is there now, and what would be.
    changes: Vec<String>,
    /// Why it cannot be done now.
    blocked: Option<String>,
}

impl Part {
    fn new(kind: Kind, changes: Vec<String>) -> Self {
        Self {
            kind,
            button: "Restore this",
            changes,
            blocked: None,
        }
    }

    fn possible(&self) -> bool {
        self.blocked.is_none() && !self.changes.is_empty()
    }
}

fn change(
    what: impl std::fmt::Display,
    now: impl std::fmt::Display,
    then: impl std::fmt::Display,
) -> String {
    format!("{what}: {now}  →  {then}")
}

fn different<T: PartialEq>(now: T, then: T, words: impl Fn(&T) -> String) -> Vec<String> {
    if now == then {
        vec![]
    } else {
        vec![format!("{}  →  {}", words(&now), words(&then))]
    }
}

fn lights(lights: &Lights) -> String {
    let mut out = format!("{}, brightness {}", lights.mode.name, lights.brightness());
    if lights.mode.speed {
        out += &format!(", speed {}", lights.speed());
    }
    if lights.mode.options > 1 {
        out += &format!(", variant {}", lights.option());
    }
    if lights.dazzle() {
        out += ", dazzle";
    } else if lights.mode.color {
        let [r, g, b] = [4, 5, 6].map(|i| lights.values[i]);
        out += &format!(", stored color {r:02X}{g:02X}{b:02X}");
    }
    out
}

/// Without a keyboard that was read there is nothing to compare with.
fn parts(app: &App, content: &Content) -> Vec<Part> {
    match (content, &app.status, &app.via, &app.gk64) {
        (Content::Via(board, then), _, via::Status::Ready(now), _) => {
            let mut part = Part::new(
                Kind::ViaKeys(keyboard(content)),
                via::differences(board, now, then),
            );
            part.blocked = if (now.protocol, now.firmware) != (then.protocol, then.firmware) {
                Some("This is from another firmware version, so it cannot be used.".into())
            } else {
                let command = if keyboard(content) == Keyboard::If68 {
                    "if68-restore"
                } else {
                    "ut472-restore"
                };
                must_type(board, now, then).err().map(|_| too_many(command))
            };
            vec![part]
        }
        (Content::Layer(then), _, _, gk64::Status::Ready(state)) => {
            let changes = match &state.known {
                Some(now) => layers(now, then),
                None => vec![
                    "What is on layer 3 now is not known, so it cannot be compared or saved first."
                        .into(),
                ],
            };
            vec![Part::new(Kind::Gk64Layer, changes)]
        }
        (_, Status::Ready(board), _, _) => gk68_parts(board, content, app),
        _ => vec![],
    }
}

fn too_many(command: &str) -> String {
    format!(
        "Too many letters would change at once to confirm them by typing. In a terminal, gk68 {command} with the \
         file below puts them back without that."
    )
}

fn gk68_parts(board: &Board, content: &Content, app: &App) -> Vec<Part> {
    // The current value may not be known. That does not stop going back.
    let unknown = |e: &String| vec![format!("What is there now is not known: {e}")];
    let settings = &board.settings;
    vec![match content {
        Content::Keys(then) => {
            let now = &board.keys;
            let differ = |now: &[u32], then: &[u32]| {
                (0..128).filter(|&i| now[i] != then[i]).collect::<Vec<_>>()
            };
            let n = usize::from(then.profile);
            let slots = differ(&now.layers[n], &then.layers[n]);
            let lines = slots.iter().map(|&i| {
                change(
                    position(i),
                    binding(now.layers[n][i]),
                    binding(then.layers[n][i]),
                )
            });
            let mut keys = Part {
                button: "Restore keys",
                ..Part::new(Kind::Keys, lines.collect())
            };
            keys.blocked = if then.profile != now.profile {
                Some(format!(
                    "These are the keys of profile {}. Switch to it first.",
                    n + 1
                ))
            } else {
                phrase(&slots).err().map(|_| too_many("key-restore"))
            };
            let maps = [
                ("Windows", &now.fn_win, &then.fn_win),
                ("Mac", &now.fn_mac, &then.fn_mac),
            ];
            let lines = maps.into_iter().flat_map(|(os, now, then)| {
                let line = move |i: usize| {
                    change(
                        format!("Fn+{} ({os})", position(i)),
                        crate::Choice(now[i]),
                        crate::Choice(then[i]),
                    )
                };
                differ(now, then).into_iter().map(line)
            });
            let combos = Part {
                button: "Restore Fn combos",
                ..Part::new(Kind::Fn, lines.collect())
            };
            return vec![keys, combos];
        }
        Content::Lights(then) => Part::new(
            Kind::Lights,
            board
                .lights
                .as_ref()
                .map_or_else(unknown, |now| different(now, then, |l| lights(l))),
        ),
        Content::Theme(then, picture) => {
            let known = app
                .themes
                .iter()
                .flatten()
                .find(|theme| theme.picture() == **picture);
            let name = known.map_or("the one from then", |theme| theme.name());
            // The library leaves other lighting alone.
            let shown = board
                .lights
                .as_ref()
                .ok()
                .filter(|now| gk68::live_theme::shows_slot(&now.values));
            let mut lines = shown.map_or(vec![], |now| different(now, then, |l| lights(l)));
            lines.push(format!("Picture in slot 4: {name}"));
            Part::new(Kind::Theme, lines)
        }
        Content::Debounce(then) => {
            let changes = settings
                .debounce
                .as_ref()
                .map_or_else(unknown, |now| different(now, then, |n| n.to_string()));
            Part::new(Kind::Debounce, changes)
        }
        Content::Option(then) => {
            let words = |(now, then): (String, String)| format!("{now}  →  {then}");
            let changes = settings.options.as_ref().map_or_else(unknown, |now| {
                then.changes(now).into_iter().map(words).collect()
            });
            Part::new(Kind::Option, changes)
        }
        Content::Switches(then) => {
            let words = |s: &&Switches| match s {
                Switches::Mechanical => "all mechanical".to_string(),
                Switches::Magnetic => "all magnetic".into(),
                Switches::Mixed => "mixed".into(),
            };
            let changes = settings
                .switches
                .as_ref()
                .map_or_else(unknown, |now| different(now, then, words));
            let mut part = Part::new(Kind::Switches, changes);
            part.blocked = (*then == Switches::Mixed)
                .then(|| "The keys had different types then, which cannot be written back.".into());
            part
        }
        Content::Via(..) | Content::Layer(_) => return vec![],
    }]
}

/// Names only. What is in a macro is not shown here.
fn layers(now: &Layer, then: &Layer) -> Vec<String> {
    let map = |prefix: &'static str, now: &Keys, then: &Keys| {
        let mut slots: Vec<_> = now.keys().chain(then.keys()).copied().collect();
        slots.sort();
        slots.dedup();
        let lines = slots
            .into_iter()
            .filter(|slot| now.get(slot) != then.get(slot))
            .map(|slot| {
                let does = |keys: &Keys| gk64::Action(keys.get(&slot).cloned());
                change(format!("{prefix}{}", position(slot)), does(now), does(then))
            });
        lines.collect::<Vec<_>>()
    };
    let mut out = map("", &now.keys, &then.keys);
    out.extend(map("Fn+", &now.combos, &then.combos));
    let mut names: Vec<_> = now.macros.keys().chain(then.macros.keys()).collect();
    names.sort();
    names.dedup();
    out.extend(names.into_iter().filter_map(|name| {
        Some(match (now.macros.get(name), then.macros.get(name)) {
            (a, b) if a == b => return None,
            (Some(_), None) => format!("Macro {name}: is removed"),
            (None, _) => format!("Macro {name}: comes back"),
            _ => format!("Macro {name}: is different"),
        })
    }));
    out
}

pub fn view(app: &App) -> Element<'_, Message> {
    let state = &app.backups;
    let mut page = column![card(column![
        heading(format!("Backups of the {}", app.keyboard.name())),
        text(
            "Changes made here save what they replace. Choose one to see what going back to it would change. That \
             saves what is there now too, so you can undo it."
        )
        .size(14),
    ])]
    .spacing(12);
    let found = match &state.found {
        None => return page.push(hint("Reading the list...")).into(),
        Some(Err(e)) => {
            return page
                .push(
                    text(format!("The backups cannot be read: {e}"))
                        .size(14)
                        .color(ERROR),
                )
                .into();
        }
        Some(Ok(found)) => found,
    };
    let mine: Vec<_> = found
        .backups
        .iter()
        .filter(|backup| keyboard(&backup.content) == app.keyboard)
        .collect();
    if mine.is_empty() {
        page = page.push(hint("None yet. The first change makes one."));
    }
    if app.keyboard == Keyboard::Gk64 {
        page = page.push(hint(
            "These files hold your macros as plain text, so keep them private.",
        ));
    }
    let limit = STEP * (state.more + 1);
    for backup in mine.iter().take(limit) {
        page = page.push(entry(app, backup));
    }
    if mine.len() > limit {
        page = page.push(row![plain(
            "Show older ones",
            Some(Message::Backups(Edit::More))
        )]);
    }
    if !found.unusable.is_empty() {
        let names = found.unusable.join("\n");
        page = page.push(
            text(format!(
                "Damaged or edited, so they cannot be used:\n{names}"
            ))
            .size(12)
            .color(ORCHID),
        );
    }
    scrollable(page.padding(iced::Padding::ZERO.right(board::SCROLLBAR))).into()
}

fn entry<'a>(app: &App, backup: &'a Backup) -> Element<'a, Message> {
    let open = app.backups.picked.as_ref() == Some(&backup.path);
    let parts = parts(app, &backup.content);
    let count: usize = parts.iter().map(|part| part.changes.len()).sum();
    let (note, color) = match (&backup.content, count) {
        (_, 0) => ("Same as now".to_string(), SUCCESS),
        // These cannot be compared completely.
        (Content::Theme(..) | Content::Layer(_), _) => (String::new(), MUTED),
        (_, 1) => ("1 difference".into(), MUTED),
        (_, n) => (format!("{n} differences"), MUTED),
    };
    let mut out = column![
        row![
            text(backup.when()).size(14).color(LILAC).width(140),
            text(title(&backup.content)).size(14).width(Fill),
            text(note).size(13).color(color),
            plain(
                if open { "Hide" } else { "Show" },
                Some(Message::Backups(Edit::Pick(backup.path.clone())))
            ),
        ]
        .spacing(12)
        .align_y(Center)
    ];
    if !open {
        return card(out);
    }
    for part in parts.into_iter().filter(|part| !part.changes.is_empty()) {
        let more = part.changes.len().saturating_sub(LINES);
        let possible = part.possible();
        for line in part.changes.into_iter().take(LINES) {
            out = out.push(text(line).size(13));
        }
        if more > 0 {
            out = out.push(text(format!("and {more} more")).size(13).color(MUTED));
        }
        if let Some(why) = part.blocked {
            out = out.push(text(why).size(13).color(ORCHID));
        }
        if possible {
            out = out.push(row![primary(
                part.button,
                Message::Backups(Edit::Restore(part.kind))
            )]);
        }
    }
    card(out.push(text(&backup.path).size(12).color(MUTED)))
}
