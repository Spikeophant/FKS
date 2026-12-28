//! The page for what goes on while the app runs: the IF68 screen, the GK64 lights and
//! the GK68 alerts. All is off at first, and each asks once before it starts.
use crate::{App, BG, CYAN, EDGE, ERROR, Keyboard, LILAC, MUTED, Message, ORCHID, SUCCESS, board};
use crate::{card, chip_button, heading, hint, panel, plain, primary, via};
use gk68_live::{Apps, Job, Kind, Report, Status, Wish};
use iced::futures::Stream;
use iced::futures::channel::mpsc::{UnboundedReceiver, UnboundedSender, unbounded};
use iced::widget::{center, column, container, opaque, row, scrollable, text, text_input};
use iced::{Center, Color, Element, Task};
use serde_json::{Value, json};
use std::io::{Error, Write};
use std::os::unix::fs::{DirBuilderExt, OpenOptionsExt};
use std::path::{Path, PathBuf};
use std::sync::{LazyLock, Mutex};

/// What can be turned on. Each is agreed to on its own.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Mode {
    Page,
    Lights,
    Alerts,
}

impl Mode {
    const ALL: [Mode; 3] = [Mode::Page, Mode::Lights, Mode::Alerts];

    fn kind(self) -> Kind {
        match self {
            Mode::Page => Kind::Screen,
            Mode::Lights => Kind::Lights,
            Mode::Alerts => Kind::Alerts,
        }
    }

    /// The action that shows it on the screen of the IF68, and its name in the list of
    /// actions. No request is known that would do the same.
    fn action(self) -> Option<(u16, &'static str)> {
        match self {
            Mode::Page => Some((0x7e10, "Screen GIF")),
            // These switch the keyboard by themselves.
            Mode::Lights | Mode::Alerts => None,
        }
    }

    /// In the settings file.
    fn key(self) -> &'static str {
        match self {
            Mode::Page => "page",
            Mode::Lights => "lights",
            Mode::Alerts => "alerts",
        }
    }

    fn risk(self) -> &'static str {
        match self {
            Mode::Page => {
                "This replaces all GIFs stored on the keyboard's screen, and there is no backup of them. Its memory is \
                 written again and again while the page runs, and nobody knows how long it lasts. The key lighting \
                 may stand still meanwhile. If the screen hangs, unplug USB and switch the battery off for 10 seconds."
            }
            Mode::Lights => {
                "While this is on, the keyboard uses a temporary layer. What you saved on its own layers does not work \
                 until you turn this off, except for the keys you pick here. Nothing is stored on the keyboard."
            }
            Mode::Alerts => {
                "Every alert writes the stored lighting twice, at most one alert in 30 seconds. Nobody knows how often \
                 that memory can be written. If the keyboard is unplugged or the app is killed during an alert, the \
                 old lighting comes back the next time this runs."
            }
        }
    }
}

fn index(kind: Kind) -> usize {
    kind as usize
}

fn keyboard(kind: Kind) -> Keyboard {
    match kind {
        Kind::Screen => Keyboard::If68,
        Kind::Lights => Keyboard::Gk64,
        Kind::Alerts => Keyboard::Gk68,
    }
}

const NAMES: [&str; 3] = ["screen", "lights", "alerts"];

/// What is kept from one start to the next.
#[derive(Clone, Debug, Default, PartialEq)]
struct Config {
    on: [Option<Mode>; 3],
    agreed: Vec<Mode>,
    apps: [Apps; 3],
    /// The first one if none is named.
    theme: Option<String>,
    keys: Option<String>,
    music: bool,
}

