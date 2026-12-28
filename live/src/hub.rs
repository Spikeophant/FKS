//! One listener for the notifications of the desktop, and who gets them. It only
//! listens while someone wants to know.
use crate::card::Message;
use crate::watch::{Event, listen};
use futures_channel::oneshot;
use std::sync::mpsc::{Receiver, Sender, channel};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::Duration;

/// Which apps get through. None from the start.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Apps {
    pub all: bool,
    pub names: Vec<String>,
}

impl Apps {
    pub fn wants(&self, app: &str) -> bool {
        self.all || self.has(app)
    }

    pub fn has(&self, app: &str) -> bool {
        self.names.iter().any(|name| name.eq_ignore_ascii_case(app))
    }

    pub fn is_empty(&self) -> bool {
        !self.all && self.names.is_empty()
    }
}

#[derive(Debug, PartialEq)]
pub enum Heard {
    /// The name of an app that notified, while someone looks for names.
    App(String),
    /// Why nothing can be heard, or None once it works again.
    Trouble(Option<String>),
}

type Tell = Arc<dyn Fn(Heard) + Send + Sync>;

struct Inner {
    next: u64,
    to: Vec<(u64, Apps, Sender<Event>)>,
    browse: bool,
    /// Counts listeners, so that one that was told to end is not heard any more.
    listener: u64,
    /// Dropping it ends the listener.
    running: Option<oneshot::Sender<()>>,
    tell: Tell,
}

pub struct Hub(Arc<Mutex<Inner>>);

fn lock(inner: &Mutex<Inner>) -> MutexGuard<'_, Inner> {
    inner.lock().unwrap_or_else(|e| e.into_inner())
}

impl Hub {
    pub fn new(tell: impl Fn(Heard) + Send + Sync + 'static) -> Self {
        let tell = Arc::new(tell);
        Self(Arc::new(Mutex::new(Inner {
            next: 0,
            to: vec![],
            browse: false,
            listener: 0,
            running: None,
            tell,
        })))
    }

    pub fn add(&self) -> (u64, Receiver<Event>) {
        let (to, events) = channel();
        let mut inner = lock(&self.0);
        inner.next += 1;
        let id = inner.next;
        inner.to.push((id, Apps::default(), to));
        (id, events)
    }

    /// Its channel ends.
    pub fn remove(&self, id: u64) {
        lock(&self.0).to.retain(|to| to.0 != id);
    }

    pub fn choose(&self, id: u64, apps: Apps) {
        if let Some(to) = lock(&self.0).to.iter_mut().find(|to| to.0 == id) {
            to.1 = apps;
        }
    }

    /// Starts or ends the listener, as needed after the calls above.
    pub fn refresh(&self, browse: bool) {
        let mut inner = lock(&self.0);
        inner.browse = browse;
        let needed = browse || inner.to.iter().any(|to| !to.1.is_empty());
        if needed == inner.running.is_some() {
            return;
        }
        inner.listener += 1;
        if !needed {
            inner.running = None;
            (inner.tell)(Heard::Trouble(None));
            return;
        }
        let (keep, end) = oneshot::channel();
        inner.running = Some(keep);
        let (number, hub) = (inner.listener, self.0.clone());
        std::thread::spawn(move || follow(&hub, number, end));
    }

    /// A made-up message for one of them, as if its app was chosen. Dismissed after 5 seconds.
    pub fn example(&self, id: u64) {
        let mut inner = lock(&self.0);
        inner.next += 1;
        let number = inner.next;
        let Some((_, _, to)) = inner.to.iter().find(|to| to.0 == id) else {
            return;
        };
        let call = ("example".to_owned(), number);
        // Far from the numbers that desktops give, which count from 1.
        let shown = u32::MAX - number as u32;
        let message = Message {
            app: "Example".into(),
            title: format!("Message {number}"),
            body: "This is only a test.".into(),
        };
        let _ = to.send(Event::New(call.clone(), message));
        let _ = to.send(Event::Numbered(call, shown));
        let hub = self.0.clone();
        std::thread::spawn(move || {
            std::thread::sleep(Duration::from_secs(5));
            // Looked up again, since keeping the channel would keep the feature from ending.
            if let Some((_, _, to)) = lock(&hub).to.iter().find(|to| to.0 == id) {
                let _ = to.send(Event::Closed(shown));
            }
        });
    }
}

