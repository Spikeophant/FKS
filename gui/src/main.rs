//! Shows the keys and lighting the board really holds, and changes them.
//! Every write goes through the library's own set and restore functions.
mod access;
mod background;
mod backups;
mod board;
mod gk64;
mod lighting;
mod live;
mod report;
mod settings;
mod via;
mod writer;

use background::Outside;
use gk68::decode::{binding, position};
use gk68::keymap::{FN_MAC, FN_WIN, actions, command, fn_actions, fn_command, is_target, phrase};
use gk68::layout::{BASE, MAC, WIN};
use gk68::live::read_lights;
use gk68::live_keymap::{Keys, STUCK, read_keys};
use gk68::live_options::Change;
use gk68::live_switch::{RESET_FAILED, Switches, same_typed};
use gk68::rgb::{Lights, Paint};
use gk68::theme::Theme as KeyTheme;
use iced::widget::{
    button, column, combo_box, container, responsive, row, scrollable, space, text, text_input,
};
use iced::{
    Background, Border, Center, Color, Element, Fill, Size, Task, Theme, border, clipboard, theme,
    window,
};
use lighting::{Draft, Pick};
use settings::Settings;
use std::collections::BTreeMap;
use std::sync::mpsc::{Sender, channel};
use writer::{Backup, Event, Kind, Order};

// CyberPastel, desktop surfaces.
const BG: Color = iced::color!(0x1A1A2E);
const RAISED: Color = iced::color!(0x24243A);
const PANEL: Color = iced::color!(0x2C2C46);
const EDGE: Color = iced::color!(0x36364E);
const TEXT: Color = iced::color!(0xEBEBFF);
const MUTED: Color = iced::color!(0x8C8CB4);
const PURPLE: Color = iced::color!(0x7850DC);
const LILAC: Color = iced::color!(0xC8A5FF);
const ORCHID: Color = iced::color!(0xF091EB);
const CYAN: Color = iced::color!(0x64E1D2);
const SUCCESS: Color = iced::color!(0x50DC78);
const ERROR: Color = iced::color!(0xF06478);

const PHRASE_BOX: &str = "phrase";

#[derive(Clone, Copy, Debug, PartialEq)]
enum Keyboard {
    Gk68,
    If68,
    Gk64,
    Ut472,
}

impl Keyboard {
    const ALL: [Keyboard; 4] = [
        Keyboard::Gk68,
        Keyboard::If68,
        Keyboard::Gk64,
        Keyboard::Ut472,
    ];

    fn name(self) -> &'static str {
        match self {
            Keyboard::Gk68 => "GK68",
            Keyboard::If68 => "IF68",
            Keyboard::Gk64 => "GK64",
            Keyboard::Ut472 => "UT47.2",
        }
    }

    /// What the VIA page needs to know, for those it is for.
    fn via(self) -> Option<&'static gk68::via::Board> {
        match self {
            Keyboard::If68 => Some(&gk68::if68::IF68),
            Keyboard::Ut472 => Some(&gk68::ut472::UT472),
            Keyboard::Gk68 | Keyboard::Gk64 => None,
        }
    }
}

/// All that are plugged in. Only looks at what Linux lists, not at the keyboards.
fn plugged() -> Vec<Keyboard> {
    let there = |keyboard: &Keyboard| match keyboard {
        Keyboard::Gk68 => gk68::discover().is_ok(),
        Keyboard::If68 | Keyboard::Ut472 => keyboard.via().is_some_and(gk68::via::attached),
        Keyboard::Gk64 => gk68::semitek::attached(),
    };
    Keyboard::ALL.into_iter().filter(there).collect()
}

/// What is plugged in, every second. Only once it is the same twice, since a new
/// one cannot be opened right away.
fn watch() -> impl iced::futures::Stream<Item = Message> {
    let (events, stream) = iced::futures::channel::mpsc::unbounded();
    std::thread::spawn(move || {
        let look = || {
            let plugged = plugged();
            (
                access::locked(&plugged),
                access::untested(&plugged),
                plugged,
                gk68::report::boards(),
            )
        };
        let mut last = look();
        loop {
            std::thread::sleep(std::time::Duration::from_secs(1));
            let now = look();
            let steady = now == last;
            last = now;
            let (locked, untested, now, boards) = last.clone();
            if steady
                && events
                    .unbounded_send(Message::Access(access::Edit::Locked(locked)))
                    .is_err()
            {
                break;
            }
            if steady
                && events
                    .unbounded_send(Message::Access(access::Edit::Untested(untested)))
                    .is_err()
            {
                break;
            }
            if steady
                && events
                    .unbounded_send(Message::Report(report::Edit::Seen(boards)))
                    .is_err()
            {
                break;
            }
            if steady && events.unbounded_send(Message::Seen(now)).is_err() {
                break;
            }
        }
    });
    stream
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum View {
    Main,
    FnWin,
    FnMac,
    Lighting,
    Settings,
}

impl View {
    /// The Fn map this tab edits, if any.
    fn os(self) -> Option<u8> {
        match self {
            View::FnWin => Some(FN_WIN),
            View::FnMac => Some(FN_MAC),
            View::Main | View::Lighting | View::Settings => None,
        }
    }
}

/// An assignable action, shown by name in the search box.
#[derive(Clone, Debug, PartialEq)]
struct Choice(u32);

impl std::fmt::Display for Choice {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        match self.0 {
            0 => f.write_str("None"),
            value => f.write_str(&binding(value)),
        }
    }
}

/// One full read. Odd lighting does not hide the keys.
#[derive(Clone, Debug)]
struct Board {
    keys: Keys,
    lights: Result<Lights, String>,
    settings: Settings,
}

enum Status {
    Reading,
    Ready(Board),
    Failed(String),
}

/// A write in progress. Dropping `answer` undoes the change.
struct Job {
    kind: Kind,
    restoring: bool,
    /// Going back to a backup from the list.
    earlier: bool,
    /// Lighting read back after the write.
    lights: Option<Lights>,
    settings: Option<Settings>,
    profile: Option<u8>,
    answer: Sender<bool>,
    lines: Vec<String>,
    saved: Option<String>,
    ask: Option<&'static str>,
    left: u64,
    typed: String,
    wrong: bool,
    answered: bool,
    /// What to do once it ends.
    leaving: Option<Leaving>,
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Leaving {
    /// The window was closed.
    Close,
    Quit,
    /// The session ends, so nothing can wait for an answer.
    Stop,
}

struct App {
    /// None while only the tray icon is there.
    window: Option<window::Id>,
    /// Whether there is a tray icon to come back from. Without one, closing quits.
    tray: bool,
    /// Whether the user knows that closing keeps the app running, without and with a tray.
    explained: [bool; 2],
    /// Telling them now.
    explaining: bool,
    live: live::Live,
    /// Those that only an administrator may open.
    locked: Vec<Keyboard>,
    /// Those that are only read. The library refuses changes to them, too.
    untested: Vec<Keyboard>,
    setup: access::Setup,
    /// Those the user agreed to change.
    accepted: Vec<Keyboard>,
    /// Waits for that.
    asked_write: Option<Order>,
    report: report::Report,
    backups: backups::Backups,

    /// The one on display. The rest of this struct is about the GK68, except
    /// the seven fields after this one and those before it.
    keyboard: Keyboard,
    /// The one on display first, then others, which are only mentioned.
    plugged: Vec<Keyboard>,
    gk64: gk64::Status,
    gk64_edits: gk64::Edits,
    via: via::Status,
    layer: usize,
    place: Option<via::Place>,
    via_edits: via::Edits,
    job: Option<Job>,
    /// How the last write ended.
    outcome: Option<Result<&'static str, String>>,
    /// Backups from before each change made here, newest last.
    undo: Vec<Backup>,
    draft: Draft,
    /// A debounce value picked but not applied.
    debounce: Option<u8>,
    /// The same for one of the other settings.
    option: Option<Change>,
    /// Waiting for a second click before painting every effect.
    asked_paint: Option<Paint>,
    themes: Vec<Result<KeyTheme, String>>,
    status: Status,
    view: View,
    selected: Option<usize>,
    /// Changes per map: the four profiles, then both Fn maps. See App::map.
    plans: [BTreeMap<usize, u32>; 6],
    choices: combo_box::State<Choice>,
    fn_choices: combo_box::State<Choice>,
    copied: bool,
}

#[derive(Clone, Debug)]
enum Message {
    Read,
    /// What is plugged in, looked up for a new read.
    Plugged(Vec<Keyboard>),
    /// The same, while nothing was asked.
    Seen(Vec<Keyboard>),
    ViaLoaded(Result<gk68::via::State, String>),
    ShowLayer(usize),
    SelectPlace(via::Place),
    Via(via::Edit),
    Gk64Loaded(Result<Box<gk64::State>, String>),
    Gk64(gk64::Edit),
    Loaded(Result<Board, String>),
    Show(View),
    Select(usize),
    Assign(Choice),
    Unplan(usize),
    Clear,
    Copy,
    Apply,
    Pick(Pick),
    ResetDraft,
    ApplyLights,
    ApplyTheme,
    AskPaint(Paint),
    Paint(Paint),
    CancelPaint,
    PickDebounce(u8),
    ApplyDebounce,
    PickOption(Change),
    ApplyOption,
    SetSwitches(Switches),
    SetProfile(u8),
    Undo,
    Writer(Event),
    /// The writer's channel ended. Only news if it never said Done.
    WriterGone,
    Typed(String),
    Confirm,
    Cancel,
    Close,
    /// Closes the window after the explanation.
    Understood,
    Quit,
    /// A window is gone, asked for or not.
    Closed(window::Id),
    Outside(Outside),
    Access(access::Edit),
    /// Go on with the first change to a keyboard, or not.
    Accept,
    Decline,
    Report(report::Edit),
    Backups(backups::Edit),
    Live(live::Edit),
    LiveNews(live::News),
    Nothing,
}

/// There once the user was told that closing keeps the app running.
fn explained_file(tray: bool) -> std::io::Result<std::path::PathBuf> {
    Ok(gk68::state_dir()?.join(if tray {
        "tray-explained"
    } else {
        "no-tray-explained"
    }))
}

fn read_board() -> Result<Board, String> {
    let read = || {
        let mut dev = gk68::Device::open(&gk68::discover()?)?;
        let keys = read_keys(&mut dev)?;
        let lights = read_lights(&mut dev).map_err(|e| e.to_string());
        Ok(Board {
            keys,
            lights,
            settings: settings::read(&mut dev),
        })
    };
    read().map_err(|e: std::io::Error| e.to_string())
}

impl App {
    fn new(status: Status) -> Self {
        Self {
            // Replaced by the real one at the start.
            window: Some(window::Id::unique()),
            tray: false,
            explained: [false; 2],
            explaining: false,
            live: live::Live::default(),
            locked: vec![],
            untested: vec![],
            setup: access::Setup::default(),
            accepted: vec![],
            asked_write: None,
            report: report::Report::default(),
            backups: backups::Backups::default(),
            keyboard: Keyboard::Gk68,
            plugged: vec![Keyboard::Gk68],
            gk64: gk64::Status::Reading,
            gk64_edits: gk64::Edits::new(None),
            via: via::Status::Reading,
            layer: 0,
            place: None,
            via_edits: via::Edits::new(Keyboard::If68, &gk68::if68::IF68),
            job: None,
            outcome: None,
            undo: vec![],
            draft: Draft::default(),
            debounce: None,
            option: None,
            asked_paint: None,
            themes: lighting::themes(None),
            status,
            view: View::Main,
            selected: None,
            plans: Default::default(),
            choices: combo_box::State::new(actions().map(Choice).collect()),
            fn_choices: combo_box::State::new(fn_actions().map(Choice).collect()),
            copied: false,
        }
    }

    fn start() -> (Self, Task<Message>) {
        let mut app = Self::new(Status::Reading);
        let dir = gk68::config_dir();
        app.themes = lighting::themes(dir.as_ref().map(|dir| dir.join("themes")).as_deref());
        app.gk64_edits = gk64::Edits::new(dir.map(|dir| dir.join("layers")).as_deref());
        app.plugged = plugged();
        app.keyboard = app.plugged.first().copied().unwrap_or(app.keyboard);
        app.explained =
            [false, true].map(|tray| explained_file(tray).is_ok_and(|file| file.exists()));
        app.live = live::Live::load();
        app.locked = access::locked(&app.plugged);
        app.untested = access::untested(&app.plugged);
        app.accepted = access::accepted();
        let open = app.open_window();
        let live = app.follow_live();
        (app, Task::batch([open, live, Task::done(Message::Read)]))
    }

    fn open_window(&mut self) -> Task<Message> {
        let (id, open) = window::open(window::Settings {
            size: Size::new(1130.0, 860.0),
            // Closing goes through update, so a pending change is undone first.
            exit_on_close_request: false,
            ..Default::default()
        });
        self.window = Some(id);
        open.discard()
    }

    /// Shows the window, for the tray or a second launch.
    fn open(&mut self) -> Task<Message> {
        if let Some(id) = self.window {
            if let Some(job) = &mut self.job
                && job.leaving == Some(Leaving::Close)
            {
                job.leaving = None;
            }
            let look =
                window::request_user_attention(id, Some(window::UserAttention::Informational));
            return Task::batch([window::minimize(id, false), window::gain_focus(id), look]);
        }
        let open = self.open_window();
        // The keyboard was not followed meanwhile. Never two reads at once.
        if self.job.is_some() || self.reading() {
            return Task::batch([open, self.browse_live()]);
        }
        Task::batch([open, self.browse_live(), Task::done(Message::Read)])
    }

    /// Whether closing now would first explain that the app goes on.
    fn must_explain(&self) -> bool {
        self.stays() && !self.explained[usize::from(self.tray)] && self.window.is_some()
    }

    /// Whether the app goes on without its window. Without a tray, only if there is
    /// something to do. Starting the app again always brings the window back.
    fn stays(&self) -> bool {
        self.tray || self.live.any()
    }

    /// Closes the window, or quits if nothing could bring it back. Not during a write.
    fn close(&mut self) -> Task<Message> {
        if !self.stays() {
            return iced::exit();
        }
        if self.must_explain() && !self.explaining {
            self.explaining = true;
            return Task::none();
        }
        let told = std::mem::take(&mut self.explaining);
        let tray = self.tray;
        self.explained[usize::from(tray)] |= told;
        let close = self.window.take().map_or(Task::none(), window::close);
        let close = Task::batch([close, self.browse_live()]);
        if !told {
            return close;
        }
        // In a task, so tests leave no file. If it fails, they are told once more.
        let remember = async move { _ = explained_file(tray).and_then(std::fs::File::create) };
        Task::batch([close, Task::perform(remember, |()| Message::Nothing)])
    }

    /// Ends a write early, undoing what was not confirmed. False if there is none.
    fn leave_job(&mut self, leaving: Leaving) -> bool {
        let Some(job) = &mut self.job else {
            return false;
        };
        // Closing the window does not take back a quit.
        if leaving != Leaving::Close || job.leaving.is_none() {
            job.leaving = Some(leaving);
        }
        self.answer(false);
        true
    }

    fn outside(&mut self, event: Outside) -> Task<Message> {
        match event {
            Outside::Open => return self.open(),
            Outside::Tray(there) => {
                self.tray = there;
                self.explaining &= self.stays();
            }
            Outside::Quit if !self.leave_job(Leaving::Quit) => return iced::exit(),
            Outside::Stop if !self.leave_job(Leaving::Stop) => return iced::exit(),
            Outside::Quit | Outside::Stop => (),
        }
        Task::none()
    }

    fn write(&mut self, order: Order) -> Task<Message> {
        if self.untested.contains(&order.kind().keyboard()) {
            self.outcome = Some(Err(gk68::boards::UNTESTED.into()));
            return Task::none();
        }
        if !self.accepted.contains(&order.kind().keyboard()) {
            self.asked_write = Some(order);
            return Task::none();
        }
        let (answer, answers) = channel();
        self.outcome = None;
        self.job = Some(Job {
            kind: order.kind(),
            restoring: matches!(order, Order::Restore(_)),
            earlier: matches!(order, Order::Earlier(_)),
            lights: None,
            settings: None,
            profile: None,
            answer,
            lines: vec![],
            saved: None,
            ask: None,
            left: writer::SECONDS,
            typed: String::new(),
            wrong: false,
            answered: false,
            leaving: None,
        });
        // The thread starts only when iced runs the task, so tests never write.
        Task::future(async move { writer::start(order, answers) })
            .then(|events| Task::run(events, Message::Writer))
            .chain(Task::done(Message::WriterGone))
    }

    fn done(&mut self, result: Result<(), String>) -> Task<Message> {
        let after = self.finish(result);
        // There is a new backup now.
        Task::batch([after, self.backups.refresh()])
    }

    fn finish(&mut self, result: Result<(), String>) -> Task<Message> {
        let Some(job) = self.job.take() else {
            return Task::none();
        };
        let stuck = result
            .as_ref()
            .is_err_and(|e| e.contains(STUCK) || e.contains(RESET_FAILED));
        let failed = result.is_err();
        // These undo themselves. No backup means nothing was written.
        let undone = failed && matches!(
            job.kind,
            Kind::Keys | Kind::Fn | Kind::Switches | Kind::Option | Kind::Profile | Kind::ViaKeys(_) | Kind::ViaLights(_)
        ) && !stuck
            // One of the two maps may be written already.
            && !(job.earlier && job.kind == Kind::Fn);
        let left_changed = job.saved.is_some() && !undone;
        self.outcome = Some(result.map(|()| match job.kind {
            Kind::Gk64Layer if job.restoring => "Undone. Layer 3 has the earlier keys, Fn combos and macros again.",
            _ if job.restoring => "Undone. The earlier settings are back and verified.",
            Kind::Clock => "Done. The screen has the time of this computer.",
            Kind::Gk64Layer => "Done. The keyboard checked and stored it on layer 3. Press Fn+R to use it, and again to leave.",
            Kind::Gk64Lights => "Done. The keyboard checked and stored the theme on layer 3. Press Fn+R to see it.",
            _ if job.earlier && left_changed => "Done. The backup is on the keyboard again and verified.",
            _ if !left_changed => "Already set. Nothing was written.",
            Kind::Keys | Kind::ViaKeys(_) => "Done. The new keys are on the keyboard and verified.",
            Kind::Fn => "Done. The new Fn combos are on the keyboard and verified.",
            Kind::Lights | Kind::ViaLights(_) => "Done. The new lighting is on the keyboard and verified.",
            Kind::Paint => "Done. All 17 effects were written. Try Fn+[ and Fn+]. Undo brings back only the effect showing.",
            Kind::Debounce => "Done. The new debounce is on the keyboard and verified.",
            Kind::Option => "Done. The new setting is on the keyboard and verified.",
            Kind::Switches => "Done. The new switch type is on the keyboard and verified.",
            Kind::Profile => "Done. The keyboard is on the new profile.",
            Kind::Theme => "Done. The theme is on the keyboard and verified.",
        }));
        if job.restoring
            && !failed
            && let Some(n) = self.last_backup()
        {
            self.undo.remove(n);
        }
        if let Some(path) = job.saved.filter(|_| left_changed) {
            self.undo.push(Backup {
                kind: job.kind,
                path,
            });
        }
        // Stay open for anything that still needs attention.
        let attention = failed && (left_changed || job.restoring || stuck);
        match job.leaving {
            Some(Leaving::Stop) => return iced::exit(),
            Some(Leaving::Quit) if !attention => return iced::exit(),
            _ => (),
        }
        let close = job.leaving == Some(Leaving::Close) && !attention;
        if !failed && job.kind.lighting() {
            self.draft = Draft::default();
        }
        if !failed && matches!(job.kind, Kind::ViaLights(_)) {
            self.via_edits.light = via::Tweaks::default();
        }
        if !failed && job.kind == Kind::Gk64Layer {
            self.gk64_edits.draft = None;
        }
        if !failed && job.kind == Kind::Gk64Lights {
            self.gk64_edits.theme = None;
        }
        if !failed && job.kind == Kind::Debounce {
            self.debounce = None;
        }
        if !failed && job.kind == Kind::Option {
            self.option = None;
        }
        if close {
            let stays = self.must_explain();
            let task = self.close();
            if !stays {
                return task;
            }
        } else if self.window.is_none() {
            // It went away by itself, and this has to be seen.
            return self.open();
        }
        // The keys did not change, so what did is enough, and quick to read.
        if let (Some(lights), Status::Ready(board)) = (job.lights, &mut self.status) {
            board.lights = Ok(lights);
            return Task::none();
        }
        if let (Some(settings), Status::Ready(board)) = (job.settings, &mut self.status) {
            board.settings = settings;
            return Task::none();
        }
        // A verified switch changed no keys, and the board has all four profiles.
        if let (Some(profile), false, Status::Ready(board)) =
            (job.profile, failed, &mut self.status)
        {
            board.keys.profile = profile;
            self.selected = None;
            return Task::none();
        }
        self.update(Message::Read)
    }

