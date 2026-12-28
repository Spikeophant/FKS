//! Starts and stops the features, one for each kind.
use crate::hub::{Apps, Heard, Hub};
use crate::run::{Job, Kind, Status, Tell, Wanted, run};
use crate::watch::Event;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::Receiver;
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;

#[derive(Clone, Debug, PartialEq)]
pub enum Report {
    Status(Kind, Status),
    /// The name of an app that notified. Only while `browse` is on.
    App(String),
    /// Why no messages can be heard, or None once it works again.
    Deaf(Option<String>),
}

/// All that should run, in the order of `Kind::ALL`.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Wish {
    pub jobs: [Wanted; 3],
    /// Tell the names of apps that notify.
    pub browse: bool,
}

struct Slot {
    job: Option<Job>,
    id: u64,
    stop: Arc<AtomicBool>,
    thread: Option<JoinHandle<()>>,
}

type Runner = fn(Job, Receiver<Event>, &AtomicBool, Tell);
type Say = Arc<dyn Fn(Report) + Send + Sync>;

pub struct Live {
    hub: Hub,
    slots: [Slot; 3],
    say: Say,
    run: Runner,
}

impl Live {
    pub fn new(say: impl Fn(Report) + Send + Sync + 'static) -> Self {
        Self::with(say, run)
    }

    fn with(say: impl Fn(Report) + Send + Sync + 'static, run: Runner) -> Self {
        let say: Say = Arc::new(say);
        let heard = say.clone();
        let hub = Hub::new(move |what| {
            heard(match what {
                Heard::App(name) => Report::App(name),
                Heard::Trouble(why) => Report::Deaf(why),
            });
        });
        let slots = [(); 3].map(|()| Slot {
            job: None,
            id: 0,
            stop: Arc::default(),
            thread: None,
        });
        Self {
            hub,
            slots,
            say,
            run,
        }
    }

    /// Does not wait. What already runs as wished goes on.
    pub fn apply(&mut self, wish: Wish) {
        for ((slot, kind), wanted) in self.slots.iter_mut().zip(Kind::ALL).zip(wish.jobs) {
            let (job, apps) = wanted.unzip();
            if slot.job != job {
                stop(slot, &self.hub);
                if slot.thread.is_some() {
                    (self.say)(Report::Status(kind, Status::Stopping));
                }
                if let Some(job) = job.clone() {
                    let (id, events) = self.hub.add();
                    (slot.id, slot.stop) = (id, Arc::default());
                    let before = slot.thread.take();
                    let (run, stop, say) = (self.run, slot.stop.clone(), self.say.clone());
                    let thread = move || {
                        // Two at once would fight over the keyboard.
                        before.map(JoinHandle::join);
                        supervise(run, job, events, &stop, &|status| {
                            say(Report::Status(kind, status))
                        });
                    };
                    slot.thread = Some(std::thread::spawn(thread));
                }
                slot.job = job;
            }
            if slot.job.is_some() {
                self.hub.choose(slot.id, apps.unwrap_or_else(Apps::default));
            }
        }
        self.hub.refresh(wish.browse);
    }

    /// Shows a made-up message, if that one runs.
    pub fn example(&self, kind: Kind) {
        let slot = self
            .slots
            .iter()
            .zip(Kind::ALL)
            .find(|(_, at)| *at == kind)
            .map(|(slot, _)| slot);
        if let Some(slot) = slot.filter(|slot| slot.job.is_some()) {
            self.hub.example(slot.id);
        }
    }

    /// Stops all, and waits until every keyboard is left as it should be.
    pub fn finish(mut self) {
        for slot in &mut self.slots {
            stop(slot, &self.hub);
        }
        self.hub.refresh(false);
        for thread in self.slots.iter_mut().filter_map(|slot| slot.thread.take()) {
            let _ = thread.join();
        }
    }
}