/// False once this listener is not wanted any more.
fn pass_on(hub: &Mutex<Inner>, number: u64, event: Event) -> bool {
    let inner = lock(hub);
    if inner.listener != number {
        return false;
    }
    let app = match &event {
        Event::New(_, message) => Some(message.app.as_str()),
        _ => None,
    };
    if let Some(app) = app.filter(|app| inner.browse && !app.trim().is_empty()) {
        (inner.tell)(Heard::App(app.to_owned()));
    }
    for (_, apps, to) in &inner.to {
        if app.is_none_or(|app| apps.wants(app)) {
            let _ = to.send(event.clone());
        }
    }
    true
}

fn follow(hub: &Mutex<Inner>, number: u64, mut end: oneshot::Receiver<()>) {
    let tell = |trouble| {
        let inner = lock(hub);
        if inner.listener == number {
            (inner.tell)(Heard::Trouble(trouble));
        }
    };
    loop {
        let heard = listen(&mut end, || tell(None), |event| pass_on(hub, number, event));
        match heard {
            Ok(()) => return,
            Err(e) => tell(Some(e.to_string())),
        }
        // Such as when the bus restarts.
        for _ in 0..50 {
            if lock(hub).listener != number {
                return;
            }
            std::thread::sleep(Duration::from_millis(100));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn new(app: &str) -> Event {
        Event::New(
            (":1".into(), 1),
            Message {
                app: app.into(),
                title: "secret".into(),
                body: String::new(),
            },
        )
    }

    fn names(names: &[&str]) -> Apps {
        Apps {
            all: false,
            names: names.iter().map(|&name| name.into()).collect(),
        }
    }

    #[test]
    fn nothing_gets_through_until_it_is_chosen() {
        let (tell, told) = channel();
        let hub = Hub::new(move |heard| tell.send(heard).unwrap());
        let ((one, first), (_, second)) = (hub.add(), hub.add());
        assert!(pass_on(&hub.0, 0, new("Signal")));
        assert!(first.try_recv().is_err() && second.try_recv().is_err());
        hub.choose(one, names(&["Signal"]));
        for app in ["Bank", "signal", "Signal Beta"] {
            pass_on(&hub.0, 0, new(app));
        }
        assert_eq!(first.try_iter().collect::<Vec<_>>(), [new("signal")]);
        hub.choose(
            one,
            Apps {
                all: true,
                names: vec![],
            },
        );
        pass_on(&hub.0, 0, new("Bank"));
        // What has no text goes to everyone.
        pass_on(&hub.0, 0, Event::Closed(3));
        assert_eq!(first.try_iter().count(), 2);
        assert_eq!(second.try_iter().collect::<Vec<_>>(), [Event::Closed(3)]);
        assert!(told.try_recv().is_err(), "names only while someone looks");
        lock(&hub.0).browse = true;
        pass_on(&hub.0, 0, new("Bank"));
        assert_eq!(
            told.try_iter().collect::<Vec<_>>(),
            [Heard::App("Bank".into())]
        );
        // An old listener is not heard.
        assert!(!pass_on(&hub.0, 9, new("Bank")));
        hub.remove(one);
        first.try_iter().for_each(drop);
        assert!(first.recv().is_err());
    }

    #[test]
    fn it_only_listens_if_someone_wants_to_know() {
        let hub = Hub::new(|_| ());
        let (id, _events) = hub.add();
        hub.refresh(false);
        assert!(lock(&hub.0).running.is_none());
        hub.choose(id, Apps::default());
        hub.refresh(false);
        assert!(lock(&hub.0).running.is_none());
    }

    /// Needs a desktop, or a session bus where something answers Notify. Then send
    /// one with  notify-send -a gk68-test hello  within 20 seconds. Run with --ignored.
    #[test]
    #[ignore]
    fn hears_the_real_bus() {
        let hub = Hub::new(|heard| println!("{heard:?}"));
        let (id, events) = hub.add();
        hub.choose(id, names(&["gk68-test"]));
        hub.refresh(true);
        let next = || events.recv_timeout(Duration::from_secs(20)).unwrap();
        let mut call = None;
        while call.is_none() {
            if let Event::New(from, message) = next() {
                assert_eq!(
                    (message.app.as_str(), message.title.as_str()),
                    ("gk68-test", "hello")
                );
                call = Some(from);
            }
        }
        while !matches!(next(), Event::Numbered(from, number) if Some(&from) == call.as_ref() && number > 0)
        {
        }
        hub.remove(id);
        hub.refresh(false);
        assert!(lock(&hub.0).running.is_none());
    }
}