    fn answer(&mut self, keep: bool) {
        if let Some(job) = &mut self.job
            && !job.answered
        {
            job.answered = true;
            let _ = job.answer.send(keep);
        }
    }

    fn update(&mut self, message: Message) -> Task<Message> {
        // During a write, only messages about that write count.
        let about_write = matches!(
            message,
            Message::Writer(_)
                | Message::WriterGone
                | Message::Typed(_)
                | Message::Confirm
                | Message::Cancel
                | Message::Close
                | Message::Closed(_)
                | Message::Outside(_)
        );
        if let Message::LiveNews(news) = message {
            self.live.hear(news);
            return Task::none();
        }
        if let Message::Access(edit) = message {
            return self.access(edit);
        }
        if let Message::Report(edit) = message {
            return self.report.update(edit);
        }
        if let Message::Backups(edit @ backups::Edit::Found(_)) = message {
            return backups::update(self, edit).1;
        }
        if self.job.is_some() && !about_write {
            return Task::none();
        }
        // These come by themselves, so they must not take back a question.
        if let Message::Outside(event) = message {
            return self.outside(event);
        }
        // Without a window the keyboards are left to other programs.
        if matches!(message, Message::Nothing)
            || (matches!(message, Message::Seen(_)) && self.window.is_none())
        {
            return Task::none();
        }
        if let (Message::Seen(list), false) = (&message, self.reading())
            && self.sorted(list.clone()) == self.plugged
        {
            return Task::none();
        }
        // Anything else in between takes the question back.
        if matches!(message, Message::Accept) {
            return self.accept();
        }
        self.asked_write = None;
        let asked = self.asked_paint.take();
        if !matches!(message, Message::Copy) {
            self.copied = false;
        }
        match message {
            // Looks first, since it may be another one now.
            Message::Read => {
                self.plugged = vec![self.keyboard];
                self.set_reading();
                return Task::perform(async { plugged() }, Message::Plugged);
            }
            Message::Plugged(list) => {
                self.plugged = self.sorted(list);
                let Some(&keyboard) = self.plugged.first() else {
                    return Task::none();
                };
                if keyboard != self.keyboard {
                    self.keyboard = keyboard;
                    self.outcome = None;
                }
                if let Some(board) = keyboard
                    .via()
                    .filter(|_| self.via_edits.keyboard != keyboard)
                {
                    // Plans are only for the keyboard they were made on.
                    self.via_edits = via::Edits::new(keyboard, board);
                    (self.layer, self.place) = (0, None);
                }
                self.set_reading();
                return match keyboard {
                    Keyboard::Gk68 => Task::perform(async { read_board() }, Message::Loaded),
                    Keyboard::If68 | Keyboard::Ut472 => {
                        let board = self.via_edits.board;
                        Task::perform(async { via::read(board) }, Message::ViaLoaded)
                    }
                    Keyboard::Gk64 => Task::perform(async { gk64::read() }, Message::Gk64Loaded),
                };
            }
            // Never while a read runs, so no two can overlap.
            Message::Seen(list) if !self.reading() => {
                let list = self.sorted(list);
                if list.first() != self.plugged.first() {
                    return self.update(Message::Read);
                }
                self.plugged = list;
            }
            Message::Seen(_) | Message::Decline => {}
            Message::ViaLoaded(Ok(state)) => {
                self.via_edits.drop_done(&state);
                self.via = via::Status::Ready(state);
            }
            Message::ViaLoaded(Err(e)) => self.via = via::Status::Failed(e),
            Message::Gk64Loaded(Ok(state)) => {
                self.gk64_edits.refresh(&state);
                self.gk64 = gk64::Status::Ready(state);
            }
            Message::Gk64Loaded(Err(e)) => self.gk64 = gk64::Status::Failed(e),
            Message::Gk64(edit) => {
                if let Some(order) = gk64::update(self, edit) {
                    return self.write(order);
                }
            }
            Message::ShowLayer(n) => {
                self.layer = n;
                self.via_edits.lighting = false;
            }
            Message::SelectPlace(at) => self.place = Some(at),
            Message::Via(edit) => {
                if let Some(order) = via::update(self, edit) {
                    return self.write(order);
                }
            }
            Message::Loaded(Ok(board)) => {
                // Drop plans the board already has, such as after key-set ran.
                let keys = &board.keys;
                let maps = keys.layers.iter().chain([&keys.fn_win, &keys.fn_mac]);
                for (plan, map) in self.plans.iter_mut().zip(maps) {
                    plan.retain(|&i, value| map[i] != *value);
                }
                self.status = Status::Ready(board);
            }
            Message::Loaded(Err(e)) => self.status = Status::Failed(e),
            Message::Show(view) => {
                self.view = view;
                self.selected = None;
            }
            Message::Select(i) => self.selected = Some(i),
            Message::Assign(Choice(value)) => {
                let Status::Ready(Board { keys, .. }) = &self.status else {
                    return Task::none();
                };
                let map = match self.view {
                    View::Main => keys.main(),
                    View::FnWin => &keys.fn_win[..],
                    View::FnMac => &keys.fn_mac[..],
                    View::Lighting | View::Settings => return Task::none(),
                };
                if let Some(i) = self.selected.filter(|&i| is_target(i)) {
                    let same = map[i] == value;
                    let plan = &mut self.plans[self.map()];
                    if same {
                        plan.remove(&i);
                    } else {
                        plan.insert(i, value);
                    }
                }
            }
            Message::Unplan(i) => {
                self.plans[self.map()].remove(&i);
            }
            Message::Clear => self.plans[self.map()].clear(),
            Message::Copy => {
                self.copied = true;
                return clipboard::write(self.command());
            }
            Message::Apply => {
                if matches!(self.status, Status::Ready(_)) && !self.planned().is_empty() {
                    return self.write(self.order());
                }
            }
            Message::Pick(pick) => {
                if let Status::Ready(Board {
                    lights: Ok(now), ..
                }) = &self.status
                {
                    self.draft.pick(pick, now);
                }
            }
            Message::AskPaint(paint) => self.asked_paint = Some(paint),
            Message::CancelPaint => {}
            Message::Paint(paint) => {
                if asked == Some(paint) && self.lights().is_some() {
                    return self.write(Order::Paint(paint));
                }
            }
            Message::PickDebounce(n) => self.debounce = Some(n),
            Message::ApplyDebounce => {
                if let (Status::Ready(_), Some(value)) = (&self.status, self.debounce) {
                    return self.write(Order::Debounce(value));
                }
            }
            Message::PickOption(change) => self.option = Some(change),
            Message::ApplyOption => {
                if let (Status::Ready(_), Some(change)) = (&self.status, self.option) {
                    return self.write(Order::Option(change));
                }
            }
            Message::SetSwitches(to) => {
                if matches!(self.status, Status::Ready(_)) {
                    return self.write(Order::Switches(to));
                }
            }
            Message::SetProfile(n) => {
                if matches!(self.status, Status::Ready(_)) && n != self.profile() {
                    return self.write(Order::Profile(n));
                }
            }
            Message::ResetDraft => self.draft = Draft::default(),
            Message::ApplyLights => {
                if let Some(now) = self.lights()
                    && self.draft.theme.is_none()
                {
                    return self.write(Order::Lights(self.draft.args(now)));
                }
            }
            Message::ApplyTheme => {
                if let (Some(now), Some(theme)) = (self.lights(), self.picked_theme()) {
                    let picture = Box::new(theme.picture());
                    return self.write(Order::Theme(picture, self.draft.level(now)));
                }
            }
            Message::Undo => {
                // Never while a read is using the keyboard.
                if let Some(n) = self.last_backup()
                    && !self.reading()
                {
                    return self.write(Order::Restore(self.undo[n].clone()));
                }
            }
            Message::Writer(Event::Done(result)) => return self.done(result),
            Message::Writer(event) => {
                let Some(job) = &mut self.job else {
                    return Task::none();
                };
                match event {
                    Event::Line(line) => job.lines.push(line),
                    Event::Saved(path) => job.saved = Some(path),
                    Event::Lights(lights) => job.lights = Some(lights),
                    Event::Settings(settings) => job.settings = Some(settings),
                    Event::Profile(profile) => job.profile = Some(profile),
                    Event::Left(left) => job.left = left,
                    Event::Ask(phrase) => {
                        job.ask = Some(phrase);
                        return iced::widget::operation::focus(PHRASE_BOX);
                    }
                    Event::Done(_) => unreachable!("handled above"),
                }
            }
            Message::WriterGone => {
                if self.job.is_some() {
                    return self.done(Err(format!("The writer stopped early. {STUCK}")));
                }
            }
            Message::Typed(typed) => {
                if let Some(job) = &mut self.job {
                    job.typed = typed;
                    job.wrong = false;
                }
            }
            Message::Confirm => {
                if let Some(job) = &mut self.job
                    && let Some(phrase) = job.ask
                {
                    if same_typed(&job.typed, phrase) {
                        self.answer(true);
                    } else {
                        job.wrong = true;
                    }
                }
            }
            Message::Cancel => self.answer(false),
            Message::Close | Message::Understood => {
                if !self.leave_job(Leaving::Close) {
                    return self.close();
                }
            }
            Message::Quit => return self.outside(Outside::Quit),
            // Ours are forgotten before they close, so this one was not asked for.
            Message::Closed(id) if self.window == Some(id) => {
                self.window = None;
                if !self.leave_job(Leaving::Close) {
                    return self.close();
                }
            }
            Message::Closed(_) => {}
            Message::Backups(edit) => {
                if matches!(edit, backups::Edit::Open) {
                    self.live.open = false;
                }
                let (order, task) = backups::update(self, edit);
                return order.map_or(task, |order| self.write(order));
            }
            Message::Live(edit) => {
                if matches!(edit, live::Edit::Open) {
                    self.backups.open = false;
                    let _ = self.report.update(report::Edit::Close);
                }
                if self.live.edit(edit) {
                    return self.follow_live();
                }
            }
            Message::Outside(_)
            | Message::LiveNews(_)
            | Message::Access(_)
            | Message::Report(_)
            | Message::Accept
            | Message::Nothing => unreachable!("handled above"),
        }
        Task::none()
    }

    /// Known only while nothing else is using the keyboard.
    fn lights(&self) -> Option<&Lights> {
        match &self.status {
            Status::Ready(board) => board.lights.as_ref().ok(),
            _ => None,
        }
    }

    fn picked_theme(&self) -> Option<&KeyTheme> {
        self.themes.get(self.draft.theme?)?.as_ref().ok()
    }

    /// The factory name, plus what the key sends now if that is different.
    fn key_name(&self, i: usize) -> String {
        let name = position(i);
        if self.view == View::Main {
            return name;
        }
        match &self.status {
            Status::Ready(Board { keys, .. }) if keys.main()[i] != BASE[i] => {
                format!("Fn + {name} (your {})", binding(keys.main()[i]))
            }
            _ => format!("Fn + {name}"),
        }
    }

    /// The newest backup of the keyboard on display.
    fn last_backup(&self) -> Option<usize> {
        self.undo
            .iter()
            .rposition(|backup| backup.kind.keyboard() == self.keyboard)
    }

    /// Stays with the one on display while it is there.
    fn sorted(&self, mut list: Vec<Keyboard>) -> Vec<Keyboard> {
        list.sort_by_key(|&keyboard| keyboard != self.keyboard);
        list
    }

    fn set_reading(&mut self) {
        match self.keyboard {
            Keyboard::Gk68 => self.status = Status::Reading,
            Keyboard::If68 | Keyboard::Ut472 => self.via = via::Status::Reading,
            Keyboard::Gk64 => self.gk64 = gk64::Status::Reading,
        }
    }

    /// Whether the keyboard on display is being read.
    fn reading(&self) -> bool {
        !self.plugged.is_empty()
            && match self.keyboard {
                Keyboard::Gk68 => matches!(self.status, Status::Reading),
                Keyboard::If68 | Keyboard::Ut472 => matches!(self.via, via::Status::Reading),
                Keyboard::Gk64 => matches!(self.gk64, gk64::Status::Reading),
            }
    }

    /// Whether the keyboard on display was read.
    fn is_ready(&self) -> bool {
        !self.plugged.is_empty()
            && match self.keyboard {
                Keyboard::Gk68 => matches!(self.status, Status::Ready(_)),
                Keyboard::If68 | Keyboard::Ut472 => matches!(self.via, via::Status::Ready(_)),
                Keyboard::Gk64 => matches!(self.gk64, gk64::Status::Ready(_)),
            }
    }

    /// The active one, or 0 while it is not known.
    fn profile(&self) -> u8 {
        match &self.status {
            Status::Ready(board) => board.keys.profile,
            _ => 0,
        }
    }

    /// Where the open tab keeps its planned changes.
    fn map(&self) -> usize {
        usize::from(self.view.os().map_or(self.profile(), |os| os + 4))
    }

    fn planned(&self) -> &BTreeMap<usize, u32> {
        &self.plans[self.map()]
    }

    fn changes(&self) -> Vec<(usize, u32)> {
        self.planned()
            .iter()
            .map(|(&i, &value)| (i, value))
            .collect()
    }

    /// What Apply sends.
    fn order(&self) -> Order {
        match self.view.os() {
            Some(os) => Order::Fn(os, self.changes()),
            None => Order::Keys(self.profile(), self.changes()),
        }
    }

    fn command(&self) -> String {
        match self.view.os() {
            Some(os) => fn_command(os, &self.changes()),
            None => command(&self.changes()),
        }
    }

    /// There is only one window.
    fn view_in(&self, _: window::Id) -> Element<'_, Message> {
        self.view()
    }