impl Config {
    fn parse(text: &[u8]) -> Result<Self, String> {
        let file: Value = serde_json::from_slice(text).map_err(|e| e.to_string())?;
        if file["version"] != 1 {
            return Err("it is not from this version of the app".into());
        }
        let bad = |what: &str| format!("\"{what}\" is not as expected");
        let strings = |list: &Value, what: &str| -> Result<Vec<String>, String> {
            let list = list.as_array().ok_or_else(|| bad(what))?;
            list.iter()
                .map(|v| v.as_str().map(String::from).ok_or_else(|| bad(what)))
                .collect()
        };
        let modes = |what: &str| -> Result<Vec<Mode>, String> {
            let find = |key: String| {
                Mode::ALL
                    .into_iter()
                    .find(|mode| mode.key() == key)
                    .ok_or_else(|| bad(what))
            };
            // Earlier versions could also show messages as pictures.
            strings(&file[what], what)?
                .into_iter()
                .filter(|key| key != "pictures")
                .map(find)
                .collect()
        };
        let name = |what: &str| match &file[what] {
            Value::Null => Ok(None),
            Value::String(name) => Ok(Some(name.clone())),
            _ => Err(bad(what)),
        };
        let flag = |value: &Value, what: &str| value.as_bool().ok_or_else(|| bad(what));
        let mut out = Self {
            agreed: modes("agreed")?,
            theme: name("theme")?,
            keys: name("keys")?,
            music: flag(&file["music"], "music")?,
            ..Self::default()
        };
        for (apps, what) in out.apps.iter_mut().zip(NAMES) {
            let from = &file["apps"][what];
            *apps = Apps {
                all: flag(&from["all"], what)?,
                names: strings(&from["names"], what)?,
            };
        }
        for mode in modes("on")? {
            out.on[index(mode.kind())] = Some(mode);
        }
        out.check();
        Ok(out)
    }

    /// Nothing runs without a yes, and alerts only for named apps.
    fn check(&mut self) {
        let agreed = &self.agreed;
        self.on
            .iter_mut()
            .for_each(|on| *on = on.filter(|mode| agreed.contains(mode)));
        let alerts = index(Kind::Alerts);
        self.apps[alerts].all = false;
        if self.apps[alerts].is_empty() {
            self.on[alerts] = None;
        }
    }

    fn text(&self) -> String {
        let keys = |modes: &mut dyn Iterator<Item = Mode>| modes.map(Mode::key).collect::<Vec<_>>();
        let apps = NAMES.iter().zip(&self.apps).map(|(name, apps)| {
            (
                (*name).to_owned(),
                json!({ "all": apps.all, "names": apps.names }),
            )
        });
        let file = json!({
            "version": 1,
            "on": keys(&mut self.on.iter().flatten().copied()),
            "agreed": keys(&mut self.agreed.iter().copied()),
            "apps": Value::Object(apps.collect()),
            "theme": self.theme,
            "keys": self.keys,
            "music": self.music,
        });
        format!("{file:#}\n")
    }
}

#[derive(Clone, Debug)]
pub enum Edit {
    /// Opens the page, or goes back to the keyboard.
    Open,
    Turn(Kind, Option<Mode>),
    Agree,
    NotNow,
    /// The keys to press were read.
    GotIt,
    All(Kind),
    App(Kind, String),
    Typed(Kind, String),
    Add(Kind),
    Theme(String),
    Keys(Option<String>),
    Music(bool),
    Example(Kind),
}

#[derive(Clone, Debug)]
pub enum News {
    Report(Report),
    Saved(Result<(), String>),
}

pub struct Live {
    pub open: bool,
    config: Config,
    /// Waits for a yes.
    asked: Option<Mode>,
    /// Was just turned on, and needs a key pressed on the keyboard.
    guide: Option<Mode>,
    status: [Status; 3],
    deaf: Option<String>,
    /// Apps that notified since the page was opened first.
    seen: Vec<String>,
    typed: [String; 3],
    /// The settings could not be read or saved.
    problem: Option<String>,
    has_music: bool,
    /// Counts changes, since tasks may run in another order.
    number: u64,
}

impl Default for Live {
    fn default() -> Self {
        Self {
            open: false,
            config: Config::default(),
            asked: None,
            guide: None,
            status: [const { Status::Off }; 3],
            deaf: None,
            seen: vec![],
            typed: Default::default(),
            problem: None,
            has_music: true,
            number: 0,
        }
    }
}

fn file() -> Option<PathBuf> {
    gk68::config_dir().map(|dir| dir.join("live.json"))
}

