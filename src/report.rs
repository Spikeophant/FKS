//! Describes keyboards that the app does not support, from what Linux lists in /sys.
//! Only `ask` sends anything: the model and firmware reads of one family, to a keyboard
//! whose interface and descriptor are exactly those of a supported one. The caller gets
//! the user's yes first. An answer does not make a keyboard supported.
use crate::boards::Entry;
use crate::{Result, Usb, boards, hex, state_dir, take_turn};
use std::ffi::CString;
use std::fs;
use std::io::Error;
use std::path::Path;
use std::time::Duration;

const ROOT: &str = "/sys/bus/usb/devices";

/// Whose reads a keyboard may understand.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Family {
    Gk68,
    Via,
    Semitek,
}

const KNOWN: [(Family, &Usb); 4] = [
    (Family::Gk68, &crate::GK68),
    (Family::Via, &crate::if68::IF68.usb),
    (Family::Via, &crate::ut472::UT472.usb),
    (Family::Semitek, &crate::semitek::SEMITEK),
];

impl Family {
    fn name(self) -> &'static str {
        match self {
            Family::Gk68 => "Skyloong GK68 HE",
            Family::Via => "VIA keyboard",
            Family::Semitek => "Semitek GK6X",
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
struct Interface {
    number: String,
    /// Class, subclass and protocol.
    kind: [String; 3],
    /// Each HID descriptor, and its hidraw device if there is one.
    hid: Vec<(Vec<u8>, Option<String>)>,
}

/// A keyboard on USB. Made only by looking at /sys.
#[derive(Clone, Debug, PartialEq)]
pub struct Board {
    /// Where it is plugged in, such as 3-1.2.
    place: String,
    vendor: String,
    id: String,
    revision: String,
    maker: String,
    product: String,
    interfaces: Vec<Interface>,
    /// The version in keyboards.json that it is.
    supported: Option<&'static Entry>,
    family: Option<Family>,
    /// To send the reads to.
    node: Option<String>,
}

/// Names come from the device, so nothing in them may format the report. A serial number
/// in a name is left out.
fn tame(name: &str, serial: &str) -> String {
    let name = if serial.len() > 3 {
        name.replace(serial, "(serial)")
    } else {
        name.into()
    };
    let fine = |c: char| c.is_alphanumeric() || " -_.,()/+".contains(c);
    name.trim()
        .chars()
        .take(80)
        .map(|c| if fine(c) { c } else { '?' })
        .collect()
}

/// Every wired keyboard, sorted by where it is plugged in. Sends nothing.
pub fn boards() -> Vec<Board> {
    boards_in(Path::new(ROOT))
}

/// For tests. `ask` only trusts the real place.
pub fn boards_in(root: &Path) -> Vec<Board> {
    let names = fs::read_dir(root)
        .into_iter()
        .flatten()
        .flatten()
        .map(|e| e.file_name().to_string_lossy().into_owned());
    // Interfaces have a colon in their name.
    let mut places: Vec<_> = names.filter(|name| !name.contains(':')).collect();
    places.sort();
    places
        .into_iter()
        .filter_map(|place| board(root, place))
        .collect()
}

fn list(dir: &Path) -> Vec<fs::DirEntry> {
    let mut out: Vec<_> = fs::read_dir(dir).into_iter().flatten().flatten().collect();
    out.sort_by_key(fs::DirEntry::file_name);
    out
}

fn board(root: &Path, place: String) -> Option<Board> {
    let get = |path: &Path| {
        fs::read_to_string(path)
            .unwrap_or_default()
            .trim()
            .to_string()
    };
    let usb = root.join(&place);
    let mut interfaces = vec![];
    for entry in list(&usb).into_iter().filter(|e| {
        e.file_name()
            .to_string_lossy()
            .starts_with(&format!("{place}:"))
    }) {
        let dir = entry.path();
        let kind = [
            "bInterfaceClass",
            "bInterfaceSubClass",
            "bInterfaceProtocol",
        ]
        .map(|key| get(&dir.join(key)));
        let hid = list(&dir).into_iter().filter_map(|child| {
            let descriptor = fs::read(child.path().join("report_descriptor")).ok()?;
            let node = list(&child.path().join("hidraw"))
                .first()
                .map(|e| format!("/dev/{}", e.file_name().to_string_lossy()));
            Some((descriptor, node))
        });
        interfaces.push(Interface {
            number: get(&dir.join("bInterfaceNumber")),
            kind,
            hid: hid.collect(),
        });
    }
    // HID, and the protocol of keyboards.
    if !interfaces
        .iter()
        .any(|i| i.kind[0] == "03" && i.kind[2] == "01")
    {
        return None;
    }
    let (vendor, id, serial) = (
        get(&usb.join("idVendor")),
        get(&usb.join("idProduct")),
        get(&usb.join("serial")),
    );
    let product = get(&usb.join("product"));
    let like = |want: &Usb| -> Vec<&(Vec<u8>, Option<String>)> {
        let same = interfaces.iter().filter(|i| i.number == want.interface);
        same.flat_map(|i| &i.hid)
            .filter(|(descriptor, _)| descriptor == want.descriptor)
            .collect()
    };
    // Some versions only differ in what the keyboard itself says. A tested one goes first.
    let known = KNOWN.iter().filter(|(_, want)| !like(want).is_empty());
    let known = known
        .flat_map(|(_, want)| boards::matching(want, &vendor, &id, &product))
        .max_by_key(|entry| entry.tested);
    let family = KNOWN.iter().find(|(_, want)| like(want).len() == 1);
    Some(Board {
        supported: known,
        family: family.map(|&(family, _)| family),
        node: family.and_then(|(_, want)| like(want)[0].1.clone()),
        revision: get(&usb.join("bcdDevice")),
        maker: tame(&get(&usb.join("manufacturer")), &serial),
        product: tame(&product, &serial),
        place,
        vendor,
        id,
        interfaces,
    })
}

impl Board {
    pub fn name(&self) -> String {
        let name = if self.product.is_empty() {
            "Keyboard without a name"
        } else {
            &self.product
        };
        format!("{name} ({}:{})", self.vendor, self.id)
    }

    pub fn supported(&self) -> Option<&'static str> {
        self.supported.map(|entry| entry.name.as_str())
    }

    /// Whether it is supported, but only read until someone tested it.
    pub fn untested(&self) -> bool {
        self.supported.is_some_and(|entry| !entry.tested)
    }

    /// A supported family that it looks like, if it is not supported itself.
    pub fn resembles(&self) -> Option<&'static str> {
        self.family
            .filter(|_| self.supported.is_none())
            .map(Family::name)
    }