    fn view(&self) -> Element<'_, Message> {
        let reading = self.reading();
        let failed = match self.keyboard {
            Keyboard::Gk68 => matches!(self.status, Status::Failed(_)),
            Keyboard::If68 | Keyboard::Ut472 => matches!(self.via, via::Status::Failed(_)),
            Keyboard::Gk64 => matches!(self.gk64, gk64::Status::Failed(_)),
        };
        let (dot, state) = match () {
            _ if self.job.is_some() => (ORCHID, "Writing to the keyboard"),
            _ if self.is_locked() => (ORCHID, "No access yet"),
            _ if reading => (LILAC, "Reading the keyboard..."),
            _ if self.plugged.is_empty() => (MUTED, "No keyboard found"),
            _ if failed => (ERROR, "Not connected"),
            _ if self.keyboard == Keyboard::Gk64 => (SUCCESS, "Connected"),
            _ => (SUCCESS, "Connected, showing what the board holds"),
        };
        let name = self
            .plugged
            .first()
            .map(|keyboard| text(keyboard.name()).size(20).color(LILAC));
        let header = row![]
            .push(name)
            .extend([
                text("●").size(14).color(dot).into(),
                text(state).size(14).color(MUTED).into(),
                space::horizontal().into(),
                plain(
                    self.live.label(),
                    self.job
                        .is_none()
                        .then_some(Message::Live(live::Edit::Open)),
                ),
                plain(
                    self.backups.label(),
                    (self.backups.open || self.is_ready())
                        .then_some(Message::Backups(backups::Edit::Open))
                        .filter(|_| self.job.is_none()),
                ),
                plain(
                    "Read again",
                    (!reading && self.job.is_none()).then_some(Message::Read),
                ),
            ])
            // Otherwise closing the window does that.
            .push(
                self.stays()
                    .then(|| plain("Quit", self.job.is_none().then_some(Message::Quit))),
            )
            .spacing(10)
            .align_y(Center);
        let body = match &self.status {
            _ if let Some(job) = &self.job => writing(job),
            _ if self.report.open => report::view(self),
            _ if self.is_locked() => access::view(self),
            _ if self.live.open => live::view(self),
            _ if self.plugged.is_empty() => note(
                "Plug in a GK68, IF68, GK64 or UT47.2 by USB. It shows up here by itself.",
                MUTED,
            ),
            _ if self.backups.open && self.is_ready() => backups::view(self),
            _ if self.keyboard.via().is_some() => responsive(|room| via::view(self, room)).into(),
            _ if self.keyboard == Keyboard::Gk64 => {
                responsive(|room| gk64::view(self, room)).into()
            }
            Status::Reading => note("This takes a few seconds. Nothing is written.", MUTED),
            Status::Failed(e) => note(
                format!("{e}\n\nPlug the keyboard in by USB, close qmk.top, then read again."),
                ERROR,
            ),
            Status::Ready(board) => responsive(|room| self.board(board, room)).into(),
        };
        let mut page = column![header].spacing(18);
        if self.explaining && self.job.is_none() {
            let (title, words) = if self.tray {
                (
                    "Still there in the tray",
                    "Closing the window keeps the app running. Click its icon in the tray, or start the app \
                     again, to bring the window back. Quit is in the tray menu and at the top of this window.",
                )
            } else {
                (
                    "Still running without a window",
                    "Your live features need the app, so it keeps running. This desktop shows no tray icon. Start \
                     the app again to bring the window back. Quit is at the top of this window.",
                )
            };
            page = page.push(card(column![
                heading(title),
                text(words).size(14),
                row![
                    plain("Close window", Some(Message::Understood)),
                    plain("Quit instead", Some(Message::Quit))
                ]
                .spacing(10),
            ]));
        }
        if let [shown, others @ ..] = &self.plugged[..]
            && !others.is_empty()
        {
            let others = others
                .iter()
                .map(|other| other.name())
                .collect::<Vec<_>>()
                .join(" and ");
            let words = format!(
                "Also plugged in: {others}. To use another one, unplug the {}.",
                shown.name()
            );
            page = page.push(text(words).size(13).color(MUTED));
        }
        if self.untested.contains(&self.keyboard) && !self.plugged.is_empty() && !self.report.open {
            let words = "Nobody has tested this version of the keyboard yet, so the app only reads it. The README \
                         says how to test it.";
            page = page.push(text(words).size(13).color(ORCHID));
        }
        if self.job.is_none() && !self.report.open {
            page = page.push(report::offer(self, failed && !self.is_locked()));
        }
        if let (Some(result), None) = (&self.outcome, &self.job) {
            page = page.push(self.result(result, reading));
        }
        let page = container(page.push(body))
            .padding(24)
            .width(Fill)
            .height(Fill);
        // Writing and the explanation of closing go first.
        let guide = live::guide(self).filter(|_| {
            self.job.is_none() && !self.explaining && !self.is_locked() && !self.report.open
        });
        let question = access::question(self).filter(|_| self.job.is_none() && !self.explaining);
        iced::widget::stack![page].push(guide).push(question).into()
    }

    fn result<'a>(
        &'a self,
        result: &'a Result<&str, String>,
        reading: bool,
    ) -> Element<'a, Message> {
        let (color, words) = match result {
            Ok(words) => (SUCCESS, *words),
            Err(e) => (ERROR, e.as_str()),
        };
        let mut out = column![text(words).size(14).color(color)];
        if let Some(Backup { kind, path }) = self.last_backup().map(|n| &self.undo[n]) {
            let what = match kind {
                Kind::Keys | Kind::Fn => "keys",
                Kind::Lights | Kind::Paint => "lighting",
                Kind::Theme => "lighting and pictures",
                Kind::Debounce => "debounce",
                Kind::Option => "settings",
                Kind::Profile => "profile number",
                Kind::Switches => "switch types",
                Kind::ViaKeys(_) | Kind::ViaLights(_) | Kind::Clock => "keys, knob and lighting",
                Kind::Gk64Layer | Kind::Gk64Lights => "layer",
            };
            out = out.push(
                row![
                    plain(
                        "Undo last change",
                        (!reading && !self.plugged.is_empty()).then_some(Message::Undo)
                    ),
                    text(format!("Old {what} saved in {path}"))
                        .size(12)
                        .color(MUTED),
                ]
                .spacing(12)
                .align_y(Center),
            );
        }
        card(out)
    }

    fn board<'a>(
        &'a self,
        Board {
            keys,
            lights,
            settings,
        }: &'a Board,
        room: Size,
    ) -> Element<'a, Message> {
        let tab = |label, view| {
            let on = self.view == view;
            let color = if on { TEXT } else { MUTED };
            button(text(label).size(14).color(color))
                .padding([7, 16])
                .style(move |_, _| face(if on { PURPLE } else { RAISED }, EDGE, 1.0, TEXT))
                .on_press(Message::Show(view))
        };
        let tabs = row![
            tab("Keys", View::Main),
            tab("Fn (Windows)", View::FnWin),
            tab("Fn (Mac)", View::FnMac),
            tab("Lighting", View::Lighting),
            tab("Settings", View::Settings),
        ]
        .spacing(8);
        if self.view == View::Settings {
            let page = column![tabs, settings::view(self, settings)].spacing(14);
            return scrollable(page.padding(iced::Padding::ZERO.right(board::SCROLLBAR))).into();
        }
        let (map, default): (_, &[u32; 128]) = match self.view {
            View::Main | View::Lighting | View::Settings => (keys.main(), &BASE),
            View::FnWin => (&keys.fn_win[..], &WIN),
            View::FnMac => (&keys.fn_mac[..], &MAC),
        };
        let rows = board::rows();
        let scale = board::scale(room, board::longest(), rows.len());
        let lines = rows.into_iter().map(|line| {
            let caps = line.into_iter().map(|cap| match self.view {
                View::Lighting => self.lit_cap(cap, map, scale),
                _ => self.cap(cap, map, default, scale),
            });
            row(caps).spacing(board::GAP * scale).into()
        });
        let page = column![tabs, keyboard(lines, scale)].spacing(14);
        let page = if self.view == View::Lighting {
            let (effect, now) = match lights {
                Ok(now) => (lighting::effect(self, now), Some(now)),
                Err(e) => (
                    note(format!("The lighting cannot be changed here: {e}"), ERROR),
                    None,
                ),
            };
            let themes = column![lighting::theme_list(self, now)]
                .push(now.map(|_| lighting::paint_card(self.asked_paint)))
                .spacing(16)
                .width(330);
            page.push(row![effect, themes].spacing(16))
        } else {
            page.push((self.view == View::Main).then(|| self.profiles()))
                .push(self.legend())
                .push(row![self.editor(map, default), self.plan()].spacing(16))
        };
        // Keep clear of the scrollbar.
        scrollable(page.padding(iced::Padding::ZERO.right(board::SCROLLBAR))).into()
    }

    /// Switches at once. Undo and the profile buttons both lead back.
    fn profiles(&self) -> Element<'_, Message> {
        let chips = (0..4).map(|n| {
            chip_button(
                format!("Profile {}", n + 1),
                n == self.profile(),
                Message::SetProfile(n),
            )
        });
        row![
            row(chips).spacing(6),
            hint("Each profile has its own keys. Fn combos, lighting and settings are shared."),
        ]
        .spacing(14)
        .align_y(Center)
        .into()
    }

    fn legend(&self) -> Element<'_, Message> {
        row![
            swatch(CYAN, "Changed from factory"),
            swatch(ORCHID, "Planned"),
            swatch(MUTED, "Protected"),
        ]
        .spacing(20)
        .into()
    }

    /// A key in the color of the picked theme.
    fn lit_cap<'a>(&self, cap: board::Cap, map: &[u32], scale: f32) -> Element<'a, Message> {
        let label = board::short(&binding(map[cap.slot]));
        let color = self.picked_theme().and_then(|theme| theme.color(cap.slot));
        let ink = color.map_or(MUTED, lighting::screen);
        let (edge, width) = if color.is_some() {
            (ink, 1.5)
        } else {
            (EDGE, 1.0)
        };
        let round = position(cap.slot).starts_with("Knob");
        container(text(label).size(board::letters(scale)).color(ink))
            .center_x(cap.width * scale)
            .center_y(board::KEY * scale)
            .style(move |_| {
                let radius = if round { board::KEY * scale / 2.0 } else { 7.0 };
                container::Style {
                    border: Border {
                        color: edge,
                        width,
                        radius: border::radius(radius),
                    },
                    ..panel(PANEL)
                }
            })
            .into()
    }

    fn cap<'a>(
        &self,
        cap: board::Cap,
        map: &[u32],
        default: &[u32; 128],
        scale: f32,
    ) -> Element<'a, Message> {
        let i = cap.slot;
        let main = self.view == View::Main;
        let plan = self.planned().get(&i);
        let value = plan.copied().unwrap_or(map[i]);
        // The Fn maps leave most keys alone. Show those dimly as the plain key.
        let idle = !main && value == 0;
        let label = if idle { position(i) } else { binding(value) };
        let edge = if self.selected == Some(i) {
            (PURPLE, 2.5)
        } else if plan.is_some() {
            (ORCHID, 2.0)
        } else if map[i] != default[i] {
            (CYAN, 2.0)
        } else {
            (EDGE, 1.0)
        };
        let ink = if idle || !is_target(i) { MUTED } else { TEXT };
        let round = position(i).starts_with("Knob");
        button(
            text(board::short(&label))
                .size(board::letters(scale))
                .color(ink)
                .center()
                .width(Fill)
                .height(Fill),
        )
        .padding(1)
        .width(cap.width * scale)
        .height(board::KEY * scale)
        .style(move |_, status| {
            let hover = matches!(status, button::Status::Hovered);
            let mut style = face(if hover { EDGE } else { PANEL }, edge.0, edge.1, ink);
            if round {
                style.border.radius = border::radius(board::KEY * scale / 2.0);
            }
            style
        })
        .on_press(Message::Select(i))
        .into()
    }

    fn editor<'a>(&'a self, map: &[u32], default: &[u32; 128]) -> Element<'a, Message> {
        let Some(i) = self.selected else {
            return card(column![
                heading("Key"),
                hint("Click a key to see or change it.")
            ]);
        };
        let line = |name, value: String| {
            row![
                text(name).size(14).color(MUTED).width(80),
                text(value).size(14)
            ]
        };
        let mut out = column![
            heading(self.key_name(i)),
            line("Now", binding(map[i])),
            line("Factory", binding(default[i])),
        ]
        .spacing(8);
        if !is_target(i) {
            out = out.push(hint("Protected, so you can always fix the keyboard."));
        } else {
            let choices = if self.view == View::Main {
                &self.choices
            } else {
                &self.fn_choices
            };
            let current = self.planned().get(&i).copied().unwrap_or(map[i]);
            out = out.push(
                combo_box(
                    choices,
                    "Search for an action",
                    Some(&Choice(current)),
                    Message::Assign,
                )
                .size(14.0)
                .width(Fill),
            );
            if current != default[i] {
                out = out.push(plain(
                    "Back to factory",
                    Some(Message::Assign(Choice(default[i]))),
                ));
            }
        }
        card(out)
    }

    fn plan(&self) -> Element<'_, Message> {
        let main = self.view == View::Main;
        let mut out = column![heading("Planned changes")].spacing(8);
        if self.planned().is_empty() {
            return card(out.push(hint("None yet. Click a key and pick an action.")));
        }
        for (&i, &value) in self.planned() {
            let label = format!("{}  →  {}", self.key_name(i), Choice(value));
            out = out.push(
                row![
                    text(label).size(14).width(Fill),
                    plain("Remove", Some(Message::Unplan(i))),
                ]
                .align_y(Center),
            );
        }
        let slots: Vec<_> = self.planned().keys().copied().collect();
        if let (true, Err(e)) = (main, phrase(&slots)) {
            return card(out.push(text(e.to_string()).size(13).color(ERROR)));
        }
        let copy = if self.copied {
            "Copied"
        } else {
            "Copy command"
        };
        out = out
            .push(hint(if main {
                "Apply saves the old keys, writes, checks every key, then asks you to type a phrase. \
                 Without it, the old keys come back."
            } else {
                "Apply saves the old combos, writes, then checks every key. \
                 If a check fails, the old combos come back."
            }))
            .push(
                row![primary("Apply to keyboard", Message::Apply), plain("Clear all", Some(Message::Clear))]
                    .spacing(8),
            )
            .push(hint("Or run this in a terminal, in the project folder:"))
            .push(
                container(text(self.command()).size(13).color(CYAN))
                    .padding(10)
                    .width(Fill)
                    .style(|_| panel(BG)),
            )
            .push(plain(copy, Some(Message::Copy)));
        card(out)
    }
}

fn writing(job: &Job) -> Element<'_, Message> {
    let title = match job.kind {
        _ if job.restoring => "Putting the old settings back",
        Kind::Keys | Kind::Fn | Kind::ViaKeys(_) => "Applying your changes",
        Kind::Lights | Kind::ViaLights(_) => "Changing the lighting",
        Kind::Clock => "Setting the clock on the screen",
        Kind::Gk64Layer => "Storing layer 3",
        Kind::Gk64Lights => "Storing the theme on layer 3",
        Kind::Paint => "Painting all effects",
        Kind::Theme => "Storing the theme",
        Kind::Debounce => "Changing the debounce",
        Kind::Option => "Changing the setting",
        Kind::Profile => "Switching the profile",
        Kind::Switches => "Changing the switch type",
    };
    let mut out = column![heading(title)];
    for line in &job.lines {
        out = out.push(text(line).size(14).color(MUTED));
    }
    let busy = "Working. Leave the keyboard plugged in.";
    let Some(phrase) = job.ask.filter(|_| !job.answered) else {
        return card(out.push(hint(busy)));
    };
    let name = job.kind.keyboard().name();
    let ask = format!("The change is live. To keep it, type this on the {name}, then Enter:");
    let say = if job.wrong {
        "That does not match. Try again."
    } else {
        ""
    };
    card(
        out.push(text(ask).size(15))
            .push(text(phrase).size(24).color(CYAN))
            .push(
                text_input("Type it here", &job.typed)
                    .id(PHRASE_BOX)
                    .size(18)
                    .on_input(Message::Typed)
                    .on_submit(Message::Confirm),
            )
            .push(text(say).size(13).color(ERROR))
            .push(
                row![
                    plain("Undo now", Some(Message::Cancel)),
                    text(format!(
                        "Undoes itself in {} seconds, or if you close this window.",
                        job.left
                    ))
                    .size(13)
                    .color(MUTED),
                ]
                .spacing(12)
                .align_y(Center),
            ),
    )
}

fn chip_button<'a>(
    label: impl text::IntoFragment<'a>,
    on: bool,
    message: Message,
) -> Element<'a, Message> {
    button(text(label).size(13).color(if on { TEXT } else { MUTED }))
        .padding([5, 11])
        .style(move |_, _| face(if on { PURPLE } else { PANEL }, EDGE, 1.0, TEXT))
        .on_press(message)
        .into()
}

fn primary<'a>(label: &'a str, message: Message) -> Element<'a, Message> {
    button(text(label).size(14).color(TEXT))
        .padding([7, 16])
        .style(|_, _| face(PURPLE, PURPLE, 1.0, TEXT))
        .on_press(message)
        .into()
}

fn face(fill: Color, edge: Color, width: f32, ink: Color) -> button::Style {
    button::Style {
        background: Some(Background::Color(fill)),
        text_color: ink,
        border: Border {
            color: edge,
            width,
            radius: border::radius(7),
        },
        ..button::Style::default()
    }
}

fn panel(fill: Color) -> container::Style {
    container::Style {
        background: Some(Background::Color(fill)),
        border: Border {
            color: EDGE,
            width: 1.0,
            radius: border::radius(12),
        },
        ..container::Style::default()
    }
}

fn plain<'a>(label: &'a str, message: Option<Message>) -> Element<'a, Message> {
    let ink = if message.is_some() { TEXT } else { MUTED };
    button(text(label).size(13).color(ink))
        .padding([6, 12])
        .style(move |_, _| face(PANEL, EDGE, 1.0, ink))
        .on_press_maybe(message)
        .into()
}

fn card<'a>(content: iced::widget::Column<'a, Message>) -> Element<'a, Message> {
    container(content.spacing(10))
        .padding(16)
        .width(Fill)
        .style(|_| panel(RAISED))
        .into()
}

/// Rows of keys in a frame as wide as the window.
fn keyboard<'a>(
    lines: impl IntoIterator<Item = Element<'a, Message>>,
    scale: f32,
) -> Element<'a, Message> {
    container(column(lines).spacing(board::GAP * scale))
        .center_x(Fill)
        .padding(board::PADDING)
        .style(|_| panel(RAISED))
        .into()
}

fn heading<'a>(label: impl text::IntoFragment<'a>) -> Element<'a, Message> {
    text(label).size(17).color(LILAC).into()
}

fn hint<'a>(label: &'a str) -> Element<'a, Message> {
    text(label).size(13).color(MUTED).into()
}

fn note<'a>(label: impl text::IntoFragment<'a>, color: Color) -> Element<'a, Message> {
    card(column![text(label).size(15).color(color)])
}

fn swatch<'a>(color: Color, label: &'a str) -> Element<'a, Message> {
    row![
        text("■").size(13).color(color),
        text(label).size(13).color(MUTED)
    ]
    .spacing(6)
    .into()
}

fn cyberpastel() -> Theme {
    let palette = theme::Palette {
        background: BG,
        text: TEXT,
        primary: PURPLE,
        success: SUCCESS,
        warning: LILAC,
        danger: ERROR,
    };
    Theme::custom("CyberPastel", palette)
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    // Held until the last write is over, so a new one waits for that.
    let Some(_instance) = background::claim()? else {
        println!("The app is running already. Its window was asked to show.");
        return Ok(());
    };
    background::catch_signals()?;
    // A daemon goes on without a window.
    let result = iced::daemon(App::start, App::update, App::view_in)
        .title("GK68")
        .theme(|_: &App, _| cyberpastel())
        .subscription(|_: &App| {
            iced::Subscription::batch([
                window::close_requests().map(|_| Message::Close),
                window::close_events().map(Message::Closed),
                iced::Subscription::run(watch),
                iced::Subscription::run(background::events).map(Message::Outside),
                iced::Subscription::run(live::news).map(Message::LiveNews),
            ])
        })
        .run();
    writer::finish();
    live::finish();
    Ok(result?)
}

#[cfg(test)]
mod tests {
    use super::*;
    use gk68::Page;
    use gk68::keymap::KeyFrame;
    use gk68::live::Port;
    use iced::futures::channel::mpsc::{UnboundedSender, unbounded};
    use iced::futures::executor::block_on_stream;
    use iced_test::Simulator;
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::sync::mpsc::Receiver;
    use std::sync::{Arc, Mutex};
    use std::time::Duration;

    const CAPS: usize = 3;

    const RAIN: [u8; 7] = [6, 2, 4, 8, 150, 150, 150];

    fn lights(values: [u8; 7]) -> Lights {
        let mode = gk68::rgb::MODES.iter().find(|m| m.id == values[0]).unwrap();
        Lights { values, mode }
    }

    /// On profile 1, with factory keys on the others.
    fn keys(main: Vec<u32>) -> Keys {
        let factory = || BASE.to_vec();
        let layers = [main, factory(), factory(), factory()];
        Keys {
            profile: 0,
            layers,
            fn_win: WIN.to_vec(),
            fn_mac: MAC.to_vec(),
        }
    }

    fn loaded(main: Vec<u32>) -> Message {
        let keys = keys(main);
        Message::Loaded(Ok(Board {
            keys,
            lights: Ok(lights(RAIN)),
            settings: settings(),
        }))
    }

    fn settings() -> Settings {
        Settings {
            switches: Ok(Switches::Mechanical),
            ..settings::read(&mut fake())
        }
    }

    #[test]
    fn closing_keeps_it_running_only_with_a_tray() {
        let mut app = ready();
        app.window = Some(window::Id::unique());
        let exits = |task: Task<Message>| {
            let stream = iced_test::runtime::task::into_stream(task);
            stream.is_some_and(|stream| {
                block_on_stream(stream)
                    .any(|action| matches!(action, iced_test::runtime::Action::Exit))
            })
        };
        assert!(exits(app.update(Message::Close)));
        assert!(app.window.is_some());
        let _ = app.update(Message::Outside(Outside::Tray(true)));
        // Told once, and still open until then.
        assert!(!exits(app.update(Message::Close)));
        assert!(app.explaining && app.window.is_some());
        click(&mut app, "Close window");
        assert!(app.window.is_none() && app.explained[1] && !app.explaining);
        // Hidden, it leaves the keyboards alone.
        let _ = app.update(Message::Seen(vec![Keyboard::If68]));
        assert!(app.keyboard == Keyboard::Gk68 && !app.reading());
        let _ = app.update(Message::Outside(Outside::Open));
        assert!(app.window.is_some());
        let _ = app.update(Message::Close);
        assert!(app.window.is_none(), "told already");
        assert!(exits(app.update(Message::Outside(Outside::Quit))));
    }

    #[test]
    fn live_features_keep_it_running_without_a_tray() {
        let mut app = ready();
        plug(&mut app, &[Keyboard::If68]);
        click(&mut app, "Live features");
        click(&mut app, "Live page");
        assert!(!app.stays(), "it only asks");
        click(&mut app, "Cancel");
        click(&mut app, "Live page");
        click(&mut app, "I understand, turn it on");
        assert!(app.stays() && !app.tray);
        // The tray is not mentioned, since there is none.
        let _ = app.update(Message::Close);
        assert!(app.explaining && ui(&app).find("Still running without a window").is_ok());
        click(&mut app, "Close window");
        assert!(app.window.is_none() && app.explained == [true, false]);
        let _ = app.update(Message::Outside(Outside::Open));
        assert!(app.window.is_some());
        // With a tray that is told once more.
        let _ = app.update(Message::Outside(Outside::Tray(true)));
        let _ = app.update(Message::Close);
        assert!(app.explaining && app.window.is_some());
        let _ = app.update(Message::Outside(Outside::Tray(false)));
        let _ = app.update(Message::Live(live::Edit::Turn(
            gk68_live::Kind::Screen,
            None,
        )));
        assert!(!app.stays());
        click(&mut app, "Back to the keyboard");
        assert!(ui(&app).find("Live features").is_ok());
    }

    #[test]
    fn live_features_are_only_those_of_plugged_in_keyboards() {
        let titles = ["IF68 screen", "GK64 lights", "GK68 message alerts"];
        let shown = |app: &App| titles.map(|title| ui(app).find(title).is_ok());
        let mut app = ready();
        let _ = app.update(Message::Live(live::Edit::Open));
        for (keyboards, expected) in [
            (&[Keyboard::Gk68][..], [false, false, true]),
            (&[Keyboard::If68], [true, false, false]),
            (&[Keyboard::Gk64, Keyboard::If68], [true, true, false]),
            (&[Keyboard::Ut472], [false; 3]),
        ] {
            plug(&mut app, keyboards);
            assert_eq!(shown(&app), expected, "{keyboards:?}");
        }
        assert!(
            ui(&app)
                .find("There are no live features for the UT47.2.")
                .is_ok()
        );
        let _ = app.update(Message::Plugged(vec![]));
        assert!(
            shown(&app) == [false; 3]
                && ui(&app)
                    .find("No keyboard found. Plug one in by USB to see what it can do.")
                    .is_ok()
        );
        // One that is on can still be turned off without its keyboard.
        plug(&mut app, &[Keyboard::Gk64]);
        click(&mut app, "On");
        click(&mut app, "I understand, turn it on");
        plug(&mut app, &[Keyboard::If68]);
        assert!(
            ui(&app)
                .find("GK64 lights is on and waits for its keyboard.")
                .is_ok()
        );
        click(&mut app, "Turn off");
        assert!(!app.stays() && ui(&app).find("Turn off").is_err());
    }

    #[test]
    fn the_if68_says_which_keys_show_its_page() {
        let mut app = ready();
        plug(&mut app, &[Keyboard::If68]);
        let has = |app: &App, words: &str| ui(app).find(words).is_ok();
        let _ = app.update(Message::Live(live::Edit::Open));
        click(&mut app, "Live page");
        assert!(!has(&app, "Got it"), "it is not on yet");
        click(&mut app, "I understand, turn it on");
        // The keys were not read yet.
        app.locked = vec![Keyboard::If68];
        assert!(!has(&app, "Got it"), "it cannot run yet");
        app.locked.clear();
        assert!(
            has(&app, "Fn+P")
                && has(
                    &app,
                    "That is the factory setting. Your keys could not be read just now."
                )
        );
        // No key has the action, as the fixture has it.
        let mut state = via_state();
        let _ = app.update(Message::ViaLoaded(Ok(state.clone())));
        assert!(!has(&app, "Fn+P"));
        // On Fn+Q for Windows, and Fn+W for Mac.
        (state.layers[0][17], state.layers[2][17]) = (0x14, 0x7e10);
        (state.layers[1][18], state.layers[3][18]) = (0x1a, 0x7e10);
        let _ = app.update(Message::ViaLoaded(Ok(state)));
        assert!(has(&app, "Fn+Q or Fn+W"));
        assert!(has(
            &app,
            "Every GIF slot shows the live page, so it does not matter which one you are on."
        ));
        click(&mut app, "Got it");
        assert!(
            !has(&app, "Got it") && has(&app, "To see it, press Fn+Q or Fn+W on the keyboard.")
        );
        // Turning it off closes the note too, and the GK64 needs none.
        click(&mut app, "Live page");
        assert!(has(&app, "Got it"));
        let _ = app.update(Message::Live(live::Edit::Turn(
            gk68_live::Kind::Screen,
            None,
        )));
        assert!(!has(&app, "Got it"));
        plug(&mut app, &[Keyboard::Gk64]);
        click(&mut app, "On");
        click(&mut app, "I understand, turn it on");
        assert!(!has(&app, "Got it"));
    }

