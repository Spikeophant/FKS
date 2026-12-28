//! Stored switch types for all 67 keys. They are only written together: a write for one
//! key once changed every other one, see PROTOCOL.md.
//! A change to mechanical is undone unless the user shows the keys still type.
use crate::live::Port;
use crate::snapshot::{Header, parse_page};
use crate::{Page, Result, hex, identity};
use serde_json::{Value, json};
use std::io::{Error, Write};
use std::time::Duration;

/// Vendor enum: 0 is the magnetic type this board stores, 7 is mechanical.
const MAGNETIC: u8 = 0;
const MECHANICAL: u8 = 7;
/// Longer than the vendor's wait. Settings are read back after this.
const SETTLE: Duration = Duration::from_millis(500);
/// Every per-key switch setting: name, e5 parameter, pages.
const GROUPS: [(&str, u8, u8); 12] = [
    ("modes", 7, 2),
    ("switches", 252, 2),
    ("actuation", 0, 4),
    ("release", 1, 4),
    ("rt_press", 2, 4),
    ("rt_release", 3, 4),
    ("dks_top", 4, 4),
    ("mt_time", 5, 2),
    ("bottom_deadzone", 6, 4),
    ("snap_partner", 9, 2),
    ("dks_flags", 10, 8),
    ("top_deadzone", 251, 2),
];
const SWITCHES: usize = 1;
const TOP_DEADZONE: usize = 11;
/// This top_deadzone byte changes by itself. It belongs to no key.
const DRIFTS: usize = 126;

/// The vendor map has Insert here. This board has no such key.
const NO_KEY: usize = 85;
const PAGE: usize = 56;

/// A 65 fc request. `table`, for every slot, is the only source.
pub struct SwitchFrame([u8; 64]);

impl SwitchFrame {
    fn table(kind: u8) -> Result<[Self; 3]> {
        let types = table(kind)?;
        Ok([0, 1, 2].map(|page| {
            let mut out = [0; 64];
            out[..5].copy_from_slice(&[0x65, 0xfc, 1, page as u8, u8::from(page == 2)]);
            out[7] = !out[..7].iter().fold(0u8, |sum, &b| sum.wrapping_add(b));
            let part = &types[page * PAGE..types.len().min((page + 1) * PAGE)];
            out[8..8 + part.len()].copy_from_slice(part);
            Self(out)
        }))
    }

    pub fn bytes(&self) -> &[u8; 64] {
        &self.0
    }
}

fn is_key(slot: usize) -> bool {
    slot < 90 && slot != NO_KEY && crate::layout::BASE[slot] != 0
}

/// The wanted type for all 128 slots.
fn table(kind: u8) -> Result<Vec<u8>> {
    if kind != MAGNETIC && kind != MECHANICAL {
        return Err(Error::other("Only switch types 0 and 7 are allowed"));
    }
    Ok((0..128)
        .map(|slot| if is_key(slot) { kind } else { 0 })
        .collect())
}

/// What all 67 keys are stored as.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Switches {
    Mechanical,
    Magnetic,
    Mixed,
}

impl Switches {
    fn of(types: &[u8]) -> Self {
        let all = |kind| table(kind).is_ok_and(|wanted| types == wanted);
        match () {
            () if all(MECHANICAL) => Self::Mechanical,
            () if all(MAGNETIC) => Self::Magnetic,
            () => Self::Mixed,
        }
    }

    fn kind(self) -> Result<u8> {
        match self {
            Self::Mechanical => Ok(MECHANICAL),
            Self::Magnetic => Ok(MAGNETIC),
            Self::Mixed => Err(Error::other("Only one type for all keys can be set")),
        }
    }
}

/// In an error, the types on the keyboard are not known.
pub const RESET_FAILED: &str = "RESET NOT VERIFIED";

pub const PHRASE: &str = "quick brown fox";

/// Compares with the phrase, ignoring repeats because keys may still bounce.
pub fn confirms_phrase(line: &str) -> bool {
    same_typed(line, PHRASE)
}

pub fn same_typed(line: &str, phrase: &str) -> bool {
    let squeeze = |text: &str| {
        let mut chars: Vec<char> = text.trim().to_lowercase().chars().collect();
        chars.dedup();
        chars
    };
    squeeze(line) == squeeze(phrase)
}

fn describe(kind: u8) -> &'static str {
    if kind == MECHANICAL {
        "mechanical (7)"
    } else {
        "magnetic (0)"
    }
}

/// One entry per group, with the drifting byte cleared.
type Settings = Vec<Vec<u8>>;