    /// Whether `ask` may send anything to it. Never to 05ac, which is Apple's number, but
    /// used by Keychron. The K6 is one of those, and must not be sent anything.
    pub fn askable(&self) -> bool {
        self.resembles().is_some() && self.node.is_some() && self.vendor != "05ac"
    }

    /// Whether only an administrator may open it.
    pub fn locked(&self) -> bool {
        self.node
            .as_ref()
            .is_some_and(|node| crate::access::denied(Path::new(node)))
    }

    /// Gives this user access until it is unplugged.
    pub fn command(&self) -> Option<String> {
        self.node
            .as_ref()
            .map(|node| format!("sudo chown {} {node}", crate::access::uid()))
    }

    /// All that a report says about it. `answer` is what `ask` returned, if it was asked.
    pub fn text(&self, answer: Option<&std::result::Result<String, String>>) -> String {
        let or = |text: &str| {
            if text.is_empty() {
                "(none)".to_string()
            } else {
                text.to_string()
            }
        };
        let mut out = format!(
            "Product: {}\nMaker: {}\nUSB ID: {}:{}\nRevision: {}\nSupported: {}\nLooks like: {}\n",
            or(&self.product),
            or(&self.maker),
            self.vendor,
            self.id,
            or(&self.revision),
            match self.supported {
                Some(entry) if entry.tested => entry.name.clone(),
                Some(entry) => format!("{}, only read until it is tested", entry.name),
                None => "no".into(),
            },
            self.family.map_or("no supported keyboard", Family::name),
        );
        for Interface {
            number,
            kind: [class, subclass, protocol],
            hid,
        } in &self.interfaces
        {
            out += &format!(
                "Interface {number}: class {class}, subclass {subclass}, protocol {protocol}\n"
            );
            for (descriptor, _) in hid {
                out += &format!("  HID descriptor: {}\n", hex(descriptor));
            }
        }
        out += &match answer {
            None => "Model and firmware: not asked\n".into(),
            Some(Ok(said)) => format!("Model and firmware: {said}\n"),
            Some(Err(e)) => format!("Model and firmware: no usable answer. {e}\n"),
        };
        out + &format!("App version: {}\n", env!("CARGO_PKG_VERSION"))
    }
}