    #[test]
    fn a_locked_keyboard_asks_for_access() {
        let mut app = ready();
        let locked = |list: &[Keyboard]| Message::Access(access::Edit::Locked(list.into()));
        let has = |app: &App, words: &str| ui(app).find(words).is_ok();
        // Another one does not get in the way.
        let _ = app.update(locked(&[Keyboard::If68]));
        assert!(!has(&app, "Allow access"));
        plug(&mut app, &[Keyboard::If68]);
        assert!(has(&app, "Allow access to the IF68") && has(&app, "No access yet"));
        let _ = app.update(Message::ViaLoaded(Err("Cannot open".into())));
        click(&mut app, "Allow access");
        assert!(has(&app, "Waiting for the password...") && !has(&app, "Allow access"));
        let _ = app.update(Message::Access(access::Edit::Ended(Err(
            "No password".into()
        ))));
        assert!(has(&app, "No password"));
        click(&mut app, "Try again");
        let _ = app.update(Message::Access(access::Edit::Ended(Ok(()))));
        assert!(!has(&app, "Try again") && app.is_locked());
        // It is read as soon as it can be, but never twice at once.
        let _ = app.update(locked(&[]));
        assert!(!app.is_locked() && app.reading());
        plug(&mut app, &[Keyboard::If68]);
        let _ = app.update(locked(&[Keyboard::If68]));
        assert!(app.reading());
        let _ = app.update(locked(&[]));
        assert!(app.is_locked(), "a read is still running");
        let _ = app.update(Message::ViaLoaded(Err("Cannot open".into())));
        let _ = app.update(locked(&[]));
        assert!(!app.is_locked() && app.reading());
    }

    #[test]
    fn the_first_change_to_a_keyboard_is_agreed_to() {
        let mut app = ready();
        app.accepted.clear();
        let clock = || writer::Order::Clock;
        let has = |app: &App, words: &str| ui(app).find(words).is_ok();
        let _ = app.write(clock());
        assert!(app.job.is_none() && has(&app, "Before the first change to your IF68"));
        click(&mut app, "Cancel");
        assert!(app.job.is_none() && !has(&app, "Cancel") && app.accepted.is_empty());
        // One that is unplugged meanwhile is not changed.
        let _ = app.write(clock());
        plug(&mut app, &[Keyboard::Gk64]);
        let _ = app.update(Message::Accept);
        assert!(app.job.is_none() && app.accepted.is_empty());
        let _ = app.write(clock());
        click(&mut app, "I understand, change it");
        assert!(app.job.is_some() && app.accepted == [Keyboard::If68]);
        app.job = None;
        let _ = app.write(clock());
        assert!(app.job.is_some(), "asked once");
        app.job = None;
        // The others ask for themselves.
        let _ = app.write(Order::Debounce(3));
        assert!(app.job.is_none() && has(&app, "Before the first change to your GK68"));
    }

    #[test]
    fn an_untested_version_is_only_read() {
        let mut app = ready();
        let has = |app: &App, words: &str| ui(app).find(words).is_ok();
        let banner = "Nobody has tested this version of the keyboard yet, so the app only reads it. The README says how to test it.";
        plug(&mut app, &[Keyboard::If68]);
        let _ = app.update(Message::ViaLoaded(Ok(via_state())));
        assert!(!has(&app, banner));
        let _ = app.update(Message::Access(access::Edit::Untested(vec![
            Keyboard::If68,
        ])));
        assert!(has(&app, banner));
        app.accepted.clear();
        let _ = app.write(Order::Clock);
        assert!(app.job.is_none() && app.asked_write.is_none());
        assert_eq!(app.outcome, Some(Err(gk68::boards::UNTESTED.into())));
        // The others are not held back.
        app.accepted = Keyboard::ALL.into();
        let _ = app.write(Order::Debounce(3));
        assert!(app.job.is_some());
    }

    /// A keyboard with the interfaces of the IF68 and another name, as Linux would list it.
    fn lookalike(name: &str) -> gk68::report::Board {
        let root = std::env::temp_dir().join(format!("gk68-gui-{name}-{}", std::process::id()));
        let usb = root.join("1-2");
        for (number, protocol, descriptor) in [
            ("00", "01", &[5, 1][..]),
            ("01", "00", gk68::if68::IF68.usb.descriptor),
        ] {
            let dir = usb.join(format!("1-2:1.{number}"));
            std::fs::create_dir_all(dir.join("0003:1.1/hidraw/hidraw-none")).unwrap();
            for (file, text) in [
                ("bInterfaceNumber", number),
                ("bInterfaceClass", "03"),
                ("bInterfaceSubClass", "00"),
                ("bInterfaceProtocol", protocol),
            ] {
                std::fs::write(dir.join(file), text).unwrap();
            }
            std::fs::write(dir.join("0003:1.1/report_descriptor"), descriptor).unwrap();
        }
        for (file, text) in [
            ("idVendor", "1234"),
            ("idProduct", "5678"),
            ("product", name),
            ("bcdDevice", "0100"),
        ] {
            std::fs::write(usb.join(file), text).unwrap();
        }
        let board = gk68::report::boards_in(&root).remove(0);
        std::fs::remove_dir_all(root).unwrap();
        board
    }

    #[test]
    fn an_unsupported_keyboard_can_be_reported() {
        let mut app = ready();
        let has = |app: &App, words: &str| ui(app).find(words).is_ok();
        let seen = |list: Vec<_>| Message::Report(report::Edit::Seen(list));
        assert!(!has(&app, "Report a keyboard"), "nothing to report");
        let _ = app.update(Message::Plugged(vec![]));
        assert!(has(&app, "Is your keyboard plugged in, but not found?"));
        let board = lookalike("Other 68");
        let _ = app.update(seen(vec![board.clone()]));
        assert!(has(
            &app,
            "Other 68 (1234:5678) is not supported yet, but it looks like a VIA keyboard, which the app knows."
        ));
        click(&mut app, "Report a keyboard");
        assert!(has(&app, "This is all of the report") && has(&app, board.text(None).as_str()));
        // It is asked only after a yes, and once.
        let agree = || Message::Report(report::Edit::Agree);
        let _ = app.update(agree());
        assert!(!has(&app, "Asking the keyboard..."));
        click(&mut app, "Ask the keyboard");
        click(&mut app, "Cancel");
        let _ = app.update(agree());
        assert!(!has(&app, "Asking the keyboard..."));
        click(&mut app, "Ask the keyboard");
        click(&mut app, "I understand, ask it once");
        assert!(has(&app, "Asking the keyboard..."));
        let answer = Ok("VIA 12".to_string());
        let _ = app.update(Message::Report(report::Edit::Answered(
            Box::new(board.clone()),
            answer.clone(),
        )));
        assert!(has(&app, "It answered: VIA 12") && has(&app, board.text(Some(&answer)).as_str()));
        assert!(!has(&app, "Ask the keyboard"));
        // The answer and the yes were for that one only.
        let other = lookalike("Another 68");
        let _ = app.update(seen(vec![other.clone()]));
        assert!(!has(&app, "This is all of the report"));
        click(&mut app, "Another 68 (1234:5678)");
        assert!(has(&app, "Ask the keyboard") && has(&app, other.text(None).as_str()));
        click(&mut app, "Close");
        assert!(!app.report.open && has(&app, "No keyboard found"));
    }

    #[test]
    fn news_of_live_features_change_nothing_else() {
        let mut app = ready();
        app.asked_paint = Some(Paint::Dazzle);
        let status = gk68_live::Report::Status(gk68_live::Kind::Screen, gk68_live::Status::Away);
        for report in [
            status,
            gk68_live::Report::App("Signal".into()),
            gk68_live::Report::App("signal".into()),
        ] {
            let _ = app.update(Message::LiveNews(live::News::Report(report)));
        }
        assert!(app.asked_paint.is_some());
        click(&mut app, "Live features");
        click(&mut app, "Signal");
        click(&mut app, "On");
        assert!(ui(&app).find("I understand, turn it on").is_ok());
    }

    #[test]
    fn a_question_survives_what_comes_from_outside() {
        let mut app = ready();
        app.asked_paint = Some(Paint::Dazzle);
        let _ = app.update(Message::Outside(Outside::Tray(true)));
        assert!(app.asked_paint.is_some());
    }

    #[test]
    fn leaving_waits_for_the_undo() {
        for (event, hidden) in [
            (Message::Close, true),
            (Message::Outside(Outside::Quit), false),
            (Message::Outside(Outside::Stop), false),
        ] {
            let dev = fake();
            let (mut app, order) = applying();
            (app.window, app.tray, app.explained) = (Some(window::Id::unique()), true, [true; 2]);
            drive(&mut app, &dev, order, |app| {
                let _ = app.update(event.clone());
                // Closing after that changes nothing.
                let _ = app.update(Message::Close);
                assert!(app.window.is_some() && app.job.as_ref().unwrap().answered);
            });
            assert_eq!((dev.main(), dev.writes()), (BASE.to_vec(), 2));
            assert_eq!(app.window.is_none(), hidden, "{event:?}");
            assert!(!matches!(app.status, Status::Reading));
        }
    }

    #[test]
    fn a_failed_undo_brings_a_lost_window_back() {
        let dev = Fake {
            accept: 1,
            ..fake()
        };
        let (mut app, order) = applying();
        let id = window::Id::unique();
        (app.window, app.tray, app.explained) = (Some(id), true, [true; 2]);
        drive(&mut app, &dev, order, |app| {
            let _ = app.update(Message::Closed(id));
            assert!(app.window.is_none());
        });
        assert!(app.window.is_some() && matches!(app.outcome, Some(Err(_))));
        std::fs::remove_file(app.undo.last().unwrap().path.clone()).unwrap();
    }

    /// Synthetic: factory keys, with Caps Lock already sending Esc.
    fn ready() -> App {
        let mut main = BASE.to_vec();
        main[CAPS] = 0x2900;
        let mut app = App::new(Status::Reading);
        app.accepted = Keyboard::ALL.into();
        let _ = app.update(loaded(main));
        app
    }

