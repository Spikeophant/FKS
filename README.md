# GK68 · Linux keyboard configurator

Configure four wired USB keyboards from a Linux desktop app or the command line.
Use the IF68 screen as a system monitor, turn the GK64 into an audio spectrum
display, or let the GK68 light up for messages from specific apps. These features
work with the tested firmware. No firmware flash is required.

## Keyboard support

| Keyboard and USB ID | What you can configure | What the Linux tools add |
| --- | --- | --- |
| [Skyloong GK68 HE](#skyloong-gk68-he) · `3151:5030` | Profile keys, Windows and Mac Fn maps, per-key RGB, switch type, debounce, polling and sleep | Green message alerts with automatic lighting recovery, key chatter detection and offline snapshot comparisons |
| [Semitek GK64](#semitek-gk64) · `1ea7:0907` | Save keys, Fn combos, macros and a theme on layer 3 | Music spectrum, notification ripples, a green Escape key for pending messages and per-key press counts |
| [Yunzii IF68](#yunzii-if68) · `36b0:30ee` | VIA keys, knob actions, lighting and screen clock | A live clock, CPU and RAM graphs, and desktop notifications on the GIF page |
| [Keyhive UT47.2](#keyhive-ut472) · `a103:0472` | Four key layers and RGB lighting on VIA 9 | A visual editor for the older keycodes, with a typing check and undo for base-layer edits |

**Check the variant before writing.** The GK68 HE is model 2967, USB revision
`0405`. The tested Semitek GK64 is model `656801801`, firmware `90206410`.
A matching product name or USB ID alone is insufficient. Other GK6X variants
and the stock Keychron K6 are outside the supported set.

Use **`gk68-gui`** to edit a layout and for live features, and **`gk68`** to
inspect a board or script supported settings. Live features work while the app
runs, also with its window closed. Saved settings such as the GK64 layer 3
keymap work after the app exits.

## Quick start

Use a current stable Rust toolchain and the hidapi hidraw library
(`libhidapi-hidraw.so.0`, in the package `hidapi` on Fedora and Arch, and
`libhidapi-hidraw0` on Debian and Ubuntu). Live operations require the matching wired keyboard.
Message features need a desktop that shows notifications over D-Bus.

```fish
cargo build --workspace --locked
```

For commands below, `gk68` can be run from `target/debug/` after the workspace
build. To install both programs under `~/.local/bin`, run

```fish
cargo install --locked --path . --root ~/.local
cargo install --locked --path gui --root ~/.local
```

Linux lets only administrators open these keyboards at first. The app notices that and
offers to add [one udev rule file](70-gk68-keyboards.rules) with your system's password
dialog. It gives access to whoever is logged in at the computer, which needs logind or
elogind. Without those, the app writes the rule for your user account instead. The app
also shows the commands for a terminal. From a checkout, these do the same.

```fish
sudo install -m 0644 70-gk68-keyboards.rules /etc/udev/rules.d/70-gk68-keyboards.rules
sudo udevadm control --reload
sudo udevadm trigger --action=change --subsystem-match=hidraw
```

This file replaces the earlier `70-gk68.rules`, `70-if68.rules`, `70-semitek.rules` and
`70-ut472.rules`, which can be deleted. On NixOS, add the file with
`services.udev.packages`, since `extraRules` come too late for `uaccess`.

Before the first change to each keyboard model, the app says what can go wrong and asks.

### Keyboards that are not supported

If a keyboard is missing, or looks like a supported one with another USB ID or name, the app
offers **Report a keyboard**. The report has the USB IDs, names, revision, interfaces and HID
descriptors that Linux lists. Serial numbers, keys and macros are left out. The app shows all of
it, then opens a [GitHub form](.github/ISSUE_TEMPLATE/keyboard.yml) in the browser, where you
add the model and submit it yourself. You can also copy the text.

If its interface matches a supported family exactly, you can let the app ask it for its model
and firmware numbers. That is optional and untested on such a keyboard, and the app says so
first. An answer does not turn on any settings.

### Add another version

Makers sell the same keyboard under other names, USB IDs or firmware versions. If yours works
like a supported one, it needs only an entry in [keyboards.json](keyboards.json):

1. Copy the entry of the keyboard it is like. Take `vendor`, `id` and `product` from the report.
   For `gk68` and `gk64`, also set `model` and `firmware`, which the report has if you let the
   app ask, or the error message when the app reads it. Set `tested` to `false`.
2. Run `cargo test --workspace --locked`. The test for `70-gk68-keyboards.rules` fails if the
   USB ID or name is new. Add the same line there, and install the file.
3. Start the app. It shows the keyboard and refuses every change. Check that all keys and
   settings are right, and open a pull request with the entry. This much is safe to merge.
4. If you accept the risk, run the tests below, with another keyboard at hand. They save what
   they change and put it back. A test can still go wrong in a way that nobody has seen yet.
5. Once they pass, set `tested` to `true` in a pull request with their output. Leave out saved
   files, which can hold macros. Everything in the app then works on this version.

| `like` | Tests |
| --- | --- |
| `gk68` | `gk68 rgb-test NEW_FILE --write --untested`, then `fn-test`, `option-test` and `profile-test` with the same two flags |
| `if68`, `ut472` | `gk68 if68-test --write --untested` or `gk68 ut472-test --write --untested` |
| `if68-screen` | `gk68 if68-live-test --write --untested`. It replaces the GIFs on the screen, and there is no backup of them |
| `gk64` | `gk68 semitek-light-test --write --untested`. It covers only the temporary layer. The first save to layer 3 cannot be tried with a way back |

`--untested` works only with the test and restore commands. A keyboard with other keys, or one
that is like none of these, needs code. Send a report instead.

Close other configurators before live operations. Keep the keyboard connected
and the process running until verification or undo finishes. Avoid typing on
the board during writes except when prompted to confirm typing.
Browser configurators do not share the device locks used by these tools.

Launch `gk68-gui` (or `target/debug/gk68-gui` from the checkout). If several
boards are connected, the window shows one and lists the others. For a
read-only first check, run the command for your board.

| Board | Inspect |
| --- | --- |
| GK68 HE | `gk68 identity` |
| GK64 | `gk68 semitek-identity` |
| IF68 | `gk68 if68-read` |
| UT47.2 | `gk68 ut472-read` |

Closing the window keeps the app in the tray. Click the icon, or start the app
again, to bring the window back. To end it, use Quit in the tray menu or at the
top of the window. On desktops without a tray, such as GNOME without an
extension, closing the window quits unless a live feature is on. Then the app
keeps running, and starting it again brings the window back. While the window is
closed, only live features use the keyboards. A change that waits for a typed confirmation
is undone before the window closes or the app quits.

**Backups** at the top of the window lists what earlier changes to this keyboard saved in
`~/.local/state/gk68`. It shows what going back to one would change. Going back is a change
like any other. It saves what is there now, is checked, and can be undone. If it changes
keys you type with, it asks for the typed confirmation. It cannot bring back what has no
backup, such as the GIFs of the IF68, or the GK64 lighting. Backups of the GK64 contain its
macros as plain text.

The GUI includes CyberPastel. To add [GMK Metropolis](themes/gmk-metropolis.json),
run the following from the checkout and restart the GUI.

```fish
install -Dm 0644 themes/gmk-metropolis.json ~/.config/gk68/themes/gmk-metropolis.json
```

## Live features

Open **Live features** at the top of the window. It shows those of the keyboards that
are plugged in. Everything is off at first.
Each feature says what it does to the keyboard and asks once before it starts. The
app remembers the choices in `~/.config/gk68/live.json` and starts them again with it.

| Keyboard | Feature | What it does to the keyboard |
| --- | --- | --- |
| IF68 | A page with a clock, CPU and RAM graphs and the newest message, on Fn+P | **Replaces all GIFs** on the screen without a backup and keeps writing |
| GK64 | A theme, ripples for messages, green Escape while one is unread, optional music spectrum, optional [layer file](layers/gk64-example.json) | Stores nothing. Saved layers do not work meanwhile |
| GK68 HE | All keys green while a message is unread | Two stored writes for each alert, at least 30 seconds apart |

The app switches the GK64 and GK68 by itself. The IF68 only changes pages from its own
keys, so the app tells you what to press after you turn a page on. If you moved those
keys, it names the ones your keyboard has now. The live page is in every GIF slot. Uploads
to the picture page, as `if68-picture-test` does, can damage the other pictures. Turning
to a damaged one can hang the screen on white, where Fn combos no longer help. Unplug the
keyboard and plug it in again. If it stays stuck, leave it unplugged for 10 seconds with
the battery switched off.

**No app gets through until you choose it.** Apps that send a notification while the
page is open are listed there, or add one by name. The IF68 and GK64 can also take
all apps. The GK68 only takes named ones. Message text is never logged. A message
goes away when it is dismissed, closed by its app or after 15 minutes.

- Messages are seen if the app sends them through `org.freedesktop.Notifications`.
  Some GNOME apps use another way and are not seen.
- The music spectrum needs `parec` from PulseAudio's tools. It also works with
  PipeWire. It listens to what the computer plays, never to a microphone.
- On the GK68, lighting you change during an alert stays. If the app was killed during an
  alert, its next start with alerts on puts the old lighting back from
  `~/.local/state/gk68/gk68-alert.json`.
- Wear of the memory in the IF68 and GK68 is unknown.
- If the IF68 screen hangs, unplug USB and switch the battery off for 10 seconds.
- Emoji on the IF68 need a font with emoji in one color, such as Noto Emoji.

**Known issue:** the IF68's key lighting may stop animating while the live page runs. In a
wired test, the configured effect resumed after the page stopped.

These features replace the program `gk68-notify`. If you installed its services, turn
them off first, or they keep the keyboard for themselves:

```fish
systemctl --user disable --now gk68-notify gk68-lights
```

## Skyloong GK68 HE

### Inspect and preview

```fish
gk68 scan
gk68 identity
gk68 dynamic-light
mkdir -p -m 700 backups
gk68 snapshot backups/next.json
gk68 decode backups/next.json
gk68 decode backups/next.json --all
gk68 diff backups/before.json backups/after.json
```

Snapshots contain private device data. Keep them outside git. They cover only
part of the keyboard state and are not restore files. The decoder supports both
the original unversioned format and schema 2. It omits macro payloads, including
from diffs. Identical reads alone do not establish that a setting can be restored.

These previews work offline and send nothing to the keyboard.

```fish
gk68 rgb backups/next.json --mode steady --color 7850DC --brightness 3
gk68 keymap backups/next.json caps=esc
gk68 theme themes/cyberpastel.json
gk68 theme themes/cyberpastel.json --slot 4
```

### Configure and recover

The CLI
examples below write to the keyboard. Setters save recovery data under
`$XDG_STATE_HOME/gk68` or `~/.local/state/gk68` and print the corresponding
restore command where applicable. Use the file printed by the setter.

| Task | Command | Recovery |
| --- | --- | --- |
| Main lighting | `gk68 rgb-set --mode steady --color 7850DC --brightness 3` | `gk68 rgb-restore FILE` |
| Per-key theme | `gk68 theme-set themes/cyberpastel.json` | `gk68 theme-restore FILE` |
| Active profile keys | `gk68 key-set caps=esc` | `gk68 key-restore FILE` |
| Windows Fn map | `gk68 fn-set up=pageup` | `gk68 fn-restore FILE` |
| Mac Fn map | `gk68 fn-set --mac up=pageup` | `gk68 fn-restore FILE` |
| Active profile | `gk68 profile-set 2` | `gk68 profile-set 1` if 1 was active |
| Switch type (all keys) | `gk68 switch-all mechanical` or `gk68 switch-all magnetic` | Reapply the previous uniform type with `switch-all` |
| Debounce | `gk68 debounce-set 5` | `gk68 debounce-restore FILE` |
| Other settings | `gk68 option-set polling 4000` | `gk68 option-restore FILE` |

Avoid changing a mixed switch table. The CLI cannot reconstruct it.
The retired single-key `switch-set` affected unrelated keys, and
`switch-restore` only accepts that older command’s backup.

GK68 keymaps are per profile. The CLI changes keys on the active profile only.
Enter and Fn are locked. Fn maps, lighting and settings are shared across
profiles. Changes that could interrupt typing may ask you to type a phrase
to keep them. Follow the prompt and leave the process running for automatic
undo if confirmation fails.

Lighting accepts `--mode`, `--color`, `--raw-color`, `--brightness`,
`--speed`, `--option` and `--dazzle` where supported by the mode. Brightness
and speed use levels 0–4. Themes write picture slot 4 and accept
`--brightness 1-4`.

`option-set` accepts the following names and values.

| Name | Values |
| --- | --- |
| `polling` | `125`, `250`, `500`, `1000`, `2000`, `4000`, `8000` |
| `os` | `windows`, `mac` |
| `wasd-swap` | `on`, `off` |
| `sleep-bluetooth`, `sleep-wireless`, `deep-sleep-bluetooth` | 1–1080 minutes, subject to timer ordering |

### Diagnostics

`gk68 chatter 120` observes fast repeated key presses for 120 seconds. It
requires access to Linux input events. Do not type passwords while it runs.

The following tests write to the keyboard and attempt to restore the original
state. Run them yourself with other configurators closed.

```fish
gk68 fn-test --write
gk68 option-test --write
gk68 profile-test --write
gk68 rgb-test backups/rgb-original.json --write
```

The profile test switches to profile 2 and returns to profile 1. If interrupted,
`gk68 profile-home` returns to profile 1. The RGB test requires lighting on.
The board ignored macro writes, so GK68 macro editing is unsupported.
`macro-test` is not a general macro editor.

`rgb-paint cyberpastel --write` and `rgb-paint dazzle --write` replace saved
colors across color-capable effects. Only the currently displayed effect can
be backed up. Use these only if you can lose the other saved colors.

## Semitek GK64

### Saved layer and key counts

Use `gk68 semitek-counts` or the GUI to see how often each key was pressed.
In the GUI, save a theme, keys, Fn combos and macros to layer 3. Fn+R
toggles that layer. The base layer stays untouched.

**Saving replaces the affected layer 3 data.** There is no known way to
read the previous contents. The GUI and `semitek-keys`, `semitek-fn` and
`semitek-layer` remember their writes in
`~/.local/state/gk68/semitek-layer3.json`. This local record can be stale
after using another configurator or connecting a different GK64. It contains
plaintext macros. Keep it private. Put your own layer files in
`~/.config/gk68/layers`.

## Yunzii IF68

With the IF68 plugged in, use the window to edit keys, the knob and lighting over VIA.
The GUI saves the previous state, verifies the result and undoes mismatches.
Typing-layer changes require a typed confirmation. Enter and Fn remain locked.
Close VIA in the browser first.

```fish
gk68 if68-read
```

For a live write check and recovery, use `gk68 if68-test --write` and
`gk68 if68-restore FILE`. The test makes small changes and attempts to undo
them. `gk68 if68-clock --write` sets the screen clock to the computer's local
time. `gk68 if68-screen-open --write` opens the screen's USB interface and
lists what appears. The vendor tool has no known close request.

### Screen experiments

These commands replace screen content without a backup. They are intended for
manual hardware testing.

```fish
gk68 if68-picture-test --write
gk68 if68-live-test --write
gk68 if68-switch-test --write
gk68 if68-erase-test --write
```

The live test sends a counter while the GIF plays. The switch and erase tests
exercise switching between two pages and replacing one while the other shows.
See [PROTOCOL.md](PROTOCOL.md) for the observed limits.

## Keyhive UT47.2

Use the GUI to edit the Base, Right, Left and Tab layers and adjust lighting
brightness, effect and color. Shift/Enter and both layer keys stay locked.
The firmware uses older VIA keycodes and does not store animation speed.
Lighting changes worked in wired tests. Persistence after reconnecting
remains unverified.

`gk68 ut472-read` inspects the layout. For a hardware check,
`gk68 ut472-test --write` makes temporary changes and attempts to undo them.
Use `gk68 ut472-restore FILE` with the backup it prints.

## Python reference

`gk68.py` independently checks the original GK68 interface and exports its
smaller, unversioned capture. It has no configuration setters.

```fish
python3 gk68.py scan
python3 gk68.py identity
python3 gk68.py snapshot backups/python.json
```

## Safety boundaries

- The tools target the exact supported interfaces and verify device identity.
  Keep raw sending private to the library.
- No firmware flashing, bootloader, reset, pairing, calibration, unknown-opcode
  probing or replay of vendor initialization.
- GK68 macro slots end at 31. Higher slots are picture storage. Keep macro
  payloads and recovery files private.
- Restore coverage varies by setting. Never use a snapshot as hardware command
  bytes or assume a successful read proves recovery.

## Contributing

See the [hardware test record](HANDOFF.md) for verified behavior and open
questions. Read the [protocol notes](PROTOCOL.md) before interpreting fields
or changing transport code. The Rust library owns all keyboard I/O for the
CLI and GUI. [Agent instructions](AGENTS.md) cover live test authorization.

### Offline verification

```fish
cargo test --workspace --locked
cargo fmt --all --check
cargo clippy --workspace --locked --all-targets -- -D warnings
```

These checks do not exercise live hardware. Run live tests separately.

## License

[MIT](LICENSE).
