//! The versions of the supported keyboards, from keyboards.json. A keyboard that differs
//! from a supported one only in its USB numbers, name or firmware needs just an entry there.
//! Until someone with that version ran the tests, it is only read.
use crate::{Result, Usb};
use serde_json::{Map, Value};
use std::fs;
use std::io::Error;
use std::path::Path;
use std::sync::LazyLock;
use std::sync::atomic::{AtomicBool, Ordering};

/// Why a change was refused. The GUI shows it too.
pub const UNTESTED: &str = "This version of the keyboard is not tested yet, so it is only read. \
    Nothing was written. See \"Add another version\" in the README";

/// One version of a keyboard.
#[derive(Debug, PartialEq)]
pub struct Entry {
    /// The keyboard in this library that it works like. See `Usb::like`.
    pub like: String,
    pub name: String,
    pub vendor: String,
    pub id: String,
    pub product: String,
    /// The model and firmware it has to answer with, for those that can tell.
    numbers: Option<(u32, u32)>,
    /// Whether the write tests passed on this version.
    pub tested: bool,
}

const LIKE: [&str; 5] = ["gk68", "if68", "if68-screen", "gk64", "ut472"];

static ALL: LazyLock<Vec<Entry>> = LazyLock::new(|| {
    parse(include_str!("../keyboards.json")).unwrap_or_else(|e| panic!("keyboards.json: {e}"))
});

fn parse(text: &str) -> std::result::Result<Vec<Entry>, String> {
    let list: Vec<Map<String, Value>> = serde_json::from_str(text).map_err(|e| e.to_string())?;
    let mut out: Vec<Entry> = vec![];
    for (n, item) in list.iter().enumerate() {
        let entry = entry(item).map_err(|e| format!("entry {}: {e}", n + 1))?;
        let same = |other: &Entry| {
            other.usb() == entry.usb()
                && (other.like != entry.like || other.numbers == entry.numbers)
        };
        if out.iter().any(same) {
            return Err(format!(
                "entry {}: these USB numbers and this name are there already",
                n + 1
            ));
        }
        out.push(entry);
    }
    Ok(out)
}

fn entry(item: &Map<String, Value>) -> std::result::Result<Entry, String> {
    const KEYS: [&str; 8] = [
        "like", "name", "vendor", "id", "product", "model", "firmware", "tested",
    ];
    if let Some(key) = item.keys().find(|key| !KEYS.contains(&key.as_str())) {
        return Err(format!("unknown \"{key}\""));
    }
    let text = |key: &str| {
        let value = item
            .get(key)
            .and_then(Value::as_str)
            .filter(|value| !value.is_empty());
        value
            .map(String::from)
            .ok_or_else(|| format!("\"{key}\" is missing or no text"))
    };
    let hex = |key: &str, digits: usize| {
        let value = text(key)?;
        let fine = value.len() == digits
            && value
                .bytes()
                .all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'));
        if fine {
            Ok(value)
        } else {
            Err(format!(
                "\"{key}\" is not {digits} hex digits in lower case"
            ))
        }
    };
    let like = text("like")?;
    if !LIKE.contains(&like.as_str()) {
        return Err(format!("\"like\" is none of {}", LIKE.join(", ")));
    }
    let digits = match like.as_str() {
        "gk68" => Some(4),
        "gk64" => Some(8),
        _ => None,
    };
    let numbers = match digits {
        Some(digits) => {
            let model = item
                .get("model")
                .and_then(Value::as_u64)
                .and_then(|n| u32::try_from(n).ok());
            let model = model
                .filter(|n| *n != 0)
                .ok_or("\"model\" is missing or no number")?;
            Some((
                model,
                u32::from_str_radix(&hex("firmware", digits)?, 16).map_err(|e| e.to_string())?,
            ))
        }
        None if item.contains_key("model") || item.contains_key("firmware") => {
            return Err(format!(
                "\"model\" and \"firmware\" are not checked for {like}"
            ));
        }
        None => None,
    };
    let vendor = hex("vendor", 4)?;
    // Apple's number, which Keychron uses. The K6 is one of those, and must not be sent anything.
    if vendor == "05ac" {
        return Err("05ac is never supported".into());
    }
    let product = text("product")?;
    // It is quoted in the udev rules, and in a shell.
    if !product
        .chars()
        .all(|c| c.is_ascii_alphanumeric() || " -_.,()/+".contains(c))
    {
        return Err("\"product\" has characters that do not fit the udev rules".into());
    }
    Ok(Entry {
        name: text("name")?,
        id: hex("id", 4)?,
        tested: item
            .get("tested")
            .and_then(Value::as_bool)
            .ok_or("\"tested\" is not true or false")?,
        like,
        vendor,
        product,
        numbers,
    })
}

