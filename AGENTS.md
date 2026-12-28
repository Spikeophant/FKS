# Contributor and agent instructions

The app is called FKS, Flabbergasting Keyboard Setup: `fks` is the app and `fksctl` the
CLI. In names of files and locks, gk68 means the Skyloong keyboard. The app changes
settings. The CLI only reads, tests and goes back to backups, so do not add setters to it.
Keep gk68.py as an independent Python hidapi reference. Read PROTOCOL.md before changing
transport or interpreting any field. Update it with evidence, distinguishing vendor code
from actual wired observations.

See [README.md](README.md) for supported hardware and [HANDOFF.md](HANDOFF.md)
for the test record. Standing approvals below govern development. Check the
live-run rules separately before touching any connected keyboard.

## Shared safety rules

- This is for other people to install, on any Linux desktop. Do not rely on one distribution,
  desktop, tray, systemd or the owner's setup. Where the owner accepted a risk for their
  own boards, every other user has to accept it in the app first.
- Only keyboards that can be programmed are supported, as the owner decided on 2026-12-25. No
  remapping on the computer instead.
- Match the exact USB interface and feature descriptor. Confirm identity before
  settings reads. Never select by hidraw number alone.
- Keep original captures private, immutable by convention and outside git.
  The partial snapshot does not authorize edits. Before future writes, verify
  backup coverage and recovery for the affected state.
- The app adds its udev rule only after the user pressed the button, through the password
  dialog of the system (src/access.rs). Agents never install it or change permissions.
- The first change to each model asks once in the app (gui/src/access.rs). Do not go around it.
- Test offline first with cargo test --locked. Keep live tests separate. Close
  other configurators during captures. No concurrent device requests.
- Files in git say "the owner", never a name. No emails, machine names, home paths or
  personal circumstances either. That goes for docs, comments, fixtures and commit messages.
- Never flash, enter bootloader, reset, erase, pair, calibrate (1c, 1e), probe
  unknown opcodes or replay browser initialization. No raw command console.
- Write values come from typed arguments, choices from the GUI's fixed action
  list, theme files, vendor defaults, or
  intact files our own commands saved from a live read of this model and
  firmware. Snapshots never supply them.

## Live runs and new setters

- Agents may run the checked write commands on any supported board, since 2026-12-25, once
  the person at that board confirms the run. The reason: someone typing on a board while it
  is being written could break it, and that goes for every contributor. So a yes means hands
  off that board until the agent says it is done. Ask with the board, the exact command,
  what it changes and how it is undone, and ask them to use another keyboard meanwhile. If
  the yes was typed on that board, start with a 5 s wait. Say when it is done. One yes is for
  one run. On the owner's Semitek GK64 the older rule stays: say so before each run, while
  the owner keeps their hands off it. A phrase that confirms the typing layers is typed by
  that person, never by an agent. Agents do not flash, and all shared safety rules still apply.
- Standing approval from the owner on 2026-12-23: a new setter needs no separate
  approval if all of this holds. Otherwise ask first.
  - It is an ordinary, reversible setting (lighting, keys, Fn, macros, switch
    settings, debounce, sleep, polling) and v4 for model 2967 or the vendor's
    Dynamic RGB app shows its exact format.
  - A typed frame checks every field, and only that type can be sent. The read
    allowlist stays free of setters.
  - It checks the model, reads twice, saves the old state, writes, then reads
    back the whole affected area and not only the changed field. A one-key 65
    write once changed every other key.
  - It undoes itself on a mismatch, and if it could stop typing, unless the owner
    confirms by typing.
  - The first live write of a new opcode goes to an unused layer or slot, or
    the smallest change possible, and is undone.
  - The handoff names the new opcode, what it can change and what is unknown.

## Skyloong GK68 HE

