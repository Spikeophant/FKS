# Hardware test record

Use the [user guide](README.md) for setup and the [protocol reference](PROTOCOL.md)
for packet formats. These results apply to the listed hardware. A matching
readback verifies stored bytes. Physical behavior, persistence after a USB
reconnect and persistence after full power loss need separate checks.

Before a live test, follow [the hardware rules](AGENTS.md). Record the model,
firmware, test date, change, recovery result and any unverified assumptions.
Keep captures, message content, macro data and recovery files out of issues
and pull requests.

## Skyloong GK68 HE

- **2026-12-23** — A single-key switch-type write affected unrelated slots.
  The full-table write removed the unexpected values. Use only the full-table
  path. Chatter improved with mechanical type and debounce 10, but the test
  did not isolate the contribution of switch type.
- **2026-12-24** — Profile, option and Fn tests passed. An inactive-layer
  key write can copy the active map over the destination. Keep key writes on
  the active profile and check it before every frame. Three macro attempts
  had no effect. Macro work remains paused.
- **2026-12-25** — The board ignored live RGB frames. The desktop alert
  worked by changing and restoring the stored effect. Writes are serialized
  through `gk68.lock`. The endurance of that storage is unknown.

## Semitek GK64

Model `656801801`, firmware `90206410`, version 1.05, tested 2026-12-25.

- **Driver layer** — Escape alone lit during the first test. The measured
  rate was 10.8 full frames/s or 56 single-key updates/s. All 64 lights were
  mapped. The theme preview, notification ripple, pending indicator,
  temporary keys, Fn combos, macro playback and audio spectrum worked.
  The service yielded to `semitek-identity` and shut down cleanly.
- **Layer 3** — The saved theme survived a USB reconnect. Caps Lock sent
  Escape on layer 3 and retained its original mapping on the base layer.
  Fn combos and both example macros worked. GUI Apply, typing confirmation
  and Undo were exercised.
- **Recovery limits** — The local record is invalidated before erasing and
  stays empty if recovery also fails. It cannot distinguish two GK64s or
  detect changes made by other tools. There is no verified hardware readback
  for saved layers.
- **Open checks** — Reconnection and sleep during live lighting, startup
  behavior and multi-hour operation remain unverified.

## Yunzii IF68

On 2026-12-24, `if68-test --write` changed and restored lighting, a key and
the knob. The test stored unchanged lighting, so persistence was verified
separately by changing lighting in the GUI and reconnecting USB. The CLI
clock test displayed the correct local time.

### Keyboard access

On 2026-12-27, `udevadm test` with the new rules file matched interface 01 of the IF68 and of its
screen, and none of their other interfaces. Installing it through the password dialog, other
distributions, and systems without logind were not tested.

### Reports of unsupported keyboards

The report page was tested with made up USB devices, and its list with the keyboards plugged in on
2026-12-27. No unsupported keyboard has been asked for its model and firmware yet. The GitHub form
was not tried.

### Versions in keyboards.json

Refusing changes to untested versions was tested without a keyboard on 2026-12-27, down to the
functions that send. No other version of a keyboard was available.

### Backups page

Going back to a backup from the list uses the same writes as an ordinary change. It was
tested on 2026-12-27 against simulated keyboards only, for every kind of backup. The owner's
backup files from all earlier versions could be read.

### Command line without setters

The commands that change settings were removed on 2026-12-27, since the app has them. So was
`if68-picture-test`, which damaged other pictures. `switch-restore` now takes the backups the
app makes and no longer those of the old one-key command. That was tested against a simulated
keyboard only.

### New name

The app was renamed from gk68 to FKS on 2026-12-27. Moving the folders was tested with made up
ones. The new udev rules file has the same matches as before, but was not installed yet.

### Screen streaming

| Wired test on 2026-12-24 | Observation |
| --- | --- |
| Picture upload | The screen returned to its previous page. Other picture slots turned white, and turning to one can hang the screen until a replug (reported 2026-12-27). No page-selection request is known. |
| Live counter | All frames arrived at least 818 ms before playback. |
| Page switch | Seven switches two seconds apart took at most 183 ms each. The initial upload showed transient corruption. |
| Block replacement | Replaced the first page three times while the second remained intact and visible. |
| Dashboard | A single process ran for over 30 minutes. Two competing processes caused alternating white frames. |

The dashboard queues five frames at two frames/s, about 2.5 seconds of delay.
Blocks 0–5 hold playback data. Blocks 6–17 hold still copies during rotation,
roughly every two minutes. A recognized still copy reduces startup flashing.
A first upload, unrelated GIFs or repeated restarts can still cause flashes.
Long runs and wear from repeated erases remain uncharacterized.

`if68.page` excludes concurrent `page` and `watch` processes. Clients waiting
on `if68.want` ask the stream to yield. On COSMIC, a popup expiring after
two seconds produced no close signal. The dashboard handles dismissal and
application closure (reasons 2 and 3) and expires messages after 15 minutes.

On 2026-12-26, the raindrop effect stopped moving during streaming and resumed
afterward. VIA continued to report the original effect. It remains unclear
whether opening the interface alone is sufficient to pause animation.

## Keyhive UT47.2

On 2026-12-25, three VIA 9 write tests changed lighting and restored the
original state. Backups matched a subsequent read. After GUI edits, a read
confirmed the new lighting and Left Ctrl in place of the stock bootloader
binding. Lighting persistence after a USB reconnect remains unverified.

## Unsupported Keychron K6

The white-backlight K6 with stock firmware 1.08 exposed no usable setup
protocol. An experimental SonixQMK build fit in flash but has never run on
this board. On 2026-12-25 the programming tool stopped during the protection
change before sending firmware. The keyboard no longer enumerated after a
reconnect. Erasure is suspected. No recovery has been verified. See the
[protocol notes](PROTOCOL.md) for the evidence. Do not treat the build as
a supported upgrade.

## Tray and closing

On 2026-12-27, tested on X11 (Xwayland on COSMIC) with every keyboard hidden from
the app, a private D-Bus session and a stand-in tray. Passed: the first close
explains and the second hides, a second launch and a tray click bring the window
back, Quit in the tray menu, SIGTERM with and without a window, and closing
without a tray quits. Not tested: native Wayland windows, real trays on COSMIC,
KDE and GNOME, a real logout, and closing during a write on a real keyboard.

## Live features in the app

On 2026-12-27, `gk68-notify` and its services were replaced by live/ and a page in the app.
The code that talks to the keyboards did not change. What feeds, starts and stops it did.

Tested with every keyboard hidden: a real notification daemon on a private D-Bus session,
turning all three on without a tray, closing and reopening the window, SIGTERM, and a
broken settings file. **Not tested: any of the three on a real keyboard since the change**,
music, and notifications on KDE and GNOME.
