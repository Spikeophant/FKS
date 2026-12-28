//! Everything that talks to or interprets the GK68. The CLI and the GUI both
//! use this. Raw sending stays private: callers can only pass checked frames.
pub mod access;
pub mod backups;
pub mod boards;
pub mod chatter;
pub mod decode;
pub mod diff;
pub mod if68;
pub mod keymap;
pub mod layout;
pub mod live;
pub mod live_alert;
pub mod live_debounce;
pub mod live_keymap;
pub mod live_macro;
pub mod live_options;
pub mod live_profile;
pub mod live_switch;
pub mod live_theme;
pub mod live_via;
pub mod qgif;
pub mod report;
pub mod rgb;
pub mod screen;
pub mod semitek;
pub mod snapshot;
pub mod theme;
pub mod ut472;
pub mod via;
use serde_json::{Value, json};
use std::cell::Cell;
use std::ffi::{CString, c_char, c_int, c_void};
use std::fs::{self, OpenOptions};
use std::io::{self, Write};
use std::os::unix::fs::{DirBuilderExt, OpenOptionsExt};
use std::path::PathBuf;
use std::time::Duration;

pub type Result<T> = io::Result<T>;
pub type Page = [u8; 64];
const DESC: &[u8] = &[
    6, 255, 255, 9, 2, 161, 1, 9, 2, 21, 128, 37, 127, 149, 64, 117, 8, 177, 2, 192,
];

/// What must match before a keyboard is opened, along with a version in keyboards.json.
pub struct Usb {
    pub name: &'static str,
    /// What its versions in that file have as "like".
    pub like: &'static str,
    pub interface: &'static str,
    pub descriptor: &'static [u8],
}

pub const GK68: Usb = Usb {
    name: "GK68",
    like: "gk68",
    interface: "02",
    descriptor: DESC,
};

pub fn discover() -> Result<(String, PathBuf)> {
    find(&GK68)
}

fn find(want: &Usb) -> Result<(String, PathBuf)> {
    let mut matches = vec![];
    for entry in fs::read_dir("/sys/class/hidraw")? {
        let entry = entry?;
        let dev = entry.path().join("device").canonicalize()?;
        let Some(interface) = dev.parent() else {
            continue;
        };
        let Some(usb) = interface.parent() else {
            continue;
        };
        if !boards::at(want, usb).is_empty()
            && fs::read_to_string(interface.join("bInterfaceNumber"))?.trim() == want.interface
            && fs::read(dev.join("report_descriptor"))? == want.descriptor
        {
            matches.push((format!("/dev/{}", entry.file_name().to_string_lossy()), dev));
        }
    }
    if matches.len() != 1 {
        return Err(io::Error::other(format!(
            "Expected one {} candidate, got {}",
            want.name,
            matches.len()
        )));
    }
    Ok(matches.remove(0))
}

#[link(
    name = "libhidapi-hidraw.so.0",
    kind = "dylib",
    modifiers = "+verbatim"
)]
unsafe extern "C" {
    fn hid_open_path(path: *const c_char) -> *mut c_void;
    fn hid_close(dev: *mut c_void);
    fn hid_send_feature_report(dev: *mut c_void, buf: *const u8, len: usize) -> c_int;
    fn hid_get_feature_report(dev: *mut c_void, buf: *mut u8, len: usize) -> c_int;
}

/// The file holds the device lock for the lifetime of the HID handle.
pub struct Device {
    ptr: *mut c_void,
    _turn: fs::File,
    pass: boards::Pass,
    /// The model and firmware it answered with.
    said: Cell<Option<(u32, u32)>>,
}
impl Drop for Device {
    fn drop(&mut self) {
        // Sole owner of a non-null handle from hid_open_path.
        unsafe { hid_close(self.ptr) }
    }
}

fn packet(header: [u8; 5]) -> Result<[u8; 65]> {
    match header {
        [
            0x80 | 0x83..=0x89 | 0x8f | 0x91 | 0x94 | 0x97 | 0xe6,
            0,
            0,
            0,
            0,
        ]
        | [0x8b, 0..=49, 0..=3, 0, 0]
        | [0x8c, 0..=4, 255, 0..=5, 0]
        | [0xe5, 0..=4 | 6, 1, 0..=3, 0]
        | [0xe5, 5 | 7 | 9 | 251 | 252, 1, 0..=1, 0]
        | [0xe5, 10, 1, 0..=7, 0]
        | [0x8a, 0..=3, 255, 0..=7, 0..=3]
        | [0x90, 0..=1, 0, 255, 0..=7] => (),
        _ => return Err(io::Error::other("Unrecognized read")),
    }
    let mut buf = [0; 65];
    buf[1..6].copy_from_slice(&header);
    buf[8] = !header.into_iter().fold(0u8, u8::wrapping_add);
    Ok(buf)
}