/// Asks for the model and firmware, and stops at the first refusal, error or odd answer.
/// Only after the user agreed for this keyboard and this report.
pub fn ask(board: &Board) -> Result<String> {
    let (Some(family), Some(node), true) = (board.family, &board.node, board.askable()) else {
        return Err(Error::other("This keyboard is not asked anything"));
    };
    let turn = take_turn(&state_dir()?.join("report.lock"), Duration::from_secs(5))?;
    // Looked at again once it is open, so nothing else can have taken its place.
    let same = || match boards().contains(board) {
        true => Ok(()),
        false => Err(Error::other("The keyboard changed meanwhile")),
    };
    match family {
        Family::Gk68 => {
            let path = CString::new(node.as_bytes())?;
            // The path remains NUL-terminated for the duration of the call.
            let ptr = unsafe { crate::hid_open_path(path.as_ptr()) };
            if ptr.is_null() {
                return Err(Error::other("The keyboard could not be opened"));
            }
            let dev = crate::Device::with(ptr, turn, boards::Pass::none());
            same()?;
            gk68(&dev.query([0x8f, 0, 0, 0, 0])?)
        }
        Family::Via => {
            let mut dev = crate::via::Device::at(node, "keyboard", Some(turn))?;
            same()?;
            let (protocol, firmware) = crate::via::identify(&mut dev)?;
            Ok(match firmware {
                Some(firmware) => format!("VIA {protocol}, firmware {firmware:08x}"),
                None => format!("VIA {protocol}"),
            })
        }
        Family::Semitek => {
            let mut dev = crate::semitek::Device::at(node, turn)?;
            same()?;
            // Its errors quote packets, which could be key presses.
            let id = crate::semitek::identify(&mut dev)
                .map_err(|_| Error::other("It did not answer as expected"))?;
            Ok(format!("model {}, firmware {:08x}", id.model, id.firmware))
        }
    }
}