fn stop(slot: &mut Slot, hub: &Hub) {
    slot.stop.store(true, Ordering::Relaxed);
    // This also wakes one that waits for a message.
    hub.remove(slot.id);
    slot.job = None;
}

fn supervise(run: Runner, job: Job, events: Receiver<Event>, stop: &AtomicBool, tell: Tell) {
    // They tell it all the time, but only news matter.
    let last = Mutex::new(None);
    let news = |status: Status| {
        let mut last = last.lock().unwrap_or_else(|e| e.into_inner());
        if last.as_ref() != Some(&status) {
            tell(status.clone());
            *last = Some(status);
        }
    };
    if !stop.load(Ordering::Relaxed) {
        news(Status::Starting);
        let ended = catch_unwind(AssertUnwindSafe(|| run(job, events, stop, &news)));
        if !stop.load(Ordering::Relaxed) {
            if ended.is_err() {
                news(Status::Trouble(
                    "This stopped because of a bug. Turn it off and on again".into(),
                ));
            }
            // It said why, or just did.
            return;
        }
    }
    news(Status::Off);
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::AtomicUsize;
    use std::sync::mpsc::channel;
    use std::time::Duration;

    static RUNNING: AtomicUsize = AtomicUsize::new(0);

    /// Tells every app it hears about, and takes a moment to end.
    fn fake(job: Job, events: Receiver<Event>, _: &AtomicBool, tell: Tell) {
        assert_eq!(RUNNING.fetch_add(1, Ordering::SeqCst), 0, "two at once");
        tell(Status::On);
        tell(Status::On);
        if matches!(job, Job::Lights { .. }) {
            RUNNING.fetch_sub(1, Ordering::SeqCst);
            panic!("a bug");
        }
        for event in events {
            if let Event::New(_, message) = event {
                tell(Status::Partly(message.app));
            }
        }
        std::thread::sleep(Duration::from_millis(50));
        RUNNING.fetch_sub(1, Ordering::SeqCst);
    }

    fn wish(job: Option<Job>) -> Wish {
        Wish {
            jobs: [job.map(|job| (job, Apps::default())), None, None],
            browse: false,
        }
    }

    #[test]
    fn one_at_a_time_and_only_news() {
        let (say, said) = channel();
        let mut live = Live::with(move |report| say.send(report).unwrap(), fake);
        let next = || match said.recv_timeout(Duration::from_secs(5)).unwrap() {
            Report::Status(Kind::Screen, status) => status,
            other => panic!("{other:?}"),
        };
        live.apply(wish(None));
        live.apply(wish(Some(Job::Page)));
        assert_eq!([next(), next()], [Status::Starting, Status::On]);
        // The same again does not start it again.
        live.apply(wish(Some(Job::Page)));
        live.example(Kind::Screen);
        live.example(Kind::Lights);
        assert_eq!(next(), Status::Partly("Example".into()));
        live.apply(wish(Some(Job::Alerts)));
        assert_eq!([next(), next()], [Status::Stopping, Status::Off]);
        assert_eq!([next(), next()], [Status::Starting, Status::On]);
        live.apply(wish(None));
        assert_eq!([next(), next()], [Status::Stopping, Status::Off]);
        let theme = serde_json::from_str(include_str!("../../themes/cyberpastel.json")).unwrap();
        let theme = Box::new(gk68::theme::Theme::parse(&theme).unwrap());
        live.apply(wish(Some(Job::Lights {
            theme,
            keys: None,
            music: false,
        })));
        assert_eq!(next(), Status::Stopping);
        assert_eq!([next(), next()], [Status::Starting, Status::On]);
        assert!(matches!(next(), Status::Trouble(e) if e.contains("bug")));
        live.apply(wish(Some(Job::Page)));
        assert_eq!(
            [next(), next(), next()],
            [Status::Stopping, Status::Starting, Status::On]
        );
        live.finish();
        assert_eq!((next(), RUNNING.load(Ordering::SeqCst)), (Status::Off, 0));
    }
}