impl Device {
    pub fn open(found: &(String, PathBuf)) -> Result<Self> {
        let turn = take_turn(&state_dir()?.join("gk68.lock"), Duration::from_secs(5))?;
        let path = CString::new(found.0.as_bytes())?;
        // The path remains NUL-terminated for the duration of the call.
        let ptr = unsafe { hid_open_path(path.as_ptr()) };
        if ptr.is_null() {
            return Err(io::Error::other(
                "Cannot open the keyboard. Is access allowed? See the README",
            ));
        }
        let dev = Self::with(ptr, turn, boards::Pass::to(&GK68, &found.1));
        if &discover()? != found {
            return Err(io::Error::other("Device changed during open"));
        }
        Ok(dev)
    }

    fn with(ptr: *mut c_void, turn: fs::File, pass: boards::Pass) -> Self {
        Self {
            ptr,
            _turn: turn,
            pass,
            said: Cell::new(None),
        }
    }

    pub fn query(&self, header: [u8; 5]) -> Result<Page> {
        let request = packet(header)?;
        let mut reply = [0u8; 65];
        let delay = Duration::from_millis(10);
        std::thread::sleep(delay);
        // Handle stays open and both buffers span the full transfer.
        if unsafe { hid_send_feature_report(self.ptr, request.as_ptr(), 65) } != 65 {
            return Err(io::Error::other("Feature request failed"));
        }
        std::thread::sleep(delay);
        if unsafe { hid_get_feature_report(self.ptr, reply.as_mut_ptr(), 65) } != 65
            || reply[0] != 0
        {
            return Err(io::Error::other("Invalid feature reply"));
        }
        let page: Page = reply[1..].try_into().unwrap();
        if header[0] == 0x8f {
            self.said.set(numbers(&page));
        }
        Ok(page)
    }
}

impl live::Port for Device {
    fn query(&mut self, header: [u8; 5]) -> Result<Page> {
        Device::query(self, header)
    }

    // The only setters. Each accepts only its own checked frame type.
    fn write_rgb(&mut self, frame: &rgb::Frame) -> Result<()> {
        self.send(frame.bytes())
    }

    fn write_picture(&mut self, frame: &theme::PictureFrame) -> Result<()> {
        self.send(frame.bytes())
    }

    fn write_debounce(&mut self, frame: &live_debounce::DebounceFrame) -> Result<()> {
        self.send(frame.bytes())
    }

    fn write_switch(&mut self, frame: &live_switch::SwitchFrame) -> Result<()> {
        self.send(frame.bytes())
    }

    fn write_key(&mut self, frame: &keymap::KeyFrame) -> Result<()> {
        self.send(frame.bytes())
    }

    fn write_fn(&mut self, frame: &keymap::FnFrame) -> Result<()> {
        self.send(frame.bytes())
    }

    fn write_macro(&mut self, frame: &live_macro::MacroFrame) -> Result<()> {
        self.send(frame.bytes())
    }

    fn write_profile(&mut self, frame: &live_profile::ProfileFrame) -> Result<()> {
        self.send(frame.bytes())
    }

    fn write_option(&mut self, frame: &live_options::OptionFrame) -> Result<()> {
        self.send(frame.bytes())
    }
}

impl Device {
    /// Private to the setters above. Callers never supply raw bytes.
    fn send(&self, bytes: &Page) -> Result<()> {
        // Every change asks for the model first.
        self.pass.check(self.said.get())?;
        let mut request = [0u8; 65];
        request[1..].copy_from_slice(bytes);
        std::thread::sleep(Duration::from_millis(10));
        // Handle stays open and the buffer spans the full transfer.
        if unsafe { hid_send_feature_report(self.ptr, request.as_ptr(), 65) } != 65 {
            return Err(io::Error::other("Feature write failed"));
        }
        Ok(())
    }
}

pub fn hex(data: &[u8]) -> String {
    data.iter().map(|b| format!("{b:02x}")).collect()
}

/// Model and firmware from the answer to 8f. None if it is something else, such as the
/// request itself, which some keyboards return.
pub(crate) fn numbers(page: &Page) -> Option<(u32, u32)> {
    let model = u32::from_le_bytes(page[1..5].try_into().unwrap());
    let firmware = u16::from_le_bytes([page[7], page[8]]);
    (page[0] == 0x8f && model != 0).then_some((model, firmware.into()))
}