/// The model and firmware in the answer to 8f, as keyboards.json has them.
fn gk68(page: &crate::Page) -> Result<String> {
    let (model, firmware) =
        crate::numbers(page).ok_or_else(|| Error::other("It did not answer as expected"))?;
    Ok(format!("model {model}, firmware {firmware:04x}"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;

    struct Tree(PathBuf);
    impl Drop for Tree {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    impl Tree {
        fn new(name: &str) -> Self {
            let tree = Self(
                std::env::temp_dir().join(format!("gk68-report-{name}-{}", std::process::id())),
            );
            fs::create_dir_all(&tree.0).unwrap();
            tree
        }

        /// A keyboard on interface 00, and `descriptor` on another.
        fn plug(&self, place: &str, ids: [&str; 3], interface: &str, descriptor: &[u8]) {
            let usb = self.0.join(place);
            let write = |path: PathBuf, data: &[u8]| {
                fs::create_dir_all(path.parent().unwrap()).unwrap();
                fs::write(path, data).unwrap();
            };
            for (file, text) in [
                ("idVendor", ids[0]),
                ("idProduct", ids[1]),
                ("product", ids[2]),
                ("bcdDevice", "0100"),
                ("serial", "SECRET99"),
            ] {
                write(usb.join(file), format!("{text}\n").as_bytes());
            }
            for (number, kind, data) in [("00", "01", &[5u8, 1][..]), (interface, "00", descriptor)]
            {
                let dir = usb.join(format!("{place}:1.{number}"));
                for (file, text) in [
                    ("bInterfaceNumber", number),
                    ("bInterfaceClass", "03"),
                    ("bInterfaceSubClass", "00"),
                    ("bInterfaceProtocol", kind),
                ] {
                    write(dir.join(file), text.as_bytes());
                }
                write(dir.join("0003:1.1/report_descriptor"), data);
                fs::create_dir_all(dir.join(format!("0003:1.1/hidraw/hidraw{number}"))).unwrap();
            }
        }

        fn only(&self) -> Board {
            let mut all = boards_in(&self.0);
            assert_eq!(all.len(), 1);
            all.remove(0)
        }
    }

    #[test]
    fn a_renamed_keyboard_is_recognized() {
        let tree = Tree::new("renamed");
        tree.plug(
            "3-1",
            ["1234", "5678", "Copy SECRET99 | `x`\n# y"],
            "02",
            crate::DESC,
        );
        let board = tree.only();
        assert_eq!(
            (board.supported(), board.resembles()),
            (None, Some("Skyloong GK68 HE"))
        );
        assert!(board.askable());
        assert_eq!(board.node.as_deref(), Some("/dev/hidraw02"));
        let text = board.text(None);
        assert!(
            text.contains("Product: Copy (serial) ? ?x??? y\n"),
            "{text}"
        );
        assert!(
            text.contains("USB ID: 1234:5678\n")
                && text.contains(&hex(crate::DESC))
                && text.contains("not asked")
        );
        assert!(!text.contains("SECRET99") && !text.contains("hidraw") && !text.contains("3-1"));
        assert!(
            board
                .text(Some(&Ok("model 5".into())))
                .contains("firmware: model 5\n")
        );
    }

    #[test]
    fn only_an_exact_match_may_be_asked() {
        let via = &crate::if68::IF68.usb;
        let ours = boards::of(via).next().unwrap();
        let mut longer = crate::DESC.to_vec();
        longer.push(0);
        for (n, (ids, interface, descriptor, resembles, askable)) in [
            // Right descriptor, wrong interface.
            (["1234", "5678", "A"], "01", crate::DESC, false, false),
            (["1234", "5678", "A"], "02", &longer[..], false, false),
            (["1234", "5678", "A"], "01", via.descriptor, true, true),
            (
                ["1234", "5678", "A"],
                "01",
                crate::semitek::SEMITEK.descriptor,
                true,
                true,
            ),
            // Never the K6, whatever it looks like.
            (
                ["05ac", "024f", "Keychron K6"],
                "01",
                via.descriptor,
                true,
                false,
            ),
            // Supported ones have their own pages.
            (
                [&ours.vendor, &ours.id, &ours.product],
                "01",
                via.descriptor,
                false,
                false,
            ),
        ]
        .into_iter()
        .enumerate()
        {
            let tree = Tree::new(&format!("exact{n}"));
            tree.plug("1-2", ids, interface, descriptor);
            let board = tree.only();
            assert_eq!(
                (board.resembles().is_some(), board.askable()),
                (resembles, askable),
                "{n}"
            );
            if !askable {
                assert!(ask(&board).unwrap_err().to_string().contains("not asked"));
            }
        }
    }

    #[test]
    fn other_devices_are_left_out() {
        let tree = Tree::new("mouse");
        tree.plug("1-2", ["1234", "5678", "Mouse"], "01", &[1]);
        fs::write(tree.0.join("1-2/1-2:1.00/bInterfaceProtocol"), "02").unwrap();
        assert!(boards_in(&tree.0).is_empty() && boards_in(Path::new("/nowhere")).is_empty());
    }

    /// Prints the reports of what is plugged in, for a person to look at. Run with --ignored.
    #[test]
    #[ignore]
    fn shows_the_real_ones() {
        for board in boards() {
            println!("{}\n{}", board.name(), board.text(None));
        }
    }

    #[test]
    fn odd_answers_are_errors() {
        let mut page = [0; 64];
        page[0] = 0x8f;
        assert!(gk68(&page).is_err(), "the request itself");
        page[..9].copy_from_slice(&[0x8f, 0x97, 11, 0, 0, 0, 0, 5, 4]);
        assert_eq!(gk68(&page).unwrap(), "model 2967, firmware 0405");
        page[0] = 0;
        assert!(gk68(&page).is_err());
    }
}
