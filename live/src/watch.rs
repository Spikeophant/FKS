//! Hears desktop notifications on the session bus. Message text is never printed.
use crate::card::Message;
use futures_channel::oneshot;
use futures_util::StreamExt;
use futures_util::future::{Either, select};
use std::collections::HashMap;
use std::io::{Error, Result};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::Receiver;
use zbus::message::Type;
use zbus::Variant;

const MATCHES: [&str; 3] = [
    "type='method_call',interface='org.freedesktop.Notifications',member='Notify'",
    // The answer to it has the number of the notification.
    "type='method_return',sender='org.freedesktop.Notifications'",
    "type='signal',interface='org.freedesktop.Notifications',member='NotificationClosed'",
];

/// Who called, and the number of the call.
pub type Call = (String, u64);

#[derive(Clone, Debug, PartialEq)]
pub enum Event {
    New(Call, Message),
    /// The number that the notification of a call got. It may be one that this replaces.
    Numbered(Call, u32),
    /// Dismissed, or taken back by its app. Not when only its popup went away.
    Closed(u32),
}

impl Event {
    pub fn message(self) -> Option<Message> {
        match self {
            Self::New(_, message) => Some(message),
            _ => None,
        }
    }
}

/// The body of a Notify call: app, replaced id, icon, title, body, actions, hints, time.
type Notify<'a> = (&'a str, u32, &'a str, &'a str, &'a str, Vec<&'a str>, HashMap<&'a str, Variant<'a>>, i32);

/// None for anything that is not about a notification.
fn read(bus: &zbus::Message) -> Option<Event> {
    let (header, body) = (bus.header(), bus.body());
    if bus.message_type() == Type::MethodReturn {
        // Other answers are not a single number.
        let number = body.deserialize::<u32>().ok()?;
        return Some(Event::Numbered((header.destination()?.to_string(), header.reply_serial()?.get().into()), number));
    }
    if header.interface()?.as_str() != "org.freedesktop.Notifications" {
        return None;
    }
    match (bus.message_type(), header.member()?.as_str()) {
        (Type::Signal, "NotificationClosed") => {
            let (number, why) = body.deserialize::<(u32, u32)>().ok()?;
            // 1 is that it expired, 2 that the user dismissed it, 3 that the app closed it.
            matches!(why, 2 | 3).then_some(Event::Closed(number))
        }
        (Type::MethodCall, "Notify") => {
            let (app, _, _, title, text, ..) = body.deserialize::<Notify>().ok()?;
            let message = Message { app: app.into(), title: title.into(), body: plain(text) };
            // Without words there is nothing to show.
            let empty = message.title.trim().is_empty() && message.body.trim().is_empty();
            let call = (header.sender()?.to_string(), bus.primary_header().serial_num().get().into());
            (!empty).then_some(Event::New(call, message))
        }
        _ => None,
    }
}

/// Hears all notifications of this session until `end` is dropped, or `take` returns false.
pub fn listen(end: &mut oneshot::Receiver<()>, ready: impl Fn(), take: impl Fn(Event) -> bool) -> Result<()> {
    let hear = async {
        let bus = zbus::Connection::session().await?;
        let mut messages = zbus::MessageStream::from(&bus);
        let rules = MATCHES.map(zbus::MatchRule::try_from).into_iter().collect::<zbus::Result<Vec<_>>>()?;
        // From here on the bus only sends copies, and nothing may be answered.
        zbus::fdo::MonitoringProxy::new(&bus).await?.become_monitor(&rules, 0).await?;
        ready();
        while let Some(message) = messages.next().await {
            if let Some(event) = read(&message?)
                && !take(event)
            {
                return Ok(());
            }
        }
        Err(zbus::Error::Failure("The session bus closed the connection".into()))
    };
    let hear = std::pin::pin!(hear);
    let heard = match zbus::block_on(select(hear, end)) {
        Either::Left((heard, _)) => heard,
        Either::Right(_) => Ok(()),
    };
    heard.map_err(|e| Error::other(format!("Notifications cannot be seen: {e}")))
}

/// Bodies may hold simple markup. Titles may not.
fn plain(body: &str) -> String {
    let mut out = String::new();
    let mut rest = body;
    while let Some(start) = rest.find('<') {
        let (before, tag) = rest.split_at(start);
        out += before;
        let name = tag[1..].trim_start_matches('/');
        match tag.find('>') {
            // Only what looks like a tag, so "a < b" stays.
            Some(end) if name.starts_with(|c: char| c.is_ascii_alphabetic()) => {
                if name.starts_with("br") {
                    out.push('\n');
                }
                rest = &tag[end + 1..];
            }
            _ => {
                out.push('<');
                rest = &tag[1..];
            }
        }
    }
    out += rest;
    for (code, c) in [("&lt;", "<"), ("&gt;", ">"), ("&quot;", "\""), ("&apos;", "'"), ("&#39;", "'"), ("&amp;", "&")] {
        out = out.replace(code, c);
    }
    out
}

