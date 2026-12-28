//! Lets the logged in user open the supported keyboards, with one udev rules file.
//! Nothing here talks to a keyboard.
use crate::{Usb, boards, find};
use std::ffi::{CString, c_char, c_int};
use std::io::{Error, ErrorKind, Result};
use std::path::Path;
use std::process::{Command, Stdio};

/// Before 73-seat-late.rules, which acts on the tag.
pub const PATH: &str = "/etc/udev/rules.d/70-fks-keyboards.rules";

/// Every interface that the app opens.
pub(crate) const ALL: [&Usb; 5] = [
    &crate::GK68,
    &crate::if68::IF68.usb,
    &crate::screen::LCD,
    &crate::semitek::SEMITEK,
    &crate::ut472::UT472.usb,
];

unsafe extern "C" {
    fn access(path: *const c_char, mode: c_int) -> c_int;
    fn getuid() -> u32;
}

/// Each version once, though some only differ in model or firmware.
fn versions() -> Vec<(&'static Usb, &'static boards::Entry)> {
    let mut out: Vec<(&Usb, &boards::Entry)> = vec![];
    for (usb, new) in ALL
        .into_iter()
        .flat_map(|usb| boards::of(usb).map(move |entry| (usb, entry)))
    {
        let same = |old: &boards::Entry| {
            (&old.vendor, &old.id, &old.product) == (&new.vendor, &new.id, &new.product)
        };
        if !out.iter().any(|(_, old)| same(old)) {
            out.push((usb, new));
        }
    }
    out
}

/// Whether it is plugged in, but only an administrator may open it. Does not open it.
pub fn locked(usb: &Usb) -> bool {
    find(usb).is_ok_and(|(path, _)| denied(Path::new(&path)))
}

pub(crate) fn denied(path: &Path) -> bool {
    let Ok(path) = CString::new(path.as_os_str().as_encoded_bytes()) else {
        return false;
    };
    // 4 is reading and 2 is writing. The path outlives the call.
    let failed = unsafe { access(path.as_ptr(), 4 | 2) } != 0;
    failed && Error::last_os_error().kind() == ErrorKind::PermissionDenied
}

/// Whether logind, or elogind, gives devices to whoever sits at the computer.
pub fn by_seat() -> bool {
    Path::new("/run/systemd/seats").is_dir()
}

/// The rules file. Without an owner, access goes to whoever is logged in at the
/// computer. It looks at what the keyboards say themselves, since the ID_ properties of
/// hidraw devices are only there with a recent udev.
pub fn rules(owner: Option<u32>) -> String {
    let grant = match owner {
        None => "TAG+=\"uaccess\"".into(),
        Some(uid) => format!("OWNER=\"{uid}\", MODE=\"0600\""),
    };
    let mut out = String::from(
        "# Access to the keyboards that FKS supports.\n\
         ACTION==\"remove\", GOTO=\"fks_end\"\n\
         SUBSYSTEM!=\"hidraw\", GOTO=\"fks_end\"\n\
         ATTRS{bInterfaceNumber}==\"?*\", ENV{.FKS_INTERFACE}=\"$attr{bInterfaceNumber}\"\n",
    );
    for (usb, version) in versions() {
        out += &format!(
            "ENV{{.FKS_INTERFACE}}==\"{}\", ATTRS{{idVendor}}==\"{}\", ATTRS{{idProduct}}==\"{}\", ATTRS{{product}}==\"{}\", {grant}\n",
            usb.interface, version.vendor, version.id, version.product
        );
    }
    out + "LABEL=\"fks_end\"\n"
}

pub(crate) fn uid() -> u32 {
    // Only asks for a number.
    unsafe { getuid() }
}

/// The rules for this computer.
fn ours() -> String {
    rules((!by_seat()).then(uid))
}

/// Gets the rules and the folder for them. The new file replaces an old one at once, also
/// the one from when this app was called gk68.
const SCRIPT: &str = "set -e; umask 022; mkdir -p \"$2\"; new=\"$2/.fks-keyboards.new\"; \
    printf %s \"$1\" > \"$new\"; mv -f \"$new\" \"$2/70-fks-keyboards.rules\"; rm -f \"$2/70-gk68-keyboards.rules\"; \
    udevadm control --reload; udevadm trigger --action=change --subsystem-match=hidraw; udevadm settle --timeout=10 || true";