/// Only for versions in keyboards.json.
pub fn identity(page: Page) -> Result<Value> {
    let (model, firmware) =
        numbers(&page).ok_or_else(|| io::Error::other("The keyboard did not tell its model"))?;
    if !boards::has(&GK68, model, firmware) {
        return Err(io::Error::other(format!(
            "Unexpected model {model} with firmware {firmware:04x}"
        )));
    }
    Ok(json!({"model_id":model,"usb_version":firmware,"identity_payload":hex(&page)}))
}

/// Reply to 94, documented only by the vendor's Dynamic RGB app.
pub fn dynamic_light(page: &Page) -> Result<&'static str> {
    if page[..] == packet([0x94, 0, 0, 0, 0])?[1..] {
        return Ok("inconclusive: reply matches the request (off, or not supported)");
    }
    Ok(match (page[0], page[1]) {
        (0x94, 1) => "on",
        (0x94, 0) => "off, with other data in the reply",
        (0x94, _) => "unknown value",
        _ => "unexpected reply, opcode not echoed",
    })
}

pub fn save(path: &str, data: &Value) -> Result<()> {
    let tmp = format!("{path}.{}.partial", std::process::id());
    let mut file = OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(&tmp)?;
    let result = (|| {
        file.write_all(&serde_json::to_vec_pretty(data)?)?;
        file.sync_all()?;
        fs::hard_link(&tmp, path)
    })();
    let cleanup = fs::remove_file(tmp);
    result.and(cleanup)
}

const FOLDER: &str = "fks";
/// What this app was called until 2026-12-27.
const OLD_FOLDER: &str = "gk68";

fn config_base() -> Option<PathBuf> {
    let base = std::env::var_os("XDG_CONFIG_HOME")
        .map(PathBuf::from)
        .filter(|dir| dir.is_absolute());
    base.or_else(|| std::env::home_dir().map(|home| home.join(".config")))
}

fn state_base() -> Result<PathBuf> {
    match (std::env::var("XDG_STATE_HOME"), std::env::var("HOME")) {
        (Ok(dir), _) if dir.starts_with('/') => Ok(PathBuf::from(dir)),
        (_, Ok(home)) if home.starts_with('/') => Ok(PathBuf::from(home).join(".local/state")),
        _ => Err(io::Error::other("HOME is not set, nowhere to save")),
    }
}

/// Where people put their own themes and layers, and settings are kept. May not exist.
pub fn config_dir() -> Option<PathBuf> {
    Some(config_base()?.join(FOLDER))
}

/// Where this program keeps its own files. Private to the user. Made if it is not there.
pub fn state_dir() -> Result<PathBuf> {
    let dir = state_base()?.join(FOLDER);
    fs::DirBuilder::new()
        .recursive(true)
        .mode(0o700)
        .create(&dir)?;
    Ok(dir)
}

/// Takes over the folders from when this app was called gk68. Call it first, before
/// anything makes the new ones.
pub fn move_old_folders() -> Result<()> {
    let state = state_base().ok();
    for base in [config_base(), state].into_iter().flatten() {
        move_old_folder(&base).map_err(|e| {
            io::Error::other(format!(
                "Cannot move {OLD_FOLDER} to {FOLDER} in {}: {e}",
                base.display()
            ))
        })?;
    }
    Ok(())
}

/// A link stays at the old place. An old version that still runs then uses the same lock
/// files, so the two never write to a keyboard at once.
fn move_old_folder(base: &std::path::Path) -> Result<()> {
    let (old, new) = (base.join(OLD_FOLDER), base.join(FOLDER));
    if new.symlink_metadata().is_ok() {
        return Ok(());
    }
    let kind = match old.symlink_metadata() {
        Ok(old) => old.file_type(),
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(()),
        Err(e) => return Err(e),
    };
    if kind.is_symlink() {
        // Someone keeps it elsewhere, so it stays there.
        return std::os::unix::fs::symlink(OLD_FOLDER, new);
    }
    match fs::rename(&old, &new) {
        // Another start was quicker.
        Err(e) if e.kind() == io::ErrorKind::NotFound && new.is_dir() => return Ok(()),
        result => result?,
    }
    std::os::unix::fs::symlink(FOLDER, &old).or_else(|e| fs::rename(&new, &old).and(Err(e)))
}