fn read_group(dev: &mut impl Port, (_, param, pages): (&str, u8, u8)) -> Result<Vec<u8>> {
    let mut data = vec![];
    for page in 0..pages {
        let header: Header = [0xe5, param, 1, page, 0];
        let reply = dev.query(header)?;
        if reply[..5] == header {
            return Err(Error::other("Settings read returned its own request"));
        }
        data.extend_from_slice(&reply);
    }
    Ok(data)
}

/// Read only, and only the switch types, so it is quick.
pub fn read_switches(dev: &mut impl Port) -> Result<Switches> {
    identity(dev.query([0x8f, 0, 0, 0, 0])?)?;
    let types = read_group(dev, GROUPS[SWITCHES])?;
    if read_group(dev, GROUPS[SWITCHES])? != types {
        return Err(Error::other("Switch type reads disagree"));
    }
    Ok(Switches::of(&types))
}

fn read_settings(dev: &mut impl Port) -> Result<Settings> {
    let mut all = vec![];
    for group in GROUPS {
        all.push(read_group(dev, group)?);
    }
    all[TOP_DEADZONE][DRIFTS] = 0;
    Ok(all)
}

fn compare(dev: &mut impl Port, expected: &Settings) -> Result<()> {
    let got = read_settings(dev)?;
    let changed: Vec<_> = GROUPS
        .iter()
        .zip(got.iter().zip(expected))
        .filter(|(_, (a, b))| a != b)
        .map(|(group, _)| group.0)
        .collect();
    if !changed.is_empty() {
        return Err(Error::other(format!(
            "unexpected values in {}",
            changed.join(", ")
        )));
    }
    Ok(())
}

/// Every saved group, unchecked until compared with `record`.
fn saved_settings(file: &Value) -> Result<Settings> {
    let mut saved = vec![];
    for (name, _, pages) in GROUPS {
        let mut data = vec![];
        for page in 0..usize::from(pages) {
            let page: Page = parse_page(&file["settings"][name][page])?;
            data.extend_from_slice(&page);
        }
        saved.push(data);
    }
    Ok(saved)
}

fn record(id: &Value, settings: &Settings) -> Value {
    let pages = |data: &[u8]| {
        let pages = data.as_chunks::<64>().0.iter();
        pages.map(|p| Value::from(hex(p))).collect()
    };
    let groups = GROUPS.iter().zip(settings);
    let all: serde_json::Map<String, Value> = groups
        .map(|(g, data)| (g.0.into(), Value::Array(pages(data))))
        .collect();
    json!({"kind": "switch_all_original", "identity": id, "key": "all", "settings": all})
}

/// Write the whole table, then compare every setting.
fn write_table(
    dev: &mut impl Port,
    kind: u8,
    before: &Settings,
    pause: &impl Fn(Duration),
) -> Result<()> {
    let mut expected = before.clone();
    expected[SWITCHES] = table(kind)?;
    // The vendor app also waits before it sends this parameter.
    pause(SETTLE);
    for frame in SwitchFrame::table(kind)? {
        dev.write_switch(&frame)?;
    }
    pause(SETTLE);
    compare(dev, &expected)
}

/// All zeros is what the board reported before anything was written to it.
fn reset_table(dev: &mut impl Port, before: &Settings, pause: &impl Fn(Duration)) -> Result<()> {
    let first = write_table(dev, MAGNETIC, before, pause);
    first.or_else(|_| write_table(dev, MAGNETIC, before, pause))
}

pub fn switch_all(
    dev: &mut impl Port,
    kind: u8,
    save: impl FnOnce(&Value) -> Result<()>,
    confirm: impl FnOnce() -> Result<bool>,
    pause: impl Fn(Duration),
    out: &mut impl Write,
) -> Result<()> {
    let wanted = table(kind)?;
    let id = identity(dev.query([0x8f, 0, 0, 0, 0])?)?;
    let before = read_settings(dev)?;
    if read_settings(dev)? != before {
        return Err(Error::other("Settings reads disagree. Nothing was written"));
    }
    // 255 is what the one-key write left in the other slots.
    if before[SWITCHES]
        .iter()
        .any(|t| ![MAGNETIC, MECHANICAL, 255].contains(t))
    {
        return Err(Error::other("Unexpected switch types. Nothing was written"));
    }
    if before[SWITCHES] == wanted {
        let _ = writeln!(
            out,
            "All keys are already {}. Nothing was written.",
            describe(kind)
        );
        return Ok(());
    }
    save(&record(&id, &before))?;
    if kind == MAGNETIC {
        reset_table(dev, &before, &pause)
            .map_err(|e| Error::other(format!("{RESET_FAILED}: {e}")))?;
        let _ = writeln!(
            out,
            "All slots  {}, no other switch setting changed",
            describe(kind)
        );
        return Ok(());
    }
    let problem = match write_table(dev, kind, &before, &pause) {
        Err(e) => format!("Write not verified: {e}"),
        Ok(()) => {
            let _ = writeln!(
                out,
                "67 keys    {}, no other switch setting changed",
                describe(kind)
            );
            if matches!(confirm(), Ok(true)) {
                let _ = writeln!(out, "Kept. Measure with  fksctl chatter 120");
                return Ok(());
            }
            "The phrase was not confirmed".into()
        }
    };
    Err(Error::other(match reset_table(dev, &before, &pause) {
        Ok(()) => format!("{problem}. All slots are back to 0 and verified"),
        Err(e) => format!(
            "{problem}. UNDO NOT VERIFIED ({e}). Set the switch types to magnetic in the app"
        ),
    }))
}