/// Installs the rules. The desktop asks for the password, which this never sees.
pub fn install() -> Result<()> {
    let dir = Path::new(PATH).parent().unwrap_or(Path::new("/"));
    let run = Command::new("pkexec")
        .args([
            "--disable-internal-agent",
            "/bin/sh",
            "-c",
            SCRIPT,
            "sh",
            &ours(),
        ])
        .arg(dir)
        .stdin(Stdio::null())
        .output();
    let out = match run {
        Err(e) if e.kind() == ErrorKind::NotFound => {
            return Err(Error::other(
                "This system has no pkexec to ask for the password. Use the commands below.",
            ));
        }
        out => out?,
    };
    let said = String::from_utf8_lossy(&out.stderr);
    match out.status.code() {
        Some(0) => Ok(()),
        Some(126) => Err(Error::other("It was not allowed, so nothing was changed.")),
        Some(127) => Err(Error::other(
            "This desktop could not ask for the password. Use the commands below.",
        )),
        _ => Err(Error::other(format!(
            "The rule could not be installed: {}",
            said.trim()
        ))),
    }
}

/// The same for a terminal. The quotes work in bash, zsh and fish.
pub fn commands() -> String {
    format!(
        "printf %s '{}' | sudo tee {PATH}\nsudo udevadm control --reload\nsudo udevadm trigger --action=change --subsystem-match=hidraw\n",
        ours()
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;
    use std::os::unix::fs::PermissionsExt;

    #[test]
    fn the_file_for_packages_is_current() {
        assert_eq!(include_str!("../70-fks-keyboards.rules"), rules(None));
    }

    #[test]
    fn each_interface_is_named_in_full() {
        let text = rules(Some(1234));
        let granting: Vec<_> = text
            .lines()
            .filter(|line| line.contains("OWNER=\"1234\", MODE=\"0600\""))
            .collect();
        assert_eq!(granting.len(), versions().len());
        for line in granting {
            for key in [
                ".FKS_INTERFACE}==\"0",
                "idVendor}==\"",
                "idProduct}==\"",
                "product}==\"",
            ] {
                assert!(line.contains(key), "{line}");
            }
        }
        // It is quoted for a shell. boards.rs checks the names, where udev would take some
        // characters for more than one.
        assert!(!text.contains(['\'', '\\']) && !text.contains("uaccess"));
    }

    #[test]
    fn only_a_refusal_counts_as_locked() {
        let dir = std::env::temp_dir().join(format!("fks-access-{}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        let file = dir.join("hidraw");
        assert!(!denied(&file), "it is not there");
        fs::write(&file, "").unwrap();
        assert!(!denied(&file));
        fs::set_permissions(&file, fs::Permissions::from_mode(0o400)).unwrap();
        // Root may do anything.
        assert_eq!(denied(&file), unsafe { getuid() } != 0);
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn the_script_replaces_the_file_and_reloads() {
        let dir = std::env::temp_dir().join(format!("fks-rules-{}", std::process::id()));
        let (bin, to) = (dir.join("bin"), dir.join("new/rules.d"));
        fs::create_dir_all(&bin).unwrap();
        let fake = bin.join("udevadm");
        let run = |ok: bool| {
            fs::write(
                &fake,
                format!(
                    "#!/bin/sh\necho \"$1\" >> '{}'\nexit {}\n",
                    dir.join("log").display(),
                    u8::from(!ok)
                ),
            )
            .unwrap();
            fs::set_permissions(&fake, fs::Permissions::from_mode(0o755)).unwrap();
            let path = format!("{}:/usr/bin:/bin", bin.display());
            let text = rules(None);
            Command::new("/bin/sh")
                .args(["-c", SCRIPT, "sh", &text])
                .arg(&to)
                .env("PATH", path)
                .status()
                .unwrap()
                .success()
        };
        // From when the app had another name. Others in the folder are not ours.
        fs::create_dir_all(&to).unwrap();
        fs::write(to.join("70-gk68-keyboards.rules"), "old").unwrap();
        fs::write(to.join("70-other.rules"), "other").unwrap();
        assert!(run(true) && run(true));
        assert_eq!(
            fs::read_to_string(to.join("70-fks-keyboards.rules")).unwrap(),
            rules(None)
        );
        assert!(to.join("70-other.rules").exists());
        assert_eq!(fs::read_dir(&to).unwrap().count(), 2);
        assert_eq!(
            fs::read_to_string(dir.join("log")).unwrap(),
            "control\ntrigger\nsettle\n".repeat(2)
        );
        assert!(!run(false), "a failure is told");
        fs::remove_dir_all(dir).unwrap();
    }
}