/// Acquire the advisory lock until the returned file is dropped. The holder
/// can detect a waiting client with `waits`. Browser configurators ignore this lock.
fn take_turn(path: &std::path::Path, wait: Duration) -> Result<fs::File> {
    let file = OpenOptions::new()
        .write(true)
        .create(true)
        .truncate(false)
        .mode(0o600)
        .open(path)?;
    let end = std::time::Instant::now() + wait;
    let mut sign = None;
    loop {
        match file.try_lock() {
            Ok(()) => return Ok(file),
            Err(fs::TryLockError::Error(e)) => return Err(e),
            Err(fs::TryLockError::WouldBlock) if std::time::Instant::now() >= end => {
                return Err(io::Error::other(
                    "Another FKS program is using the keyboard",
                ));
            }
            Err(fs::TryLockError::WouldBlock) => {
                if sign.is_none() {
                    let file = open_sign(path)?;
                    file.lock_shared()?;
                    sign = Some(file);
                }
                std::thread::sleep(Duration::from_millis(50));
            }
        }
    }
}

/// For programs that go on showing things on the IF68's screen. Two of them would
/// take it from each other again and again. Keep the file for as long as it runs.
pub fn claim_screen() -> Result<fs::File> {
    claim(&state_dir()?.join("if68.page"))
}

/// The same for programs that go on lighting a Semitek keyboard.
pub fn claim_lights() -> Result<fs::File> {
    claim(&state_dir()?.join("semitek.page"))
}

/// The same for programs that show messages with the lighting of the GK68.
pub fn claim_alerts() -> Result<fs::File> {
    claim(&state_dir()?.join("gk68.page"))
}

/// Where the lighting from before an alert is kept until it is back.
pub fn alert_file() -> Result<PathBuf> {
    Ok(state_dir()?.join("gk68-alert.json"))
}

fn claim(path: &std::path::Path) -> Result<fs::File> {
    let file = OpenOptions::new()
        .write(true)
        .create(true)
        .truncate(false)
        .mode(0o600)
        .open(path)?;
    match file.try_lock() {
        Ok(()) => Ok(file),
        Err(fs::TryLockError::Error(e)) => Err(e),
        Err(fs::TryLockError::WouldBlock) => Err(io::Error::other(
            "Another program shows something there already, such as an old gk68-notify. Stop it first",
        )),
    }
}

/// Everyone who waits for a turn holds a lock on this file.
fn open_sign(path: &std::path::Path) -> Result<fs::File> {
    let path = path.with_extension("want");
    OpenOptions::new()
        .write(true)
        .create(true)
        .truncate(false)
        .mode(0o600)
        .open(path)
}

fn waits(path: &std::path::Path) -> bool {
    open_sign(path).is_ok_and(|sign| matches!(sign.try_lock(), Err(fs::TryLockError::WouldBlock)))
}

/// Whether another client is waiting for the IF68.
fn is_wanted() -> bool {
    state_dir().is_ok_and(|dir| waits(&dir.join("if68.lock")))
}

pub fn backup_path(prefix: &str) -> Result<String> {
    let dir = state_dir()?;
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_err(io::Error::other)?;
    let path = dir.join(format!("{prefix}-{}.json", now.as_millis()));
    path.into_os_string()
        .into_string()
        .map_err(|_| io::Error::other("State directory is not valid UTF-8"))
}