/// The same as switch_all, for callers with a checked choice.
pub fn switches_set(
    dev: &mut impl Port,
    to: Switches,
    save: impl FnOnce(&Value) -> Result<()>,
    confirm: impl FnOnce() -> Result<bool>,
    pause: impl Fn(Duration),
    out: &mut impl Write,
) -> Result<()> {
    switch_all(dev, to.kind()?, save, confirm, pause, out)
}

/// Puts back the one type all keys had. Only the types are written, so every
/// other switch setting must stay as it is now. Mechanical asks again.
pub fn switches_restore(
    dev: &mut impl Port,
    file: &Value,
    confirm: impl FnOnce() -> Result<bool>,
    pause: impl Fn(Duration),
    out: &mut impl Write,
) -> Result<()> {
    switches_set_from(dev, file, |_| Ok(()), confirm, pause, out)
}

/// The same, saving what is there now first.
pub fn switches_set_from(
    dev: &mut impl Port,
    file: &Value,
    save: impl FnOnce(&Value) -> Result<()>,
    confirm: impl FnOnce() -> Result<bool>,
    pause: impl Fn(Duration),
    out: &mut impl Write,
) -> Result<()> {
    let id = identity(dev.query([0x8f, 0, 0, 0, 0])?)?;
    let to = saved_switches(file, &id)?;
    if to == Switches::Mixed {
        return Err(Error::other(
            "Not a usable switch backup: the keys had different types, which cannot be written back",
        ));
    }
    switches_set(dev, to, save, confirm, pause, out)
}