- Current limits: 0c writes picture slot 4 only. 0a writes single keys on
  the layer of the active profile, never on an inactive one: that copies the whole
  active layer over it. The active profile is checked before every key frame.
  key-test wrote to an inactive layer and is retired. 10 writes single
  Fn combos in the Windows and Mac maps. fn-test passed live on 2026-12-24.
  Enter and Fn are never remapped. 65 writes only the
  switch type, for all keys in one table and never for a single key.
  0f (live colors) is ignored by the board and is not sent.
  The live alerts (src/live_alert.rs) write 07 twice per alert, only for named apps and
  at least 30 s apart. Do not animate with 07, its wear is unknown.
  03, 09 and 11 change one option at a time and passed option-test live on
  2026-12-24. 17 (OS detection) was ignored by the board and is never sent.
  The board has 32 macro slots, not 50. Never write slot 32 or up, it is
  picture storage. 0b so far only writes and erases the macro-test tap in an unused slot. Macros are
  parked: the board ignored three writes, so do not try other formats without
  asking. 04 switches profiles, and passed profile-test live on 2026-12-24. Slots
  that already hold data are not ours to overwrite without asking the owner.
- Approved exception, 2026-12-24: repainting may replace the saved color of all
  effects, though only the one showing can be backed up. It must ask first.

## Reports for unsupported boards

- A report for a new board comes from sysfs only: USB IDs, names, revision, interfaces and
  HID descriptors. It sends nothing. Leave out serial numbers, key maps and macros. The user
  sees all of it before it leaves the computer, and submits it themselves.
- Exception to exact matching, approved by the owner on 2026-12-27: the report may ask an
  unsupported board for its model and firmware if all of this holds.
  - Its interface number and descriptor are exactly those of a supported board. USB IDs,
    name and revision may differ.
  - The user agreed for this board and this report, after being told that it is unverified.
  - Only the identity reads of that matching family are sent: 8f for the GK68, 01 and 02 04
    for VIA, 01 01 and 01 08 for Semitek. They are typed reads and stay in the library.
  - It stops at the first refusal, error or odd answer. No other family is tried.
  - Never the stock Keychron K6 below.
- The code is src/report.rs and gui/src/report.rs. An answer does not make a board supported. Settings reads and writes stay blocked.

## Other versions of supported boards

- keyboards.json lists every version (src/boards.rs). An entry with `"tested": false` is only
  read. The devices in the library refuse its changes, so do not add a way around them.
- Agents may add an untested entry from a report. `tested` becomes true only after a person with
  that version ran the tests in the README and showed the output.
- `--untested` is for the person at that board. Agents use it only with their yes for that run,
  as in the rules for live runs.
- Entries are for the same keys and protocol. Never add 05ac, which the K6 has.

## VIA keyboards

- The Yunzii IF68 (src/via.rs, src/if68.rs) changes over VIA only, through
  src/live_via.rs. Approved by the owner on 2026-12-24 for lighting, keys and the
  knob under the GK68 rules: backup, full read back, undo, a typed phrase for
  the typing layers, Enter and Fn locked. They also approved experiments with
  the screen, at their own risk, but not flashing. Live writes as above.
  Never send VIA 0a (EEPROM reset), 0b (bootloader), 06 or 10 (resets), and never
  assign its LVGL_BOOT, RESET_BOOT, LVGL_OPEN or U_EE_CLR keys.
- Keyhive UT47.2 (src/ut472.rs): the owner approved key and lighting writes on 2026-12-25,
  under the IF68 rules and through src/live_via.rs. Shift/Enter and both layer keys are
  locked. Live writes as above, ut472-test first. Never assign 5c00 (bootloader) or
  5cda to 5cdf (the EEPROM reset is there) in its old numbering.

### IF68 screen