/// Shows each message until the channel ends or it is stopped. If several arrive
/// while one is being shown, only the newest is shown next.
pub fn run(messages: &Receiver<Event>, stop: &AtomicBool, mut show: impl FnMut(&Message) -> Result<()>) {
    let mut last = None;
    while let Ok(first) = messages.recv() {
        let waiting = std::iter::once(first).chain(messages.try_iter());
        let newest = waiting.filter_map(Event::message).last();
        // What still waits after a stop is not shown, since each takes many seconds.
        if stop.load(Ordering::Relaxed) {
            break;
        }
        // Some apps repeat themselves.
        if let Some(message) = newest.filter(|message| last.as_ref() != Some(message))
            && show(&message).is_ok()
        {
            last = Some(message);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::mpsc::channel;

    fn message(app: &str, title: &str) -> Message {
        Message { app: app.into(), title: title.into(), body: String::new() }
    }

    const PATH: &str = "/org/freedesktop/Notifications";
    const NAME: &str = "org.freedesktop.Notifications";

    fn call(member: &str, title: &str, body: &str) -> zbus::Message {
        let hints = HashMap::from([("urgency", Variant::U8(1))]);
        let body = ("gk68-probe", 0u32, "", title, body, Vec::<&str>::new(), hints, 2000i32);
        let call = zbus::Message::method_call(PATH, member);
        call.sender(":1.284").interface(NAME).build(&body).unwrap()
    }

    #[test]
    fn reads_a_call() {
        let bus = call("Notify", "Test & <title>", "Body with <b>bold</b> &amp; more");
        let expected = Message {
            app: "gk68-probe".into(),
            title: "Test & <title>".into(),
            body: "Body with bold & more".into(),
        };
        let from = (":1.284".to_owned(), u64::from(bus.primary_header().serial_num().get()));
        assert_eq!(read(&bus), Some(Event::New(from, expected)));
        for bad in [call("Other", "a", "b"), call("Notify", " ", "")] {
            assert_eq!(read(&bad), None);
        }
        let odd = zbus::Message::method_call(PATH, "Notify");
        assert_eq!(read(&odd.sender(":1.2").interface(NAME).build(&"text").unwrap()), None);
    }

    #[test]
    fn numbers_and_closing_are_read() {
        let bus = call("Notify", "a", "b");
        let reply = || zbus::Message::method_return(&bus.header());
        let from = (":1.284".to_owned(), u64::from(bus.primary_header().serial_num().get()));
        assert_eq!(read(&reply().build(&19u32).unwrap()), Some(Event::Numbered(from, 19)));
        assert_eq!(read(&reply().build(&vec!["body"]).unwrap()), None);
        let closed = |why: u32| {
            let signal = zbus::Message::signal(PATH, NAME, "NotificationClosed");
            read(&signal.build(&(20u32, why)).unwrap())
        };
        assert_eq!([closed(2), closed(3)], [Some(Event::Closed(20)), Some(Event::Closed(20))]);
        // A popup that went away by itself is still in the tray.
        assert_eq!([closed(1), closed(4)], [None, None]);
    }

    #[test]
    fn the_rules_are_valid() {
        for rule in MATCHES {
            zbus::MatchRule::try_from(rule).unwrap();
        }
    }

    #[test]
    fn markup_goes_and_text_stays() {
        for (body, want) in [
            ("a < b > c", "a < b > c"),
            ("<a href=\"x\">link</a><br/>next", "link\nnext"),
            ("1 <3 you", "1 <3 you"),
            ("&amp;lt; stays", "&lt; stays"),
            ("open <b", "open <b"),
            ("<", "<"),
        ] {
            assert_eq!(plain(body), want);
        }
    }

    fn new(app: &str, title: &str) -> Event {
        Event::New((":1".into(), 1), message(app, title))
    }

    #[test]
    fn shows_the_newest() {
        let (send, messages) = channel();
        let other = send.clone();
        for m in [new("Signal", "1"), Event::Closed(1), new("Signal", "2"), Event::Closed(1)] {
            send.send(m).unwrap();
        }
        drop(send);
        let mut other = Some(other);
        let mut shown = vec![];
        let show = |m: &Message| {
            shown.push(m.title.clone());
            // More arrive while the first is being shown.
            if let Some(send) = other.take() {
                for title in ["2", "3", "4"] {
                    send.send(new("Signal", title)).unwrap();
                }
            }
            if m.title == "4" { Err(Error::other("unplugged")) } else { Ok(()) }
        };
        run(&messages, &AtomicBool::new(false), show);
        assert_eq!(shown, ["2", "4"]);
    }

    #[test]
    fn a_repeated_message_is_shown_once() {
        let (send, messages) = channel();
        let mut send = Some(send);
        send.as_ref().unwrap().send(new("Signal", "1")).unwrap();
        let mut shown = 0;
        let show = |_: &Message| {
            shown += 1;
            if let Some(send) = send.take() {
                send.send(new("Signal", "1")).unwrap();
            }
            Ok(())
        };
        run(&messages, &AtomicBool::new(false), show);
        assert_eq!(shown, 1);
    }

    #[test]
    fn nothing_is_shown_after_a_stop() {
        let (send, messages) = channel();
        send.send(new("Signal", "1")).unwrap();
        let stop = AtomicBool::new(false);
        let mut shown = 0;
        run(&messages, &stop, |_| {
            shown += 1;
            send.send(new("Signal", "2")).unwrap();
            stop.store(true, Ordering::Relaxed);
            Ok(())
        });
        assert_eq!(shown, 1);
    }
}