pub(crate) fn saved_switches(file: &Value, id: &Value) -> Result<Switches> {
    let bad = |why: &str| Error::other(format!("Not a usable switch backup: {why}"));
    if file["kind"] != "switch_all_original" {
        return Err(bad("not saved before a change of the switch types"));
    }
    if file["identity"] != *id {
        return Err(bad("saved from a different model or firmware"));
    }
    let saved = saved_settings(file)?;
    if *file != record(id, &saved) {
        return Err(bad("unexpected contents"));
    }
    Ok(Switches::of(&saved[SWITCHES]))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::live_debounce::DebounceFrame;
    use crate::packet;
    use crate::rgb::Frame;
    use crate::theme::PictureFrame;

    struct Sim {
        data: Settings,
        pages: Vec<u8>,
        reads: usize,
        ignore: bool,
        fail: bool,
        side_effect: bool,
        unstable: bool,
        wrong_model: bool,
    }

    fn sim() -> Sim {
        let data = GROUPS.map(|(_, param, pages)| vec![param; usize::from(pages) * 64]);
        let mut data = data.to_vec();
        data[SWITCHES].fill(0);
        Sim {
            data,
            pages: vec![],
            reads: 0,
            ignore: false,
            fail: false,
            side_effect: false,
            unstable: false,
            wrong_model: false,
        }
    }

    impl Sim {
        fn write_page(&mut self, b: &[u8; 64]) -> Result<()> {
            assert_eq!(b[..8].iter().fold(0u8, |a, &x| a.wrapping_add(x)), 255);
            assert_eq!((b[4], b[5], b[6]), (u8::from(b[3] == 2), 0, 0));
            self.pages.push(b[3]);
            if self.fail && self.pages.len() == 2 {
                return Err(Error::other("transfer failed"));
            }
            let start = usize::from(b[3]) * 56;
            let end = (start + 56).min(128);
            if !self.ignore {
                self.data[SWITCHES][start..end].copy_from_slice(&b[8..8 + end - start]);
            }
            if self.side_effect {
                self.data[2][100] = b[8 + 1];
            }
            Ok(())
        }
    }

    impl Port for Sim {
        fn query(&mut self, h: Header) -> Result<Page> {
            let mut page: Page = packet(h)?[1..].try_into().unwrap();
            if h[0] == 0x8f {
                let model = if self.wrong_model { 0x98 } else { 0x97 };
                page[1..9].copy_from_slice(&[model, 11, 0, 0, 0, 0, 5, 4]);
                return Ok(page);
            }
            assert_eq!((h[0], h[2]), (0xe5, 1));
            self.reads += 1;
            // The known drift must never matter.
            self.data[TOP_DEADZONE][DRIFTS] = self.reads as u8;
            if self.unstable {
                self.data[2][0] = self.reads as u8;
            }
            let group = GROUPS.iter().position(|g| g.1 == h[1]).unwrap();
            let start = usize::from(h[3]) * 64;
            Ok(self.data[group][start..start + 64].try_into().unwrap())
        }
        fn write_rgb(&mut self, _: &Frame) -> Result<()> {
            panic!("switch commands must not write RGB")
        }
        fn write_picture(&mut self, _: &PictureFrame) -> Result<()> {
            panic!("switch commands must not write pictures")
        }
        fn write_debounce(&mut self, _: &DebounceFrame) -> Result<()> {
            panic!("switch commands must not write debounce")
        }
        fn write_switch(&mut self, frame: &SwitchFrame) -> Result<()> {
            let b = frame.bytes();
            assert_eq!(b[..3], [0x65, 0xfc, 1]);
            self.write_page(b)
        }
    }

    /// What a write for the I key alone left behind.
    fn damaged() -> Sim {
        let mut dev = sim();
        dev.data[SWITCHES][..126].fill(255);
        dev.data[SWITCHES][50] = 7;
        dev
    }

    fn all(dev: &mut Sim, kind: u8, answer: Result<bool>) -> (Result<()>, bool) {
        let mut saved = false;
        let keep = |v: &Value| {
            assert_eq!(v["kind"], "switch_all_original");
            saved = true;
            Ok(())
        };
        let result = switch_all(dev, kind, keep, || answer, |_| (), &mut vec![]);
        (result, saved)
    }

    #[test]
    fn table_covers_only_real_keys() {
        let types = table(7).unwrap();
        assert_eq!(types.len(), 128);
        assert_eq!(types.iter().filter(|&&t| t == 7).count(), 67);
        // I and A are keys. Insert, the knob entries and spare slots are not.
        assert_eq!((types[50], types[9]), (7, 7));
        assert!(types[85] == 0 && types[90..].iter().all(|&t| t == 0));
        assert!(table(0).unwrap().iter().all(|&t| t == 0));
        let last = &SwitchFrame::table(7).unwrap()[2];
        assert_eq!(last.bytes()[..8], [0x65, 0xfc, 1, 2, 1, 0, 0, 0x9a]);
        for kind in (1..=6).chain(8..=255) {
            assert!(table(kind).is_err() && SwitchFrame::table(kind).is_err());
        }
        assert!(packet([0x65, 0xfc, 1, 0, 0]).is_err());
        assert!(confirms_phrase("Quick  brrown foxx\n"));
        for bad in ["", "\n", "quick brown", "quck brown fox"] {
            assert!(!confirms_phrase(bad), "{bad}");
        }
    }

    #[test]
    fn all_keys_kept_only_when_confirmed() {
        let mut dev = damaged();
        let (result, saved) = all(&mut dev, 7, Ok(true));
        result.unwrap();
        assert!(saved);
        assert_eq!(
            (&dev.data[SWITCHES], &dev.pages[..]),
            (&table(7).unwrap(), &[0, 1, 2][..])
        );
        assert!(!all(&mut dev, 7, Ok(true)).1);
        all(&mut dev, 0, Err(Error::other("not asked"))).0.unwrap();
        assert_eq!(dev.data[SWITCHES], [0; 128]);

        for answer in [Ok(false), Err(Error::other("no terminal"))] {
            let mut dev = damaged();
            let error = all(&mut dev, 7, answer).0.unwrap_err().to_string();
            assert!(error.contains("not confirmed") && error.contains("back to 0 and verified"));
            assert_eq!(dev.data[SWITCHES], [0; 128]);
        }
    }

    #[test]
    fn all_keys_problems_go_back_to_zero_or_are_loud() {
        // The second page fails once, so the table is half written.
        let mut dev = Sim {
            fail: true,
            ..damaged()
        };
        let error = all(&mut dev, 7, Ok(true)).0.unwrap_err().to_string();
        assert!(error.contains("transfer failed") && error.contains("back to 0 and verified"));
        assert_eq!(dev.data[SWITCHES], [0; 128]);

        for kind in [0, 7] {
            let mut stuck = Sim {
                ignore: true,
                ..damaged()
            };
            assert!(
                all(&mut stuck, kind, Ok(true))
                    .0
                    .unwrap_err()
                    .to_string()
                    .contains("NOT VERIFIED")
            );
            let mut side = Sim {
                side_effect: true,
                ..damaged()
            };
            side.data[2][100] = 9;
            let error = all(&mut side, kind, Ok(true)).0.unwrap_err().to_string();
            assert!(error.contains("NOT VERIFIED") && error.contains("actuation"));
        }
    }

    #[test]
    fn all_keys_restore_puts_the_one_type_back() {
        let restore = |dev: &mut Sim, file: &Value, answer| {
            switches_restore(dev, file, || answer, |_| (), &mut vec![])
        };
        let change = |dev: &mut Sim, to| {
            let mut file = Value::Null;
            let keep = |v: &Value| {
                file = v.clone();
                Ok(())
            };
            switches_set(dev, to, keep, || Ok(true), |_| (), &mut vec![]).unwrap();
            file
        };
        let mut dev = sim();
        assert_eq!(read_switches(&mut dev).unwrap(), Switches::Magnetic);
        let was_magnetic = change(&mut dev, Switches::Mechanical);
        assert_eq!(read_switches(&mut dev).unwrap(), Switches::Mechanical);
        let was_mechanical = change(&mut dev, Switches::Magnetic);
        restore(&mut dev, &was_mechanical, Ok(true)).unwrap();
        assert_eq!(dev.data[SWITCHES], table(7).unwrap());
        // Going back to magnetic asks for nothing.
        restore(&mut dev, &was_magnetic, Ok(false)).unwrap();
        assert_eq!(dev.data[SWITCHES], [0; 128]);
        assert!(restore(&mut dev, &was_mechanical, Ok(false)).is_err());
        assert_eq!(dev.data[SWITCHES], [0; 128]);

        // The same with a backup of what was there.
        let mut kept = None;
        let keep = |v: &Value| {
            kept = Some(saved_switches(v, &v["identity"]).unwrap());
            Ok(())
        };
        switches_set_from(
            &mut dev,
            &was_mechanical,
            keep,
            || Ok(true),
            |_| (),
            &mut vec![],
        )
        .unwrap();
        assert!(kept == Some(Switches::Magnetic) && dev.data[SWITCHES] == table(7).unwrap());

        // A mixed board can be read and changed, but not put back.
        let mut dev = damaged();
        assert_eq!(read_switches(&mut dev).unwrap(), Switches::Mixed);
        let mixed = change(&mut dev, Switches::Magnetic);
        let mut files = vec![mixed];
        for (key, value) in [
            ("kind", json!("switch_original")),
            ("identity", json!(null)),
            ("key", json!("I")),
            ("extra", json!(1)),
            ("settings", json!({})),
        ] {
            let mut file = was_mechanical.clone();
            file[key] = value;
            files.push(file);
        }
        dev.pages.clear();
        for file in files {
            assert!(restore(&mut dev, &file, Ok(true)).is_err());
        }
        assert!(
            switches_set(
                &mut dev,
                Switches::Mixed,
                |_| Ok(()),
                || Ok(true),
                |_| (),
                &mut vec![]
            )
            .is_err()
        );
        assert!(dev.pages.is_empty());
        assert!(
            read_switches(&mut Sim {
                wrong_model: true,
                ..sim()
            })
            .is_err()
        );
    }

    #[test]
    fn all_keys_refuses_before_any_write() {
        let mut odd = damaged();
        odd.data[SWITCHES][3] = 3;
        for mut dev in [
            Sim {
                wrong_model: true,
                ..damaged()
            },
            Sim {
                unstable: true,
                ..damaged()
            },
            odd,
        ] {
            let (result, saved) = all(&mut dev, 7, Ok(true));
            assert!(result.is_err() && !saved && dev.pages.is_empty());
        }
        let mut dev = damaged();
        let full = |_: &Value| Err(Error::other("disk full"));
        assert!(switch_all(&mut dev, 7, full, || Ok(true), |_| (), &mut vec![]).is_err());
        assert!(dev.pages.is_empty());
    }
}