impl Live {
    pub fn load() -> Self {
        let mut live = Self {
            has_music: gk68_live::music_available(),
            ..Self::default()
        };
        let Some(path) = file() else {
            return live;
        };
        match std::fs::read(&path) {
            Ok(bytes) => match Config::parse(&bytes) {
                Ok(config) => live.config = config,
                Err(e) => {
                    // Kept, since the next change writes a new one.
                    let _ = std::fs::rename(&path, path.with_extension("json.broken"));
                    live.problem = Some(format!(
                        "{}: {e}. Everything is off. The old file is live.json.broken.",
                        path.display()
                    ));
                }
            },
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => (),
            Err(e) => live.problem = Some(format!("{}: {e}. Everything is off.", path.display())),
        }
        live
    }

    /// Whether something should run.
    pub fn any(&self) -> bool {
        self.config.on.iter().any(Option::is_some)
    }

    pub fn label(&self) -> &'static str {
        match (self.open, self.any()) {
            (true, _) => "Back to the keyboard",
            (false, true) => "Live features ●",
            (false, false) => "Live features",
        }
    }

    pub fn hear(&mut self, news: News) {
        match news {
            News::Saved(result) => {
                if let Err(e) = result {
                    self.problem = Some(format!("The settings could not be saved: {e}"));
                }
            }
            News::Report(Report::Status(kind, status)) => self.status[index(kind)] = status,
            News::Report(Report::Deaf(why)) => self.deaf = why,
            News::Report(Report::App(name)) => {
                if !self
                    .seen
                    .iter()
                    .any(|seen| seen.eq_ignore_ascii_case(&name))
                {
                    self.seen.push(name);
                }
            }
        }
    }

    /// Returns whether anything may have to start, stop or be saved.
    pub fn edit(&mut self, edit: Edit) -> bool {
        let toggle = |apps: &mut Apps, name: String| {
            if apps.has(&name) {
                apps.names.retain(|has| !has.eq_ignore_ascii_case(&name));
            } else {
                apps.names.push(name);
            }
        };
        match edit {
            Edit::Open => {
                self.open = !self.open;
                (self.asked, self.guide) = (None, None);
            }
            Edit::Turn(kind, None) => {
                self.config.on[index(kind)] = None;
                (self.asked, self.guide) = (None, None);
            }
            Edit::Turn(kind, Some(mode)) => {
                if self.config.agreed.contains(&mode) {
                    self.asked = None;
                    self.guide = Some(mode).filter(|mode| mode.action().is_some());
                    self.config.on[index(kind)] = Some(mode);
                } else {
                    self.asked = Some(mode);
                    return false;
                }
            }
            Edit::Agree => {
                let Some(mode) = self.asked.take() else {
                    return false;
                };
                self.config.agreed.push(mode);
                self.config.on[index(mode.kind())] = Some(mode);
                self.guide = Some(mode).filter(|mode| mode.action().is_some());
            }
            Edit::GotIt => {
                self.guide = None;
                return false;
            }
            Edit::NotNow => {
                self.asked = None;
                return false;
            }
            Edit::All(kind) => self.config.apps[index(kind)].all ^= true,
            Edit::App(kind, name) => toggle(&mut self.config.apps[index(kind)], name),
            Edit::Typed(kind, typed) => {
                self.typed[index(kind)] = typed;
                return false;
            }
            Edit::Add(kind) => {
                let name = std::mem::take(&mut self.typed[index(kind)])
                    .trim()
                    .to_owned();
                let apps = &mut self.config.apps[index(kind)];
                if name.is_empty() || apps.has(&name) {
                    return false;
                }
                apps.names.push(name);
            }
            Edit::Theme(name) => self.config.theme = Some(name),
            Edit::Keys(name) => self.config.keys = name,
            Edit::Music(on) => self.config.music = on,
            Edit::Example(kind) => {
                // Through the features that run, so there are none in tests.
                if let Some(live) = &ENGINE.lock().unwrap_or_else(|e| e.into_inner()).live {
                    live.example(kind);
                }
                return false;
            }
        }
        self.config.check();
        true
    }
}

/// The features that run. Only `apply`, inside a task, puts something here.
struct Engine {
    live: Option<gk68_live::Live>,
    number: u64,
    /// What the settings file holds, if that is known.
    text: Option<String>,
    closed: bool,
}

static ENGINE: Mutex<Engine> = Mutex::new(Engine {
    live: None,
    number: 0,
    text: None,
    closed: false,
});

