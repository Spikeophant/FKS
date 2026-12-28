//! Command line. The work is in the library.
use fks::if68::IF68;
use fks::snapshot::capture;
use fks::ut472::UT472;
use fks::{Device, Result, backup_path, discover, dynamic_light, hex, identity, load, save};
use fks::{
    boards, chatter, decode, diff, keymap, live, live_debounce, live_keymap, live_macro,
    live_options, live_profile, live_switch, live_theme, live_via, rgb, screen, semitek, snapshot,
    theme, via,
};
use serde_json::Value;
use std::ffi::c_int;
use std::fs;
use std::io::{self, IsTerminal, Write};
use std::process::ExitCode;
use std::time::Duration;

unsafe extern "C" {
    fn tcflush(fd: c_int, queue: c_int) -> c_int;
    fn signal(number: c_int, handler: usize) -> usize;
}

const USAGE: &str = "\
Usage: fksctl COMMAND. To change settings, use the app, fks.

Look, changes nothing:
  scan | identity | dynamic-light | chatter [SECONDS] | snapshot NEW_FILE
  if68-read | ut472-read | semitek-identity | semitek-counts

Files, needs no keyboard:
  decode FILE [--all] | diff OLD NEW | rgb FILE [CHANGES] | theme FILE [--slot 0-4]
  keymap FILE [--layer 0-3] KEY=ACTION...

Go back to a backup:
  key-restore FILE | fn-restore FILE | rgb-restore FILE | theme-restore FILE
  switch-restore FILE | debounce-restore FILE | option-restore FILE | profile-home
  if68-restore FILE | ut472-restore FILE

Test on the keyboard, these write to it:
  fn-test --write | option-test --write | profile-test --write | macro-test --write
  rgb-test NEW_FILE --write | if68-test --write | ut472-test --write
  if68-live-test --write | if68-switch-test --write | if68-erase-test --write
  semitek-light-test --write | semitek-map --write | semitek-learn --write

Add --untested to a test or restore command for a version of a keyboard that nobody tested yet";

/// Asks for typed text. False on anything else, or when time runs out.
fn confirm_typed(text: &str, seconds: u64, check: impl Fn(&str) -> bool) -> Result<bool> {
    println!("On the keyboard, type  {text}  then Enter within {seconds} seconds to keep this.");
    println!("Do nothing, or press Enter alone, to undo it.");
    // Drop anything typed before the change. 0 is stdin and TCIFLUSH on Linux.
    if unsafe { tcflush(0, 0) } != 0 {
        return Err(io::Error::last_os_error());
    }
    let (tx, rx) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        let mut line = String::new();
        let _ = tx.send(io::stdin().read_line(&mut line).map(|_| line));
    });
    match rx.recv_timeout(Duration::from_secs(seconds)) {
        Ok(line) => Ok(check(&line?)),
        Err(_) => Ok(false),
    }
}

/// For live lighting, which ends by itself and must get to the way back.
fn ignore_signals() {
    // SIGHUP, SIGINT and SIGTERM to SIG_IGN on Linux. No handler runs.
    for number in [1, 2, 15] {
        unsafe { signal(number, 1) };
    }
}

fn main() -> ExitCode {
    match run() {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("{e}");
            ExitCode::FAILURE
        }
    }
}