impl Entry {
    fn usb(&self) -> [&str; 3] {
        [&self.vendor, &self.id, &self.product]
    }
}

/// The versions of this keyboard.
pub fn of(usb: &Usb) -> impl Iterator<Item = &'static Entry> + use<> {
    let like = usb.like;
    ALL.iter().filter(move |entry| entry.like == like)
}

/// Those with these USB numbers and this name. More than one if they differ in model or firmware.
pub(crate) fn matching(usb: &Usb, vendor: &str, id: &str, product: &str) -> Vec<&'static Entry> {
    of(usb)
        .filter(|entry| entry.usb() == [vendor, id, product])
        .collect()
}

/// The same for the USB device in this folder of /sys.
pub(crate) fn at(usb: &Usb, dir: &Path) -> Vec<&'static Entry> {
    let get = |key: &str| fs::read_to_string(dir.join(key)).unwrap_or_default();
    matching(
        usb,
        get("idVendor").trim(),
        get("idProduct").trim(),
        get("product").trim(),
    )
}

/// Whether one is plugged in whose versions are all untested. Sends nothing, so it cannot
/// tell versions apart that only differ in model or firmware. Those are refused later.
pub fn only_read(usb: &Usb) -> bool {
    crate::find(usb).is_ok_and(|(_, dev)| !Pass::to(usb, &dev).0.iter().any(|entry| entry.tested))
}

/// Whether the model and firmware are those of any version, tested or not.
pub(crate) fn has(usb: &Usb, model: u32, firmware: u32) -> bool {
    of(usb).any(|entry| entry.numbers == Some((model, firmware)))
}

static TESTING: AtomicBool = AtomicBool::new(false);

/// Allows changes to untested versions, for as long as this program runs. Only for the
/// test and restore commands, after the user asked for exactly this.
pub fn allow_untested() {
    TESTING.store(true, Ordering::Relaxed);
}

