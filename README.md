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
| [Yunzii IF68](#yunzii-if68) · `36b0:30ee` | VIA keys, knob actions, lighting and screen clock | A live clock, CPU and RAM graphs, and desktop notifications on the GIF page, or a message on the picture page |
| [Keyhive UT47.2](#keyhive-ut472) · `a103:0472` | Four key layers and RGB lighting on VIA 9 | A visual editor for the older keycodes, with a typing check and undo for base-layer edits |

**Check the variant before writing.** The GK68 HE is model 2967, USB revision
`0405`. The tested Semitek GK64 is model `656801801`, firmware `90206410`.
A matching product name or USB ID alone is insufficient. Other GK6X variants
and the stock Keychron K6 are outside the supported set.

Use **`gk68-gui`** to edit a layout, **`gk68`** to inspect a board or script
supported settings, and **`gk68-notify`** for features that follow desktop
events or audio. Live features need a running process. Saved settings such as
the GK64 layer 3 keymap work after the app exits.

## Quick start

On Fedora, use a current stable Rust toolchain and the hidapi hidraw library
(`libhidapi-hidraw.so.0`). Live operations require the matching wired keyboard.
The notification watcher also needs `busctl` and a desktop notification bus.

```fish
cargo build --workspace --locked
```

For commands below, `gk68` and `gk68-notify` can be run from `target/debug/`
after the workspace build. To install all three under `~/.local/bin`, run

```fish
cargo install --locked --path . --root ~/.local
cargo install --locked --path gui --root ~/.local
cargo install --locked --path notify --root ~/.local
```

Run only the install lines for your boards, reload the rules, then reconnect USB.
The IF68 rule also covers its separate screen interface.

```fish
sudo install -m 0644 70-gk68.rules /etc/udev/rules.d/70-gk68.rules
sudo install -m 0644 70-if68.rules /etc/udev/rules.d/70-if68.rules
sudo install -m 0644 70-semitek.rules /etc/udev/rules.d/70-semitek.rules
sudo install -m 0644 70-ut472.rules /etc/udev/rules.d/70-ut472.rules
sudo udevadm control --reload-rules
```

Close other configurators before live operations. Keep the keyboard connected
and the process running until verification or undo finishes. Avoid typing on
the board during writes except when prompted to confirm typing.
Browser configurators do not share the device locks used by these tools.

Launch `gk68-gui` (or `target/debug/gk68-gui` from the checkout). If several
boards are connected, the window shows one and lists the others. For a
read-only first check, run the command for your board.

| Board | Inspect | udev rule |
| --- | --- | --- |
| GK68 HE | `gk68 identity` | `70-gk68.rules` |
| GK64 | `gk68 semitek-identity` | `70-semitek.rules` |
| IF68 | `gk68 if68-read` | `70-if68.rules` |
| UT47.2 | `gk68 ut472-read` | `70-ut472.rules` |

Closing the window keeps the app in the tray. Click the icon, or start the app
again, to bring the window back. To end it, use Quit in the tray menu or at the
top of the window. On desktops without a tray, such as GNOME without an
extension, closing the window quits. While the window is closed, the app leaves
the keyboards to other programs. A change that waits for a typed confirmation
is undone before the window closes or the app quits.

The GUI includes CyberPastel. To add [GMK Metropolis](themes/gmk-metropolis.json),
run the following from the checkout and restart the GUI.

```fish
install -Dm 0644 themes/gmk-metropolis.json ~/.config/gk68/themes/gmk-metropolis.json
```

## Skyloong GK68 HE

### Message alerts

Use `names` to find the app names, then stop it and substitute those names
in `alert`. Both `alert-test` and `alert` write stored lighting settings.

```fish
gk68-notify names
gk68-notify alert-test --write
gk68-notify alert 'Example' 'Another app'
```

The test lasts five seconds. An alert stays green until the last matching
notification closes or expires after 15 minutes. Lighting that was off stays
off. Manual lighting changes during an alert take precedence. After an
interruption, the next start uses `~/.local/state/gk68/gk68-alert.json`
to recover the previous lighting.

This firmware ignored live RGB commands. Each alert uses two stored writes,
so alerts start at least 30 seconds apart. Flash wear is unknown.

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

### Live lighting and temporary keymaps

```fish
gk68-notify lights
gk68-notify lights themes/gmk-metropolis.json --keys layers/gk64-example.json --music
```

Run one example at a time. The first uses CyberPastel. Each desktop message
sends a ripple across the keys and Escape stays green until all messages are
dismissed. The effect ignores message text. With `--music`, the keys show
the audio output spectrum and return to the theme after three seconds of
silence. Install `pulseaudio-utils` for `parec`, which monitors playback.

Live lighting uses the driver layer. While active, it bypasses saved layer
mappings. Use `--keys` with a [layer file](layers/gk64-example.json) for
temporary keys, Fn combos and macros. Stop with Ctrl+C to return to the
base layer and saved lighting.

The included user service starts the default theme at login.

```fish
install -Dm 0644 gk68-lights.service ~/.config/systemd/user/gk68-lights.service
systemctl --user daemon-reload
systemctl --user enable --now gk68-lights
```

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

### Screen content and notifications

Press **Fn+P** for the dashboard or **Fn+O** for picture messages.
The screen returns to its previous page after an upload. Try both layouts
offline first. These commands create new 200 × 480 PPM files.

```fish
gk68-notify preview message.ppm 'Example' 'Build finished' 'All checks passed'
gk68-notify preview-page page.ppm 'Example' 'Build finished' 'All checks passed'
```

**Uploads overwrite screen content without a backup.** Writing picture 1
has also turned other slots white. If the display hangs, unplug USB and
switch the battery off for 10 seconds.

| Command | Result |
| --- | --- |
| `gk68-notify names` | List app names as notifications arrive. Stop with Ctrl+C. |
| `gk68-notify page` | Replace GIFs with a clock, CPU and RAM graphs, and the latest notification. |
| `gk68-notify watch` | Forward desktop notifications to the first picture. |
| `gk68-notify send 'Example' 'Build finished' 'All checks passed'` | Replace the first picture with a single message. |

By default `page` and `watch` forward **all apps**, so private messages can
appear on the screen. To filter them, supply the names reported by `names`,
for example `gk68-notify page 'Example'`. Message text is never logged.

The dashboard removes a message when dismissed, closed by its app or after
15 minutes. The previous open message then reappears. Only one `page` or
`watch` process can run at a time. The dashboard yields to the CLI and GUI.

To start the live page at login, install the user service. For `watch` instead,
change its `ExecStart` to `%h/.local/bin/gk68-notify watch` in a user service
override.

```fish
install -Dm 0644 gk68-notify.service ~/.config/systemd/user/gk68-notify.service
systemctl --user daemon-reload
systemctl --user enable --now gk68-notify
```

Emoji rendering requires a monochrome emoji font. Allow an in-progress
upload to finish when stopping the service.

**Known issue:** the IF68's key lighting may stop animating while the live
page runs. In a wired test, the configured effect resumed after the page stopped.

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