    fn ui(app: &App) -> Simulator<'_, Message> {
        Simulator::with_size(iced::Settings::default(), (1130.0, 800.0), app.view())
    }

    /// As after a read that found these.
    fn plug(app: &mut App, keyboards: &[Keyboard]) {
        app.keyboard = keyboards[0];
        let _ = app.update(Message::Plugged(keyboards.into()));
    }

    fn click(app: &mut App, label: &str) {
        let mut ui = ui(app);
        ui.click(label).unwrap_or_else(|e| panic!("{label}: {e:?}"));
        let messages: Vec<_> = ui.into_messages().collect();
        assert!(!messages.is_empty(), "{label} does nothing");
        for message in messages {
            let _ = app.update(message);
        }
    }

    #[test]
    fn plan_a_remap_by_clicking() {
        let mut app = ready();
        click(&mut app, "A");
        assert_eq!(app.selected, Some(9));
        let _ = app.update(Message::Assign(Choice(0x0500)));
        assert_eq!(app.command(), "target/debug/gk68 key-set \"A=B\"");
        assert!(ui(&app).find("A  →  B").is_ok());
        click(&mut app, "Remove");
        assert!(app.planned().is_empty());
        // Assigning what the board already holds is not a change.
        let _ = app.update(Message::Assign(Choice(0x0400)));
        assert!(app.planned().is_empty());
    }

    #[test]
    fn protected_keys_cannot_be_planned_on_any_map() {
        let mut app = ready();
        for view in [View::Main, View::FnWin, View::FnMac] {
            let _ = app.update(Message::Show(view));
            for label in ["Enter", "Fn"] {
                click(&mut app, label);
                let _ = app.update(Message::Assign(Choice(0x0500)));
                assert!(app.planned().is_empty(), "{label}");
                assert!(
                    ui(&app)
                        .find("Protected, so you can always fix the keyboard.")
                        .is_ok()
                );
            }
        }
    }

    #[test]
    fn fn_combos_apply_to_their_own_map_and_undo() {
        for (view, os, tab) in [
            (View::FnWin, 0, "Fn (Windows)"),
            (View::FnMac, 1, "Fn (Mac)"),
        ] {
            let dev = fake();
            let before = dev.maps.lock().unwrap().clone();
            let mut app = ready();
            let _ = app.update(loaded(BASE.to_vec()));
            click(&mut app, tab);
            let _ = app.update(Message::Select(82));
            let _ = app.update(Message::Assign(Choice(0x4b00)));
            assert!(app.view == view && ui(&app).find("Fn + Up  →  Page Up").is_ok());
            assert!(app.command().contains("fn-set"));
            // A remapped key is named by its place and by what it sends now.
            if let Status::Ready(board) = &mut app.status {
                board.keys.layers[0][87] = 0x4d00;
            }
            let _ = app.update(Message::Select(87));
            assert!(ui(&app).find("Fn + Page Up (your End)").is_ok());
            // Each tab keeps its own plan.
            let _ = app.update(Message::Show(View::Main));
            assert!(app.planned().is_empty());
            let _ = app.update(Message::Show(view));
            click(&mut app, "Apply to keyboard");
            assert_eq!(app.job.as_ref().unwrap().kind, Kind::Fn);
            let order = Order::Fn(os, app.changes());
            drive(&mut app, &dev, order, |_| panic!("no phrase for Fn combos"));
            assert!(matches!(app.outcome, Some(Ok(_))), "{:?}", app.outcome);
            let mut expected = before.clone();
            expected[16 + usize::from(os)][82 * 4..83 * 4].copy_from_slice(&[0, 0, 0x4b, 0]);
            assert_eq!(*dev.maps.lock().unwrap(), expected);
            assert!(
                matches!(app.status, Status::Reading),
                "the maps are read again"
            );
            let mut keys = keys(BASE.to_vec());
            if os == 0 {
                keys.fn_win[82] = 0x4b00
            } else {
                keys.fn_mac[82] = 0x4b00
            }
            let _ = app.update(Message::Loaded(Ok(Board {
                keys,
                lights: Ok(lights(RAIN)),
                settings: settings(),
            })));
            assert!(app.planned().is_empty());
            let backup = app.undo[0].clone();
            click(&mut app, "Undo last change");
            drive(&mut app, &dev, Order::Restore(backup.clone()), |_| panic!());
            assert_eq!(*dev.maps.lock().unwrap(), before);
            std::fs::remove_file(backup.path).unwrap();
        }
    }

    #[test]
    fn a_failed_fn_check_puts_the_old_combo_back() {
        // The first write is dropped, so the check fails and the undo runs.
        let dev = Fake {
            accept: 0,
            ..fake()
        };
        let mut app = ready();
        let _ = app.update(Message::Show(View::FnWin));
        let _ = app.update(Message::Select(82));
        let _ = app.update(Message::Assign(Choice(0x4b00)));
        let _ = app.update(Message::Apply);
        let order = Order::Fn(0, app.changes());
        drive(&mut app, &dev, order, |_| panic!());
        assert!(matches!(&app.outcome, Some(Err(e)) if e.contains("back and verified")));
        assert!(app.undo.is_empty() && app.planned().len() == 1);
    }

    #[test]
    fn reading_again_drops_plans_the_board_now_has() {
        let mut app = ready();
        let _ = app.update(Message::Select(9));
        let _ = app.update(Message::Assign(Choice(0x0500)));
        let _ = app.update(Message::Select(CAPS));
        let _ = app.update(Message::Assign(Choice(0x3900)));
        assert_eq!(app.planned().len(), 2);
        let mut main = BASE.to_vec();
        main[9] = 0x0500;
        main[CAPS] = 0x2900;
        let _ = app.update(loaded(main));
        assert_eq!(app.planned().keys().collect::<Vec<_>>(), [&CAPS]);
    }

    #[test]
    fn profiles_switch_edit_and_undo_in_order() {
        let dev = fake();
        let before = dev.maps.lock().unwrap().clone();
        let mut app = ready();
        let _ = app.update(loaded(BASE.to_vec()));
        // A plan stays with the profile it was made for.
        let _ = app.update(Message::Select(9));
        let _ = app.update(Message::Assign(Choice(0x0500)));
        click(&mut app, "Profile 3");
        drive(&mut app, &dev, Order::Profile(2), |_| {
            panic!("factory keys need no phrase")
        });
        assert!(matches!(app.outcome, Some(Ok(_))), "{:?}", app.outcome);
        assert!(app.profile() == 2 && *dev.profile.lock().unwrap() == 2);
        assert!(app.planned().is_empty() && app.plans[0].len() == 1);
        click(&mut app, "Profile 3");
        assert!(app.job.is_none(), "already there");

        let _ = app.update(Message::Select(CAPS));
        let _ = app.update(Message::Assign(Choice(0x2900)));
        let _ = app.update(Message::Apply);
        let order = app.order();
        assert_eq!(order, Order::Keys(2, vec![(CAPS, 0x2900)]));
        drive(&mut app, &dev, order, |app| {
            let phrase = app.job.as_ref().unwrap().ask.unwrap();
            let _ = app.update(Message::Typed(phrase.into()));
            let _ = app.update(Message::Confirm);
        });
        let mut expected = before.clone();
        expected[8][CAPS * 4 + 2] = 0x29;
        assert!(*dev.maps.lock().unwrap() == expected, "{:?}", app.outcome);

        // Undo takes back the keys, then the switch.
        for (kind, profile) in [(Kind::Keys, 2), (Kind::Profile, 0)] {
            let mut keys = keys(BASE.to_vec());
            keys.profile = 2;
            let _ = app.update(Message::Loaded(Ok(Board {
                keys,
                lights: Ok(lights(RAIN)),
                settings: settings(),
            })));
            let backup = app.undo.last().unwrap().clone();
            assert_eq!(backup.kind, kind);
            click(&mut app, "Undo last change");
            drive(&mut app, &dev, Order::Restore(backup.clone()), |_| panic!());
            assert!(matches!(app.outcome, Some(Ok(_))), "{:?}", app.outcome);
            assert_eq!(*dev.maps.lock().unwrap(), before);
            assert_eq!(*dev.profile.lock().unwrap(), profile);
            std::fs::remove_file(backup.path).unwrap();
        }
        assert!(app.profile() == 0 && app.planned().len() == 1);
    }

    #[test]
    fn a_failed_switch_reads_the_board_again() {
        let dev = Fake {
            accept: 0,
            ..fake()
        };
        let mut app = ready();
        click(&mut app, "Profile 2");
        drive(&mut app, &dev, Order::Profile(1), |_| panic!());
        assert!(matches!(&app.outcome, Some(Err(e)) if e.contains("back and verified")));
        assert!(app.undo.is_empty() && matches!(app.status, Status::Reading));
    }

    /// Made up: every key sends A, but the knob and one Fn key differ.
    fn via_state() -> gk68::via::State {
        let mut layers = vec![vec![4; 80]; 4];
        layers[0][4 * 16 + 7] = 0x7e1c;
        layers[2][0] = 0x35;
        layers[0][3 * 16 + 14] = 0x52;
        let lighting = gk68::via::Lighting {
            brightness: 204,
            effect: 44,
            speed: 99,
            hue: 0,
            saturation: 255,
        };
        gk68::via::State {
            protocol: 12,
            firmware: 0,
            layers,
            knob: Ok(vec![[0xaa, 0xa9]; 4]),
            lighting: Ok(lighting),
        }
    }

    #[test]
    fn the_if68_shows_its_layers_knob_and_lighting() {
        let mut app = ready();
        plug(&mut app, &[Keyboard::If68]);
        assert!(app.reading() && ui(&app).find("Reading. Nothing is written.").is_ok());
        let _ = app.update(Message::ViaLoaded(Ok(via_state())));
        for words in ["Volume down", "Knob press"] {
            assert!(ui(&app).find(words).is_ok(), "{words}");
        }
        click(&mut app, "Lighting");
        assert!(ui(&app).find("starlight dual sat").is_ok());
        click(&mut app, "Windows");
        assert!(ui(&app).find("`").is_err());
        click(&mut app, "Up");
        assert!(app.place == Some(via::Place::Key((3, 14))) && ui(&app).find("0x0052").is_ok());
        click(&mut app, "Fn (Windows)");
        click(&mut app, "`");
        assert!(app.place == Some(via::Place::Key((0, 0))) && ui(&app).find("0x0035").is_ok());
        // Nothing is planned, and the GK68 is as it was.
        assert!(ui(&app).find("Apply to keyboard").is_err() && app.job.is_none());
        plug(&mut app, &[Keyboard::Gk68]);
        let _ = app.update(loaded(BASE.to_vec()));
        assert!(ui(&app).find("Fn (Mac)").is_ok());
        // Fewer layers than the one on display.
        plug(&mut app, &[Keyboard::If68]);
        let mut state = via_state();
        state.layers.truncate(1);
        state.knob = Err("no knob".into());
        state.lighting = Err("no lights".into());
        let _ = app.update(Message::ViaLoaded(Ok(state)));
        assert!(ui(&app).find("no knob").is_ok());
        click(&mut app, "Lighting");
        assert!(ui(&app).find("no lights").is_ok());
    }

    /// A simulated IF68 that outlives the writer thread, and how often it was written.
    #[derive(Clone)]
    struct FakeVia(Arc<Mutex<(gk68::via::State, usize)>>);

    impl FakeVia {
        fn new() -> Self {
            Self(Arc::new(Mutex::new((via_state(), 0))))
        }
        fn state(&self) -> gk68::via::State {
            self.0.lock().unwrap().0.clone()
        }
        fn writes(&self) -> usize {
            self.0.lock().unwrap().1
        }
    }

    impl gk68::via::Link for FakeVia {
        fn read(&mut self, what: gk68::via::Read) -> gk68::Result<gk68::via::Report> {
            let state = self.state();
            let light = state.lighting.unwrap();
            let mut b = what.request();
            match b[0] {
                0x08 if state.protocol == 9 => match b[1] {
                    0x80 => b[2] = light.brightness,
                    0x81 => b[2] = light.effect,
                    0x82 => b[2] = light.speed,
                    _ => b[2..4].copy_from_slice(&[light.hue, light.saturation]),
                },
                0x01 => b[2] = state.protocol as u8,
                0x02 => (),
                0x11 => b[1] = state.layers.len() as u8,
                0x12 => {
                    let keys: Vec<u8> = state
                        .layers
                        .concat()
                        .iter()
                        .flat_map(|k| k.to_be_bytes())
                        .collect();
                    let (at, len) = (
                        usize::from(u16::from_be_bytes([b[1], b[2]])),
                        usize::from(b[3]),
                    );
                    b[4..4 + len].copy_from_slice(&keys[at..at + len]);
                }
                0x14 => {
                    let code = state.knob.unwrap()[usize::from(b[1])][usize::from(b[3])];
                    b[4..6].copy_from_slice(&code.to_be_bytes());
                }
                0x08 => match b[2] {
                    1 => b[3] = light.brightness,
                    2 => b[3] = light.effect,
                    3 => b[3] = light.speed,
                    _ => b[3..5].copy_from_slice(&[light.hue, light.saturation]),
                },
                other => panic!("{other:#x} is not a read"),
            }
            Ok(b)
        }

        fn write(&mut self, what: &gk68::live_via::Write) -> gk68::Result<()> {
            let b = what.bytes();
            let (state, writes) = &mut *self.0.lock().unwrap();
            *writes += 1;
            let code = u16::from_be_bytes([b[4], b[5]]);
            let light = state.lighting.as_mut().unwrap();
            let cols = if state.protocol == 9 { 12 } else { 16 };
            match (b[0], b[2]) {
                (0x07, n) if state.protocol == 9 => match b[1] {
                    0x80 => light.brightness = n,
                    0x81 => light.effect = n,
                    0x83 => (light.hue, light.saturation) = (n, b[3]),
                    other => panic!("{other:x} must never be sent"),
                },
                (0x05, row) => {
                    state.layers[usize::from(b[1])][usize::from(row) * cols + usize::from(b[3])] =
                        code
                }
                (0x15, _) => {
                    state.knob.as_mut().unwrap()[usize::from(b[1])][usize::from(b[3])] = code
                }
                (0x07, 1) => light.brightness = b[3],
                (0x07, 2) => light.effect = b[3],
                (0x07, 3) => light.speed = b[3],
                (0x07, 4) => (light.hue, light.saturation) = (b[3], b[4]),
                (0x09, _) => (),
                other => panic!("{other:x?} must never be sent"),
            }
            Ok(())
        }
    }

    fn edit(app: &mut App, edit: via::Edit) {
        let _ = app.update(Message::Via(edit));
    }

    fn assign(app: &mut App, layer: usize, place: via::Place, code: u16) {
        let action = via::offered(app.via_edits.board)
            .into_iter()
            .find(|action| action.code == code)
            .unwrap();
        let _ = app.update(Message::ShowLayer(layer));
        let _ = app.update(Message::SelectPlace(place));
        edit(app, via::Edit::Assign(action));
    }

    /// The window on the IF68, as the fake holds it.
    fn on_if68(dev: &FakeVia) -> App {
        let mut app = ready();
        plug(&mut app, &[Keyboard::If68]);
        let _ = app.update(Message::ViaLoaded(Ok(dev.state())));
        app
    }

    const TAB: via::Place = via::Place::Key((1, 0));
    const RIGHT: via::Place = via::Place::Turn { clockwise: true };

    fn planned_order(app: &App) -> Order {
        let keys = app
            .via_edits
            .plan
            .iter()
            .map(|(&spot, &code)| (spot, code))
            .collect();
        Order::ViaKeys(
            app.via_edits.keyboard,
            gk68::live_via::Change {
                keys,
                ..Default::default()
            },
        )
    }

    #[test]
    fn if68_keys_apply_on_all_layers_and_undo() {
        let dev = FakeVia::new();
        let mut app = on_if68(&dev);
        assign(&mut app, 0, TAB, 0x2b);
        assign(&mut app, 3, RIGHT, 0xae);
        assert!(ui(&app).find("Windows: A  →  Tab").is_ok());
        assert!(ui(&app).find("Fn (Mac): Knob right  →  Play/pause").is_ok());
        let order = planned_order(&app);
        click(&mut app, "Apply to keyboard");
        assert_eq!(
            app.job.as_ref().unwrap().kind,
            Kind::ViaKeys(Keyboard::If68)
        );
        let mut asked = 0;
        drive_via(&mut app, &dev, order, |app| {
            asked += 1;
            assert!(
                ui(app)
                    .find("The change is live. To keep it, type this on the IF68, then Enter:")
                    .is_ok()
            );
            let phrase = app.job.as_ref().unwrap().ask.unwrap();
            let _ = app.update(Message::Typed(phrase.into()));
            let _ = app.update(Message::Confirm);
        });
        assert!(
            asked == 1 && matches!(app.outcome, Some(Ok(_))),
            "{:?}",
            app.outcome
        );
        let mut expected = via_state();
        expected.layers[0][16] = 0x2b;
        expected.knob.as_mut().unwrap()[3][1] = 0xae;
        assert_eq!(dev.state(), expected);
        assert!(app.reading(), "the keyboard is read again");
        let _ = app.update(Message::ViaLoaded(Ok(dev.state())));
        assert!(app.via_edits.plan.is_empty());

        let backup = app.undo[0].clone();
        click(&mut app, "Undo last change");
        drive_via(&mut app, &dev, Order::Restore(backup.clone()), |_| {
            panic!("no phrase to undo")
        });
        assert!(app.undo.is_empty() && matches!(app.outcome, Some(Ok(_))));
        assert_eq!(dev.state(), via_state());
        std::fs::remove_file(&backup.path).unwrap();
    }

    #[test]
    fn if68_keys_come_back_without_the_phrase() {
        let dev = FakeVia::new();
        let mut app = on_if68(&dev);
        assign(&mut app, 1, TAB, 0x2b);
        let order = planned_order(&app);
        click(&mut app, "Apply to keyboard");
        drive_via(&mut app, &dev, order, |app| _ = app.update(Message::Cancel));
        assert!(matches!(&app.outcome, Some(Err(e)) if e.contains("back and verified")));
        assert!(dev.state() == via_state() && dev.writes() == 2 && app.undo.is_empty());
        // The plan is kept, to try again.
        let _ = app.update(Message::ViaLoaded(Ok(dev.state())));
        assert_eq!(app.via_edits.plan.len(), 1);
    }

    #[test]
    fn if68_plans_skip_protected_keys_and_what_is_already_there() {
        let mut app = on_if68(&FakeVia::new());
        for at in gk68::if68::IF68.locked {
            for layer in 0..4 {
                assign(&mut app, layer, via::Place::Key(*at), 0x2b);
                assert!(
                    ui(&app)
                        .find("Protected, so you can always fix the keyboard.")
                        .is_ok()
                );
            }
        }
        assign(&mut app, 0, TAB, 0x04);
        assert!(app.via_edits.plan.is_empty());
        assign(&mut app, 0, TAB, 0x2b);
        click(&mut app, "Remove");
        assert!(app.via_edits.plan.is_empty());
        edit(&mut app, via::Edit::Apply);
        assert!(app.job.is_none(), "nothing to apply");
        // A plan for a layer that is gone is dropped.
        assign(&mut app, 3, TAB, 0x2b);
        let mut state = via_state();
        state.layers.truncate(1);
        state.knob.as_mut().unwrap().truncate(1);
        let _ = app.update(Message::ViaLoaded(Ok(state)));
        assert!(app.via_edits.plan.is_empty() && ui(&app).find("Planned changes").is_ok());
    }

    #[test]
    fn if68_lighting_applies_and_undoes() {
        let dev = FakeVia::new();
        let mut app = on_if68(&dev);
        click(&mut app, "Lighting");
        assert!(
            ui(&app).find("Apply lighting").is_err(),
            "nothing picked yet"
        );
        edit(&mut app, via::Edit::Effect("breathing"));
        edit(&mut app, via::Edit::Brightness(90));
        click(&mut app, "Purple");
        let via::Tweaks {
            effect,
            brightness,
            speed,
            color,
        } = app.via_edits.light.clone();
        assert_eq!(
            (effect, brightness, speed, color),
            (Some(5), Some(90), None, Some((183, 162)))
        );
        click(&mut app, "Apply lighting");
        let change = gk68::live_via::Change {
            keys: vec![],
            effect,
            brightness,
            speed,
            color,
        };
        drive_via(
            &mut app,
            &dev,
            Order::ViaLights(Keyboard::If68, change),
            |_| panic!("no phrase for lighting"),
        );
        assert!(matches!(app.outcome, Some(Ok(_))), "{:?}", app.outcome);
        let light = gk68::via::Lighting {
            brightness: 90,
            effect: 5,
            speed: 99,
            hue: 183,
            saturation: 162,
        };
        assert_eq!(
            dev.state(),
            gk68::via::State {
                lighting: Ok(light),
                ..via_state()
            }
        );
        let _ = app.update(Message::ViaLoaded(Ok(dev.state())));
        assert!(app.via_edits.light == via::Tweaks::default());
        assert!(ui(&app).find("This is what the board shows now.").is_ok());
        let backup = app.undo[0].clone();
        click(&mut app, "Undo last change");
        drive_via(&mut app, &dev, Order::Restore(backup), |_| panic!());
        assert_eq!(dev.state(), via_state());
    }

    /// Its stock keys that matter here. All others send A or nothing.
    fn ut472_state() -> gk68::via::State {
        let mut layers = vec![vec![1; 48]; 4];
        layers[0].fill(4);
        (layers[0][35], layers[0][40], layers[0][43]) = (0x5cd9, 0x5102, 0x5101);
        layers[1][36] = 0x5c00;
        let lighting = gk68::via::Lighting {
            brightness: 255,
            effect: 7,
            speed: 0,
            hue: 0,
            saturation: 255,
        };
        gk68::via::State {
            protocol: 9,
            firmware: 0,
            layers,
            knob: Err("This keyboard has no knob".into()),
            lighting: Ok(lighting),
        }
    }

    #[test]
    fn the_ut472_loses_its_bootloader_key_and_changes_its_light() {
        let dev = FakeVia(Arc::new(Mutex::new((ut472_state(), 0))));
        let mut app = on_if68(&FakeVia::new());
        assign(&mut app, 0, TAB, 0x2b);
        plug(&mut app, &[Keyboard::Ut472]);
        // What was planned for the other keyboard must not end up here.
        assert!(app.via_edits.plan.is_empty() && app.place.is_none());
        let _ = app.update(Message::ViaLoaded(Ok(dev.state())));
        for words in ["Knob", "Set screen clock", "Windows"] {
            assert!(ui(&app).find(words).is_err(), "{words}");
        }
        click(&mut app, "Right");
        let boot = via::Place::Key((3, 0));
        let _ = app.update(Message::SelectPlace(boot));
        assert!(ui(&app).find("BOOTLOADER").is_ok());
        assert!(ui(&app).find("0x5c00").is_ok());
        assign(&mut app, 1, boot, 0xe0);
        let order = planned_order(&app);
        click(&mut app, "Apply to keyboard");
        assert_eq!(
            app.job.as_ref().unwrap().kind,
            Kind::ViaKeys(Keyboard::Ut472)
        );
        drive_via(&mut app, &dev, order, |_| {
            panic!("no phrase for this layer")
        });
        assert!(matches!(app.outcome, Some(Ok(_))), "{:?}", app.outcome);
        assert_eq!(dev.state().layers[1][36], 0xe0);
        let _ = app.update(Message::ViaLoaded(Ok(dev.state())));
        // Undo belongs to the keyboard too.
        let backup = app.undo[0].clone();
        plug(&mut app, &[Keyboard::If68]);
        let _ = app.update(Message::ViaLoaded(Ok(via_state())));
        assert!(ui(&app).find("Undo last change").is_err());
        plug(&mut app, &[Keyboard::Ut472]);
        let _ = app.update(Message::ViaLoaded(Ok(dev.state())));
        click(&mut app, "Undo last change");
        drive_via(&mut app, &dev, Order::Restore(backup), |_| panic!());
        assert_eq!(dev.state().layers, ut472_state().layers);

        let _ = app.update(Message::ViaLoaded(Ok(dev.state())));
        click(&mut app, "Lighting");
        assert!(ui(&app).find("Brightness").is_ok() && ui(&app).find("Speed").is_err());
        edit(&mut app, via::Edit::Effect("solid color"));
        click(&mut app, "Purple");
        let via::Tweaks {
            effect,
            brightness,
            speed,
            color,
        } = app.via_edits.light.clone();
        assert_eq!((effect, speed), (Some(1), None));
        click(&mut app, "Apply lighting");
        let change = gk68::live_via::Change {
            keys: vec![],
            effect,
            brightness,
            speed,
            color,
        };
        drive_via(
            &mut app,
            &dev,
            Order::ViaLights(Keyboard::Ut472, change),
            |_| panic!(),
        );
        assert!(matches!(app.outcome, Some(Ok(_))), "{:?}", app.outcome);
        let light = dev.state().lighting.unwrap();
        assert_eq!((light.effect, light.hue, light.saturation), (1, 183, 162));
    }

    #[test]
    fn an_order_for_another_via_keyboard_is_refused() {
        let dev = on_if68(&FakeVia::new());
        let fake = FakeVia::new();
        let (events, stream) = unbounded();
        let (_answer, answers) = channel();
        let change = gk68::live_via::Change {
            brightness: Some(1),
            ..Default::default()
        };
        let order = Order::ViaLights(Keyboard::Ut472, change);
        let (link, board) = (fake.clone(), dev.via_edits.board);
        writer::run_via(
            board,
            || Ok(link),
            order,
            |_: &str| panic!("no backup"),
            &events,
            &answers,
            |_| (),
            Duration::ZERO,
        );
        drop(events);
        let last = block_on_stream(stream).last();
        assert!(
            matches!(last, Some(Event::Done(Err(e))) if e.contains("other keyboard"))
                && fake.writes() == 0
        );
    }

    /// The screen is open already, and keeps the commands it gets.
    impl gk68::screen::Port for FakeVia {
        fn ask(&mut self, what: gk68::screen::Ask) -> gk68::Result<gk68::via::Report> {
            let mut reply = what.request();
            assert_eq!(
                reply[..2],
                [0xaa, 0xe2],
                "it is open, so only this is asked"
            );
            reply[8] = 1;
            what.answer(&reply).unwrap()
        }
    }

    struct FakePanel(Arc<Mutex<Vec<u8>>>, bool);

    impl gk68::screen::Panel for FakePanel {
        fn send(&mut self, frame: &gk68::screen::Frame) -> gk68::Result<Page> {
            let page = *frame.bytes();
            self.0.lock().unwrap().push(page[1]);
            if self.1 && page[1] == 0x17 {
                return Err(std::io::Error::other("no answer"));
            }
            frame.answer(&page).unwrap()
        }
    }

    #[test]
    fn the_screen_clock_is_set_with_one_click() {
        for fails in [false, true] {
            let dev = FakeVia::new();
            let mut app = on_if68(&dev);
            assign(&mut app, 0, TAB, 0x2b);
            click(&mut app, "Set screen clock");
            assert_eq!(app.job.as_ref().unwrap().kind, Kind::Clock);
            assert!(ui(&app).find("Setting the clock on the screen").is_ok());
            let sent = Arc::new(Mutex::new(vec![]));
            let (keyboard, commands) = (dev.clone(), sent.clone());
            drive_with(
                &mut app,
                |_| panic!("no phrase for the clock"),
                move |path, events, _, _| {
                    let panel = || Ok(Some(FakePanel(commands.clone(), fails)));
                    let now = gk68::screen::Moment::now;
                    writer::run_clock(
                        || Ok(keyboard.clone()),
                        panel,
                        now,
                        |_: &str| Ok(path),
                        events,
                        |_| (),
                    );
                },
            );
            assert_eq!(*sent.lock().unwrap(), [0x10, 0x17, 0x11]);
            match &app.outcome {
                Some(Ok(words)) => assert!(!fails && words.contains("time of this computer")),
                Some(Err(e)) => assert!(fails && e.contains("Clock: no answer"), "{e}"),
                None => panic!("no outcome"),
            }
            // No settings were written, there is nothing to undo, and the plan is kept.
            assert!(dev.writes() == 0 && app.undo.is_empty() && app.reading());
            let _ = app.update(Message::ViaLoaded(Ok(dev.state())));
            assert_eq!(app.via_edits.plan.len(), 1);
        }
    }

    /// A simulated GK64: what was written, and which writes fail.
    #[derive(Clone, Default)]
    struct FakeGk64(Arc<Mutex<Vec<gk68::semitek::light::Write>>>, Vec<usize>);

    fn sealed(mut page: Page) -> Page {
        let crc = |data: &[u8]| {
            data.iter().fold(0xffffu16, |crc, &byte| {
                (0..8).fold(crc ^ (u16::from(byte) << 8), |crc, _| {
                    if crc & 0x8000 != 0 {
                        (crc << 1) ^ 0x1021
                    } else {
                        crc << 1
                    }
                })
            })
        };
        if page[..2] == [1, 8] {
            let sum = crc(&page[8..14]);
            page[14..16].copy_from_slice(&sum.to_le_bytes());
        }
        page[6..8].fill(0);
        let sum = crc(&page);
        page[6..8].copy_from_slice(&sum.to_le_bytes());
        page
    }

    impl gk68::semitek::Link for FakeGk64 {
        fn read(&mut self, what: gk68::semitek::Read) -> gk68::Result<Page> {
            let mut page = what.request();
            page[2] = 1;
            let (model, firmware) = (656801801u32.to_le_bytes(), 0x9020_6410u32.to_le_bytes());
            let id = if page[1] == 8 { model } else { firmware };
            page[8..12].copy_from_slice(&id);
            Ok(sealed(page))
        }
    }

    impl gk68::semitek::light::Port for FakeGk64 {
        fn write(&mut self, what: gk68::semitek::light::Write) -> gk68::Result<Page> {
            let mut sent = self.0.lock().unwrap();
            sent.push(what);
            if self.1.contains(&sent.len()) {
                return Err(std::io::Error::other("broken"));
            }
            let mut page = what.request()?;
            // 0 is good, except for lighting.
            page[1] = u8::from(page[0] == 0x27);
            Ok(sealed(page))
        }
        fn macro_key(&mut self, _: Duration) -> gk68::Result<Option<u8>> {
            Ok(None)
        }
    }

    use gk68::semitek::layer::{Does, Layer, Memory};

    /// Made up, with more presses on keys further on.
    fn gk64_state(known: Option<Layer>) -> Message {
        let counts = std::array::from_fn(|n| (n * n * n) as u32);
        Message::Gk64Loaded(Ok(Box::new(gk64::State { counts, known })))
    }

    fn on_gk64(known: Option<Layer>) -> App {
        let mut app = ready();
        plug(&mut app, &[Keyboard::Gk64]);
        assert!(app.reading());
        let _ = app.update(gk64_state(known));
        app
    }

    fn drive_gk64(
        app: &mut App,
        dev: &FakeGk64,
        memory: &std::path::Path,
        order: Order,
        at_ask: impl FnMut(&mut App),
    ) {
        let (dev, memory) = (dev.clone(), Memory::at(memory.into()));
        drive_with(app, at_ask, move |path, events, answers, tick| {
            writer::run_gk64(
                || Ok(dev),
                &memory,
                order,
                |_| Ok(path),
                events,
                answers,
                |_| (),
                tick,
            );
        });
    }

    fn keep(app: &mut App) {
        let phrase = app.job.as_ref().unwrap().ask.unwrap();
        assert!(
            ui(app)
                .find("The change is live. To keep it, type this on the GK64, then Enter:")
                .is_ok()
        );
        let _ = app.update(Message::Typed(phrase.into()));
        let _ = app.update(Message::Confirm);
    }

    #[test]
    fn gk64_layer_applies_and_undoes() {
        let (dev, file) = (FakeGk64::default(), std::path::PathBuf::from(temp_path()));
        let mut app = on_gk64(None);
        assert!(ui(&app).find("Apply to keyboard").is_err());
        click(&mut app, "Example");
        let order = Order::Gk64Layer(app.gk64_edits.draft.clone().unwrap());
        click(&mut app, "Apply to keyboard");
        drive_gk64(&mut app, &dev, &file, order, keep);
        // Nothing was known before, so there is nothing to go back to.
        assert!(
            matches!(app.outcome, Some(Ok(_)))
                && app.undo.is_empty()
                && app.gk64_edits.draft.is_none()
        );
        let first = Memory::at(file.clone()).layer().unwrap();
        assert_eq!(first.keys[&CAPS], Does::Action(0x2900));

        // Caps Lock to a macro. Q is protected with Fn only.
        let _ = app.update(gk64_state(Some(first.clone())));
        assert!(ui(&app).find("Apply to keyboard").is_err());
        let slot = |name: &str| (0..128).find(|&i| position(i) == name).unwrap();
        for (tab, name, planned) in [
            ("Fn combos", "Q", false),
            ("Keys", "Enter", false),
            ("Keys", "Caps Lock", true),
        ] {
            click(&mut app, tab);
            let _ = app.update(Message::Gk64(gk64::Edit::Select(slot(name))));
            let _ = app.update(Message::Gk64(gk64::Edit::Assign(gk64::macro_action(
                "hello",
            ))));
            assert_eq!(app.gk64_edits.draft.is_some(), planned, "{name}");
        }
        let second = app.gk64_edits.draft.clone().unwrap();
        click(&mut app, "Apply to keyboard");
        drive_gk64(
            &mut app,
            &dev,
            &file,
            Order::Gk64Layer(second.clone()),
            keep,
        );
        assert!(Memory::at(file.clone()).layer().unwrap() == second);

        let _ = app.update(gk64_state(Some(second.clone())));
        let backup = app.undo.last().cloned().unwrap();
        click(&mut app, "Undo last change");
        drive_gk64(&mut app, &dev, &file, Order::Restore(backup.clone()), keep);
        assert!(Memory::at(file.clone()).layer().unwrap() == first && app.undo.is_empty());

        // Without the phrase it is all built-in, and what was there can come back.
        let _ = app.update(gk64_state(Some(first)));
        let _ = app.update(Message::Gk64(gk64::Edit::Empty));
        let _ = app.update(Message::Gk64(gk64::Edit::Apply));
        drive_gk64(&mut app, &dev, &file, Order::Gk64Layer(second), |app| {
            click(app, "Undo now")
        });
        assert!(matches!(&app.outcome, Some(Err(e)) if e.contains("built-in")));
        assert!(
            Memory::at(file.clone()).layer().unwrap() == Layer::default() && app.undo.len() == 1
        );
        std::fs::remove_file(&app.undo[0].path).unwrap();
        std::fs::remove_file(backup.path).unwrap();
        std::fs::remove_file(file).unwrap();
    }

    #[test]
    fn gk64_macros_are_checked_and_go_with_their_keys() {
        let mut app = on_gk64(Some(Layer::default()));
        click(&mut app, "Macros");
        let add = |app: &mut App, name: &str, text: &str| {
            let _ = app.update(Message::Gk64(gk64::Edit::Name(name.into())));
            let _ = app.update(Message::Gk64(gk64::Edit::Text(text.into())));
            click(app, "Add macro");
        };
        for (name, text) in [
            ("", "a"),
            ("x", ""),
            ("x", "caf\u{e9}"),
            ("x", &"a".repeat(32)),
        ] {
            add(&mut app, name, text);
            assert!(app.gk64_edits.draft.is_none(), "{text}");
        }
        add(&mut app, "hi", "hi\\n");
        assert!(ui(&app).find("types 3 characters").is_ok());
        click(&mut app, "Presses keys");
        add(&mut app, "copy", "lctrl+a, lctrl+c");
        assert!(ui(&app).find("presses 2 in a row").is_ok());
        click(&mut app, "Keys");
        let _ = app.update(Message::Gk64(gk64::Edit::Select(CAPS)));
        let _ = app.update(Message::Gk64(gk64::Edit::Assign(gk64::macro_action("hi"))));
        assert!(ui(&app).find("Macro").is_ok());
        let _ = app.update(Message::Gk64(gk64::Edit::DropMacro("hi".into())));
        let draft = app.gk64_edits.draft.clone().unwrap();
        assert!(draft.keys.is_empty() && draft.macros.len() == 1);
        let _ = app.update(Message::Gk64(gk64::Edit::DropMacro("copy".into())));
        assert!(app.gk64_edits.draft.is_none(), "the same as before again");
    }

    #[test]
    fn gk64_lighting_and_wear() {
        let mut app = on_gk64(None);
        click(&mut app, "Wear");
        // Key 87, Up, is the highest of our numbers.
        assert!(ui(&app).find("658503").is_ok() && ui(&app).find("658k").is_ok());
        click(&mut app, "Lighting");
        assert!(ui(&app).find("Store on layer 3").is_err());
        click(&mut app, "CyberPastel");
        click(&mut app, "Store on layer 3");
        let picture = gk68::semitek::keys::themed(app.themes[0].as_ref().unwrap());
        let (dev, file) = (FakeGk64::default(), std::path::PathBuf::from(temp_path()));
        drive_gk64(
            &mut app,
            &dev,
            &file,
            Order::Gk64Lights(Box::new(picture)),
            |_| panic!("no phrase"),
        );
        assert!(
            matches!(app.outcome, Some(Ok(w)) if w.contains("theme")),
            "{:?}",
            app.outcome
        );
        assert!(app.gk64_edits.theme.is_none() && app.undo.is_empty());
        let stored = |w: &gk68::semitek::light::Write| {
            matches!(w, gk68::semitek::light::Write::StoreLighting(_))
        };
        assert_eq!(
            dev.0.lock().unwrap().iter().filter(|w| stored(w)).count(),
            19
        );
        // A failure is shown, and the theme stays picked to try again.
        let _ = app.update(gk64_state(None));
        let _ = app.update(Message::Gk64(gk64::Edit::Theme(0)));
        click(&mut app, "Store on layer 3");
        let dev = FakeGk64(Default::default(), vec![5]);
        drive_gk64(
            &mut app,
            &dev,
            &file,
            Order::Gk64Lights(Box::new(picture)),
            |_| (),
        );
        assert!(matches!(app.outcome, Some(Err(_))) && app.gk64_edits.theme.is_some());
    }

    #[test]
    fn undo_stays_with_the_keyboard_on_display() {
        let dev = FakeVia::new();
        let mut app = on_if68(&dev);
        let backup = |kind, path: &str| Backup {
            kind,
            path: path.into(),
        };
        app.undo = vec![
            backup(Kind::ViaLights(Keyboard::If68), "via"),
            backup(Kind::Keys, "gk"),
        ];
        app.outcome = Some(Ok("test"));
        assert!(
            ui(&app)
                .find("Old keys, knob and lighting saved in via")
                .is_ok()
        );
        click(&mut app, "Undo last change");
        assert_eq!(
            app.job.as_ref().unwrap().kind,
            Kind::ViaLights(Keyboard::If68)
        );
        let _ = app.update(Message::Writer(Event::Done(Ok(()))));
        assert_eq!(app.undo, [backup(Kind::Keys, "gk")]);
        let _ = app.update(Message::ViaLoaded(Ok(dev.state())));
        let _ = app.update(Message::Undo);
        assert!(
            app.job.is_none(),
            "the other backup is not for this keyboard"
        );

        // Orders that reach the wrong writer change nothing.
        let mut app = on_if68(&dev);
        assign(&mut app, 0, TAB, 0x2b);
        let order = planned_order(&app);
        click(&mut app, "Apply to keyboard");
        let gk = fake();
        drive(&mut app, &gk, order, |_| panic!());
        assert!(matches!(&app.outcome, Some(Err(e)) if e.contains("other keyboard")));
        let _ = app.update(Message::ViaLoaded(Ok(dev.state())));
        click(&mut app, "Apply to keyboard");
        drive_via(&mut app, &dev, Order::Debounce(5), |_| panic!());
        assert!(matches!(&app.outcome, Some(Err(e)) if e.contains("other keyboard")));
        assert!(gk.writes() == 0 && dev.writes() == 0);
    }

    #[test]
    fn only_the_keyboard_that_is_plugged_in_shows() {
        use Keyboard::*;
        let mut app = ready();
        let shows = |app: &App, words: &str| ui(app).find(words).is_ok();
        assert!(shows(&app, "GK68") && !shows(&app, "IF68") && !shows(&app, "GK64"));
        // Others are mentioned and change nothing, even plans.
        let _ = app.update(Message::Select(9));
        let _ = app.update(Message::Assign(Choice(0x0500)));
        let _ = app.update(Message::Seen(vec![Gk68, If68, Gk64]));
        let words = "Also plugged in: IF68 and GK64. To use another one, unplug the GK68.";
        assert!(!app.reading() && shows(&app, words) && app.planned().len() == 1);
        // It stays on this one, wherever it is in the list.
        let _ = app.update(Message::Seen(vec![Gk64, Gk68]));
        assert!(app.keyboard == Gk68 && !app.reading());
        // Unplugged, with another one still there. That one is looked up and read.
        let _ = app.update(Message::Seen(vec![Gk64]));
        assert!(app.reading());
        let _ = app.update(Message::Plugged(vec![Gk64]));
        assert!(app.reading() && shows(&app, "GK64") && !shows(&app, "GK68"));
        let _ = app.update(gk64_state(None));
        // A second one that comes first in the list does not take over.
        let _ = app.update(Message::Seen(vec![Gk68, Gk64]));
        assert!(app.keyboard == Gk64 && !app.reading());

        let _ = app.update(Message::Seen(vec![]));
        let _ = app.update(Message::Plugged(vec![]));
        assert!(!app.reading() && shows(&app, "No keyboard found") && !shows(&app, "GK64"));
        let _ = app.update(Message::Seen(vec![]));
        assert!(!app.reading());
        click(&mut app, "Read again");
        assert!(app.reading());
        let _ = app.update(Message::Plugged(vec![]));
        let _ = app.update(Message::Seen(vec![Gk68]));
        let _ = app.update(Message::Plugged(vec![Gk68]));
        let _ = app.update(loaded(BASE.to_vec()));
        assert!(
            shows(&app, "GK68") && app.planned().len() == 1,
            "the plan waited"
        );
    }

    #[test]
    fn plugging_waits_for_a_read_or_write() {
        let mut app = ready();
        let _ = app.update(Message::AskPaint(Paint::CyberPastel));
        let _ = app.update(Message::Seen(vec![Keyboard::Gk68]));
        assert!(
            app.asked_paint.is_some(),
            "looking does not answer the question"
        );
        let _ = app.update(Message::Read);
        let _ = app.update(Message::Seen(vec![Keyboard::If68]));
        assert!(app.keyboard == Keyboard::Gk68 && app.plugged == [Keyboard::Gk68]);
        let (mut app, _) = applying();
        let _ = app.update(Message::Seen(vec![Keyboard::If68]));
        let _ = app.update(Message::Plugged(vec![Keyboard::If68]));
        assert!(app.job.is_some() && app.keyboard == Keyboard::Gk68);
    }

    #[test]
    fn a_failed_read_says_why() {
        let mut app = App::new(Status::Reading);
        assert!(ui(&app).click("Read again").is_ok());
        let _ = app.update(Message::Loaded(Err(
            "Expected one GK68 candidate, got 0".into()
        )));
        assert!(ui(&app).find("Not connected").is_ok());
        click(&mut app, "Read again");
        assert!(matches!(app.status, Status::Reading));
    }

    /// A simulated keyboard that outlives the writer thread.
    #[derive(Clone)]
    struct Fake {
        maps: Arc<Mutex<Vec<Vec<u8>>>>,
        writes: Arc<Mutex<usize>>,
        /// Ignore writes after this many, so an undo can fail.
        accept: usize,
        rgb: Arc<Mutex<[u8; 7]>>,
        pictures: Arc<Mutex<[[u8; 384]; 5]>>,
        debounce: Arc<Mutex<u8>>,
        profile: Arc<Mutex<u8>>,
        types: Arc<Mutex<Vec<u8>>>,
        /// Pages by read opcode.
        options: Arc<Mutex<BTreeMap<u8, Page>>>,
    }

    fn fake() -> Fake {
        let bytes = |map: &[u32]| {
            map.iter()
                .flat_map(|v| v.to_be_bytes())
                .collect::<Vec<u8>>()
        };
        let mut maps = vec![bytes(&BASE); 16];
        maps.extend([bytes(&WIN), bytes(&MAC)]);
        Fake {
            maps: Arc::new(Mutex::new(maps)),
            writes: Arc::default(),
            accept: usize::MAX,
            rgb: Arc::new(Mutex::new(RAIN)),
            pictures: Arc::new(Mutex::new([[0; 384]; 5])),
            debounce: Arc::new(Mutex::new(10)),
            profile: Arc::default(),
            types: Arc::new(Mutex::new(vec![0; 128])),
            options: Arc::new(Mutex::new(BTreeMap::from([0x83, 0x89, 0x91, 0x97].map(
                |op| {
                    let mut page = [0; 64];
                    (page[0], page[7]) = (op, !op);
                    if op == 0x91 {
                        page[8..16].copy_from_slice(&[120, 0, 120, 0, 0x90, 6, 0x90, 6]);
                    }
                    (op, page)
                },
            )))),
        }
    }

    impl Fake {
        fn main(&self) -> Vec<u32> {
            let map = &self.maps.lock().unwrap()[0];
            map.chunks(4)
                .map(|b| u32::from_be_bytes(b.try_into().unwrap()))
                .collect()
        }
        fn accepts(&self) -> bool {
            let mut writes = self.writes.lock().unwrap();
            *writes += 1;
            *writes <= self.accept
        }
        fn writes(&self) -> usize {
            *self.writes.lock().unwrap()
        }
    }

    impl Port for Fake {
        fn query(&mut self, h: [u8; 5]) -> gk68::Result<Page> {
            let mut page = [0; 64];
            let (n, p) = match h[0] {
                0x8f => {
                    page[..9].copy_from_slice(&[0x8f, 0x97, 11, 0, 0, 0, 0, 5, 4]);
                    return Ok(page);
                }
                0x84 => {
                    (page[0], page[1], page[7]) = (0x84, *self.profile.lock().unwrap(), !0x84);
                    return Ok(page);
                }
                0x87 => {
                    page[0] = 0x87;
                    page[1..8].copy_from_slice(&*self.rgb.lock().unwrap());
                    return Ok(page);
                }
                0x86 => {
                    page[0] = 0x86;
                    page[7] = !0x86;
                    page[1] = *self.debounce.lock().unwrap();
                    return Ok(page);
                }
                0x83 | 0x89 | 0x91 | 0x97 => return Ok(self.options.lock().unwrap()[&h[0]]),
                0x85 | 0x88 => return Ok(page),
                0xe5 => {
                    if h[1] == 0xfc {
                        let start = usize::from(h[3]) * 64;
                        page.copy_from_slice(&self.types.lock().unwrap()[start..start + 64]);
                    }
                    return Ok(page);
                }
                0x8c => {
                    let start = usize::from(h[3]) * 64;
                    let picture = &self.pictures.lock().unwrap()[usize::from(h[1])];
                    page.copy_from_slice(&picture[start..start + 64]);
                    return Ok(page);
                }
                0x8a => (h[1] * 4 + h[4], h[3]),
                _ => (16 + h[1], h[4]),
            };
            let start = usize::from(p) * 64;
            page.copy_from_slice(&self.maps.lock().unwrap()[usize::from(n)][start..start + 64]);
            Ok(page)
        }
        fn write_key(&mut self, frame: &KeyFrame) -> gk68::Result<()> {
            let b = frame.bytes();
            if self.accepts() {
                let at = usize::from(b[2]) * 4;
                self.maps.lock().unwrap()[usize::from(b[1]) * 4][at..at + 4]
                    .copy_from_slice(&b[8..12]);
            }
            Ok(())
        }
        fn write_profile(&mut self, frame: &gk68::live_profile::ProfileFrame) -> gk68::Result<()> {
            if self.accepts() {
                *self.profile.lock().unwrap() = frame.bytes()[1];
            }
            Ok(())
        }
        fn write_fn(&mut self, frame: &gk68::keymap::FnFrame) -> gk68::Result<()> {
            let b = frame.bytes();
            if self.accepts() {
                let at = usize::from(b[3]) * 4;
                self.maps.lock().unwrap()[16 + usize::from(b[1])][at..at + 4]
                    .copy_from_slice(&b[8..12]);
            }
            Ok(())
        }
        fn write_rgb(&mut self, frame: &gk68::rgb::Frame) -> gk68::Result<()> {
            if self.accepts() {
                self.rgb
                    .lock()
                    .unwrap()
                    .copy_from_slice(&frame.bytes()[1..8]);
            }
            Ok(())
        }
        fn write_picture(&mut self, frame: &gk68::theme::PictureFrame) -> gk68::Result<()> {
            if self.accepts() {
                let b = frame.bytes();
                let (at, len) = (usize::from(b[3]) * 56, usize::from(b[4]));
                self.pictures.lock().unwrap()[usize::from(b[1])][at..at + len]
                    .copy_from_slice(&b[8..8 + len]);
            }
            Ok(())
        }
        fn write_debounce(
            &mut self,
            frame: &gk68::live_debounce::DebounceFrame,
        ) -> gk68::Result<()> {
            if self.accepts() {
                *self.debounce.lock().unwrap() = frame.bytes()[1];
            }
            Ok(())
        }
        fn write_option(&mut self, frame: &gk68::live_options::OptionFrame) -> gk68::Result<()> {
            if self.accepts() {
                let mut page = *frame.bytes();
                page[0] |= 0x80;
                page[7] = !page[0];
                self.options.lock().unwrap().insert(page[0], page);
            }
            Ok(())
        }
        fn write_switch(&mut self, frame: &gk68::live_switch::SwitchFrame) -> gk68::Result<()> {
            if self.accepts() {
                let b = frame.bytes();
                let start = usize::from(b[3]) * 56;
                let end = (start + 56).min(128);
                self.types.lock().unwrap()[start..end].copy_from_slice(&b[8..8 + end - start]);
            }
            Ok(())
        }
    }

    fn temp_path() -> String {
        static NEXT: AtomicUsize = AtomicUsize::new(0);
        let n = NEXT.fetch_add(1, Ordering::Relaxed);
        let name = format!("gk68-gui-{}-{n}.json", std::process::id());
        std::env::temp_dir().join(name).to_str().unwrap().into()
    }

    /// Runs the job the window just started, but against the fake.
    fn drive(app: &mut App, dev: &Fake, order: Order, at_ask: impl FnMut(&mut App)) {
        let dev = dev.clone();
        drive_with(app, at_ask, move |path, events, answers, tick| {
            writer::run(
                || Ok(dev),
                order,
                |_: &str| Ok(path),
                events,
                answers,
                |_| (),
                tick,
            );
        });
    }

    fn drive_via(app: &mut App, dev: &FakeVia, order: Order, at_ask: impl FnMut(&mut App)) {
        let dev = dev.clone();
        let board = app.via_edits.board;
        drive_with(app, at_ask, move |path, events, answers, tick| {
            writer::run_via(
                board,
                || Ok(dev),
                order,
                |_: &str| Ok(path),
                events,
                answers,
                |_| (),
                tick,
            );
        });
    }

    fn drive_with(
        app: &mut App,
        mut at_ask: impl FnMut(&mut App),
        run: impl FnOnce(String, &UnboundedSender<Event>, &Receiver<bool>, Duration) + Send + 'static,
    ) {
        let (answer, answers) = channel();
        app.job.as_mut().expect("no job started").answer = answer;
        let (events, stream) = unbounded();
        let path = temp_path();
        let backup = path.clone();
        let worker = std::thread::spawn(move || {
            let tick = Duration::from_millis(20);
            run(backup, &events, &answers, tick);
        });
        for event in block_on_stream(stream) {
            let ask = matches!(event, Event::Ask(_));
            let _ = app.update(Message::Writer(event));
            if ask {
                at_ask(app);
            }
        }
        worker.join().unwrap();
        let _ = app.update(Message::WriterGone);
        assert!(app.job.is_none());
        if app.undo.iter().all(|b| b.path != path) {
            let _ = std::fs::remove_file(path);
        }
    }

    /// The window with A planned to send B, after clicking Apply.
    fn applying() -> (App, Order) {
        let mut app = ready();
        let _ = app.update(loaded(BASE.to_vec()));
        let _ = app.update(Message::Select(9));
        let _ = app.update(Message::Assign(Choice(0x0500)));
        click(&mut app, "Apply to keyboard");
        (app, Order::Keys(0, vec![(9, 0x0500)]))
    }

    #[test]
    fn apply_keep_then_undo() {
        let dev = fake();
        let (mut app, order) = applying();
        drive(&mut app, &dev, order, |app| {
            // The change is live but not settled until the phrase is typed.
            assert_eq!(dev.main()[9], 0x0500);
            let phrase = app.job.as_ref().unwrap().ask.unwrap();
            assert!(ui(app).find(phrase).is_ok());
            let _ = app.update(Message::Typed("something else".into()));
            let _ = app.update(Message::Confirm);
            assert!(!app.job.as_ref().unwrap().answered);
            assert!(ui(app).find("That does not match. Try again.").is_ok());
            let mut ui = ui(app);
            ui.click(iced::widget::Id::new(PHRASE_BOX)).unwrap();
            ui.typewrite("x");
            let typed: Vec<_> = ui.into_messages().collect();
            assert!(matches!(&typed[..], [Message::Typed(_)]), "{typed:?}");
            let _ = app.update(Message::Typed(phrase.into()));
            let _ = app.update(Message::Confirm);
        });
        assert_eq!((dev.main()[9], dev.writes()), (0x0500, 1));
        assert!(matches!(app.outcome, Some(Ok(_))));
        let backup = app.undo.last().cloned().unwrap();
        // Undo waits until the new read is over.
        assert!(matches!(app.status, Status::Reading));
        let _ = app.update(Message::Undo);
        assert!(app.job.is_none());
        let _ = app.update(loaded(dev.main()));
        assert!(app.planned().is_empty());
        click(&mut app, "Undo last change");
        drive(&mut app, &dev, Order::Restore(backup.clone()), |_| {
            panic!("undo needs no phrase")
        });
        assert_eq!((dev.main(), dev.writes()), (BASE.to_vec(), 2));
        assert!(app.undo.is_empty());
        std::fs::remove_file(backup.path).unwrap();
    }

    #[test]
    fn anything_but_the_phrase_puts_the_keys_back() {
        let time_out = |_: &mut App| ();
        let cancel = |app: &mut App| click(app, "Undo now");
        let close = |app: &mut App| {
            let _ = app.update(Message::Close);
            assert!(
                app.job.as_ref().unwrap().answered,
                "must not wait for the timer"
            );
        };
        let late = |app: &mut App| {
            let phrase = app.job.as_ref().unwrap().ask.unwrap();
            let _ = app.update(Message::Cancel);
            let _ = app.update(Message::Typed(phrase.into()));
            let _ = app.update(Message::Confirm);
        };
        let cases: [(&str, fn(&mut App)); 4] = [
            ("time out", time_out),
            ("cancel", cancel),
            ("close", close),
            ("late", late),
        ];
        for (name, act) in cases {
            let dev = fake();
            let (mut app, order) = applying();
            drive(&mut app, &dev, order, act);
            assert_eq!((dev.main(), dev.writes()), (BASE.to_vec(), 2), "{name}");
            let Some(Err(e)) = &app.outcome else {
                panic!("{name}")
            };
            assert!(e.contains("back and verified"), "{name}: {e}");
            assert!(app.undo.is_empty() && app.planned().len() == 1, "{name}");
            // Closing exits instead of reading again.
            assert_eq!(
                matches!(app.status, Status::Reading),
                name != "close",
                "{name}"
            );
        }
    }

    #[test]
    fn a_vanished_window_puts_the_keys_back() {
        // With and without someone still listening for events.
        for listening in [false, true] {
            let dev = fake();
            let (events, stream) = unbounded();
            let (answer, answers) = channel::<bool>();
            drop(answer);
            let stream = listening.then_some(stream);
            let order = Order::Keys(0, vec![(9, 0x0500)]);
            let (port, path) = (dev.clone(), temp_path());
            let tick = Duration::from_secs(1);
            writer::run(
                || Ok(port),
                order,
                |_: &str| Ok(path.clone()),
                &events,
                &answers,
                |_| (),
                tick,
            );
            drop(stream);
            std::fs::remove_file(path).unwrap();
            assert_eq!((dev.main(), dev.writes()), (BASE.to_vec(), 2));
        }
    }

    /// A folder with these backups under the names the app gives them, oldest first,
    /// and the window listing them.
    fn list_backups(app: &mut App, files: &[(&str, &str)]) -> std::path::PathBuf {
        let dir = std::path::PathBuf::from(temp_path()).with_extension("dir");
        std::fs::create_dir(&dir).unwrap();
        for (n, (prefix, path)) in files.iter().enumerate() {
            std::fs::copy(
                path,
                dir.join(format!("{prefix}-{}.json", 1_700_000_000_000 + n)),
            )
            .unwrap();
        }
        if !app.backups.open {
            click(app, "Backups");
        }
        let found = gk68::backups::list_in(&dir).map_err(|e| e.to_string());
        let _ = app.update(Message::Backups(backups::Edit::Found(found)));
        dir
    }

    /// What the window asked to write, with the path it picked.
    fn earlier(app: &App, dir: &std::path::Path, name: &str) -> Order {
        assert!(app.job.as_ref().unwrap().earlier);
        let path = dir.join(name).to_str().unwrap().into();
        Order::Earlier(Backup {
            kind: app.job.as_ref().unwrap().kind,
            path,
        })
    }

    fn confirm(app: &mut App) {
        let phrase = app.job.as_ref().unwrap().ask.unwrap();
        let _ = app.update(Message::Typed(phrase.into()));
        let _ = app.update(Message::Confirm);
    }

    #[test]
    fn an_older_backup_can_be_picked_and_undone() {
        let dev = fake();
        let (mut app, order) = applying();
        drive(&mut app, &dev, order, confirm);
        let _ = app.update(loaded(dev.main()));
        let first = app.undo.pop().unwrap();
        let dir = list_backups(&mut app, &[("keymap", &first.path)]);
        let has = |app: &App, words: &str| ui(app).find(words).is_ok();
        assert!(has(&app, "1 difference") && !has(&app, "Restore keys"));
        click(&mut app, "Show");
        assert!(has(&app, "A: B  →  A") && !has(&app, "Restore Fn combos"));
        // Not for another profile.
        let mut keys = keys(dev.main());
        (keys.layers[1], keys.profile) = (dev.main(), 1);
        let board = |keys| {
            Message::Loaded(Ok(Board {
                keys,
                lights: Ok(lights(RAIN)),
                settings: settings(),
            }))
        };
        let _ = app.update(board(keys));
        assert!(
            has(&app, "These are the keys of profile 1. Switch to it first.")
                && !has(&app, "Restore keys")
        );
        let _ = app.update(Message::Backups(backups::Edit::Restore(Kind::Keys)));
        assert!(app.job.is_none());
        let _ = app.update(loaded(dev.main()));
        // Asks for the phrase, and is undone without it.
        for keep in [false, true] {
            click(&mut app, "Restore keys");
            let order = earlier(&app, &dir, "keymap-1700000000000.json");
            let mut asked = 0;
            drive(&mut app, &dev, order, |app| {
                asked += 1;
                if keep {
                    confirm(app)
                } else {
                    click(app, "Undo now")
                }
            });
            assert_eq!(
                (asked, dev.main()[9] == BASE[9], app.undo.len()),
                (1, keep, usize::from(keep))
            );
            let _ = app.update(loaded(dev.main()));
        }
        assert!(
            has(&app, "Same as now")
                && has(
                    &app,
                    "Done. The backup is on the keyboard again and verified."
                )
        );
        // What it replaced was saved, too.
        let second = app.undo[0].clone();
        click(&mut app, "Undo last change");
        drive(&mut app, &dev, Order::Restore(second.clone()), |_| panic!());
        assert!(dev.main()[9] == 0x0500 && app.undo.is_empty());
        for path in [first.path, second.path] {
            std::fs::remove_file(path).unwrap();
        }
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn every_kind_of_backup_goes_back() {
        let dev = fake();
        let mut app = ready();
        let theme = Box::new(app.themes[0].as_ref().unwrap().picture());
        let orders = [
            (
                "keymap",
                Order::Fn(FN_WIN, vec![(9, 0x0500)]),
                "Restore Fn combos",
            ),
            ("debounce", Order::Debounce(3), "Restore this"),
            ("option", Order::Option(Change::Mac(true)), "Restore this"),
            (
                "switch-all",
                Order::Switches(Switches::Mechanical),
                "Restore this",
            ),
            (
                "rgb",
                Order::Lights(["--mode", "steady"].map(String::from).into()),
                "Restore this",
            ),
            ("theme", Order::Theme(theme, 4), "Restore this"),
        ];
        let read = |app: &mut App| {
            let dev = &mut dev.clone();
            let board = Board {
                keys: read_keys(dev).unwrap(),
                lights: Ok(read_lights(dev).unwrap()),
                settings: settings::read(dev),
            };
            let _ = app.update(Message::Loaded(Ok(board)));
        };
        for (prefix, order, button) in orders {
            read(&mut app);
            let Status::Ready(Board {
                keys,
                lights,
                settings,
            }) = &app.status
            else {
                panic!()
            };
            let before = format!("{keys:?}{lights:?}{settings:?}");
            let _ = app.write(order.clone());
            drive(&mut app, &dev, order, confirm);
            assert!(
                matches!(app.outcome, Some(Ok(_))),
                "{prefix}: {:?}",
                app.outcome
            );
            read(&mut app);
            let path = app.undo.pop().unwrap().path;
            let dir = list_backups(&mut app, &[(prefix, &path)]);
            click(&mut app, "Show");
            click(&mut app, button);
            let order = earlier(&app, &dir, &format!("{prefix}-1700000000000.json"));
            drive(&mut app, &dev, order, confirm);
            assert!(
                matches!(app.outcome, Some(Ok(_))) && app.undo.len() == 1,
                "{prefix}: {:?}",
                app.outcome
            );
            read(&mut app);
            let Status::Ready(Board {
                keys,
                lights,
                settings,
            }) = &app.status
            else {
                panic!()
            };
            assert_eq!(
                format!("{keys:?}{lights:?}{settings:?}"),
                before,
                "{prefix}"
            );
            for path in [path, app.undo.pop().unwrap().path] {
                std::fs::remove_file(path).unwrap();
            }
            std::fs::remove_dir_all(dir).unwrap();
            click(&mut app, "Close backups");
        }
    }

    #[test]
    fn via_and_layer_backups_go_back() {
        let dev = FakeVia::new();
        let before = dev.state();
        let mut app = on_if68(&dev);
        assign(&mut app, 0, TAB, 0x2b);
        let order = planned_order(&app);
        click(&mut app, "Apply to keyboard");
        drive_via(&mut app, &dev, order, confirm);
        let _ = app.update(Message::ViaLoaded(Ok(dev.state())));
        let path = app.undo.pop().unwrap().path;
        let (memory, old, new) = (
            std::path::PathBuf::from(temp_path()),
            temp_path(),
            Layer::default(),
        );
        let layer =
            serde_json::json!({"keys": {"Caps": "macro:m"}, "macros": {"m": {"type": "secret"}}});
        std::fs::write(&old, layer.to_string()).unwrap();
        // Only those of the keyboard on display are listed.
        let dir = list_backups(&mut app, &[("if68", &path), ("gk64", &old)]);
        assert!(ui(&app).find("Layer 3").is_err());
        click(&mut app, "Show");
        assert!(ui(&app).find("Windows: Tab: Tab  →  A").is_ok());
        click(&mut app, "Restore this");
        let order = earlier(&app, &dir, "if68-1700000000000.json");
        drive_via(&mut app, &dev, order, confirm);
        assert!(dev.state() == before && app.undo.len() == 1);
        std::fs::remove_file(app.undo.pop().unwrap().path).unwrap();

        plug(&mut app, &[Keyboard::Gk64]);
        let _ = app.update(gk64_state(Some(new)));
        click(&mut app, "Show");
        assert!(
            ui(&app).find("Caps Lock: Built-in  →  Macro: m").is_ok()
                && ui(&app).find("Macro m: comes back").is_ok()
        );
        click(&mut app, "Restore this");
        let order = earlier(&app, &dir, "gk64-1700000000001.json");
        drive_gk64(&mut app, &FakeGk64::default(), &memory, order, confirm);
        assert!(matches!(app.outcome, Some(Ok(_))), "{:?}", app.outcome);
        assert!(Memory::at(memory.clone()).layer().unwrap() == Layer::parse(&layer).unwrap());
        for path in [path, old] {
            std::fs::remove_file(path).unwrap();
        }
        std::fs::remove_file(memory).unwrap();
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn a_failed_undo_stays_open_and_offers_the_backup() {
        let dev = Fake {
            accept: 1,
            ..fake()
        };
        let (mut app, order) = applying();
        drive(&mut app, &dev, order, |app| {
            let _ = app.update(Message::Close);
        });
        assert!(matches!(&app.outcome, Some(Err(e)) if e.contains(STUCK)));
        assert!(matches!(app.status, Status::Reading), "must not exit");
        let backup = app.undo.last().cloned().unwrap();
        // Still offered when the keyboard cannot be read.
        let _ = app.update(Message::Loaded(Err("gone".into())));
        click(&mut app, "Undo last change");
        let dev = Fake {
            accept: usize::MAX,
            ..dev
        };
        drive(&mut app, &dev, Order::Restore(backup.clone()), |_| panic!());
        assert_eq!(dev.main(), BASE);
        std::fs::remove_file(backup.path).unwrap();
    }

    #[test]
    fn nothing_else_runs_during_a_write() {
        let (mut app, _) = applying();
        for message in [
            Message::Read,
            Message::Undo,
            Message::Clear,
            Message::Select(3),
            Message::Assign(Choice(0x0600)),
            Message::Loaded(Err("late".into())),
        ] {
            let _ = app.update(message);
        }
        assert!(app.job.is_some() && matches!(app.status, Status::Ready(_)));
        assert_eq!(app.changes(), [(9, 0x0500)]);
        // A writer that dies without a word is a loud failure.
        let _ = app.update(Message::WriterGone);
        assert!(matches!(&app.outcome, Some(Err(e)) if e.contains(STUCK)));
    }

    fn pick(app: &mut App, pick: Pick) {
        let _ = app.update(Message::Pick(pick));
    }

    fn tidy(app: &App) {
        for backup in &app.undo {
            std::fs::remove_file(&backup.path).unwrap();
        }
    }

    #[test]
    fn lighting_then_theme_then_undo_both() {
        let dev = fake();
        let mut app = ready();
        click(&mut app, "Lighting");
        assert!(
            ui(&app).find("Apply lighting").is_err(),
            "nothing picked yet"
        );
        click(&mut app, "steady");
        click(&mut app, "Purple");
        pick(&mut app, Pick::Brightness(3));
        let args = app.draft.args(&lights(RAIN));
        assert_eq!(
            args,
            ["--mode", "steady", "--brightness", "3", "--color", "7850DC"]
        );
        click(&mut app, "Apply lighting");
        drive(&mut app, &dev, Order::Lights(args), |_| {
            panic!("no phrase for lighting")
        });
        let steady = *dev.rgb.lock().unwrap();
        assert_eq!((steady[0], steady[2], steady[3]), (1, 3, 7));
        assert_eq!(
            app.draft.args(&lights(steady)),
            ["--mode", "steady"],
            "form starts afresh"
        );
        // Only the lighting is read again, so the window is ready at once.
        assert_eq!(app.lights().unwrap().values, steady);
        assert!(ui(&app).find("This is what the board shows now.").is_ok());

        click(&mut app, "CyberPastel");
        let picture = app.picked_theme().unwrap().picture();
        click(&mut app, "Apply theme");
        let level = app.draft.level(&lights(steady));
        drive(
            &mut app,
            &dev,
            Order::Theme(Box::new(picture), level),
            |_| panic!(),
        );
        assert_eq!(
            *dev.rgb.lock().unwrap(),
            [13, steady[1], 3, 0x40, 0, 200, 200]
        );
        assert_eq!(dev.pictures.lock().unwrap()[4], picture);
        assert_eq!(app.undo.len(), 2);

        let backups = app.undo.clone();
        for backup in backups.iter().rev() {
            click(&mut app, "Undo last change");
            assert!(app.job.as_ref().unwrap().restoring);
            drive(&mut app, &dev, Order::Restore(backup.clone()), |_| panic!());
            std::fs::remove_file(&backup.path).unwrap();
        }
        assert!(app.undo.is_empty());
        assert_eq!(*dev.rgb.lock().unwrap(), RAIN);
        assert_eq!(*dev.pictures.lock().unwrap(), [[0; 384]; 5]);
        assert_eq!(dev.main(), BASE);
    }

    #[test]
    fn debounce_applies_and_undoes() {
        let (mut app, dev) = (ready(), fake());
        click(&mut app, "Settings");
        assert!(ui(&app).find("The keyboard is set to 10.").is_ok());
        assert!(ui(&app).find("Apply debounce").is_err());
        let _ = app.update(Message::ApplyDebounce);
        assert!(app.job.is_none(), "nothing was picked");
        click(&mut app, "8");
        click(&mut app, "Apply debounce");
        assert_eq!(app.job.as_ref().unwrap().kind, Kind::Debounce);
        drive(&mut app, &dev, Order::Debounce(8), |_| panic!("no phrase"));
        assert_eq!((*dev.debounce.lock().unwrap(), dev.writes()), (8, 1));
        // Shown at once, without reading all the keys again.
        assert!(ui(&app).find("The keyboard is set to 8.").is_ok());
        let backup = app.undo[0].clone();
        click(&mut app, "Undo last change");
        drive(&mut app, &dev, Order::Restore(backup.clone()), |_| panic!());
        assert_eq!(*dev.debounce.lock().unwrap(), 10);
        assert!(app.undo.is_empty() && ui(&app).find("The keyboard is set to 10.").is_ok());
        std::fs::remove_file(backup.path).unwrap();
    }

    #[test]
    fn other_settings_apply_and_undo() {
        let (mut app, dev) = (ready(), fake());
        let _ = app.update(Message::Show(View::Settings));
        let _ = app.update(Message::ApplyOption);
        assert!(app.job.is_none() && ui(&app).find("Apply setting").is_err());
        let before = dev.options.lock().unwrap().clone();
        for (label, change, op, at, value) in [
            ("Mac", Change::Mac(true), 0x89, 1, 1),
            (
                "60 min",
                Change::Sleep(gk68::live_options::Timer::BluetoothDeep, 60),
                0x91,
                13,
                14,
            ),
        ] {
            click(&mut app, label);
            assert_eq!(app.option, Some(change));
            click(&mut app, "Apply setting");
            assert_eq!(app.job.as_ref().unwrap().kind, Kind::Option);
            drive(&mut app, &dev, Order::Option(change), |_| {
                panic!("no phrase")
            });
            assert_eq!(dev.options.lock().unwrap()[&op][at], value);
            // Shown from a fresh read, with nothing left to apply.
            let Status::Ready(board) = &app.status else {
                panic!()
            };
            assert!(board.settings.options.as_ref().unwrap().has(change) && app.option.is_none());
            let backup = app.undo[0].clone();
            click(&mut app, "Undo last change");
            drive(&mut app, &dev, Order::Restore(backup.clone()), |_| panic!());
            assert_eq!(*dev.options.lock().unwrap(), before);
            std::fs::remove_file(backup.path).unwrap();
        }
        // Picking what is already set offers nothing.
        click(&mut app, "8000 Hz");
        assert!(ui(&app).find("Apply setting").is_err());
        // Polling needs the phrase, and comes back without it.
        click(&mut app, "1000 Hz");
        assert!(ui(&app).find("Polling 8000 Hz  →  Polling 1000 Hz").is_ok());
        click(&mut app, "Apply setting");
        let mut asked = false;
        drive(&mut app, &dev, Order::Option(Change::Rate(3)), |app| {
            asked = true;
            assert!(ui(app).find("one more time").is_ok());
            click(app, "Undo now");
        });
        assert!(asked && app.undo.is_empty());
        assert!(matches!(&app.outcome, Some(Err(e)) if e.contains("back and verified")));
        assert_eq!(*dev.options.lock().unwrap(), before);
    }

    #[test]
    fn a_setting_that_does_not_fit_says_why() {
        let mut app = ready();
        let _ = app.update(Message::Show(View::Settings));
        let _ = app.update(Message::PickOption(
            Change::parse("sleep-bluetooth", "30").unwrap(),
        ));
        assert!(
            ui(&app)
                .find("Bluetooth deep sleep cannot come before Bluetooth sleep")
                .is_ok()
        );
        assert!(ui(&app).find("Apply setting").is_err());
    }

    #[test]
    fn switch_types_need_the_phrase_and_undo() {
        let count = |dev: &Fake| {
            dev.types
                .lock()
                .unwrap()
                .iter()
                .filter(|&&t| t == 7)
                .count()
        };
        let (mut app, dev) = (ready(), fake());
        if let Status::Ready(board) = &mut app.status {
            board.settings.switches = Ok(Switches::Magnetic);
        }
        let _ = app.update(Message::Show(View::Settings));
        let order = Order::Switches(Switches::Mechanical);
        // Not confirmed: back to magnetic, with nothing left to undo.
        click(&mut app, "Set all to mechanical");
        drive(&mut app, &dev, order.clone(), |app| click(app, "Undo now"));
        assert!(matches!(&app.outcome, Some(Err(e)) if e.contains("back to 0 and verified")));
        assert_eq!((count(&dev), dev.writes(), app.undo.len()), (0, 6, 0));

        let confirm = |app: &mut App| {
            let _ = app.update(Message::Typed("quick brown fox".into()));
            let _ = app.update(Message::Confirm);
        };
        click(&mut app, "Set all to mechanical");
        drive(&mut app, &dev, order, confirm);
        assert_eq!(count(&dev), 67);
        assert!(ui(&app).find("All keys are set to mechanical.").is_ok());
        let backup = app.undo[0].clone();
        click(&mut app, "Undo last change");
        drive(&mut app, &dev, Order::Restore(backup.clone()), |_| {
            panic!("magnetic needs no phrase")
        });
        assert_eq!(count(&dev), 0);
        std::fs::remove_file(backup.path).unwrap();
    }

    #[test]
    fn a_failed_switch_reset_can_still_be_undone() {
        // Nothing is accepted, so the types on the board are in doubt.
        let (mut app, dev) = (
            ready(),
            Fake {
                accept: 0,
                ..fake()
            },
        );
        dev.types.lock().unwrap()[..67].fill(7);
        let _ = app.update(Message::Show(View::Settings));
        click(&mut app, "Set all to magnetic");
        drive(
            &mut app,
            &dev,
            Order::Switches(Switches::Magnetic),
            |_| panic!(),
        );
        assert!(matches!(&app.outcome, Some(Err(e)) if e.contains(RESET_FAILED)));
        assert_eq!(app.undo.len(), 1);
        std::fs::remove_file(&app.undo[0].path).unwrap();
    }

    #[test]
    fn odd_settings_are_shown_and_not_offered() {
        let mut app = ready();
        if let Status::Ready(board) = &mut app.status {
            board.settings = Settings {
                debounce: Err("odd reply".into()),
                switches: Ok(Switches::Mixed),
                options: Err("odd option".into()),
            };
        }
        let _ = app.update(Message::Show(View::Settings));
        assert!(
            ui(&app)
                .find("This cannot be changed here: odd reply")
                .is_ok()
        );
        assert!(ui(&app).find("8").is_err());
        assert!(
            ui(&app)
                .find("This cannot be changed here: odd option")
                .is_ok()
        );
        assert!(ui(&app).find("8000 Hz").is_err());
        assert!(
            ui(&app)
                .find("The keys do not all have the same type.")
                .is_ok()
        );
    }

    #[test]
    fn painting_all_effects_asks_first() {
        let mut app = ready();
        let _ = app.update(Message::Show(View::Lighting));
        // Not without the question, and not after doing something else.
        let _ = app.update(Message::Paint(Paint::CyberPastel));
        assert!(app.job.is_none());
        click(&mut app, "Paint in CyberPastel");
        assert!(app.job.is_none());
        click(&mut app, "Cancel");
        let _ = app.update(Message::Paint(Paint::CyberPastel));
        assert!(app.job.is_none());
        click(&mut app, "Paint in CyberPastel");
        let _ = app.update(Message::Paint(Paint::Dazzle));
        assert!(app.job.is_none(), "the other choice was never asked about");

        click(&mut app, "Paint in CyberPastel");
        click(&mut app, "Replace all 17");
        assert_eq!(app.job.as_ref().unwrap().kind, Kind::Paint);
        let dev = fake();
        drive(&mut app, &dev, Order::Paint(Paint::CyberPastel), |_| {
            panic!("no phrase")
        });
        assert_eq!(dev.writes(), 17);
        let orchid = [6, 2, 4, 7, 0xff, 0x53, 0xf3];
        assert_eq!(
            (*dev.rgb.lock().unwrap(), app.lights().unwrap().values),
            (orchid, orchid)
        );
        let backup = app.undo[0].clone();
        click(&mut app, "Undo last change");
        drive(&mut app, &dev, Order::Restore(backup.clone()), |_| panic!());
        assert_eq!(*dev.rgb.lock().unwrap(), RAIN);
        std::fs::remove_file(backup.path).unwrap();
    }

    #[test]
    fn a_failed_lighting_write_shows_the_truth_and_keeps_its_backup() {
        let dev = Fake {
            accept: 0,
            ..fake()
        };
        let mut app = ready();
        pick(&mut app, Pick::Brightness(1));
        let args = app.draft.args(&lights(RAIN));
        let _ = app.update(Message::ApplyLights);
        drive(&mut app, &dev, Order::Lights(args), |_| panic!());
        assert!(matches!(&app.outcome, Some(Err(e)) if e.contains("not verified")));
        assert_eq!(app.lights().unwrap().values, RAIN);
        assert_eq!((app.undo.len(), app.undo[0].kind), (1, Kind::Lights));
        tidy(&app);
    }

    #[test]
    fn every_effect_gives_flags_the_library_accepts() {
        // From raindrop, from off, and from a dark effect.
        for start in [RAIN, [0, 4, 0, 7, 1, 2, 3], [1, 0, 0, 7, 1, 2, 3]] {
            let now = lights(start);
            for mode in &gk68::rgb::MODES {
                let mut draft = Draft::default();
                // Leftovers from another effect must not break this one.
                draft.pick(Pick::Speed(1), &now);
                draft.pick(Pick::Variant(4), &now);
                draft.pick(Pick::Color("7850DC".into()), &now);
                draft.pick(Pick::Mode(mode), &now);
                let args = draft.args(&now);
                now.would_change(&args)
                    .unwrap_or_else(|e| panic!("{start:?} {args:?}: {e}"));
                assert!(mode.id == 0 || draft.level(&now) > 0);
                for option in 0..mode.options {
                    draft.pick(Pick::Variant(option), &now);
                    now.would_change(&draft.args(&now)).unwrap();
                }
            }
        }
    }

    #[test]
    fn bad_choices_cannot_be_applied() {
        let mut app = ready();
        let _ = app.update(Message::Show(View::Lighting));
        pick(&mut app, Pick::Color("purple".into()));
        assert!(ui(&app).find("Colors are RRGGBB").is_ok());
        assert!(ui(&app).find("Apply lighting").is_err());
        pick(&mut app, Pick::Theme(0));
        assert!(ui(&app).find("Apply theme").is_ok());
        pick(&mut app, Pick::Brightness(0));
        assert!(ui(&app).find("Apply theme").is_err());
        // Lighting this tool does not know leaves the keys usable.
        let keys = keys(BASE.to_vec());
        let _ = app.update(Message::Loaded(Ok(Board {
            keys,
            lights: Err("mode 22".into()),
            settings: settings(),
        })));
        for message in [Message::ApplyTheme, Message::ApplyLights] {
            let _ = app.update(message);
            assert!(app.job.is_none());
        }
        click(&mut app, "Keys");
        click(&mut app, "A");
    }

    #[test]
    fn theme_files_load_and_bad_ones_say_why() {
        let dir = std::env::temp_dir().join(format!("gk68-gui-themes-{}", std::process::id()));
        std::fs::create_dir(&dir).unwrap();
        let good = r##"{"name":"Mine","colors":{"a":"#112233"},"default":"a","keys":{}}"##;
        std::fs::write(dir.join("a.json"), good).unwrap();
        std::fs::write(dir.join("b.json"), "{}").unwrap();
        std::fs::write(dir.join("notes.txt"), "not a theme").unwrap();
        let themes = lighting::themes(Some(&dir));
        std::fs::remove_dir_all(&dir).unwrap();
        assert_eq!(themes.len(), 3);
        assert_eq!(themes[1].as_ref().unwrap().name(), "Mine");
        assert!(themes[2].as_ref().unwrap_err().contains("b.json"));
        assert_eq!(lighting::themes(Some(&dir)).len(), 1);
    }

    /// Reads the real keyboard, and only reads. Run with --ignored.
    #[test]
    #[ignore]
    fn live_read() {
        let start = std::time::Instant::now();
        let Board {
            keys,
            lights,
            settings,
        } = read_board().unwrap();
        println!("{:.1?} {lights:?}\n{settings:?}", start.elapsed());
        for (i, (&now, &factory)) in keys.fn_win.iter().zip(&WIN).enumerate() {
            if now != factory {
                println!(
                    "Fn+{}: {} -> {}",
                    position(i),
                    binding(factory),
                    binding(now)
                );
            }
        }
        for (i, (&now, &factory)) in keys.main().iter().zip(&BASE).enumerate() {
            if now != factory {
                println!("{}: {} -> {}", position(i), binding(factory), binding(now));
            }
        }
    }

    /// Times building, laying out and drawing each tab. Run with --ignored --nocapture.
    #[test]
    #[ignore]
    fn speed() {
        let mut app = ready();
        let median = |mut times: Vec<f64>| {
            times.sort_by(f64::total_cmp);
            times[times.len() / 2]
        };
        for view in [View::Main, View::FnWin, View::Lighting] {
            let _ = app.update(Message::Show(view));
            let time = |f: &dyn Fn()| {
                let start = std::time::Instant::now();
                f();
                start.elapsed().as_secs_f64() * 1000.0
            };
            let build = median((0..15).map(|_| time(&|| drop(app.view()))).collect());
            let layout = median((0..15).map(|_| time(&|| drop(ui(&app)))).collect());
            let draw = (0..5).map(|_| {
                let mut ui = ui(&app);
                let _ = ui.snapshot(&cyberpastel()).unwrap();
                let start = std::time::Instant::now();
                let _ = ui.snapshot(&cyberpastel()).unwrap();
                start.elapsed().as_secs_f64() * 1000.0
            });
            let draw = median(draw.collect());
            println!(
                "{view:?}: build {build:.2} ms, with layout {layout:.2} ms, full draw {draw:.1} ms"
            );
        }
    }

    /// Writes pictures for a person to look at. Run with --ignored.
    #[test]
    #[ignore]
    fn render() {
        let dir = std::env::var("GK68_RENDER_DIR").expect("GK68_RENDER_DIR");
        let mut app = ready();
        let _ = app.update(Message::Select(92));
        let _ = app.update(Message::Assign(Choice(0x0300_cd00)));
        let draw = |app: &App, name: &str| {
            let shot = ui(app).snapshot(&cyberpastel()).unwrap();
            assert!(shot.matches_image(format!("{dir}/{name}.png")).unwrap());
        };
        draw(&app, "keys");
        (app.tray, app.explaining) = (true, true);
        draw(&app, "tray");
        app.explaining = false;
        for edit in [
            live::Edit::Open,
            live::Edit::App(gk68_live::Kind::Alerts, "Signal".into()),
            live::Edit::Turn(gk68_live::Kind::Alerts, Some(live::Mode::Alerts)),
        ] {
            let _ = app.update(Message::Live(edit));
        }
        draw(&app, "live");
        plug(&mut app, &[Keyboard::Gk64]);
        let _ = app.update(Message::Live(live::Edit::NotNow));
        draw(&app, "live-gk64");
        plug(&mut app, &[Keyboard::If68]);
        draw(&app, "live-if68");
        let mut state = via_state();
        (state.layers[0][26], state.layers[2][26]) = (0x13, 0x7e10);
        let _ = app.update(Message::ViaLoaded(Ok(state)));
        for edit in [
            live::Edit::Turn(gk68_live::Kind::Screen, Some(live::Mode::Page)),
            live::Edit::Agree,
        ] {
            let _ = app.update(Message::Live(edit));
        }
        draw(&app, "live-guide");
        let _ = app.update(Message::Live(live::Edit::GotIt));
        let _ = app.update(Message::Report(report::Edit::Seen(vec![lookalike(
            "Other 68",
        )])));
        draw(&app, "offer");
        let _ = app.update(Message::Report(report::Edit::Open));
        let _ = app.update(Message::Report(report::Edit::Ask));
        draw(&app, "report");
        let _ = app.update(Message::Report(report::Edit::Close));
        let _ = app.update(Message::Report(report::Edit::Seen(vec![])));
        let _ = app.update(Message::Access(access::Edit::Locked(vec![Keyboard::If68])));
        draw(&app, "access");
        app.locked.clear();
        app.live.open = false;
        app.accepted.clear();
        let _ = app.write(Order::Clock);
        draw(&app, "first-change");
        app.accepted = Keyboard::ALL.into();
        app.live.open = true;
        let _ = app.update(Message::Live(live::Edit::Turn(
            gk68_live::Kind::Screen,
            None,
        )));
        let _ = app.update(Message::Live(live::Edit::Open));
        plug(&mut app, &[Keyboard::If68]);
        let _ = app.update(Message::ViaLoaded(
            via::read(&gk68::if68::IF68).or_else(|_| Ok(via_state())),
        ));
        for (n, name) in ["if68", "if68-mac", "if68-fn"].iter().enumerate() {
            let _ = app.update(Message::ShowLayer(n));
            let _ = app.update(Message::SelectPlace(via::Place::Key((1, 5))));
            draw(&app, name);
        }
        for (place, code) in [
            (via::Place::Key((2, 0)), 0x29),
            (via::Place::Turn { clockwise: true }, 0xae),
        ] {
            assign(&mut app, 0, place, code);
        }
        draw(&app, "if68-plan");
        edit(&mut app, via::Edit::Brightness(120));
        edit(&mut app, via::Edit::Effect("breathing"));
        edit(&mut app, via::Edit::ShowLighting);
        draw(&app, "if68-light");
        plug(&mut app, &[Keyboard::Ut472]);
        let _ = app.update(Message::ViaLoaded(
            via::read(&gk68::ut472::UT472).or_else(|_| Ok(ut472_state())),
        ));
        draw(&app, "ut472");
        let _ = app.update(Message::ShowLayer(1));
        let _ = app.update(Message::SelectPlace(via::Place::Key((3, 0))));
        draw(&app, "ut472-right");
        for (n, name) in [(2, "ut472-left"), (3, "ut472-tab")] {
            let _ = app.update(Message::ShowLayer(n));
            draw(&app, name);
        }
        edit(&mut app, via::Edit::ShowLighting);
        draw(&app, "ut472-light");
        plug(&mut app, &[Keyboard::Gk64]);
        let _ = app.update(gk64_state(None));
        draw(&app, "gk64");
        let _ = app.update(Message::Seen(vec![Keyboard::Gk64, Keyboard::If68]));
        draw(&app, "two");
        for (name, size) in [("small", (800.0, 600.0)), ("large", (2560.0, 1400.0))] {
            let shot = Simulator::with_size(iced::Settings::default(), size, app.view())
                .snapshot(&cyberpastel());
            assert!(
                shot.unwrap()
                    .matches_image(format!("{dir}/{name}.png"))
                    .unwrap()
            );
        }
        let _ = app.update(Message::Gk64(gk64::Edit::Load(0)));
        let _ = app.update(Message::Gk64(gk64::Edit::Select(CAPS)));
        draw(&app, "gk64-plan");
        for (tab, name) in [
            (gk64::Tab::Combos, "fn"),
            (gk64::Tab::Macros, "macros"),
            (gk64::Tab::Lighting, "light"),
            (gk64::Tab::Wear, "wear"),
        ] {
            let _ = app.update(Message::Gk64(gk64::Edit::Show(tab)));
            let _ = app.update(Message::Gk64(gk64::Edit::Theme(0)));
            draw(&app, &format!("gk64-{name}"));
        }
        plug(&mut app, &[Keyboard::Gk68]);
        let mut main = BASE.to_vec();
        (main[86], main[87], main[88]) = (0x4a00, 0x4d00, 0x4c00);
        let _ = app.update(loaded(main));
        let _ = app.update(Message::Show(View::FnWin));
        for (i, value) in [
            (87, 0x0d02_0100),
            (88, 0x0d02_0200),
            (83, 0x4e00),
            (82, 0x4b00),
        ] {
            let _ = app.update(Message::Select(i));
            let _ = app.update(Message::Assign(Choice(value)));
        }
        draw(&app, "fn");
        let _ = app.update(Message::Show(View::Main));
        let _ = app.update(Message::Apply);
        for line in [
            "Reading all keymaps twice",
            "Knob press     Mute -> Play/pause",
        ] {
            let _ = app.update(Message::Writer(Event::Line(line.into())));
        }
        let _ = app.update(Message::Writer(Event::Saved(
            "/home/you/.local/state/gk68/keymap-1.json".into(),
        )));
        let _ = app.update(Message::Writer(Event::Ask("quick brown fox")));
        draw(&app, "confirm");
        let _ = app.update(Message::Writer(Event::Done(Ok(()))));
        let _ = app.update(loaded(BASE.to_vec()));
        draw(&app, "done");
        let mut app = ready();
        let _ = app.update(Message::Show(View::Lighting));
        pick(&mut app, Pick::Mode(&gk68::rgb::MODES[4]));
        pick(&mut app, Pick::Color("64E1D2".into()));
        draw(&app, "lighting");
        pick(&mut app, Pick::Theme(0));
        draw(&app, "theme");
        let _ = app.update(Message::AskPaint(Paint::CyberPastel));
        draw(&app, "paint");
        let _ = app.update(Message::Show(View::Settings));
        let _ = app.update(Message::PickDebounce(8));
        let _ = app.update(Message::PickOption(Change::Rate(3)));
        draw(&app, "settings");
        // Factory keys, debounce 10 and raindrop, from before three changes.
        let (dev, mut files) = (fake(), vec![]);
        for (prefix, order) in [
            ("keymap", Order::Keys(0, vec![(9, 0x0500), (CAPS, 0x2900)])),
            ("debounce", Order::Debounce(3)),
            (
                "rgb",
                Order::Lights(["--mode", "steady"].map(String::from).into()),
            ),
        ] {
            let _ = app.write(order.clone());
            drive(&mut app, &dev, order, confirm);
            files.push((prefix, app.undo.pop().unwrap().path));
        }
        let _ = app.update(loaded(dev.main()));
        let files: Vec<_> = files
            .iter()
            .map(|(prefix, path)| (*prefix, path.as_str()))
            .collect();
        let folder = list_backups(&mut app, &files);
        let path = folder
            .join("keymap-1700000000000.json")
            .to_str()
            .unwrap()
            .to_string();
        let _ = app.update(Message::Backups(backups::Edit::Pick(path)));
        draw(&app, "backups");
        app.untested = vec![Keyboard::Gk68];
        app.backups.open = false;
        draw(&app, "untested");
        std::fs::remove_dir_all(folder).unwrap();
        for (_, path) in files {
            std::fs::remove_file(path).unwrap();
        }
    }
}
