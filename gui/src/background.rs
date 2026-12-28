//! What reaches the app from outside its window: the tray icon, a second launch,
//! and signals. None of it touches a keyboard.
use iced::futures::Stream;
use iced::futures::channel::mpsc::{UnboundedSender, unbounded};
use ksni::blocking::TrayMethods;
use std::ffi::{c_int, c_void};
use std::fs::{File, OpenOptions, TryLockError};
use std::io::{Error, Read, Result, Write};
use std::os::fd::IntoRawFd;
use std::os::unix::fs::OpenOptionsExt;
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicI32, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Outside {
    /// From the tray, or because the app was started again.
    Open,
    /// From the tray.
    Quit,
    /// A signal, as at the end of a session. There is no time for questions.
    Stop,
    /// Whether the desktop shows our tray icon.
    Tray(bool),
}

/// Held by the only running app. The system lets go of it even after a crash.
pub struct Instance(#[allow(dead_code)] File);

static LISTENER: Mutex<Option<UnixListener>> = Mutex::new(None);
static SIGNALS: Mutex<Option<UnixStream>> = Mutex::new(None);
static SIGNALED: AtomicI32 = AtomicI32::new(-1);

unsafe extern "C" {
    fn signal(number: c_int, handler: usize) -> usize;
    fn write(fd: c_int, data: *const c_void, len: usize) -> isize;
}

extern "C" fn on_signal(_: c_int) {
    // Only write, which is allowed in a handler. The other end stays open.
    unsafe { write(SIGNALED.load(Ordering::Relaxed), [1u8].as_ptr().cast(), 1) };
}

/// SIGHUP, SIGINT and SIGTERM become `Stop`, so an unconfirmed change is undone first.
pub fn catch_signals() -> Result<()> {
    let (ours, theirs) = UnixStream::pair()?;
    *SIGNALS.lock().unwrap() = Some(ours);
    SIGNALED.store(theirs.into_raw_fd(), Ordering::Relaxed);
    for number in [1, 2, 15] {
        unsafe { signal(number, on_signal as extern "C" fn(c_int) as usize) };
    }
    Ok(())
}

/// None if the app runs already. That one was asked to show its window.
pub fn claim() -> Result<Option<Instance>> {
    let runtime = std::env::var_os("XDG_RUNTIME_DIR").map(PathBuf::from);
    let dir = match runtime.filter(|dir| dir.is_absolute() && dir.is_dir()) {
        Some(dir) => dir,
        None => gk68::state_dir()?,
    };
    // Long enough for one that is quitting to undo a change, or finish with a screen.
    let Some((instance, listener)) = claim_in(&dir, Duration::from_secs(30))? else {
        return Ok(None);
    };
    *LISTENER.lock().unwrap() = Some(listener);
    Ok(Some(instance))
}

fn claim_in(dir: &Path, wait: Duration) -> Result<Option<(Instance, UnixListener)>> {
    let socket = dir.join("gk68-gui.sock");
    let lock = OpenOptions::new()
        .write(true)
        .create(true)
        .truncate(false)
        .mode(0o600)
        .open(dir.join("gk68-gui.lock"))?;
    let end = Instant::now() + wait;
    loop {
        match lock.try_lock() {
            Ok(()) => {
                // Left from a crash. Nobody else holds the lock, so nobody listens.
                match std::fs::remove_file(&socket) {
                    Err(e) if e.kind() != std::io::ErrorKind::NotFound => return Err(e),
                    _ => (),
                }
                return Ok(Some((Instance(lock), UnixListener::bind(&socket)?)));
            }
            Err(TryLockError::Error(e)) => return Err(e),
            Err(TryLockError::WouldBlock) => (),
        }
        if ask(&socket).is_ok() {
            return Ok(None);
        }
        if Instant::now() >= end {
            return Err(Error::other(
                "The app is running already, but does not answer",
            ));
        }
        std::thread::sleep(Duration::from_millis(100));
    }
}

/// Connecting is the whole request. One byte comes back once it was passed on.
fn ask(socket: &Path) -> Result<()> {
    let mut stream = UnixStream::connect(socket)?;
    stream.set_read_timeout(Some(Duration::from_secs(2)))?;
    stream.read_exact(&mut [0])
}

fn answer(listener: &UnixListener, events: &UnboundedSender<Outside>) {
    for stream in listener.incoming() {
        let Ok(mut stream) = stream else {
            // Such as too many open files. Not a reason to spin.
            std::thread::sleep(Duration::from_secs(1));
            continue;
        };
        if events.unbounded_send(Outside::Open).is_err() {
            break;
        }
        let _ = stream.write_all(&[1]);
    }
}

struct Tray {
    events: UnboundedSender<Outside>,
    there: Arc<AtomicBool>,
}

impl Tray {
    fn seen(&self, there: bool) {
        self.there.store(there, Ordering::Relaxed);
        let _ = self.events.unbounded_send(Outside::Tray(there));
    }
}

impl ksni::Tray for Tray {
    fn id(&self) -> String {
        "gk68-gui".into()
    }

    fn title(&self) -> String {
        "GK68".into()
    }

    fn icon_pixmap(&self) -> Vec<ksni::Icon> {
        vec![icon()]
    }

    fn activate(&mut self, _: i32, _: i32, _: Option<String>) {
        let _ = self.events.unbounded_send(Outside::Open);
    }

    fn menu(&self) -> Vec<ksni::MenuItem<Self>> {
        let item = |label: &str, event| {
            ksni::menu::StandardItem {
                label: label.into(),
                activate: Box::new(move |tray: &mut Self, _| _ = tray.events.unbounded_send(event)),
                ..Default::default()
            }
            .into()
        };
        vec![item("Open", Outside::Open), item("Quit", Outside::Quit)]
    }

    fn tray_unavailable(&self, _: ksni::Error) -> bool {
        self.seen(false);
        // Waits for one, as when the panel starts later than the app.
        true
    }

    fn tray_available(&self) {
        self.seen(true);
    }
}

/// A keyboard in CyberPastel. Drawn here, so it needs no installed icon theme.
fn icon() -> ksni::Icon {
    const SIZE: i32 = 32;
    let mut data = Vec::with_capacity((SIZE * SIZE * 4) as usize);
    for y in 0..SIZE {
        for x in 0..SIZE {
            let corner = (x == 1 || x == 30) && (y == 6 || y == 25);
            let body = (1..31).contains(&x) && (6..26).contains(&y) && !corner;
            let key = (4..28).contains(&x) && (x - 4) % 5 < 4;
            let cap = key && ((9..13).contains(&y) || (14..18).contains(&y));
            let space = (9..23).contains(&x) && (19..23).contains(&y);
            // Alpha first.
            data.extend(match () {
                _ if cap => [0xff, 0xeb, 0xeb, 0xff],
                _ if space => [0xff, 0x64, 0xe1, 0xd2],
                _ if body => [0xff, 0x78, 0x50, 0xdc],
                _ => [0; 4],
            });
        }
    }
    ksni::Icon {
        width: SIZE,
        height: SIZE,
        data,
    }
}

/// Runs for as long as the app does. Call it once, after `claim` and `catch_signals`.
pub fn events() -> impl Stream<Item = Outside> {
    let (events, stream) = unbounded();
    if let Some(listener) = LISTENER.lock().unwrap().take() {
        let events = events.clone();
        std::thread::spawn(move || answer(&listener, &events));
    }
    if let Some(mut signals) = SIGNALS.lock().unwrap().take() {
        let events = events.clone();
        std::thread::spawn(move || {
            while signals.read_exact(&mut [0]).is_ok()
                && events.unbounded_send(Outside::Stop).is_ok()
            {}
        });
    }
    std::thread::spawn(move || {
        let there = Arc::new(AtomicBool::new(true));
        let tray = Tray {
            events: events.clone(),
            there: there.clone(),
        };
        // Fails only without a session bus. Then there is no tray, as from the start.
        if let Ok(handle) = tray.assume_sni_available(true).spawn() {
            let _ = events.unbounded_send(Outside::Tray(there.load(Ordering::Relaxed)));
            while !handle.is_stopped() {
                std::thread::park();
            }
        }
    });
    stream
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_dir(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("gk68-gui-{name}-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn a_second_launch_shows_the_first() {
        let dir = temp_dir("second");
        let (first, listener) = claim_in(&dir, Duration::ZERO).unwrap().unwrap();
        let (events, mut stream) = unbounded();
        std::thread::spawn(move || answer(&listener, &events));
        assert!(claim_in(&dir, Duration::from_secs(5)).unwrap().is_none());
        assert_eq!(stream.try_recv().unwrap(), Outside::Open);
        // One that is ending does not answer, so the next launch takes over.
        drop(stream);
        let ending = std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(300));
            drop(first);
        });
        // The socket file is still there, as after a crash.
        assert!(claim_in(&dir, Duration::from_secs(5)).unwrap().is_some());
        ending.join().unwrap();
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn one_that_hangs_is_an_error() {
        let dir = temp_dir("hangs");
        let (_first, listener) = claim_in(&dir, Duration::ZERO).unwrap().unwrap();
        drop(listener);
        assert!(claim_in(&dir, Duration::from_millis(200)).is_err());
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn the_icon_is_whole() {
        let icon = icon();
        assert_eq!(icon.data.len() as i32, icon.width * icon.height * 4);
        assert!(
            icon.data.chunks(4).any(|dot| dot[0] == 0)
                && icon.data.chunks(4).any(|dot| dot[0] == 0xff)
        );
    }
}