type Channel = (
    UnboundedSender<Report>,
    Mutex<Option<UnboundedReceiver<Report>>>,
);
static REPORTS: LazyLock<Channel> = LazyLock::new(|| {
    let (send, receive) = unbounded();
    (send, Mutex::new(Some(receive)))
});

/// Runs for as long as the app does.
pub fn news() -> impl Stream<Item = News> {
    use iced::futures::StreamExt;
    let reports = REPORTS.1.lock().unwrap().take();
    iced::futures::stream::iter(reports)
        .flatten()
        .map(News::Report)
}

fn apply(number: u64, text: String, wish: Wish) -> Result<(), String> {
    let mut engine = ENGINE.lock().unwrap_or_else(|e| e.into_inner());
    if engine.closed || number <= engine.number {
        return Ok(());
    }
    engine.number = number;
    let say = |report| _ = REPORTS.0.unbounded_send(report);
    engine
        .live
        .get_or_insert_with(|| gk68_live::Live::new(say))
        .apply(wish);
    // The first time brings what was just read.
    if number > 1 && engine.text.as_ref() != Some(&text) {
        let path = file().ok_or("There is no home directory")?;
        store(&path, &text).map_err(|e| e.to_string())?;
    }
    engine.text = Some(text);
    Ok(())
}

/// The old file stays whole if this fails.
fn store(path: &Path, text: &str) -> std::io::Result<()> {
    let dir = path.parent().ok_or_else(|| Error::other("no directory"))?;
    std::fs::DirBuilder::new()
        .recursive(true)
        .mode(0o700)
        .create(dir)?;
    let new = path.with_extension("json.new");
    let mut file = std::fs::OpenOptions::new()
        .write(true)
        .create(true)
        .truncate(true)
        .mode(0o600)
        .open(&new)?;
    file.write_all(text.as_bytes())?;
    file.sync_all()?;
    std::fs::rename(new, path)
}

/// Called after the window is gone. Leaves every keyboard as it should be.
pub fn finish() {
    let live = {
        let mut engine = ENGINE.lock().unwrap_or_else(|e| e.into_inner());
        engine.closed = true;
        engine.live.take()
    };
    if let Some(live) = live {
        live.finish();
    }
}

impl App {
    fn wish(&self) -> Result<Wish, String> {
        let live = &self.live;
        let mut problem = None;
        let mut jobs = [None, None, None];
        for (kind, on) in Kind::ALL.into_iter().zip(live.config.on) {
            let job = match on {
                None => continue,
                Some(Mode::Page) => Job::Page,
                Some(Mode::Alerts) => Job::Alerts,
                Some(Mode::Lights) => match self.lights_job() {
                    Ok(job) => job,
                    Err(e) => {
                        problem = Some(e);
                        continue;
                    }
                },
            };
            jobs[index(kind)] = Some((job, live.config.apps[index(kind)].clone()));
        }
        let wish = Wish {
            jobs,
            browse: live.open && self.window.is_some(),
        };
        problem.map_or(Ok(wish), Err)
    }

    /// The picked files may be gone since.
    fn lights_job(&self) -> Result<Job, String> {
        let Config {
            theme, keys, music, ..
        } = &self.live.config;
        let mut themes = self.themes.iter().flatten();
        let theme = match theme {
            Some(name) => themes
                .find(|theme| theme.name() == name)
                .ok_or(format!("The theme {name} is gone. Pick another"))?,
            None => themes.next().ok_or("There is no theme")?,
        };
        let keys = match keys {
            Some(name) => {
                let found = self.gk64_edits.layers().find(|layer| layer.0 == name);
                Some(
                    found
                        .ok_or(format!("The layer {name} is gone. Pick another"))?
                        .1
                        .clone(),
                )
            }
            None => None,
        };
        Ok(Job::Lights {
            theme: Box::new(theme.clone()),
            keys,
            music: *music,
        })
    }

    /// Starts and stops what is needed, and saves the settings. Only a task does
    /// that, so tests never reach a keyboard or a file.
    pub fn follow_live(&mut self) -> Task<Message> {
        let wish = match self.wish() {
            Ok(wish) => {
                // What went wrong at the start stays until something changes.
                if self.live.number > 0 {
                    self.live.problem = None;
                }
                wish
            }
            Err(e) => {
                self.live.problem = Some(e);
                self.live.config.on[index(Kind::Lights)] = None;
                self.wish().unwrap_or_default()
            }
        };
        self.live.number += 1;
        let number = self.live.number;
        let text = self.live.config.text();
        Task::perform(async move { apply(number, text, wish) }, |saved| {
            Message::LiveNews(News::Saved(saved))
        })
    }

