//! Backups that earlier changes left on this computer, and what is in them. Only for
//! choosing one. The functions that write check the file and the keyboard again.
use crate::if68::IF68;
use crate::live_keymap::{Keys, saved_keys};
use crate::live_options::{Saved, saved_option};
use crate::live_switch::{Switches, saved_switches};
use crate::rgb::Lights;
use crate::screen::Moment;
use crate::semitek::layer::Layer;
use crate::theme::Picture;
use crate::ut472::UT472;
use crate::via::{self, Board};
use crate::{Result, live, live_debounce, live_theme, live_via};
use serde_json::Value;
use std::fs;
use std::io::Error;
use std::path::Path;

/// Backups of layer 3 of the GK64 are plain layer files, so only their name tells.
const LAYER: &str = "gk64";
/// Written by tests and by switching the profile. Not something to go back to here.
const OTHER: [&str; 5] = [
    "macro_test_original",
    "profile_test_original",
    "profile_original",
    "rgb_test_original",
    "switch_original",
];

#[derive(Clone, Debug)]
pub enum Content {
    /// All keys and Fn combos of the GK68, and the profile that was active.
    Keys(Box<Keys>),
    Lights(Lights),
    /// The lighting and picture slot 4.
    Theme(Lights, Box<Picture>),
    Debounce(u8),
    Option(Saved),
    Switches(Switches),
    Via(&'static Board, via::State),
    /// May hold macros, so take care not to show those.
    Layer(Layer),
}

#[derive(Clone, Debug)]
pub struct Backup {
    pub path: String,
    /// In milliseconds since 1970, from its name.
    at: u64,
    pub content: Content,
}

impl Backup {
    /// The local date and time.
    pub fn when(&self) -> String {
        match Moment::local((self.at / 1000) as i64) {
            Ok(Moment {
                year,
                month,
                day,
                hour,
                minute,
                ..
            }) => {
                format!("{year}-{month:02}-{day:02} {hour:02}:{minute:02}")
            }
            Err(_) => "Unknown time".into(),
        }
    }
}

#[derive(Clone, Debug, Default)]
pub struct Found {
    /// Newest first.
    pub backups: Vec<Backup>,
    /// Files that should be backups, but are damaged or edited.
    pub unusable: Vec<String>,
}

/// Reads all of them in the folder where this program keeps its files.
pub fn list() -> Result<Found> {
    list_in(&crate::state_dir()?)
}

pub fn list_in(dir: &Path) -> Result<Found> {
    let mut found = Found::default();
    for entry in fs::read_dir(dir)? {
        let path = entry?.path();
        let Some((path, prefix, at)) = path.to_str().and_then(|path| {
            let (prefix, number) = Path::new(path)
                .file_name()?
                .to_str()?
                .strip_suffix(".json")?
                .rsplit_once('-')?;
            let digits = number.len() >= 13 && number.bytes().all(|b| b.is_ascii_digit());
            Some((
                path.to_string(),
                prefix.to_string(),
                number.parse().ok().filter(|_| digits)?,
            ))
        }) else {
            continue;
        };
        match fs::read(&path).and_then(|bytes| content(&prefix, &serde_json::from_slice(&bytes)?)) {
            Ok(None) => {}
            Ok(Some(content)) => found.backups.push(Backup { path, at, content }),
            Err(_) => found.unusable.push(path),
        }
    }
    found
        .backups
        .sort_by(|a, b| (b.at, &b.path).cmp(&(a.at, &a.path)));
    found.unusable.sort();
    Ok(found)
}

/// None if it is not for this. The identity in the file is only compared with the
/// keyboard when something is written.
fn content(prefix: &str, file: &Value) -> Result<Option<Content>> {
    if prefix == LAYER {
        return Ok(Some(Content::Layer(Layer::parse(file)?)));
    }
    let id = &file["identity"];
    let lights = |page: &crate::Page| -> Result<Lights> {
        let (values, mode) = live::fields(page)?;
        Ok(Lights { values, mode })
    };
    let kind = file["kind"].as_str().unwrap_or_default();
    Ok(Some(match kind {
        "keymap_original" => Content::Keys(Box::new(saved_keys(file)?)),
        "rgb_original" => Content::Lights(lights(&live::saved_setting(file, id)?.0)?),
        "theme_original" => {
            let (page, _, picture) = live_theme::saved_theme(file, id)?;
            Content::Theme(lights(&page)?, Box::new(picture))
        }
        "debounce_original" => Content::Debounce(live_debounce::saved_debounce(file, id)?),
        // Of option-test, which already put everything back.
        "option_original" if file["setting"] == "all" => return Ok(None),
        "option_original" => Content::Option(saved_option(file)?),
        "switch_all_original" => Content::Switches(saved_switches(file, id)?),
        "via_original" => {
            let board = [&IF68, &UT472]
                .into_iter()
                .find(|board| file["keyboard"] == board.usb.name);
            let state =
                board.and_then(|board| Some(Content::Via(board, live_via::saved(board, file)?)));
            state.ok_or_else(|| Error::other("Not a usable backup"))?
        }
        kind if OTHER.contains(&kind) => return Ok(None),
        _ => return Err(Error::other("Not a backup")),
    }))
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn lists_what_can_be_used_newest_first() {
        let dir = std::env::temp_dir().join(format!("gk68-backups-{}", std::process::id()));
        fs::create_dir(&dir).unwrap();
        let layer = json!({"keys": {"Caps": "Esc"}, "macros": {"m": {"type": "secret"}}});
        let light = [1, 2, 3, 4, 5];
        let layers = vec![vec![0u16; usize::from(IF68.rows) * usize::from(IF68.cols)]; 4];
        let via = |lighting: Value| {
            json!({"kind": "via_original", "keyboard": IF68.usb.name, "protocol": 12, "firmware": 1,
                "layers": layers, "knob": null, "lighting": lighting})
        };
        let test = json!({"kind": "macro_test_original"});
        for (name, file) in [
            ("gk64-1700000000001.json", &layer),
            ("if68-1700000000003.json", &via(json!(light))),
            ("if68-1700000000002.json", &via(json!(null))),
            // Edited, so it is not used.
            ("if68-1700000000004.json", &via(json!([1, 2]))),
            (
                "keymap-1700000000005.json",
                &json!({"kind": "keymap_original"}),
            ),
            ("macro-test-1700000000006.json", &test),
            // These are something else.
            ("semitek-layer3.json", &layer),
            ("gk68-alert.json", &test),
            ("if68.lock", &test),
            ("gk64-1700000000007.json.12.partial", &layer),
        ] {
            fs::write(dir.join(name), file.to_string()).unwrap();
        }
        let found = list_in(&dir);
        fs::remove_dir_all(&dir).unwrap();
        let found = found.unwrap();
        let names = |paths: Vec<&String>| -> Vec<String> {
            paths
                .iter()
                .map(|path| path.rsplit('/').next().unwrap()[..].to_string())
                .collect()
        };
        assert_eq!(
            names(found.backups.iter().map(|b| &b.path).collect()),
            [
                "if68-1700000000003.json",
                "if68-1700000000002.json",
                "gk64-1700000000001.json"
            ]
        );
        assert_eq!(
            names(found.unusable.iter().collect()),
            ["if68-1700000000004.json", "keymap-1700000000005.json"]
        );
        assert!(found.backups[0].when().starts_with("2023-11-1"));
        let Content::Via(_, state) = &found.backups[0].content else {
            panic!()
        };
        assert_eq!(state.lighting.as_ref().unwrap().brightness, 2);
        // Debug output must not have macros.
        assert!(!format!("{found:?}").contains("secret"));
    }
}