pub fn load(path: &str) -> Result<snapshot::Snapshot> {
    let read = || snapshot::Snapshot::parse(&serde_json::from_slice(&fs::read(path)?)?);
    read().map_err(|e| io::Error::new(e.kind(), format!("{path}: {e}")))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::snapshot::capture;

    #[test]
    fn only_one_shows_things() {
        let path = std::env::temp_dir().join(format!("fks-page-{}", std::process::id()));
        let first = claim(&path).unwrap();
        assert!(
            claim(&path)
                .unwrap_err()
                .to_string()
                .contains("Stop it first")
        );
        drop(first);
        assert!(claim(&path).is_ok());
        fs::remove_file(path).unwrap();
    }

    #[test]
    fn programs_take_turns() {
        let path = std::env::temp_dir().join(format!("fks-lock-{}", std::process::id()));
        let first = take_turn(&path, Duration::ZERO).unwrap();
        assert!(take_turn(&path, Duration::from_millis(60)).is_err());
        let other = path.clone();
        assert!(!waits(&path), "nobody waits any more");
        let waiting =
            std::thread::spawn(move || take_turn(&other, Duration::from_secs(10)).is_ok());
        let end = std::time::Instant::now() + Duration::from_secs(5);
        while !waits(&path) {
            assert!(std::time::Instant::now() < end, "the wait cannot be seen");
            std::thread::sleep(Duration::from_millis(5));
        }
        drop(first);
        assert!(waiting.join().unwrap() && !waits(&path));
        fs::remove_file(path.with_extension("want")).unwrap();
        fs::remove_file(path).unwrap();
    }

    #[test]
    fn allowlist_and_checksum() {
        assert_eq!(
            &packet([0x8f, 0, 0, 0, 0]).unwrap()[..9],
            &[0, 143, 0, 0, 0, 0, 0, 0, 112]
        );
        assert_eq!(packet([0x8a, 3, 255, 7, 3]).unwrap()[8], 105);
        for bad in [[10, 0, 0, 0, 0], [0x8a, 4, 255, 0, 0], [0x90, 1, 0, 255, 8]] {
            assert!(packet(bad).is_err());
        }
    }

    #[test]
    fn dynamic_light_replies() {
        let mut page: Page = packet([0x94, 0, 0, 0, 0]).unwrap()[1..].try_into().unwrap();
        assert_eq!(page[7], 0x6b);
        assert!(dynamic_light(&page).unwrap().starts_with("inconclusive"));
        page[1] = 1;
        assert_eq!(dynamic_light(&page).unwrap(), "on");
        page[1] = 2;
        assert_eq!(dynamic_light(&page).unwrap(), "unknown value");
        page[..2].copy_from_slice(&[0, 1]);
        assert!(dynamic_light(&page).unwrap().starts_with("unexpected"));
        // The matching setter and the color stream stay blocked.
        for bad in [
            [0x14, 0, 0, 0, 0],
            [0x14, 1, 0, 0, 0],
            [0x0f, 1, 0, 56, 1],
            [0x94, 1, 0, 0, 0],
        ] {
            assert!(packet(bad).is_err());
        }
    }

    #[test]
    fn reject_wrong_device_before_config() {
        let mut calls = 0;
        assert!(
            capture(|_| {
                calls += 1;
                Ok([0; 64])
            })
            .is_err()
        );
        assert_eq!(calls, 1);
    }

    #[test]
    fn the_old_folder_moves_once_and_stays_reachable() {
        let base = std::env::temp_dir().join(format!("fks-move-{}", std::process::id()));
        let (old, new) = (base.join("gk68"), base.join("fks"));
        let is_link = |path: &PathBuf| path.symlink_metadata().unwrap().is_symlink();
        let reset = || {
            let _ = fs::remove_dir_all(&base);
            fs::create_dir_all(&base).unwrap();
        };
        // A new user has nothing to move, and gets nothing.
        reset();
        move_old_folder(&base).unwrap();
        move_old_folder(&base.join("missing")).unwrap();
        assert_eq!(fs::read_dir(&base).unwrap().count(), 0);

        fs::create_dir(&old).unwrap();
        fs::write(old.join("live.json"), "mine").unwrap();
        // An old version that still runs has the keyboard.
        let turn = take_turn(&old.join("gk68.lock"), Duration::ZERO).unwrap();
        move_old_folder(&base).unwrap();
        move_old_folder(&base).unwrap();
        assert!(is_link(&old) && !is_link(&new));
        for dir in [&old, &new] {
            assert_eq!(fs::read_to_string(dir.join("live.json")).unwrap(), "mine");
            assert!(take_turn(&dir.join("gk68.lock"), Duration::ZERO).is_err());
        }
        drop(turn);
        assert!(take_turn(&new.join("gk68.lock"), Duration::ZERO).is_ok());

        // Both there: neither is touched.
        reset();
        for dir in [&old, &new] {
            fs::create_dir(dir).unwrap();
        }
        fs::write(old.join("a"), "").unwrap();
        move_old_folder(&base).unwrap();
        assert!(!is_link(&old) && old.join("a").exists() && !new.join("a").exists());

        // One that is kept elsewhere stays there.
        reset();
        fs::create_dir(base.join("dotfiles")).unwrap();
        fs::write(base.join("dotfiles/live.json"), "mine").unwrap();
        std::os::unix::fs::symlink("dotfiles", &old).unwrap();
        move_old_folder(&base).unwrap();
        assert!(is_link(&old) && base.join("dotfiles/live.json").exists());
        assert_eq!(fs::read_to_string(new.join("live.json")).unwrap(), "mine");
        fs::remove_dir_all(&base).unwrap();
    }

    #[test]
    fn never_replace_original() {
        let path = format!("target/test-{}.json", std::process::id());
        save(&path, &json!(1)).unwrap();
        assert!(save(&path, &json!(2)).is_err());
        assert_eq!(fs::read_to_string(&path).unwrap(), "1");
        fs::remove_file(path).unwrap();
    }
}