    /// After the window came or went, since names are only looked for on the page.
    pub fn browse_live(&mut self) -> Task<Message> {
        if self.live.open {
            self.follow_live()
        } else {
            Task::none()
        }
    }
}

fn words(status: &Status, on: bool) -> (Color, String) {
    match status {
        Status::Off if on => (LILAC, "Starting".into()),
        Status::Off => (MUTED, "Off".into()),
        Status::Starting => (LILAC, "Starting".into()),
        Status::On => (SUCCESS, "On".into()),
        Status::Partly(why) => (ORCHID, format!("On. {why}")),
        Status::Away => (MUTED, "Waiting for the keyboard. Plug it in by USB".into()),
        Status::Trouble(why) => (ERROR, format!("Trying again: {why}")),
        Status::Stopping => (LILAC, "Stopping. This can take some seconds".into()),
    }
}

pub fn view(app: &App) -> Element<'_, Message> {
    let live = &app.live;
    let mut page = column![hint(
        "These work for as long as the app runs, also with the window closed. Message text stays on this computer \
         and your keyboard, and is never logged."
    )]
    .spacing(14);
    if let Some(problem) = &live.problem {
        page = page.push(text(problem).size(14).color(ERROR));
    }
    if let Some(why) = &live.deaf {
        page = page.push(text(why).size(14).color(ERROR));
    }
    let (here, away): (Vec<_>, Vec<_>) = Kind::ALL
        .into_iter()
        .partition(|&kind| app.plugged.contains(&keyboard(kind)));
    if here.is_empty() {
        let names: Vec<_> = app.plugged.iter().map(|keyboard| keyboard.name()).collect();
        page = page.push(card(column![
            text(match &names[..] {
                [] => "No keyboard found. Plug one in by USB to see what it can do.".into(),
                names => format!(
                    "There are no live features for the {}.",
                    names.join(" and ")
                ),
            })
            .size(15)
            .color(MUTED)
        ]));
    }
    for kind in here {
        page = page.push(feature(app, kind));
    }
    // Others only if they are on, or they could not be turned off without their keyboard.
    for kind in away
        .into_iter()
        .filter(|&kind| live.config.on[index(kind)].is_some())
    {
        page = page.push(card(column![
            row![
                text(format!("{} is on and waits for its keyboard.", title(kind)))
                    .size(14)
                    .color(MUTED),
                plain("Turn off", Some(Message::Live(Edit::Turn(kind, None)))),
            ]
            .spacing(10)
            .align_y(Center)
        ]));
    }
    scrollable(page.padding(iced::Padding::ZERO.right(board::SCROLLBAR))).into()
}

