//! Runs one feature on its own thread until it is stopped. Each opens its keyboard
//! only through `gk68`, waits for one that is away, and leaves it as it should be.
use crate::hub::Apps;
use crate::page::Page;
use crate::watch::Event;
use crate::{alert, card, lights, music, watch};
use gk68::if68::IF68;
use gk68::screen::{Ended, Next, show_picture, stream};
use gk68::semitek;
use gk68::semitek::layer::Layer;
use gk68::semitek::remap::{Change, LiveKeys};
use gk68::theme::Theme;
use std::fs::File;
use std::io::{Result, sink};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::Receiver;
use std::time::{Duration, Instant};

/// Only one job can run for each.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Kind {
    /// On the IF68.
    Screen,
    /// On the GK64.
    Lights,
    /// On the GK68.
    Alerts,
}

impl Kind {
    pub const ALL: [Kind; 3] = [Kind::Screen, Kind::Lights, Kind::Alerts];
}

#[derive(Clone, Debug, PartialEq)]
pub enum Job {
    /// Clock, load and the newest message, in place of the GIFs.
    Page,
    /// Every message in place of the first picture.
    Pictures,
    Lights { theme: Box<Theme>, keys: Option<Layer>, music: bool },
    /// Green while a message is unread.
    Alerts,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Status {
    Off,
    Starting,
    On,
    /// It runs, but something about it does not work.
    Partly(String),
    /// The keyboard is not plugged in.
    Away,
    /// It is tried again and again.
    Trouble(String),
    Stopping,
}

pub(crate) type Tell<'a> = &'a dyn Fn(Status);

/// False if it was stopped meanwhile.
fn nap(stop: &AtomicBool, time: Duration) -> bool {
    let end = Instant::now() + time;
    while !stop.load(Ordering::Relaxed) {
        let left = end.saturating_duration_since(Instant::now());
        if left.is_zero() {
            return true;
        }
        std::thread::sleep(left.min(Duration::from_millis(100)));
    }
    false
}

/// None if it was stopped before it got its turn.
fn claim(take: fn() -> Result<File>, stop: &AtomicBool, tell: Tell) -> Option<File> {
    loop {
        match take() {
            Ok(file) => return Some(file),
            Err(e) => tell(Status::Trouble(e.to_string())),
        }
        if !nap(stop, Duration::from_secs(5)) {
            return None;
        }
    }
}

pub(crate) fn run(job: Job, messages: Receiver<Event>, stop: &AtomicBool, tell: Tell) {
    match job {
        Job::Page => page(messages, stop, tell),
        Job::Pictures => pictures(&messages, stop, tell),
        Job::Lights { theme, keys, music } => light(&theme, keys.as_ref(), music, messages, stop, tell),
        Job::Alerts => alerts(messages, stop, tell),
    }
}

fn page(messages: Receiver<Event>, stop: &AtomicBool, tell: Tell) {
    let Some(_only) = claim(gk68::claim_screen, stop, tell) else {
        return;
    };
    // Before the screen is opened, since finding fonts takes a moment.
    let mut page = Page::new(card::fonts(), messages);
    while !page.over() && !stop.load(Ordering::Relaxed) {
        if !gk68::via::attached(&IF68) {
            tell(Status::Away);
            page.wait(Duration::from_secs(3));
            continue;
        }
        let next = |size| {
            if stop.load(Ordering::Relaxed) {
                return Next::Stop;
            }
            tell(Status::On);
            page.next(size)
        };
        let wait = match stream(next, &mut sink()) {
            Ok(Ended::Stopped) => break,
            // Long enough for the other one to begin.
            Ok(Ended::Wanted) => 3,
            Err(e) => {
                tell(Status::Trouble(e.to_string()));
                10
            }
        };
        page.wait(Duration::from_secs(wait));
    }
}

fn pictures(messages: &Receiver<Event>, stop: &AtomicBool, tell: Tell) {
    let Some(_only) = claim(gk68::claim_screen, stop, tell) else {
        return;
    };
    let mut fonts = card::fonts();
    tell(Status::On);
    let show = |message: &card::Message| {
        let shown = show_picture(|size| card::draw(&mut fonts, message, size), &mut sink());
        tell(match &shown {
            Ok(()) => Status::On,
            Err(_) if !gk68::via::attached(&IF68) => Status::Away,
            Err(e) => Status::Partly(format!("The last message could not be shown: {e}")),
        });
        shown
    };
    watch::run(messages, stop, show);
}

fn light(theme: &Theme, keys: Option<&Layer>, music: bool, messages: Receiver<Event>, stop: &AtomicBool, tell: Tell) {
    let Some(_only) = claim(gk68::claim_lights, stop, tell) else {
        return;
    };
    let keys = match keys.map(|layer| Change::of(layer).map(Change::live)).transpose() {
        Ok(keys) => keys.unwrap_or_else(LiveKeys::default),
        // It would be the same the next time.
        Err(e) => {
            tell(Status::Trouble(e.to_string()));
            while nap(stop, Duration::from_secs(60)) {}
            return;
        }
    };
    let (music, silent) = match music.then(music::Music::listen).transpose() {
        Ok(music) => (music, None),
        Err(e) => (None, Some(e.to_string())),
    };
    let over = || stop.load(Ordering::Relaxed);
    let mut lights = lights::Lights::new(theme, messages, music);
    let connect = || {
        lights.again();
        semitek::light::stream(&keys, || {
            if over() {
                return semitek::light::Next::Stop;
            }
            let next = lights.next(Instant::now());
            tell(match silent.as_deref().or(lights.silent()) {
                Some(why) => Status::Partly(why.into()),
                None => Status::On,
            });
            next
        })
    };
    let trouble = |e: String| tell(if semitek::attached() { Status::Trouble(e) } else { Status::Away });
    lights::run(connect, &over, std::thread::sleep, trouble);
}

fn alerts(messages: Receiver<Event>, stop: &AtomicBool, tell: Tell) {
    let Some(_only) = claim(gk68::claim_alerts, stop, tell) else {
        return;
    };
    let mut board = match alert::Gk68::new() {
        Ok(board) => board,
        Err(e) => return tell(Status::Trouble(e.to_string())),
    };
    let mut alerts = alert::Alerts::new(messages);
    let mut looked: Option<Instant> = None;
    let mut there = false;
    while !alerts.over() && !stop.load(Ordering::Relaxed) {
        if looked.is_none_or(|at| at.elapsed() > Duration::from_secs(2)) {
            looked = Some(Instant::now());
            there = gk68::discover().is_ok();
        }
        alerts.step(&mut board, Instant::now(), &mut sink());
        tell(match alerts.trouble() {
            _ if !there => Status::Away,
            Some(e) => Status::Trouble(e.into()),
            None => Status::On,
        });
        nap(stop, Duration::from_millis(200));
    }
    // If this fails, the file stays, and the next start puts the lighting back.
    let _ = alert::leave(&mut board, std::thread::sleep, &mut sink());
}

/// What a feature should do, and for which apps.
pub type Wanted = Option<(Job, Apps)>;