fn run() -> Result<()> {
    let mut args: Vec<_> = std::env::args().skip(1).collect();
    if args.iter().any(|arg| arg == "--untested") {
        args.retain(|arg| arg != "--untested");
        let command = args.first().map_or("", String::as_str);
        if !command.ends_with("-test") && !command.ends_with("-restore") {
            return Err(io::Error::other(
                "--untested is only for the test and restore commands",
            ));
        }
        boards::allow_untested();
    }

    if let [cmd] = args.as_slice()
        && ["help", "--help", "-h"].contains(&cmd.as_str())
    {
        println!("{USAGE}");
        return Ok(());
    }
    fks::move_old_folders()?;
    match args.as_slice() {
        [cmd] if cmd == "scan" => {
            let (node, _) = discover()?;
            println!("GK68 interface {} {node}", fks::GK68.interface);
        }
        [cmd, flag] if cmd == "if68-test" && flag == "--write" => {
            let path = backup_path("if68")?;
            let mut dev = via::Device::open(&IF68)?;
            let keep = |v: &Value| {
                save(&path, v)?;
                println!("Undo with  fksctl if68-restore {path}");
                Ok(())
            };
            live_via::test(&mut dev, &IF68, keep, std::thread::sleep, &mut io::stdout())?;
            println!("IF68 write test passed. Everything is as it was.");
        }
        [cmd, flag] if cmd == "if68-live-test" && flag == "--write" => {
            println!("Press Fn+P now and watch. This replaces all GIFs on the screen.");
            screen::live_test(&mut io::stdout())?;
            println!("Did it count from 1 to 20 without white or broken parts? It now repeats.");
        }
        [cmd, flag] if cmd == "if68-switch-test" && flag == "--write" => {
            println!("Press Fn+P now and watch. This replaces all GIFs on the screen.");
            screen::switch_test(&mut io::stdout())?;
            println!("Did it go 1 2 1 2 1 2 1 2, and was there a download page in between?");
        }
        [cmd, flag] if cmd == "if68-erase-test" && flag == "--write" => {
            println!("Press Fn+P now and watch. This replaces all GIFs on the screen.");
            screen::erase_test(&mut io::stdout())?;
            println!("Did it go 1 2 3 2 4 2 5, and was the 2 whole each time?");
        }
        [cmd, path] if cmd == "if68-restore" => {
            let file = serde_json::from_slice(&fs::read(path)?)?;
            let mut dev = via::Device::open(&IF68)?;
            live_via::restore(
                &mut dev,
                &IF68,
                &file,
                std::thread::sleep,
                &mut io::stdout(),
            )?;
        }
        [cmd] if cmd == "if68-read" => {
            let mut dev = via::Device::open(&IF68)?;
            print!("{}", via::render(&via::read(&mut dev, &IF68)?, &IF68));
        }
        [cmd, flag] if cmd == "ut472-test" && flag == "--write" => {
            let path = backup_path("ut472")?;
            let mut dev = via::Device::open(&UT472)?;
            ignore_signals();
            let keep = |v: &Value| {
                save(&path, v)?;
                println!("Undo with  fksctl ut472-restore {path}");
                Ok(())
            };
            live_via::test(
                &mut dev,
                &UT472,
                keep,
                std::thread::sleep,
                &mut io::stdout(),
            )?;
            println!("UT47.2 write test passed. Everything is as it was.");
        }
        [cmd, path] if cmd == "ut472-restore" => {
            let file = serde_json::from_slice(&fs::read(path)?)?;
            let mut dev = via::Device::open(&UT472)?;
            ignore_signals();
            live_via::restore(
                &mut dev,
                &UT472,
                &file,
                std::thread::sleep,
                &mut io::stdout(),
            )?;
        }
        [cmd] if cmd == "ut472-read" => {
            let mut dev = via::Device::open(&UT472)?;
            print!("{}", via::render(&via::read(&mut dev, &UT472)?, &UT472));
        }
        [cmd] if cmd == "semitek-counts" => {
            let counts = semitek::counts::read(&mut semitek::Device::open()?)?;
            let total: u64 = counts.iter().copied().map(u64::from).sum();
            println!(
                "{total} presses on {} keys",
                counts.iter().filter(|c| **c != 0).count()
            );
            for (number, _) in counts
                .iter()
                .enumerate()
                .filter(|(n, c)| **c != 0 && !semitek::keys::numbered().any(|(key, _)| key == *n))
            {
                println!("Key {number} has presses but is not in our table");
            }
            for (number, key) in semitek::keys::numbered().filter(|(n, _)| counts[*n] == 0) {
                println!("Key {number}, {}, has none", decode::binding(key));
            }
        }
        [cmd] if cmd == "semitek-identity" => {
            print!(
                "{}",
                semitek::render(&semitek::identify(&mut semitek::Device::open()?)?)
            );
        }
        [cmd, flag]
            if ["semitek-light-test", "semitek-map", "semitek-learn"].contains(&cmd.as_str())
                && flag == "--write" =>
        {
            let mut dev = semitek::Device::open()?;
            ignore_signals();
            if cmd == "semitek-map" {
                semitek::map::find(&mut dev, std::thread::sleep, &mut io::stdout())?;
            } else if cmd == "semitek-learn" {
                semitek::learn::learn(&mut dev, std::thread::sleep, &mut io::stdout())?;
            } else {
                semitek::light::test(&mut dev, std::thread::sleep, &mut io::stdout())?;
            }
        }
        [cmd] if cmd == "identity" => {
            println!(
                "{}",
                identity(Device::open(&discover()?)?.query([0x8f, 0, 0, 0, 0])?)?
            );
        }
        [cmd, rest @ ..] if cmd == "chatter" && rest.len() <= 1 => {
            let seconds = match rest {
                [text] => text.parse().ok().filter(|n| (1..=3600).contains(n)),
                _ => Some(60),
            }
            .ok_or_else(|| io::Error::other("chatter takes 1 to 3600 seconds"))?;
            println!("Listening for {seconds} seconds. Type normally, but no passwords.");
            print!(
                "{}",
                chatter::run(&discover()?.1, Duration::from_secs(seconds))?
            );
        }
        [cmd] if cmd == "dynamic-light" => {
            let dev = Device::open(&discover()?)?;
            identity(dev.query([0x8f, 0, 0, 0, 0])?)?;
            let page = dev.query([0x94, 0, 0, 0, 0])?;
            println!("{}\nDynamic light: {}", hex(&page), dynamic_light(&page)?);
        }
        [cmd, path, rest @ ..] if cmd == "decode" && (rest.is_empty() || rest == ["--all"]) => {
            let snapshot = load(path)?;
            io::stdout().write_all(decode::render(&snapshot, !rest.is_empty()).as_bytes())?;
        }
        [cmd, old, new] if cmd == "diff" => {
            let text = diff::render(&load(old)?, &load(new)?);
            io::stdout().write_all(text.as_bytes())?;
        }
        [cmd, path, rest @ ..] if cmd == "rgb" => {
            let text = rgb::preview(&load(path)?, rest)?;
            io::stdout().write_all(text.as_bytes())?;
        }
        [cmd, path, rest @ ..] if cmd == "keymap" => {
            print!("{}", keymap::preview(&load(path)?, rest)?);
        }
        [cmd, path] if cmd == "key-restore" => {
            let file = serde_json::from_slice(&fs::read(path)?)?;
            let mut dev = Device::open(&discover()?)?;
            live_keymap::key_restore(&mut dev, &file, std::thread::sleep, &mut io::stdout())?;
        }
        [cmd, path] if cmd == "fn-restore" => {
            let file = serde_json::from_slice(&fs::read(path)?)?;
            let mut dev = Device::open(&discover()?)?;
            live_keymap::fn_restore(&mut dev, &file, std::thread::sleep, &mut io::stdout())?;
        }
        [cmd, flag] if cmd == "fn-test" && flag == "--write" => {
            let path = backup_path("keymap")?;
            let mut dev = Device::open(&discover()?)?;
            let keep = |v: &Value| {
                save(&path, v)?;
                println!("Saved all keymaps in {path}");
                Ok(())
            };
            live_keymap::fn_test(&mut dev, keep, std::thread::sleep, &mut io::stdout())?;
            println!("Fn write test passed. All keymaps are as they were.");
        }
        [cmd, path, rest @ ..] if cmd == "theme" && matches!(rest.len(), 0 | 2) => {
            let slot = match rest {
                [flag, slot] if flag == "--slot" => theme::parse_slot(slot)?,
                [] => 4,
                _ => return Err(io::Error::other("Usage: fksctl theme FILE [--slot 0-4]")),
            };
            let theme = theme::Theme::parse(&serde_json::from_slice(&fs::read(path)?)?)?;
            let ansi = io::stdout().is_terminal() && std::env::var_os("NO_COLOR").is_none();
            io::stdout().write_all(theme::preview(&theme, slot, ansi).as_bytes())?;
        }
        [cmd, path, flag] if cmd == "rgb-test" && flag == "--write" => {
            let mut dev = Device::open(&discover()?)?;
            let save = |v: &Value| save(path, v);
            live::rgb_test(&mut dev, save, std::thread::sleep, &mut io::stdout())?;
            println!("RGB write test passed. Original saved in {path}");
        }
        [cmd, path] if cmd == "switch-restore" => {
            let file = serde_json::from_slice(&fs::read(path)?)?;
            if !io::stdin().is_terminal() {
                return Err(io::Error::other("switch-restore must run in a terminal"));
            }
            let mut dev = Device::open(&discover()?)?;
            ignore_signals();
            let phrase = live_switch::PHRASE;
            live_switch::switches_restore(
                &mut dev,
                &file,
                || confirm_typed(phrase, 60, live_switch::confirms_phrase),
                std::thread::sleep,
                &mut io::stdout(),
            )?;
        }
        [cmd, path] if cmd == "debounce-restore" => {
            let file = serde_json::from_slice(&fs::read(path)?)?;
            let mut dev = Device::open(&discover()?)?;
            live_debounce::debounce_restore(
                &mut dev,
                &file,
                std::thread::sleep,
                &mut io::stdout(),
            )?;
        }
        [cmd, flag] if cmd == "macro-test" && flag == "--write" => {
            let path = backup_path("macro-test")?;
            let mut dev = Device::open(&discover()?)?;
            let keep = |v: &Value| {
                save(&path, v)?;
                println!("Saved the unused slot in {path}");
                Ok(())
            };
            live_macro::macro_test(&mut dev, keep, std::thread::sleep, &mut io::stdout())?;
            println!("Macro write test passed.");
        }
        [cmd, flag] if cmd == "profile-test" && flag == "--write" => {
            let path = backup_path("profile-test")?;
            let mut dev = Device::open(&discover()?)?;
            let keep = |v: &Value| {
                save(&path, v)?;
                println!("Saved the current settings in {path}");
                Ok(())
            };
            live_profile::profile_test(&mut dev, keep, std::thread::sleep, &mut io::stdout())?;
            println!("Profile test passed. Profile 1 is back and everything is as it was.");
        }
        [cmd] if cmd == "profile-home" => {
            let mut dev = Device::open(&discover()?)?;
            live_profile::profile_home(&mut dev, std::thread::sleep, &mut io::stdout())?;
        }
        [cmd, path] if cmd == "option-restore" => {
            let file = serde_json::from_slice(&fs::read(path)?)?;
            let mut dev = Device::open(&discover()?)?;
            live_options::option_restore(&mut dev, &file, std::thread::sleep, &mut io::stdout())?;
        }
        [cmd, flag] if cmd == "option-test" && flag == "--write" => {
            let path = backup_path("option")?;
            let mut dev = Device::open(&discover()?)?;
            let keep = |v: &Value| {
                save(&path, v)?;
                println!("Saved the current settings in {path}");
                Ok(())
            };
            live_options::option_test(&mut dev, keep, std::thread::sleep, &mut io::stdout())?;
            println!("All four settings can be written. Everything is as it was.");
        }
        [cmd, path] if cmd == "theme-restore" => {
            let file = serde_json::from_slice(&fs::read(path)?)?;
            let mut dev = Device::open(&discover()?)?;
            live_theme::theme_restore(&mut dev, &file, std::thread::sleep, &mut io::stdout())?;
        }
        [cmd, path] if cmd == "rgb-restore" => {
            let file = serde_json::from_slice(&fs::read(path)?)?;
            let mut dev = Device::open(&discover()?)?;
            live::rgb_restore(&mut dev, &file, std::thread::sleep, &mut io::stdout())?;
        }
        [cmd, path] if cmd == "snapshot" => {
            let dev = Device::open(&discover()?)?;
            let data = capture(|h| dev.query(h))?;
            snapshot::Snapshot::parse(&data)?;
            save(path, &data)?;
            println!("Saved partial snapshot to {path}");
        }
        _ => return Err(io::Error::other(USAGE)),
    }
    Ok(())
}