- IF68 screen (src/screen.rs): aa e2 (ask) and aa e0 (open) worked live on
  2026-12-24. aa 10, 17 and 11 set its clock, which passed live too. The owner allowed
  replacing its pictures and GIFs without a backup on 2026-12-24, and does not
  mind wear. aa 12, 1b, 1d, 1e and 1a replaced picture 1 but damaged others, so 1b, 1d and
  1e are not sent any more.
  aa 14, 15, 16, 18 and 19 replace the GIFs (src/screen/live.rs), which passed live
  on 2026-12-24, also sending 19 while the GIF plays.
  Send 14 only at address 0, keep each erase under about 5 s, and never send 19
  after 1b: each of these froze a QK108.

## Semitek GK64

- Semitek GK6X (1ea7:0907, src/semitek.rs), starting with the owner's old GK64. It
  is identified, and semitek-light-test (0b 01, 0b 05, 0c, 17, 1a) lights one key on the
  driver layer, accepted live on 2026-12-25. The live lights keep a
  theme there with the same writes. semitek::saved::save
  (21, 27, 0b 04) replaces the lighting of layer 3 only. semitek-counts reads 04 01.
  semitek::remap::save (21, 22, 31, 25, 0b 04) replaces keys, Fn combos and macros of layer 3
  together, and undoes that unless a phrase is typed. Never Fn with Q, W, E or R, which
  change the layer. Macros play once, and errors never show them.
  The live lights can send the keys of a layer file to the driver layer (16 01, 16 02), RAM only,
  and play macros there (15 02) when 18 01 names one of ours. Other 15 and 18 are ignored.
  What layer 3 holds is only known from
  the private state file managed by `src/semitek/layer.rs`. It contains macros.
  Never print it.
  Never send 04 02 or 04 04, they clear counters. Key press packets (15, 18) are never
  shown. The owner approved on 2026-12-25 writing the saved
  layers of the GK64 without a backup, since no way to read them is known. The
  other rules still apply: live writes as above, typed frames only, exact model
  and firmware, Enter and Fn locked. Try the driver layer first. Never send 03, it
  restarts the keyboard, also into its bootloader. Do not copy GK6X's Build/Data,
  it is proprietary.

## Unsupported Keychron K6

- Do not send further commands to the stock white-backlight K6 (SN32F260).
  The 2026-12-25 exception applies only to this board. The owner accepted
  the risk of proceeding without a tested recovery path and performs every
  flash. Agents may only build and check files.

## Live features

- live/ holds what runs along with the app. It is off at first, and each feature starts only
  after the user agreed to what it does to the keyboard (gui/src/live.rs).
- No app gets through until the user chose it. GK68 alerts only take named apps, never all.
  Never print or log message text. Only listen for notifications while something needs them.
- Stopping has to leave the keyboard as it should be, and the app waits for that before it
  ends. Take turns through the shared lock files.
- Turning a feature on is a live run. The rules for live runs apply when an agent does it.

## Backups page

- Going back to a backup (gui/src/backups.rs) saves the current state first. Keys, settings and
  switch types undo themselves on a mismatch and ask for the phrase like any change. Lighting is
  left for the user to undo. Do not call the plain `*_restore` functions from there, they do not
  save first. Never show what is in a macro.

## Implementation and review

- Review and stage changes. The owner authors commits. The library holds
  everything that touches the keyboard. The CLI and gui/ (iced) are front ends
  that only call its checked functions. Keep raw sending private to it. Use the
  CyberPastel desktop palette. Test the GUI headless with iced_test. GUI writes
  start only inside an iced Task, so tests cannot reach the keyboard. The
  process must not exit during a write.
- Keep decode offline and support both unversioned Python/Rust files and
  schema 2. Keep the capture and validation plans in sync. Never use a
  snapshot to supply hardware command bytes.
- Treat macro pages as sensitive even for unassigned slots. Keep real
  payloads out of fixtures, logs, errors and git. Test with synthetic data.
- Resolve conflicts using model 2967's v4 driver and record the source.
  Preserve unknown values. Flag possible request echoes and never claim
  restore coverage on the strength of identical reads alone.