/// What an open keyboard may be. Decides whether it may be changed.
pub(crate) struct Pass(Vec<&'static Entry>);

impl Pass {
    /// For keyboards that nobody added. Never allows a change.
    pub fn none() -> Self {
        Self(vec![])
    }

    /// `dev` is the HID device that `find` returned.
    pub fn to(usb: &Usb, dev: &Path) -> Self {
        Self(
            dev.parent()
                .and_then(Path::parent)
                .map(|dir| at(usb, dir))
                .unwrap_or_default(),
        )
    }

    /// `said` is the model and firmware that it answered with, if it was asked.
    pub fn check(&self, said: Option<(u32, u32)>) -> Result<()> {
        decide(&self.0, said, TESTING.load(Ordering::Relaxed))
    }
}

fn decide(entries: &[&Entry], said: Option<(u32, u32)>, testing: bool) -> Result<()> {
    let mut fits = entries
        .iter()
        .filter(|entry| entry.numbers.is_none() || entry.numbers == said)
        .peekable();
    if fits.peek().is_none() {
        let what = said.map_or("It did not tell its model".into(), |(model, firmware)| {
            format!("Model {model} with firmware {firmware:04x} is not known")
        });
        return Err(Error::other(format!("{what}. Nothing was written")));
    }
    if testing || fits.any(|entry| entry.tested) {
        Ok(())
    } else {
        Err(Error::other(UNTESTED))
    }
}

/// The same by model and firmware alone, to refuse before the first request.
pub(crate) fn changeable(usb: &Usb, model: u32, firmware: u32) -> Result<()> {
    decide(
        &of(usb).collect::<Vec<_>>(),
        Some((model, firmware)),
        TESTING.load(Ordering::Relaxed),
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn the_file_covers_every_keyboard() {
        assert!(ALL.len() >= LIKE.len());
        for usb in crate::access::ALL {
            assert!(
                LIKE.contains(&usb.like) && of(usb).any(|entry| entry.tested),
                "{}",
                usb.name
            );
        }
    }

    fn with(key: &str, value: Value) -> std::result::Result<Vec<Entry>, String> {
        let mut item = json!({
            "like": "gk64", "name": "A", "vendor": "12ab", "id": "0001", "product": "B (2)", "model": 5,
            "firmware": "90206410", "tested": false,
        });
        match value {
            Value::Null => _ = item.as_object_mut().unwrap().remove(key),
            value => item[key] = value,
        }
        parse(&json!([item]).to_string())
    }

    #[test]
    fn bad_entries_are_refused() {
        let good = with("id", json!("0002")).unwrap();
        assert_eq!(
            (good[0].numbers, good[0].tested),
            (Some((5, 0x90206410)), false)
        );
        for (key, value) in [
            ("like", json!("k6")),
            ("name", json!("")),
            ("vendor", json!("05ac")),
            ("vendor", json!("12AB")),
            ("vendor", json!("12a")),
            ("product", json!("B*")),
            ("product", json!("it's")),
            ("product", Value::Null),
            ("model", json!(0)),
            ("model", Value::Null),
            ("firmware", json!("0405")),
            ("firmware", json!(5)),
            ("tested", json!("true")),
            ("tested", Value::Null),
            ("other", json!(1)),
            // These have no numbers to check, so an entry must not promise it.
            ("like", json!("if68")),
        ] {
            assert!(with(key, value.clone()).is_err(), "{key} {value}");
        }
    }

    #[test]
    fn no_entry_is_there_twice() {
        let item = |like: &str, model: u32| {
            let mut item = json!({"like": like, "name": "A", "vendor": "1234", "id": "0001", "product": "B", "tested": true});
            if like == "gk64" {
                (item["model"], item["firmware"]) = (json!(model), json!("00000001"));
            }
            item
        };
        let two = |a, b| parse(&json!([a, b]).to_string());
        assert!(two(item("gk64", 1), item("gk64", 1)).is_err());
        assert!(two(item("gk64", 1), item("gk64", 2)).is_ok());
        // One keyboard cannot work like two.
        assert!(two(item("gk64", 1), item("if68", 0)).is_err());
    }

    /// These have no keyboard behind them, so anything that got past the check would crash.
    #[test]
    fn nothing_is_sent_without_a_pass() {
        use crate::live::Port as _;
        use crate::screen::Port as _;
        use crate::semitek::light::Port as _;
        use crate::via::Link as _;
        let path = std::env::temp_dir().join(format!("gk68-pass-{}", std::process::id()));
        let file = || fs::File::create(&path).unwrap();
        let refused = |result: Result<()>| {
            assert!(
                result
                    .unwrap_err()
                    .to_string()
                    .contains("Nothing was written")
            )
        };
        let frame = crate::rgb::Frame::new([1, 0, 4, 7, 0, 0, 0]).unwrap();
        refused(crate::Device::with(std::ptr::null_mut(), file(), Pass::none()).write_rgb(&frame));
        let mut via = crate::via::Device::unplugged();
        refused(via.write(&crate::live_via::Write::keep_lighting(&crate::if68::IF68)));
        refused(via.ask(crate::screen::Ask::OPEN).map(|_| ()));
        refused(
            crate::semitek::Device::unplugged(file())
                .write(crate::semitek::light::Write::Ping)
                .map(|_| ()),
        );
        fs::remove_file(&path).unwrap();
    }

    #[test]
    fn only_tested_versions_are_changed() {
        let version = |numbers, tested| -> &'static Entry {
            Box::leak(Box::new(Entry {
                like: "gk64".into(),
                name: "A".into(),
                vendor: "1234".into(),
                id: "0001".into(),
                product: "B".into(),
                numbers,
                tested,
            }))
        };
        let two = [version(Some((1, 1)), true), version(Some((1, 2)), false)];
        assert!(decide(&two, Some((1, 1)), false).is_ok());
        assert!(
            decide(&two, Some((1, 2)), false)
                .unwrap_err()
                .to_string()
                .contains("not tested yet")
        );
        assert!(decide(&two, Some((1, 2)), true).is_ok());
        // Not even for a test.
        for said in [None, Some((1, 3)), Some((2, 1))] {
            assert!(
                decide(&two, said, true)
                    .unwrap_err()
                    .to_string()
                    .contains("Nothing was written")
            );
        }
        assert!(decide(&[], None, true).is_err());
        assert!(decide(&[version(None, false)], None, false).is_err());
        assert!(decide(&[version(None, true)], None, false).is_ok());
    }
}