/// How to get to a page on the screen of the IF68.
#[derive(Debug, PartialEq)]
enum Press {
    This(String),
    /// From the factory. The keys were not read.
    Usually(&'static str),
    /// No key does it. The action to put on one.
    Nothing(&'static str),
}

fn press(app: &App, mode: Mode) -> Press {
    let factory = "Fn+P";
    let (Some((action, name)), Keyboard::If68, via::Status::Ready(state)) =
        (mode.action(), app.keyboard, &app.via)
    else {
        return Press::Usually(factory);
    };
    let found = via::presses(&gk68::if68::IF68, state, action);
    if found.is_empty() {
        Press::Nothing(name)
    } else {
        Press::This(found.join(" or "))
    }
}

/// Over the page, once something was turned on that needs a key pressed.
pub fn guide(app: &App) -> Option<Element<'_, Message>> {
    let live = &app.live;
    let mode = live
        .guide
        .filter(|mode| live.open && app.plugged.contains(&keyboard(mode.kind())))?;
    let status = &live.status[index(mode.kind())];
    let title = match status {
        Status::On | Status::Partly(_) => "The live page is on",
        _ => "The live page is turned on",
    };
    let mut out = column![heading(title)];
    out = match press(app, mode) {
        Press::Nothing(name) => out.push(
            text(format!(
                "No key on your IF68 shows this page, and the app cannot switch the screen itself. Go back to the \
                 keyboard, put \"{name}\" on a key, and press that key."
            ))
            .size(15),
        ),
        known => {
            let (keys, sure) = match known {
                Press::This(keys) => (keys, true),
                Press::Usually(keys) => (keys.to_owned(), false),
                Press::Nothing(_) => unreachable!("handled above"),
            };
            out.push(text("Now press this on the IF68 to see it:").size(15))
                .push(text(keys).size(28).color(CYAN))
                .push(hint("The app cannot switch the screen itself."))
                .push((!sure).then(|| hint("That is the factory setting. Your keys could not be read just now.")))
        }
    };
    out = out.push(hint(
        "Every GIF slot shows the live page, so it does not matter which one you are on.",
    ));
    if live.config.apps[index(mode.kind())].is_empty() {
        out = out.push(
            text("No message shows up until you choose apps under \"Messages from\".")
                .size(13)
                .color(ORCHID),
        );
    }
    let (color, state) = words(status, true);
    let state = row![
        text("●").size(13).color(color),
        text(state).size(13).color(MUTED)
    ]
    .spacing(8)
    .align_y(Center);
    let window = container(
        out.push(state)
            .push(primary("Got it", Message::Live(Edit::GotIt)))
            .spacing(14),
    )
    .padding(24)
    .max_width(480)
    .style(|_| panel(EDGE));
    let shade = Color { a: 0.75, ..BG };
    Some(opaque(
        center(window).style(move |_| container::background(shade)),
    ))
}

fn title(kind: Kind) -> &'static str {
    match kind {
        Kind::Screen => "IF68 screen",
        Kind::Lights => "GK64 lights",
        Kind::Alerts => "GK68 message alerts",
    }
}

fn feature(app: &App, kind: Kind) -> Element<'_, Message> {
    let live = &app.live;
    let on = live.config.on[index(kind)];
    let turn = |to| Message::Live(Edit::Turn(kind, to));
    let (about, choices): (_, &[(&str, Mode)]) = match kind {
        Kind::Screen => (
            "The live page has a clock, processor and memory graphs, and the newest message.",
            &[("Live page", Mode::Page)],
        ),
        Kind::Lights => (
            "A theme on all keys. A message sends a ripple across them, and Escape stays green until it is dismissed.",
            &[("On", Mode::Lights)],
        ),
        Kind::Alerts => (
            "All keys turn green while a message of an app you chose is unread. Lighting you change meanwhile stays.",
            &[("On", Mode::Alerts)],
        ),
    };
    let (color, state) = words(&live.status[index(kind)], on.is_some());
    let mut out = column![
        row![
            heading(title(kind)),
            text("●").size(13).color(color),
            text(state).size(13).color(MUTED)
        ]
        .spacing(10)
        .align_y(Center),
        hint(about),
    ];
    let mut switch = row![chip_button("Off", on.is_none(), turn(None))].spacing(6);
    for &(label, mode) in choices {
        // Alerts need the name of an app.
        let ready = kind != Kind::Alerts || !live.config.apps[index(kind)].is_empty();
        switch = switch.push(if ready {
            chip_button(label, on == Some(mode), turn(Some(mode)))
        } else {
            plain(label, None)
        });
    }
    let example = on.map(|_| {
        plain(
            "Send a test message",
            Some(Message::Live(Edit::Example(kind))),
        )
    });
    out = out.push(switch.push(example).align_y(Center));
    if let Some(mode) = live.asked.filter(|mode| mode.kind() == kind) {
        out = out.push(text(mode.risk()).size(13).color(ORCHID)).push(
            row![
                primary("I understand, turn it on", Message::Live(Edit::Agree)),
                plain("Cancel", Some(Message::Live(Edit::NotNow)))
            ]
            .spacing(10)
            .align_y(Center),
        );
    }
    if let Some(mode) = on.filter(|mode| mode.action().is_some()) {
        let words = match press(app, mode) {
            Press::This(keys) => format!("To see it, press {keys} on the keyboard."),
            Press::Usually(keys) => {
                format!("To see it, press {keys} on the keyboard, unless you changed that key.")
            }
            Press::Nothing(name) => {
                format!("No key shows it. Put \"{name}\" on a key of the keyboard first.")
            }
        };
        out = out.push(text(words).size(13).color(CYAN));
    }
    if kind == Kind::Lights {
        out = out.push(lights(app));
    }
    card(out.push(apps(live, kind)))
}

fn lights(app: &App) -> Element<'_, Message> {
    let config = &app.live.config;
    let label = |name| text(name).size(14).color(MUTED).width(70);
    let themes: Vec<_> = app
        .themes
        .iter()
        .flatten()
        .map(|theme| theme.name())
        .collect();
    let picked = config.theme.as_deref().or(themes.first().copied());
    let themes = themes.iter().map(|&name| {
        chip_button(
            name,
            picked == Some(name),
            Message::Live(Edit::Theme(name.into())),
        )
    });
    let keys = app.gk64_edits.layers().map(|(name, _)| {
        let on = config.keys.as_deref() == Some(name);
        chip_button(name, on, Message::Live(Edit::Keys(Some(name.into()))))
    });
    let none = chip_button(
        "Built-in",
        config.keys.is_none(),
        Message::Live(Edit::Keys(None)),
    );
    let music: Element<_> = if app.live.has_music {
        let set = |label, on: bool| {
            chip_button(label, config.music == on, Message::Live(Edit::Music(on)))
        };
        let (off, on) = (set("Off", false), set("Show what the computer plays", true));
        row![off, on].spacing(6).into()
    } else {
        hint(
            "Needs the program parec, which comes with PulseAudio's tools. Install it and start the app again.",
        )
    };
    column![
        row![label("Theme"), row(themes).spacing(6).wrap()].align_y(Center),
        row![
            label("Keys"),
            row(std::iter::once(none).chain(keys)).spacing(6).wrap()
        ]
        .align_y(Center),
        row![label("Music"), music].align_y(Center),
        hint(
            "The lights pause for some seconds whenever this window reads or changes the keyboard."
        ),
    ]
    .spacing(8)
    .into()
}

fn apps(live: &Live, kind: Kind) -> Element<'_, Message> {
    let apps = &live.config.apps[index(kind)];
    let seen = live.seen.iter().filter(|name| !apps.has(name));
    let chips = apps.names.iter().chain(seen).map(|name| {
        chip_button(
            name.as_str(),
            apps.has(name),
            Message::Live(Edit::App(kind, name.clone())),
        )
    });
    let all = (kind != Kind::Alerts)
        .then(|| chip_button("All apps", apps.all, Message::Live(Edit::All(kind))));
    let about = match kind {
        _ if apps.all => "Every app gets through, also private messages.",
        Kind::Screen if apps.is_empty() => {
            "No app is chosen, so no message is shown. Others may see the screen."
        }
        _ if apps.is_empty() => "No app is chosen, so messages do nothing.",
        _ => "Only the apps you chose get through.",
    };
    let typed = &live.typed[index(kind)];
    column![
        text("Messages from").size(14).color(MUTED),
        row(all.into_iter().chain(chips))
            .spacing(6)
            .wrap()
            .vertical_spacing(6),
        hint(about),
        row![
            text_input("Name of another app", typed)
                .on_input(move |typed| Message::Live(Edit::Typed(kind, typed)))
                .on_submit(Message::Live(Edit::Add(kind)))
                .size(13)
                .width(240),
            plain(
                "Add",
                (!typed.trim().is_empty()).then_some(Message::Live(Edit::Add(kind)))
            ),
        ]
        .spacing(8)
        .align_y(Center),
        hint("Apps that send a message while this page is open show up here by themselves."),
    ]
    .spacing(8)
    .into()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn apps(all: bool, names: &[&str]) -> Apps {
        Apps {
            all,
            names: names.iter().map(|&name| name.into()).collect(),
        }
    }

    #[test]
    fn settings_survive_a_restart() {
        let config = Config {
            on: [Some(Mode::Page), Some(Mode::Lights), Some(Mode::Alerts)],
            agreed: vec![Mode::Page, Mode::Lights, Mode::Alerts],
            apps: [
                apps(true, &[]),
                apps(false, &["A \"b\""]),
                apps(false, &["Signal"]),
            ],
            theme: Some("Mine".into()),
            keys: Some("Work".into()),
            music: true,
        };
        for config in [config, Config::default()] {
            assert_eq!(Config::parse(config.text().as_bytes()).unwrap(), config);
        }
    }

    #[test]
    fn a_file_cannot_skip_the_question() {
        let config = Config {
            on: [Some(Mode::Page), None, None],
            agreed: vec![Mode::Lights],
            ..Config::default()
        };
        assert_eq!(
            Config::parse(config.text().as_bytes()).unwrap().on,
            [None; 3]
        );
        // Alerts are only for named apps.
        for (chosen, runs) in [(apps(true, &[]), false), (apps(true, &["Signal"]), true)] {
            let mut config = Config {
                on: [None, None, Some(Mode::Alerts)],
                agreed: vec![Mode::Alerts],
                ..Config::default()
            };
            config.apps[2] = chosen;
            let read = Config::parse(config.text().as_bytes()).unwrap();
            assert_eq!((read.on[2].is_some(), read.apps[2].all), (runs, false));
        }
    }

    #[test]
    fn a_file_with_message_pictures_keeps_the_rest() {
        let config = Config {
            on: [None, Some(Mode::Lights), None],
            agreed: vec![Mode::Lights],
            music: true,
            ..Config::default()
        };
        let now: Value = serde_json::from_str(&config.text()).unwrap();
        let mut old = now.clone();
        (old["on"], old["agreed"]) = (json!(["pictures", "lights"]), json!(["pictures", "lights"]));
        assert_eq!(Config::parse(old.to_string().as_bytes()).unwrap(), config);
    }

    #[test]
    fn odd_files_are_errors() {
        let good = Config::default().text();
        for (from, to) in [
            ("\"version\": 1", "\"version\": 2"),
            ("\"music\": false", "\"music\": 1"),
            ("\"on\": []", "\"on\": [\"x\"]"),
            ("\"theme\": null", "\"theme\": 3"),
            ("\"screen\"", "\"scren\""),
        ] {
            assert!(good.contains(from), "{from}");
            assert!(
                Config::parse(good.replace(from, to).as_bytes()).is_err(),
                "{to}"
            );
        }
        assert!(Config::parse(b"").is_err());
    }

    #[test]
    fn nothing_runs_until_it_was_agreed_to() {
        let mut live = Live::default();
        assert!(!live.edit(Edit::Agree) && !live.any());
        assert!(!live.edit(Edit::Turn(Kind::Screen, Some(Mode::Page))) && !live.any());
        live.edit(Edit::NotNow);
        assert!(!live.edit(Edit::Agree) && !live.any());
        live.edit(Edit::Turn(Kind::Screen, Some(Mode::Page)));
        assert!(live.edit(Edit::Agree) && live.config.on[0] == Some(Mode::Page));
        // No app gets through yet, and the other features ask for themselves.
        assert!(live.config.apps[0].is_empty());
        assert!(!live.edit(Edit::Turn(Kind::Lights, Some(Mode::Lights))));
        assert_eq!(live.config.on[0], Some(Mode::Page));
        live.edit(Edit::Turn(Kind::Screen, None));
        assert!(!live.any());
        assert!(live.edit(Edit::Turn(Kind::Screen, Some(Mode::Page))) && live.any());
    }

    #[test]
    fn alerts_end_with_the_last_app() {
        let mut live = Live::default();
        live.edit(Edit::Typed(Kind::Alerts, " Signal ".into()));
        assert!(live.edit(Edit::Add(Kind::Alerts)));
        live.edit(Edit::Turn(Kind::Alerts, Some(Mode::Alerts)));
        live.edit(Edit::Agree);
        assert!(live.any());
        live.edit(Edit::App(Kind::Alerts, "signal".into()));
        assert!(!live.any() && live.config.apps[2].is_empty());
    }

    #[test]
    fn storing_replaces_the_file() {
        let dir = std::env::temp_dir().join(format!("gk68-live-{}", std::process::id()));
        let path = dir.join("new/live.json");
        for text in ["one", "two"] {
            store(&path, text).unwrap();
            assert_eq!(std::fs::read_to_string(&path).unwrap(), text);
        }
        assert_eq!(std::fs::read_dir(dir.join("new")).unwrap().count(), 1);
        std::fs::remove_dir_all(dir).unwrap();
    }
}
