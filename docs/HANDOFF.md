# Lantern — handoff (Plans 5 and 6 implemented, device acceptance pending, 2026-11-18)

Start here in a new session. Read this file, then `README.md`, then the spec
`docs/superpowers/specs/2026-11-07-lantern-design.md`.

## Where things stand

- **Plan 1** (`docs/superpowers/plans/2026-11-07-lantern-core.md`) is done and merged into
  `main`.
- **Plan 2** (`docs/superpowers/plans/2026-11-10-lantern-desktop-integration.md`) is **done,
  pending the deferred device checks below**. Each of the 10 tasks passed its own review (Tasks 3,
  4, 7, 8 and 9 after one fix round each); the final whole-branch review then found 1 critical, 4
  important and 5 minor issues, all fixed in one wave (`final-findings.md` and
  `final-fix-report.md`). Branch `plan2-desktop-integration` was fast-forward merged into `main`
  (at `c151d37`) and its worktree removed; the SDD ledger and per-task reports went with the
  worktree. No record survives of a separate re-review of the fix wave (`f33642d..3050bf9`).
- **Plan 3** (`docs/superpowers/plans/2026-11-10-lantern-phones-and-tray.md`) is **implemented on
  branch `plan3-phones-and-tray`** (worktree `.worktrees/plan3`, base `main` `b926173`). Device
  steps were deferred during execution by Sahaj's instruction and run together at the end (see
  "Plan 3 device acceptance"). Tasks 1–7 each passed their own review (Tasks 6 and 7 after one fix
  round). The final whole-branch review found 1 important issue (a single `paused` slot let a
  disconnected phone restart) plus 1 minor; both fixed in `8c05253` and re-reviewed clean. Every
  other `minor (deferred)` line was triaged OK-TO-DEFER (listed under Known minor issues).
  Rebased onto `main` and fast-forward merged (`a865291`); the worktree was removed and the SDD
  ledger copied to the main checkout's gitignored `.superpowers/sdd/`.
  - Host: `cargo test --workspace --offline` 308 passed, 1 ignored (2026-11-13). Helper build:
    170 host-JVM tests, companion build: 41, all passing.
  - The SDD ledger and per-task reports are in the main checkout's gitignored
    `.superpowers/sdd/2026-11-10-lantern-phones-and-tray/`.
- **Plan 4a** (`docs/superpowers/plans/2026-11-13-lantern-unlock-prompt.md`, design
  `docs/superpowers/specs/2026-11-13-lantern-unlock-prompt-design.md`): **done and merged into
  `main`** (fast-forward to `08b974b`, 2026-11-13), device acceptance passed (see "Plan 4a
  device acceptance"). Device steps were
  deferred by Sahaj's instruction to one run at the end (he typed the PIN). Tasks 1–3 each passed their own review after one fix round; Task 4 (tray row,
  item 22, docs) passed review without one. The final branch review asked for two fixes (the
  keyguard focus check now rejects any `pkg/cls` title; these docs), both done. The SDD ledger and reports are in the main checkout's gitignored
  `.superpowers/sdd/2026-11-13-lantern-unlock-prompt/`.
  - Host: `cargo test --workspace --offline` 341 passed, 1 ignored; clippy clean (2026-11-13).
- **Plan 4b** (`docs/superpowers/plans/2026-11-14-lantern-phone-switchboard.md`, design
  `docs/superpowers/specs/2026-11-14-lantern-multi-phone-design.md` G1–G5): **done and merged
  into `main`** (2026-11-15), device acceptance passed (see "Plan 4b device acceptance"). Device
  steps were deferred by Sahaj's instruction to one run at the end. Tasks 1, 4 and 5 passed
  review without a fix round, Tasks 2 and 3 after one, Task 6 after two; the final review's fix
  wave and three acceptance fixes (start-up live check after the first adb list; one top-level
  launcher category per phone, R9; manual-only replug) were each reviewed. The branch also
  carries the `screen_off` setting (another session's commit `583da55`, reviewed, fix round
  `c6104a4`).
  - Host: `cargo test --workspace --offline` all passing; clippy `-D warnings` clean.
  - The SDD ledger and per-task reports are in the main checkout's gitignored
    `.superpowers/sdd/2026-11-14-lantern-phone-switchboard/`.
  - **Menu incident (Task 2, 2026-11-14):** a Task 2 test run spawned `lantern daemon` on the real
    XDG dirs and migrated Sahaj's real KDE menu (Exec lines pointed into the worktree), and a
    fake_adb undo test then deleted `lantern.menu` and `lantern-phone.directory`. It was restored
    to the Plan 3 format the same day (70 entries, `Exec` = `~/.local/bin/lantern`, serial counts
    15/3/52 as at the Plan 3 acceptance, menu files back; residual: every shared entry's
    `X-Lantern-Serial` marker reads `ZD222LMDFV` and mtimes are new, both rewritten on the real
    migration). Since then every test that spawns `lantern` uses scratch XDG dirs (incl. cache),
    a dead session bus and stubbed `kbuildsycoca6`/`notify-send`/`kdialog` with asserted markers,
    and every task checked a before/after fingerprint of his real files (identical).
- **Plan 4c** (`docs/superpowers/plans/2026-11-15-lantern-many-phones.md`, design
  `docs/superpowers/specs/2026-11-14-lantern-multi-phone-design.md` G6–G8 and the 2026-11-15
  addendum: G9 and the Plan 4b rough edges): **done and merged into `main`** (2026-11-18), device acceptance 33/34 (see below), on
  branch `plan4c-many-phones` (worktree `.worktrees/plan4c`, base `main` `5a9ab86`). Device steps
  were deferred by Sahaj's instruction to one acceptance run at the end (Task 8 Steps 2–8, see
  "Plan 4c device acceptance"). Task 1 passed review after one fix round; Tasks 2–7 passed
  without one, with binding follow-ups (rulings R6–R10) folded into the next task each time.
  Ruling R10's fixes (1), (3), (4) — (2) deferred, fixed in Plan 6 — and these docs are Task 8's code part.
  - Host: `cargo test --workspace --offline` 547 passed (2026-11-15); clippy `-D warnings` and
    `cargo fmt --check` clean; `tools/test_device_test.py` 28 passed.
  - The SDD ledger and per-task reports are in the worktree's gitignored
    `.superpowers/sdd/2026-11-15-lantern-many-phones/` (copy it to the main checkout before
    removing the worktree).
- **Plan 5** (`docs/superpowers/plans/2026-11-18-lantern-field-fixes.md`, field fixes from the
  Plan 4c acceptance and field findings 2 and 3): **implemented, device acceptance pending**, on
  branch `plan5-field-fixes` (worktree `.worktrees/plan5`, base `main` `ff6605f`). Device steps
  were deferred by Sahaj's instruction to one acceptance run at the end (see "Plan 5 device
  acceptance (pending)"). Tasks 1–5 passed review (Tasks 3 and 4 after one fix round). Reviewer
  follow-ups R5, R9 and R10 were folded into Task 6 before acceptance, and the final review's
  findings into one fix wave. What changed:
  - lanternd finds adb without the login PATH (`LANTERN_ADB`, `PATH`, `~/.local/bin`, SDK dirs;
    README "How lanternd finds adb"); a bare `LANTERN_ADB=adb` is pinned to `./adb`; a missing
    adb logs one error and one `failed to start adb track-devices` per stretch, not per retry.
    `forward tcp:0` takes the last numeric line; undo-setup's `adb devices` is bounded.
  - Keyboard journal: originals are cleaned of the Lantern keyboard before journaling and on
    restore (old journals included); a list changed mid-session loses only the Lantern entry;
    when the restore deletes `default_input_method`, it selects the first other enabled keyboard,
    or runs `ime reset` when none is left (never Lantern's). No device item reaches the `ime reset`
    branch (it needs a phone whose only keyboard is Lantern's); it is covered by host tests only. A keyboard changed mid-session is logged (`keyboard: …`), not undone.
  - Suite: waits for lanternd to settle after a restart before reading a baseline; item 31 checks
    the unplug grace; new automatic items 35–37.
  - Ctrl shortcuts: `KeyProbe` in the helper jar plus `tools/key_probe.py` (four encodings typed
    into the remote Notepad); injected keys carry Linux scan codes and ordinary input is dropped
    when it can't be bound to its display (Task 5, commit `bafd203`; at acceptance Decision 10
    keeps the scan codes or reverts only them, R11).
  - The SDD ledger and reports are in the worktree's gitignored
    `.superpowers/sdd/2026-11-18-lantern-field-fixes/` (copy it to the main checkout before
    removing the worktree).
- **Plan 6** (`docs/superpowers/plans/2026-11-18-lantern-notifications.md`, design
  `docs/superpowers/specs/2026-11-18-lantern-notifications-design.md`, spike S8 in
  `docs/spikes/RESULTS.md`): a connected phone's notifications in KDE. **Implemented, device
  acceptance pending**, on branch `plan6-notifications` (worktree `.worktrees/plan6`), built on
  top of the unmerged `plan5-field-fixes` (`44d0ccd`). **Merge order: Plan 5, then Plan 6.**
  `plan6-notifications` contains every Plan 5 commit, so once Plan 5 is accepted and
  fast-forward merged into `main`, merging Plan 6 fast-forwards over it. Both acceptances run in
  one desk session (see "Plan 5 + Plan 6 device acceptance (pending)"). Device steps were
  deferred by ruling R3 (Sahaj away, the installed build is his, the Motorola is shared with
  another project). Tasks 1–3 passed review without a fix round; Tasks 4, 5 and 6 after one each
  (rulings R14, R16, R18). The binding carry-overs R10, R12 and R15 (below) are built as "wave A"
  on the side branch `plan6-wave` and are merged into `plan6-notifications` before the final
  whole-branch review; they are part of Plan 6. What changed:
  - Companion: a notification listener (`Notifs`) that forwards only after the helper's
    link-only `notif_sync`, with spike S8's filter, the caps (title 1 KiB, text 4 KiB) and an
    opaque key per notification (at most 256 per link); a DUMP-only click trampoline
    (`NotifOpen`) that fires the notification's own intent on the window's display and cancels
    it; the shell-only test hook `TEST_NOTIFY` (channel `lantern-test`, only while the test
    screen is enabled).
  - Helper: relays `notif`/`notif_removed` to lanternd, turns `notif_ready` into `notif_state`,
    sends `notif_sync` from the session-up hook unless `hello.notifications` is false, and on
    `notif_open{key, win}` starts the trampoline on that window's display.
  - lanternd: the `notifications` setting (tray row 17 "Show phone notifications", default on);
    the access step at every connection (the setting decides, R14); a notifications task on its
    own bus connection (show, replace, close, rate limit, dismissed vs expired, server restarts,
    NUL replaced); clicks that focus or open the app's window on its own phone and send
    `notif_open` only to the same session; the focus rule through the new host-only `blur`;
    `lantern status` `phones[].notifications`. Folded in: the connect prompt forgets a dismissed
    notice (R10(2) of Plan 4c), `SettingsHandle::toggle` (no lost tray flip), and held keys
    released in reverse press order on focus loss.
  - Wave A (`plan6-wave`, part of Plan 6): the companion forgets its key table, texts and
    intents when the current link goes down (R10 M1), an evicted key at 256 sends
    `notif_removed` (M2), a `TEST_NOTIFY` cancel works with the test screen off (M3); the
    helper's trampoline re-checks right before the start that the display still belongs to an
    open window, and reports `notif_state` unavailable ("companion unavailable") when the
    companion link is lost while notifications are wanted (R12); a grant whose read-back does not
    confirm within 3 s writes the record back to false, so the next connection adopts it and
    shows the notice (R15); tests pin the 5 s access limit and the 30 s token wait.
  - Suite: items 38–42 (38 access granted and taken back with the setting off, 39 explicit
    Remove and set up again, 40 a test notification in KDE, 41 a click through the test seam,
    42 a real click), `--restore-permissions`, session-bus monitors that keep only Lantern's and
    the run's own notifications (`busctl --json=short`), and the test seams
    `LANTERN_TEST_NOTIF_ANY_SENDER` and `LANTERN_UNPLUG_GRACE_MS`, which never outlive a run
    (R19).
  - Host (at `536280e`, before wave A): `cargo test --workspace --offline` 678 passed, 1
    ignored; clippy `-D warnings` and `cargo fmt --check` clean; helper build 279 host-JVM
    tests, companion build 55; `tools/test_device_test.py` 113 passed.
  - The SDD ledger and reports are in the worktree's gitignored
    `.superpowers/sdd/2026-11-18-lantern-notifications/` (copy it to the main checkout before
    removing the worktree).
- The git remote is `origin` (`https://github.com/SahajJain01/lantern.git`, branch `main`).

Lantern is **installed and running** on the PC from the **Plan 4b** branch build (2026-11-14;
same code as `main` after the merge): `~/.local/bin/lantern`, user unit `lanternd.service`
(enabled). Autoconnect is off: a plugged-in phone shows "<phone> is plugged in" with Connect, or
is switched on from its tray row. While connected it is kept awake, the Lantern keyboard is
selected, and its screen stays on unless `screen_off = true`. Each phone's apps are a top-level
category in the launcher, named after the phone.

### Plan 5 + Plan 6 device acceptance (pending)

Not run yet. One desk session with Sahaj: desktop unlocked, both phones plugged in, run from
`.worktrees/plan6` (the Plan 6 build contains Plan 5). It joins Plan 5's sheet (Task 6 Steps 2–8
of that plan, its steps kept as written) with Plan 6's (Task 7). Rules for the whole session:

- Work in a reset shell before any command against the real lanternd: `unset XDG_DATA_HOME
  XDG_CONFIG_HOME XDG_CACHE_HOME XDG_STATE_HOME; export XDG_RUNTIME_DIR=/run/user/$(id -u)
  DBUS_SESSION_BUS_ADDRESS=unix:path=/run/user/$(id -u)/bus`.
- After every lanternd restart (install, the end of each suite run, a step's own restart) wait
  until `lantern status` settles (the phone the next step needs reads `ready`) before the next
  step or item.
- Cable pulls are asked one at a time, one per message, never "pull twice". Never use `adb
  reconnect` (it once left the Xiaomi in a USB mode without adb until a real replug).
- `--only` runs items in item order, whatever order they are listed in. `--pair` items need
  `--manual`, because the Motorola (PIN phone) takes part.
- A click step says "click now, leave the cable alone". Passive waits (Pass A, item 42's history
  wait) need no one at the desk, but the desktop must stay unlocked.
- Never a real app's notification: every test notification is a synthetic `Lantern test …` one.
  Don't record titles or texts of real notifications anywhere.
- Every wrong PIN counts toward the Motorola's lockout.

1. **Before installing** (nothing is changed yet):
   - Check that no other project is using the phones (`ps -eo pid,lstart,args | grep -E
     'gradle|cargo'`, and foreign debug packages with `pm list packages`); if one is, wait.
   - Back up the launcher files, menus, Lantern state and settings to scratch:
     `mkdir -p ~/.hermes/cache/scratch/acc56 && tar czf ~/.hermes/cache/scratch/acc56/before.tgz
     -C ~ .local/share/applications .local/share/desktop-directories .config/menus
     .local/state/lantern .config/lantern .local/share/lantern/icons` (a missing path is
     reported and skipped).
   - Record `systemctl --user is-enabled lanternd`, `lantern status` (which phones are
     connected) and each device record's `off`/`live` (`~/.local/state/lantern/devices/*.json`).
   - Record both phones' `stay_on_while_plugged_in`, `default_input_method` and
     `enabled_input_methods` (`adb -s <serial> shell settings get global|secure …`). Don't clear
     a Motorola leftover: step 3a must heal it.
   - Record both phones' pre-Lantern listener lists: `adb -s 20e9318 shell settings --user 0 get
     secure enabled_notification_listeners`, and the same for `ZD222LMDFV`.
   - Check `~/.local/state/lantern-device-test/state.json` is absent (the suite records the
     companion's original `POST_NOTIFICATIONS` there at its first grant).
   - Ask Sahaj whether `lantern status` shows windows he is using: `build.py install` restarts
     lanternd (those windows close) and re-enables Start at login. Ask him to switch Do Not
     Disturb off for the session (item 42 refuses with it on).
2. **Install** the Plan 6 build: `python3 tools/build.py install` (lanternd restarts and starts
   a session for each phone that was connected). Wait for `lantern status` to settle. Journal
   (`journalctl --user -u lanternd --since <install time>`): `notification access granted` for
   each phone at its next session. Each phone set up before this build gets "Lantern now shows
   your <name>'s notifications here" once, at its first session on this build: the Xiaomi now
   (if it was connected), the Motorola at its first connection (step 3a's heal, or step 4). Tell
   him these notices are expected.
3. **Plan 5's steps, as written** (its steps 2–8):
   - **3a. Motorola leftover heal evidence** (before Pass A/B): if
      `adb -s ZD222LMDFV shell settings get secure enabled_input_methods` lists
      `dev.lantern.companion/.LanternIme`, run `lantern connect ZD222LMDFV` (the Motorola has a
      PIN: Sahaj enters it in the unlock prompt), wait until `lantern status` shows it ready, and
      record `adb -s ZD222LMDFV shell cat /data/local/tmp/lantern-session.json`. Expect the
      `secure/enabled_input_methods` entry's `orig` without `LanternIme` and the
      `secure/default_input_method` entry's `orig` = his own keyboard (Gboard), never
      `LanternIme`. Then `lantern disconnect ZD222LMDFV`, and check that `enabled_input_methods`
      has no `LanternIme` and `default_input_method` is Gboard. If there is no leftover, record
      that and skip. This connection is also the Motorola's first on this build: expect its
      grant and the one-time notice.
   - **3b. Pass A** (both phones attached, the preflight pins `LANTERN_SERIAL=20e9318`):
      `python3 tools/device_test.py`. Expect every automatic item to pass, **27/27**: 1–7,
      9–13, 15–20, 22, 23, 34–38, 40 and 41. Item 35 shows `adb found … ~/.local/bin/adb` with
      PATH `/usr/bin:/bin`, 36 a cleaned journal over a pre-enabled Lantern keyboard, 37 the
      `keyboard: …` log lines. Item 38's cleanup grants the access again, so "Lantern now shows
      your Xiaomi 11T Pro's notifications here" appears on his desktop during the pass
      (expected). Items 40 and 41 pop `Lantern test …` notifications: he must not click them
      (a click makes those items fail); they close by themselves. Item 41 restarts lanternd
      with the click seam and puts it back. Needs no input from him, but the desktop must stay
      unlocked (items 20, 40 and 41). At the end the suite puts `LANTERN_SERIAL` back and
      restarts lanternd: wait for `lantern status` to settle.
   - **3c. undo-setup's bounded `adb devices` against a killed adb server, once** (Plan 5 Task
      2 concern, R5). Keep lanternd **running**: it is the guard. With both phones plugged in
      and `LANTERN_SERIAL` unset, in a reset shell (real `XDG_RUNTIME_DIR`, no scratch env left
      over), run `lantern status >/dev/null && adb kill-server && lantern undo-setup` (no
      `--serial`): the `lantern status` guard proves this shell reaches lanternd's socket, so
      `check_daemon` will too. In `main.rs` the serial is resolved first, with the bounded
      (10 s) `adb devices`, and only then does `undo::run` call `check_daemon`, which refuses
      while lanternd answers on its socket, before any phone step. Expected: exit 1 within a
      few seconds, possibly after an INFO `adb found …` line, with `several phones connected
      (…); pass --serial <serial>` (with one phone it would print `stop lanternd first
      (systemctl --user stop lanternd), or use "Remove Lantern from a phone…" in Lantern's tray
      menu` instead); no `helper --forget:`, `notifications:` or `companion:` line, nothing
      undone. A 10 s wait ending in an `adb devices` error means the started server held the
      pipe: a bug. Note: `adb kill-server` drops both live sessions (their Cleanup restores the
      phones) and lanternd's own `track-devices` may restart the server first; either way the
      bounded call must return at once. Wait for `lantern status` to settle before the next
      step.
   - **3d. Pass B** (two phones): `python3 tools/device_test.py --pair --manual --only 28 29 30
      31` (runs 28, 29, 30, 31 in that order). Expect 4/4 with no `ime disable` by hand;
      afterwards the Motorola's `enabled_input_methods` has no `LanternIme`. Sahaj types the
      Motorola's PIN if the suite asks. Item 31 needs the cable out at least 15 s: ask for the
      one pull only when the suite prints its `>>>` prompt (one pull per message). Wait for
      `lantern status` to settle afterwards.
   - **3e. Ctrl probe** (Motorola served, Windows App window open, remote Notepad focused with
      `start` typed): `python3 tools/key_probe.py --serial ZD222LMDFV`, then
      `python3 tools/key_probe.py --readout "<his line>"` (add the `--variants` the probe
      printed). Then Sahaj tries Ctrl+A, Ctrl+C and Ctrl+V in that Notepad by hand.
      **Keep or partially revert Plan 5 Task 5 (Plan 5 Decision 10, R11).** A *partial revert*
      means: in `Input.Policy.keyEventArgs` the scan-code argument (index 5) goes back to `0`,
      and the two tests of it (`InputTest.keyEventArgsCarryTheScanCode`,
      `scanCodeDoesNotChangeKeycodeOrMeta`) are removed; the fail-closed drop of unbound input
      and the scan-code table (`KeyProbe` uses it) stay. Never revert the whole of `bafd203`.
      - v1 `scan` works → keep `bafd203` as is.
      - Only v0 `lantern-now` works → partial revert (scan codes don't help and aren't needed).
      - Only v3 `input-cmd` works → partial revert, and a "Next" item: send what Android's
        `input keycombination` sends (its deviceId/source/flags) in a later plan.
      - Only v2 `scan-dev0` works → partial revert, and a "Next" item for scan codes with
        deviceId 0.
      - None works → partial revert, and a "Next" probe idea: a real keyboard source (a UHID
        keyboard or a physical keyboard's deviceId), or Windows App's own keyboard-mode
        settings.
      A partial revert is made on `plan5-field-fixes` and `plan6-notifications` is rebased onto
      it. Then, **before step 4**: rebuild and reinstall (`python3 tools/build.py install`, wait
      for `lantern status` to settle) and re-run `python3 tools/device_test.py --only 12 13 40
      41`. Record the verdict and the hand check in field finding 3.
   - **3f. Item 26** (Motorola unplugged, Xiaomi only). Ask him to unplug the Motorola (one
      step), wait until `adb devices` no longer lists it, then `python3 tools/device_test.py
      --manual --only 26`; Sahaj clicks **Connect** on "Connect your Xiaomi 11T Pro" at once and
      leaves the cable alone (if the popup has gone, it is in the notification history, the
      bell in the tray). Read `Connect clicked … open=` in the journal before calling a result a
      Lantern bug. Then ask him to plug the Motorola back in (one step), and wait for
      `lantern status` to settle.
   - **3g. Items 35–38, 40 and 41** are part of Pass A; re-run any that fails alone with
      `--only` (after lanternd settled).
4. **Item 38 on the Motorola** (the Motorola plugged in, its leftover healed by 3a, else the
   item's baseline fails): `LANTERN_SERIAL=ZD222LMDFV python3 tools/device_test.py --only 38`.
   Sahaj types the PIN if Lantern asks. The suite serves only the Motorola for the run (the
   Xiaomi's session ends and its Cleanup restores it), then puts `LANTERN_SERIAL` back and
   restarts lanternd: wait for `lantern status` to settle. Its cleanup grants the access again,
   so "Lantern now shows your edge 50 pro's notifications here" appears on his desktop
   (expected). Afterwards `adb -s ZD222LMDFV shell settings --user 0 get secure
   enabled_notification_listeners` must equal the step 1 list plus only the companion's entry
   (`dev.lantern.companion/dev.lantern.companion.Notifs`), every other entry byte-identical and
   in order.
5. **Item 39 on the Xiaomi.** Ask him first: it removes Lantern from the Xiaomi and sets it up
   again, and the Xiaomi's menu entries are rewritten (nothing of his is pinned there). Then
   `python3 tools/device_test.py --only 39`. It refuses before any change unless `20e9318` is
   attached and, once lanternd has settled, served ready; it runs `lantern undo-setup --serial
   20e9318` with lanternd stopped, after checking the phone is still attached. Expect
   `notifications: access removed` and `companion: uninstalled`, the other listeners unchanged,
   then "Lantern set up your phone" (which mentions notifications) on his desktop and the
   access granted again. Wait for `lantern status` to settle.
6. **Item 42** (manual, desktop unlocked, Do Not Disturb off; it refuses otherwise):
   `python3 -u tools/device_test.py --manual --only 42 | tee
   ~/.hermes/cache/scratch/acc56/item42.log`. Send him its two steps in one message, as the
   item prints them:
   > Two Lantern test notifications are coming; leave any older "Lantern test …" ones alone.
   > 1. When "Lantern test 42 …" pops up, click it now, once, and leave the cables alone. If the
   >    popup has already gone, click it in the notification history (the bell in the tray).
   >    The companion's test window should come to the front.
   > 2. A second "Lantern test 42 …" follows. Don't click its popup: let it close by itself,
   >    then open the notification history (the bell in the tray) and click it there.
   The item waits for each step (the second at most 10 minutes) and ends on its observation;
   relay each `>>>` prompt from the tee'd log as it appears. Verify from the log, the journal
   (`phone notification clicked … token=`) and logcat (`notif=` lines; the item reads them).
   Record: whether the click carried a token, whether the window came to the front (the item
   waits for it to be active), the `NotificationClosed` reasons of the expired popup (printed as
   "B's close reasons"), and whether the history click worked ("observation: B …"). Then apply
   the rule: if the history click didn't reach lanternd, Decision 8's "keep on 1/4" is
   harmless (a kept id costs one table entry); note it.
7. **Passive, no item:** if a work-profile app's notification arrives on the Motorola during the
   session, read `phone notification shown … user=10` (or its absence) from the journal.
   Nothing is posted into user 10, and its title and text are not recorded.
8. **Restore:**
   - Disconnect both phones in Lantern: `lantern disconnect 20e9318`, wait until `lantern
     status` shows it `off`; then `lantern disconnect ZD222LMDFV`, likewise.
   - `POST_NOTIFICATIONS` as found: `python3 tools/device_test.py --restore-permissions`. It
     reads the suite's state file (`$XDG_STATE_HOME/lantern-device-test/state.json`, i.e.
     `~/.local/state/lantern-device-test/state.json`), prints each phone's recorded original,
     and for each phone that is attached and not connected in Lantern revokes the permission
     only where it was not granted before the suite, then clears that entry. A phone still
     connected is refused (nothing touched) and a phone not attached keeps its entry; it exits
     1 unless every entry was done. Expect exit 0 and `entries left: 0`. (Item 39's uninstall
     already dropped the Xiaomi's grant; item 42 granted it again.)
   - Start at login as recorded (`build.py install` enabled it), and `LANTERN_SERIAL` unset:
     `systemctl --user show-environment | grep LANTERN` prints nothing.
   - Each phone's on/off record as recorded in step 1: `lantern connect <serial>` for each phone
     that was connected or not switched off (this clears `off`; 3a's and this step's
     `disconnect` saved both as off). Wait for `lantern status` to settle.
   - Both phones' stay-awake, keyboard and enabled list as recorded in step 1.
   - Both phones' listener lists equal to step 1 plus at most the companion's entry (the
     setting is on; a phone not connected since keeps it).
   - Tell him which phone is connected, and that Lantern now shows his phones' notifications
     (the tray row "Show phone notifications" switches it off).
9. **Optional, only with Sahaj's explicit OK: the grant after a reboot (Xiaomi only).** `lantern
   disconnect 20e9318` and wait for `off`, then `adb -s 20e9318 reboot`; wait until `adb
   devices` lists it, `lantern connect 20e9318`, and wait for `lantern status` ready. Read the
   listener list, the record's `notif_access` (`~/.local/state/lantern/devices/20e9318.json`)
   and status `phones[].notifications`. Put the Xiaomi's on/off record back as in step 8.
   Without his OK, skip it and keep it under "Still unverified".

**Check while you're there** (open facts; record each answer, or "unverified" with why):
- Whether Plasma sends `ActivationToken` for a default-action click before `ActionInvoked`
  (item 42's `token=` in the journal).
- Which `NotificationClosed` reason an expired popup gets, and whether a click in the
  notification history sends `ActionInvoked` (item 42 B).
- The order of Plasma's signals on a real click: `ActionInvoked` before `NotificationClosed` is
  assumed from Plasma's source (item 42 A accepts both orders after the click).
- Whether Plasma's signals are targeted or broadcast (harmless either way: ids are filtered).
- Whether Do Not Disturb is readable on his Plasma (item 42 notes `Do Not Disturb: unreadable`
  and goes on if not).
- Whether `getLaunchedFromUid()` reads 2000 for the helper's start (item 41 fails with
  `notif_open refused: caller uid` in logcat if not).
- Whether a trampoline frame flashes on a click.
- Whether the system drops a listener entry by itself when the companion is uninstalled (item 39
  runs `disallow_listener` first anyway).
- Work-profile delivery (step 7).
- What real Plasma returns for a replace aimed at a restarted notification server, and a
  plasmashell restart with phone notifications on screen (not run: it restarts his panel; only
  with his OK).
- Whether revoking `POST_NOTIFICATIONS` kills the companion on these phones (step 8, with the
  phones disconnected: `adb -s <serial> shell pidof dev.lantern.companion` before and after).
- The Motorola's one-time-code redaction, and whether Android 17's
  `redact_otp_from_untrusted_listeners` affects the Xiaomi (only if a real code arrives; record
  "redacted or not", never the code).
- The grant after a phone reboot (step 9).

### Plan 4c device acceptance (2026-11-16/18, desktop unlocked) — 33/34

- **Pass A** (both phones attached, Xiaomi pinned): **21/21 PASS** (1–7, 9–13, 15–20, 22, 23, 34).
- **Pass B** (`--pair --manual --only 28 29 30`): **3/3** after one re-run. Item 28 first failed at
  its baseline: the Motorola's `enabled_input_methods` held `dev.lantern.companion/.LanternIme`
  with no session (field finding 2's leftover, journaled into `orig`, so every restore put it
  back). Cleared with `ime disable`; Gboard stayed default. Two windows (`win` 1/2) on separate
  phones, adb-chosen forward ports, per-phone KWin app ids.
- **Manual:** 8 and 14 PASS (item 8's first pass ever: `cleanup: panel on` since the yank);
  31 and 32 PASS (second run; the first lost the Motorola off USB mid-item); 21 and 27 PASS on
  the Motorola (27: the "Unlock your edge 50 pro" notice 0.2 s after ready, 5 minutes unlocked
  with the panel Off, same helper — G9 and "kept unlocked while connected" hold); 25 and 33 PASS
  (33: the replug notice said "Connect it to open Settings here." and Connect opened it); 24 PASS
  on its third run (earlier runs: a second pull given too early, then a suite setup race).
- **Not passed: item 26** (Connect on "Connect your Xiaomi 11T Pro" opens the app). Four runs never
  got a Connect click to lanternd (a 36-minute wait then a cable pull, twice; two suite setup
  races). The same open-after-Connect path passed in item 33 and in Plan 4b's hand check.
- **Found during acceptance (follow-ups, all addressed by Plan 5 except the hand checks):**
  - After a reboot lanternd started before the session PATH held `~/.local/bin`, so every `adb`
    spawn failed (`failed to start adb track-devices: No such file`) until it was quit. Resolve
    adb independently of the boot PATH.
  - A poisoned `enabled_input_methods` `orig` (already containing the Lantern IME) persists across
    sessions: strip the Lantern IME from `orig` when journaling.
  - Suite: `serves()` reads a phone as not served in the window right after a cleanup or preflight
    restart (live flag pending), so `read_baseline` fails "released"; treat a plugged `live` phone
    as served or wait for the restart to settle.
  - Hand checks (two tray rows screenshot, Remove dialog rendering) not done separately; two live
    phones with a window from each were used by Sahaj during the run.

### Plan 4b device acceptance (2026-11-14/15, desktop unlocked)

- **Migration on the real menu:** `menu migrated: primary=ZD222LMDFV written=73 removed=15`;
  `menu.json` `{"primary":"ZD222LMDFV","version":2}`; the pinned
  `lantern.com.microsoft.rdc.androidx-u10.desktop` unchanged; 18 `…-p20e9318.desktop` entries;
  no `X-Lantern-Serials=` left; `dev.lantern.Lantern.desktop` byte-identical. Backup of the
  pre-migration menu: `~/.hermes/cache/scratch/plan4b-menu-before/`.
- **Kickoff flattens nested menus** (Sahaj's screenshot: "Phone" showed one mixed list), so each
  phone became a top-level category (R9, `8b49040`). `kbuildsycoca6 --menutest`: `Xiaomi 11T
  Pro/` 18 entries, `edge 50 pro/` 55; no `Phone`. No Xiaomi pin needed re-pinning.
- **Pass 1, both phones attached:** `device_test.py --only 1 … 23` **20/20 PASS** on the final
  build (item 23 checks the top-level layout).
- **Items 24–26 and the hand check:** the scripted manual items (900 s waits per step) kept
  timing out against chat round-trips, so the behaviour was checked by hand and read back from
  the lanternd journal:
  - Quit then start with both phones plugged: both waiting, two "… is plugged in" notices.
  - Tray: checking the Xiaomi then the Motorola switched phones; unchecking set `off:true`.
  - Autoconnect on (item 24 run): the switched-off Xiaomi stayed off for 15 s after a real
    replug.
  - Autoconnect off: a real replug (≥10 s) showed "Xiaomi 11T Pro is plugged in" and the phone
    waited; its tray row connected it (item 25 PASS in one run); Connect on the notice was ready
    1.2 s later. Short pulls (~3 s) logged "back within the unplug grace; not asking again".
  - Connect from an app: `lantern open --phone 20e9318 com.android.settings` while disconnected
    gave "Connect your Xiaomi 11T Pro"; its Connect opened Settings 1.4 s after the click
    (`opening the requested app`, window `win=1`).
- **Item 8 (USB yank, `screen_off = true`):** the helper's Cleanup set the panel on 0.3 s after
  the yank (`cleanup: panel on`, SurfaceFlinger power mode 2); Android's own 60 s timeout slept
  it before Sahaj answered in chat, so the y/n question failed. Plan-next: read the panel state
  from logcat instead of asking.
- **Not re-run on this build:** item 21 (unlock, Motorola) and item 14.
- **Found during acceptance, fixed:** the start-up stale-live timer could fire before adb's first
  device list (`3dfc231`); `adb reconnect` leaves the Xiaomi in a non-adb USB mode until a
  physical replug, so replug is manual-only.
- **Plan-next findings:** a replug's "is plugged in" notice replaces a pending "Connect your
  <phone>" notice and drops the app to open; `released()`/`baseline()` in the suite need the
  panel On, so a phone asleep on its own timeout fails "phone released after stop"; the manual
  items should not depend on chat-speed answers.

### Plan 2 acceptance (`tools/device_test.py`, Xiaomi 20e9318, 2026-11-10)

The Plasma session was **locked** (Sahaj away), and a locked session sends windows no frames, so
the window items ran in a private headless KWin (`--nested`, new in Task 10). The Motorola was not
attached.

- `--nested`: **12/12 automatic PASS**, three runs (one with `--signal=KILL`). Item 12 read
  `text=Tiếng Việt 👍việ`; item 13 got the phone's copy into Klipper 0.04 s after Ctrl+C.
- Without `--nested` on the locked desktop: 7/12. Items 4, 6, 12 and 13 fail only because the
  window gets no frames (no configure acks, debug steps never start), and item 5 fails because item
  4 killed its window. 1–3, 7 and 9–11 pass there.
- Not run (need Sahaj or the other phone): items 8 and 14 (`--manual`), and the Motorola check.
- After the final-review fix wave: `--nested` **12/12 PASS** again (scratch `XDG_RUNTIME_DIR`,
  real-session KWin config mtimes and `kwin_wayland`/`ksecretd`/`xdg-desktop-portal-kde` pids
  unchanged). Also on the device: text bound to its window (TestActivity window on display A
  typed `alpha`, Settings then took the IME to display B, A's next `text:` was dropped with
  `ime op=commit dropped len=4: typed for display A, the keyboard is on display B`), a
  left-enabled TestActivity disabled on relink, and lanternd waiting for the previous helper
  before the companion update.
- Real desktop, unlocked (2026-11-10, after the merge): `python3 tools/build.py install &&
  python3 tools/device_test.py` **12/12 PASS without `--nested`**. Item 12 read
  `text=Tiếng Việt 👍việ` through real window focus; item 13 got the phone's copy into Klipper
  0.077 s after Ctrl+C; item 7 restored the phone 0.9 s after the kill.

### Plan 3 device acceptance (2026-11-13, both phones attached, desktop unlocked)

- `LANTERN_SERIAL=20e9318` set in the systemd user environment for the run (both phones were
  plugged in), then `python3 tools/build.py install && python3 tools/device_test.py`: **17/18**;
  item 20 failed on two test-script bugs (busctl took `-1` as an option; the tray's bus name was
  taken before `baseline()` restarted lanternd), fixed in `14f4a7c`; `--only 20` then **PASS**
  (paused 0.6 s after the tray's Disconnect, phone restored 0.4 s later, ready 1.3 s after
  Connect). So **18/18 automatic PASS**. The tray screenshot is in the item's log dir.
- Two-phone check (Review Focus 1), `LANTERN_SERIAL` unset again: with the Xiaomi served, the menu
  held 15 Xiaomi-only, 3 shared (`X-Lantern-Serials=20e9318;ZD222LMDFV;`) and 52 Motorola-only
  entries, including `Files (work)` / `Play Store (work)` / `Authenticator (work)`. `lantern
  disconnect` paused the Xiaomi (restored: LatinIME, stay-awake 15) and lanternd went straight on
  to the Motorola (`serve_next`); its record got `"name":"edge 50 pro"` (its `device_name`), and
  after its full sync the counts were unchanged (no Xiaomi entry pruned). `lantern open
  com.android.calculator2` (Xiaomi-only) then gave `app not on this phone` and `connect notice:
  Connect your Xiaomi 11T Pro`.
- Left as found by the run: the Motorola is served, the Xiaomi is paused (replug it or click
  Connect in the tray).
- Still to check by hand: open the tray menu on the Plasma panel and look at it.

To re-run: in the worktree, with the desktop **unlocked** (item 20 needs the real desktop and its
session bus; there is no `--nested` equivalent for it). `build.py install` restarts lanternd from
the Plan 3 build: the phone panel goes off and stay-awake reads 7.

```sh
cd .worktrees/plan3
python3 tools/build.py install && python3 tools/device_test.py
```

Expected: **18/18 automatic PASS** (items 1–7, 9–13 and 15–20; 8 and 14 stay `--manual`). With
both phones plugged in, `systemctl --user set-environment LANTERN_SERIAL=20e9318` first (and
`unset-environment` after). Still deferred:
- Plan 2's remaining deferred checks 2–6 below (manual USB unplug items 8 and 14, Motorola work
  profile, a real PC input method, reboot mid-session, two windows on the real desktop).

**Plan 2 deferred checks, with the commands to run:**
1. ~~Real desktop, unlocked~~ — done, see above.
2. With Sahaj, cable in hand: `python3 tools/device_test.py --manual --only 8 14`.
3. Motorola edge 50 pro (work profile, user 10): with only it attached (or `LANTERN_SERIAL=<its
   serial>`), check the menu has "Files (work)" with the badged icon, open it from the menu
   (`lantern open --user 10 com.google.android.apps.nbu.files`), check the title is
   `Files (work)` and the taskbar icon is badged, and type into its search field.
4. Typing with a real PC input method: start ibus or fcitx5 with a Vietnamese engine, type
   `Tiếng Việt` into the companion's test screen (or any phone app) on the real desktop.
5. Reboot mid-session (see "Still unverified" below): the companion gives the keyboard back
   after the phone restarts with the Lantern keyboard still selected.
6. Two windows on the real desktop: type into the test screen, click a second Lantern window's
   text field, type there, and check nothing typed lands in the other window's field.

### Plan 4a device acceptance (2026-11-13, three phones attached, desktop unlocked)

Installed from the branch (`build.py install`, helper `c0d475e7…`).

- **Xiaomi `20e9318`** (`LANTERN_SERIAL=20e9318`, `device_test.py`): **19/19 automatic PASS**,
  including item 22 `swipe_phone_never_prompts` (21.9 s).
- **Motorola `ZD222LMDFV`** (`LANTERN_SERIAL=ZD222LMDFV`), Sahaj typing the PIN:
  - Task 1 step 5: a PC copy while locked logged `lock: phone locked (clipboard)` once and wrote
    nothing; after the unlock, `lock: phone unlocked` and `clip: held PC copy (27 chars) set on
    the phone` within 0.2 s of each other.
  - Item 21 right-PIN pass, twice: "Unlock your edge 50 pro" 0.2 s after the copy,
    `deviceLocked=0` 3.5–3.9 s after lanternd sent the unlock, the panel `powerMode=Off` again,
    and the tag pasted into the test screen (`LanternTest: text=lantern-unlock-…`).
  - Item 21 as a whole FAILED twice, both times only because Sahaj typed the right PIN in the
    wrong-PIN step (he confirmed). The wrong-PIN pass was then done by hand: the tray's
    **Unlock edge 50 pro…** row (row 13) prompted, one wrong PIN gave exactly one
    `unlock: still locked`, "That PIN didn't unlock edge 50 pro", the phone still locked and the
    panel off. A careful retry from the tray row unlocked it (`ok in 3685 ms`) and wrote the
    held PC copy.
  - Two dialog answers that were not 4–16 digits were refused on the PC ("Couldn't unlock …",
    nothing sent). One more attempt was a mistype: Android's keyguard registered about half the
    key events of every successful unlock (diagnosed from the `NumPadKey` userActivity lines in
    `logcat -b all`; every successful unlock showed the same count, so Lantern drops no digits).
  - Real use in between: three more unlocks from the notification, each with the held copy
    written once.
- Not re-run: item 21 end to end in one pass. All of its assertions were seen on the device
  above, across the two runs and the manual steps.
- Afterwards: `LANTERN_SERIAL` unset, lanternd restarted (it served the Xiaomi, the first phone
  online), the PC clipboard restored by the suite.

### Field findings on the Motorola (2026-11-13, Plan 2 build)

Seen by Sahaj on the installed Plan 2 build with the Motorola edge 50 pro. Finding 1 is addressed
by Plan 4a (device-checked 2026-11-13); Plan 5 works on 2 and 3 (device results pending).

1. **Fixed by Plan 4a (device-checked 2026-11-13).** Clipboard is dead while the phone's PIN keyguard is locked (`dumpsys trust` deviceLocked=1):
   apps render behind the keyguard (ALWAYS_UNLOCKED) but Android returns null for every clipboard
   read, so pastes are empty and the helper's listener silently drops phone copies;
   setPrimaryClip still 'succeeds'. Unlocking once with the PIN fixed it (stay-awake keeps it
   unlocked). The Xiaomi has a swipe keyguard (deviceLocked=0). Plan 4a: the helper reports
   `locked{reason}` when the lock gets in the way and holds the PC copy until the unlock;
   lanternd shows "Unlock your {name}" (and the tray an Unlock row), asks for the PIN in a KDE
   dialog and the helper types it on display 0 (one checked attempt); blocked opens reopen.
2. default_input_method became Gboard mid-session (journal still recorded set=Lantern IME; cause
   unknown, logcat had rolled). Under IME policy LOCAL, Gboard then popped up inside the PC
   window. Re-selecting the Lantern IME (`ime set dev.lantern.companion/.LanternIme`) fixed it.
   Also enabled_input_methods' journaled orig already contained the Lantern IME (a leftover from
   an earlier session). **Plan 5:** the leftover is fixed (originals are cleaned of the Lantern
   keyboard, and every restore strips it; item 36). The mid-session switch's cause is still
   unknown; the helper now logs `keyboard: default_input_method is <id>, not the Lantern
   keyboard` with a timestamp when it happens (item 37), so logcat around it can be captured.
3. Ctrl shortcuts don't reach the remote Windows session in Windows App
   (com.microsoft.rdc.androidx, work profile), while typing works and Ctrl+A/C/V work in ordinary
   Android text fields. Hypothesis (unconfirmed): injected KeyEvents carry deviceId
   VIRTUAL_KEYBOARD and scanCode 0 (Input.java:146), and RDC uses scan codes for non-text keys.
   Fix idea: fill scanCode from a keycode->evdev table in the helper (no protocol change); confirm
   first with a probe. **Plan 5:** the probe (`tools/key_probe.py`, `KeyProbe`) and the scan-code
   fix (Task 5) are built; probe verdict and Sahaj's Ctrl+A/C/V hand check: *pending
   acceptance*.

### Still unverified
- **All of Plan 6 on a device** (pending acceptance above): the listener, the grant and revoke,
  the trampoline click and the test items 38–42 are host-tested only (and spike S8 for the phone
  facts). The open facts the run sheet records: whether Plasma sends `ActivationToken` before
  `ActionInvoked` for a default-action click; the order of Plasma's signals on a real click
  (`ActionInvoked` before `NotificationClosed` is assumed from Plasma's source); which
  `NotificationClosed` reason an expired popup gets, and whether a click in the notification
  history sends `ActionInvoked`; whether Plasma's signals are targeted or broadcast; whether Do
  Not Disturb is readable on his Plasma; what real Plasma returns for a replace aimed at a
  restarted notification server, and a plasmashell restart with phone notifications on screen;
  whether `getLaunchedFromUid()` reads 2000 for the helper's start; whether a trampoline frame
  flashes; whether the system drops a listener entry by itself when the companion is
  uninstalled; work-profile delivery to the user-0 listener; whether revoking
  `POST_NOTIFICATIONS` kills the companion on these phones; the Motorola's one-time-code
  redaction, and whether Android 17's `redact_otp_from_untrusted_listeners` affects the Xiaomi;
  the grant after a phone reboot.
- **All of Plan 4c on a device** (pending acceptance above): two live sessions at once, the
  clipboard fan-out, unlock per phone, G9's prompt at connect, a replug keeping an offered app,
  notices closing when lanternd stops, and the PIN dialog killed at stop (R10).
- The Motorola work-profile catalogue, badged icons and the `Files (work)` title (Task 5/6/10).
- Typing on the real desktop: real focus, a physical `abc`, and any real PC input method (none
  runs on this PC: no ibus, no fcitx5). The composition path ran only through `LANTERN_DEBUG_INPUT`
  steps in a headless KWin.
- The keyboard restore after a USB yank (item 14). Helper death (`kill -9`) and a clean stop are
  device-verified (Cleanup restores LatinIME in about 0.6 s).
- The keyboard-less fallback session on a device (`ime set` refused → stay-awake-only session,
  IME policy HIDE). Host-JVM tested only; forcing it needs a hand-made settings change.
- The companion's watchdog switch on a device (link lost and nothing else restored the keyboard).
- **Reboot mid-session** (host-JVM tested only, `ImeWatchdogTest`): with a session live, reboot
  the phone (`adb reboot`) with lanternd stopped or the cable out, unlock it, and check that within
  about 5 s `settings get secure default_input_method` reads the original keyboard again, logcat
  `LanternCompanion` shows `ime created; no helper link: ...` then `ime_restored` and
  `ime_restore done`, and that the next session restores `enabled_input_methods` and stay-awake
  from the journal. Not run because a reboot is disruptive to Sahaj's phone.
- A real password manager's secret hint (tested with a throwaway ext-data-control client, not
  KeePassXC).
- **Encoder crash on resize (observation, not fixed):** in Task 9, 1 of 3 window opens died on the
  first resize to 1024x740 in a nested KWin: `c2.qti.hevc.encoder` "work failed to complete: 14",
  then `video stream failed: fatal codec error: ... Pending dequeue output buffer request
  cancelled`. In Task 10 it did not recur: 0 codec errors in 23 window opens across six suite
  invocations (window logs and logcat checked). `DrainLoop` treats `IllegalStateException` as fatal; worth a look with Plan 1's "failed
  resize" item.
- Plan 3 on a device beyond items 15–20 and the two-phone check: the tray menu opened by hand on
  the Plasma panel, re-registration after a plasmashell restart (host-tested only), Quit and the
  Lantern launcher, start-at-login toggling, Undo phone setup from the tray.
- From Plan 1: app-started rotation on a real device, long runs with 5–6 encoders, interactive
  play in games. (Third-party notification clicks are Plan 6's, above.)

## Layout

| Path | What |
|---|---|
| `android/helper/` | Java helper. It runs as the shell user via `app_process` and owns the virtual displays, encoders, input, power, settings, the companion link and the phone clipboard. Built with `source ~/.local/opt/pd-toolchain/env.sh && python3 tools/build.py helper`; host-JVM tests run as part of the build. |
| `android/companion/` | Companion APK `dev.lantern.companion`: `LinkProvider` (the link), `LanternIme` (the invisible keyboard), the launcher catalogue, the notification listener `Notifs` (pure rules in `NotifRules`, `NotifTable`, `NotifGate`) and the click trampoline `NotifOpen`, `LinkReceiver` (test-only `TEST_ACTIVITY` and `TEST_NOTIFY`) and the disabled `TestActivity`. Built without Gradle by `python3 tools/build.py companion`. |
| `host/proto/` | Rust crate `lantern-proto`: the wire protocol v1 and golden vectors that both sides test against. |
| `host/lantern/` | Rust crate `lantern`. `lantern daemon` is lanternd: device tracking, helper and companion deploy, session, window IPC, KDE menu catalogue for every phone (`daemon/catalog.rs`), commands and the published view (`daemon/control.rs`), PC clipboard (`clipboard/`), settings file (`settings.rs`), the tray (`tray/`: `menu.rs` pure menu model, fixed row ids 1, 4–12, 14, 15 (retired), 16 (screen off) and 17 (Show phone notifications) plus `100n`, `100n+1`, `100n+2` per phone slot and `100n+50` Remove children, `sni.rs`, `dbusmenu.rs` with submenus, `mod.rs`), desktop command env (`desktop.rs`), the unlock prompt (`unlock.rs`: PIN dialog, `Pin`, the tray's `Request` handle), notifications with actions (`notices.rs`), the connect prompt (`connect.rs`: "… is plugged in" / "Connect your …" / "Plug in your …"), phone notifications in KDE (`notifs/`: the task, `table.rs` per-phone table and rate limiter; the access step is in `daemon/companion.rs`), the pure connect rules (`daemon/phones.rs`), per-phone names and `menu.json` (`naming.rs`). `lantern open [--phone S] <pkg>` is one process per window (winit/wgpu, VA-API decode, text input; `window/resolve.rs` picks the phone without `--phone`). `lantern status` prints the daemon state; `lantern connect`/`disconnect [<serial>]` switch a phone on and off. `lantern undo-setup` reverses the phone setup. |
| `docs/protocol.md` | The wire spec, including the companion link. Keep it in step with both sides. |
| `docs/spikes/RESULTS.md` | Risk-spike measurements, plus the Plan 2 IME display policy finding. |
| `tools/build.py` | Targets: `helper`, `companion`, `all`, `install` (also the Lantern launcher `dev.lantern.Lantern.desktop`), `uninstall` (runs `lantern undo-setup` best effort, removes the launcher). |
| `tools/key_probe.py` | Ctrl-shortcut probe for Windows App (field finding 3): types four encodings of Ctrl+Backspace through the helper jar's `KeyProbe` into the focused remote field, then `--readout "<line>"` judges which work. Needs `--serial`; never runs on its own. |
| `tools/device_test.py` | On-device acceptance suite, items 1–42 (see its docstring; the list below dates from items 1–26; 38–42 are Plan 6's notification items, 39 runs only when named in `--only`, 42 needs `--manual`; `--restore-permissions` puts back the companion's `POST_NOTIFICATIONS` after a run): `--manual` adds 8, 14, 21, 24, 25 and 26 (replugs, PIN, Connect click; each wait for Sahaj prints `>>>` and lasts up to 900 s; the suite never uses `adb reconnect`), `--only N…` (numbers or names), `--nested` (headless KWin for a locked desktop; items 20 and 26 still need the real session bus), `--state`. The preflight pins `LANTERN_SERIAL` (restored afterwards), so other phones may stay plugged in, except for items 24–26: they lift it and refuse to run while another phone is attached (run them as their own pass). |

## Environment facts
- Phone: Xiaomi 11T Pro, serial `20e9318`, Android 17 / SDK 37, LineageOS 24, swipe keyguard, USB
  only. Friendly name (`settings get global device_name`) "Xiaomi 11T Pro"; `ro.product.model`
  is `2107113SG`. Its originals: `stay_on_while_plugged_in` 15, keyboard
  `com.android.inputmethod.latin/.LatinIME` (also the whole `enabled_input_methods`).
- Also used: a Motorola edge 50 pro, Android 16, users 0 and 10 (a managed work profile with
  `no_debugging_features`); its `stay_on_while_plugged_in` original is `0`.
- Rust is in `~/.cargo/bin`, which is not on the agent tool's PATH. Prefix commands with
  `export PATH="$HOME/.cargo/bin:$PATH"`. Work in `host/` (`cargo test --workspace --offline`):
  305 tests (1 ignored) on the Plan 3 branch. The helper build runs 170 host-JVM tests, the
  companion build 41. Tests that spawn `lantern daemon` set `DBUS_SESSION_BUS_ADDRESS` to a dead
  socket; tray tests run on a private `dbus-daemon`, never the real session bus.
- Motorola edge 50 pro serial: `ZD222LMDFV`. PIN keyguard (deviceLocked=1 until unlocked once).
- The FFmpeg, VA-API, Wayland and clang dev headers are installed. The GPU is Intel (renderD128).
- The companion signing key is `~/.local/share/lantern/companion-signing.p12`
  (`LANTERN_COMPANION_KEY`); `build.py` pins its certificate into the helper (`CompanionPin`).
- Commit with the repo's usual author identity (`git log -1 --format='%an <%ae>'`).
- What Lantern leaves on the phone:
  - Always: `/data/local/tmp/lantern-helper-<sha256>.jar` and the companion app.
  - While the `notifications` setting is on (Plan 6): the companion's entry
    `dev.lantern.companion/dev.lantern.companion.Notifs` in `secure
    enabled_notification_listeners` (granted with `cmd notification allow_listener`, removed
    with `disallow_listener` when the setting is off at a connection, and by Remove /
    undo-setup). After an acceptance run, until `device_test.py --restore-permissions`: the
    companion's `POST_NOTIFICATIONS`.
  - During a session: `/data/local/tmp/lantern-session.json`, a journal of the originals of
    `stay_on_while_plugged_in`, `enabled_input_methods` and `default_input_method`. While a
    session is live, stay-awake reads 7, the keyboard is `dev.lantern.companion/.LanternIme`
    (appended to the enabled list), and the panel stays on unless `screen_off = true` (then it
    is off; Cleanup turns it back on only when the session turned it off).
- Any helper or daemon death restores the phone, through the setsid Cleanup child and the persisted
  journal; the companion's watchdog is the last line for the keyboard, also after a phone reboot
  or battery death mid-session (it persists `ime_prev` in device-protected storage and arms when
  the Lantern IME is created with no link). After such a reboot, stay-awake (7) and the Lantern
  entry in `enabled_input_methods` stay until the next session restores them from the journal.
- Lantern's PC-side files: `~/.config/lantern/settings.toml` (Plan 3; `autoconnect` from 4b,
  `notifications` from 6), the device suite's own state
  `~/.local/state/lantern-device-test/state.json` (the companion's original
  `POST_NOTIFICATIONS` per phone, read by `--restore-permissions`), the device records
  `~/.local/state/lantern/devices/<serial>.json` (`name`, `companion`, `off`, `live`,
  `connected_at`, `serial`, and from Plan 6 `notif_access`; `.lock` beside them),
  `~/.local/state/lantern/menu.json`
  (Plan 4b: the primary phone), the menu entries `~/.local/share/applications/lantern.*.desktop`
  (Plan 4b: one per phone and app, `X-Lantern-Serial=`; until the migration runs, Plan 3's shared
  `X-Lantern-Serials=`), the folder files `lantern-phone[-<tag>].directory`, icons in
  `~/.local/share/lantern/icons/`, and the launcher `dev.lantern.Lantern.desktop`.
- A locked Plasma session gives windows no frames. Window checks then need `--nested` (or
  `kwin_wayland --virtual --no-lockscreen --socket <name>` and `WAYLAND_DISPLAY=<name>`); that
  compositor gives no keyboard focus, hence the `focus` debug step.

## Plan 2 architecture (decisions Sahaj may override)
- **Companion link.** An app cannot dial the helper (SELinux denies `connectto` on shell sockets;
  the network policy drops the companion's loopback TCP). The helper creates two pipes and hands
  them to the companion's shell-only provider (`content://dev.lantern.companion.link`, `call("link",
  token, {in, out})`, permission DUMP plus a caller-uid check). Before the call it verifies the
  provider's owner: package `dev.lantern.companion`, its uid in user 0, and exactly one signer
  equal to the pinned certificate (`CompanionTrust`). On any mismatch it releases the provider and
  runs without the companion. Holding the provider keeps the companion's process unfrozen. Any
  new phone-side IPC that carries tokens or text must keep that check.
- **Startup order.** The helper waits up to 3 s for the companion, then `Session.start`, then the
  hello reply, so lanternd allows 20 s for the reply (the keyboard-less fallback path takes about
  9 s). lanternd waits for the previous session's helpers before it updates the companion (an
  update kills the companion's process). `ime_prev` (the original keyboard) is a link-only
  message sent after `Session.start`;
  the catalogue starts only on the link-only `sync` sent from the session-up hook, so no bulk
  data waits in the Router's pre-hello buffer.
- **Keyboard.** Journaled before any change, restored in reverse by the helper, by Cleanup on
  helper death, and by the companion's watchdog (5 s after the link is lost or after the IME is
  created with no link, e.g. after a reboot, from a persisted `ime_prev`, with retries and a
  fallback keyboard). Each restore applies only while the setting still holds Lantern's value. If
  the switch fails, the session falls back to stay-awake only and reports
  `companion{unavailable, "keyboard switch failed: …"}`; a session never fails for the keyboard.
- **IME display policy rule.** Lantern displays use `LOCAL` only while the session selected the
  Lantern keyboard, `HIDE` otherwise. Under `HIDE` Android keeps the IME bound to the launcher on
  display 0 and commits never reach the app; under `LOCAL` any keyboard that draws would draw into
  the PC window. `AppDisplay.open` takes it as `lanternIme` (the session's
  `ImeSetup.Started.imeSelected`).
- **Text vs keys.** The window sends a key event when Ctrl/Alt/Super is held or the text equals
  what the US layout gives for that key; any other text goes as an `ime commit`, and preedit as
  `compose`/`finish`. lanternd forwards `ime` only up to `MAX_IME_TEXT`.
- **Test readback.** `TestActivity` (one EditText; logs `text=<content>`, tag `LanternTest`) is
  disabled except during tests. The shell cannot `pm enable` another package's component, so it is
  toggled with the companion's DUMP-only broadcast `am broadcast --user 0 -n
  dev.lantern.companion/.LinkReceiver -a dev.lantern.companion.TEST_ACTIVITY --es enabled
  true|false` (result 1 = done). Window debug steps (`LANTERN_DEBUG_INPUT`) gained `text:`,
  `compose:`, `finish`, `key:Ctrl+X` and `focus`.
- **Menu catalogue.** `lantern.<pkg>[-u<N>].desktop` entries in `~/.local/share/applications` with
  `Categories=X-Lantern` and ownership marker `X-Lantern-Serial`, gathered into a "Phone" submenu
  (`lantern.menu`, `lantern-phone.directory`). Prune only users that sent at least one app in a
  full sync whose count matched, so a paused work profile keeps its entries. Window titles use the
  helper's `opened.label` plus " (work)" / " (user N)"; the app_id is unchanged.
- **Clipboard.** lanternd reads and sets the PC clipboard through `ext_data_control_v1` on its own
  thread; the helper listens on a `lantern-clip` HandlerThread (with `ClipboardManager.mHandler`
  redirected by reflection). Each side suppresses only the echo of what it last received, and
  any other local change clears that; the helper dedupes Android's double listener fire by clip
  timestamp. KDE secret hints and Android `IS_SENSITIVE` clips are never synced; no text is logged.
- **`lantern undo-setup`.** Refuses whenever lanternd answers on its socket, in any state (idle
  includes retry backoff). Otherwise it runs the helper's `--forget` (restores any journaled
  setting that still holds Lantern's value, deletes Lantern's files in `/data/local/tmp`),
  uninstalls the companion, removes that serial's menu entries and icons, and deletes the device
  record (kept if a phone step failed). Exit 0 only if every step succeeded.
- **Companion install.** lanternd installs or updates the companion before each session and shows
  "Lantern set up your phone" the first time (record in `~/.local/state/lantern/devices/`). A
  failed install leaves a session without the companion and one notification per daemon run.

## Plan 4c decisions (Sahaj may override)
The design (`docs/superpowers/specs/2026-11-14-lantern-multi-phone-design.md`, G6–G9) left these
to the builder; the plan's numbering:

1. **Window ids** come from one registry for lanternd's lifetime: unique across phones, never
   reused within a run. Single-instance focus keys on `serial|pkg:user`.
2. **`lantern status` top level** describes the *default phone*: the phone whose session came up
   most recently in this run; else `starting` for the first phone in view order whose start is
   in flight, else `paused`, else `idle`. `windows[]` entries gain an optional `phone`.
3. **An `open` without `phone`** (old pins, hand-typed commands) goes to the default phone, with
   Plan 3's "app not on this phone" check against it.
4. **Connect rules:** `on_plug` lost its `wanted` argument. A `live` phone connects, and so does
   a phone with autoconnect on and not `off`, whatever else is live. Plan 4b decision 4 and the
   tray's row 15 ("Lantern connects one phone at a time") are retired; id 15 is never reused.
5. **Pending connect-and-open requests are independent per phone.** A choice for one phone no
   longer drops another phone's request. Disconnect and Undo drop that phone's own.
6. **Undo:** one at a time. Commands for other phones run normally during it. A Connect for the
   phone being undone, and an Undo of a second phone, are refused with a notification saying why.
7. **Clipboard fan-out goes through the PC selection:** a phone copy reaches the other phones when
   its own PC selection event comes back. Without a PC clipboard phone copies reach no other
   phone. Phone texts in flight to the PC (at most 8) make a stale echo go nowhere and keep a
   burst from echoing a copy back to its source.
8. **Fan-out sends** `try_send` to every live helper first; helpers whose queue is full share one
   1 s wait. A wedged helper ends only its own session.
9. **G9 is helper-side:** at session-up the helper reads its lock on its `lantern-clip` thread
   and, if sure it is locked, opens a stretch with `locked{reason:"session"}`. lanternd shows the
   usual "Unlock your {name}". A swipe phone reads `deviceLocked=0` and never prompts. Each new
   helper session checks once.
10. **Unlock dialogs:** a click for phone B while A's dialog is open is queued, at most one per
    phone, and B's dialog opens when A's closes if B is still in that stretch.
11. **A PIN is sent only to a phone whose session is up and whose lock stretch is open**
    (`Hub::send_unlock`); the prompt pins a dialog to its stretch's serial.
12. **`adb forward tcp:0`:** each session takes the port adb chose (no free-port race).
13. **The companion-install failure notice** is once per phone per run.
14. **The start-up stale-live check** runs once adb's first device list was handled and the grace
    passed, or at the latest grace + 30 s after start.
15. **Notices on exit:** when lanternd stops (Quit or a signal), the connect and unlock prompts
    close every notification they show; lanternd waits at most 3 s for that.
16. **kdialog texts** (the Remove confirm and the PIN dialog) are `<qt>…</qt>` with the phone name
    escaped.
17. **A `menu.json` rerun** picks as primary the serial that owns the most per-phone entries at
    legacy (unsuffixed) stems, before the pin/entry rules.
18. **A replug keeps an offered app:** a `PluggedIn` that replaces a shown "Connect your {name}"
    keeps its app; its body names the app and its Connect opens it.
19. **Tray tooltip** with several live phones: `Connected to {a} and {b}`, or `Connected to {n}
    phones` for three or more; a live phone that isn't ready shows first.
20. **Suite:** `--pair` runs the two-phone items. The second phone is `LANTERN_OTHER_SERIAL`, else
    the only other attached phone. Manual waits last `LANTERN_MANUAL_WAIT` (default 3600 s), and
    the suite never reads stdin.

Also settled during execution (ledger rulings):
- **R1/R4:** device steps deferred to one acceptance run, verified from the lanternd journal and
  logcat (never `adb reconnect`, no tight interactive waits).
- **R3:** host-test isolation binding for every task (scratch XDG, dead or private bus, stubbed
  desktop tools with markers, fingerprint of Sahaj's real files before and after).
- **R5:** a replug inside the unplug grace during items 8/14 fails at once ("plugged back within
  the unplug grace; redo with the cable out >= 15 s").
- **R6:** a catalogue tag is taken by another open sync window with the same tag too (the first
  window keeps it).
- **R8:** a phone's restart waits for its own background close (at most 5 s, then that close is
  aborted), so an old close can't remove a same-port new forward; quitting aborts closes still
  running after 10 s.
- **R9:** phone names escaped in the tray tooltip body; a failed `unlock_result` after its stretch
  ended is only logged; a queued unlock click is dropped when that phone unlocks.
- **R10:** Disconnect and the start of an Undo send the connect prompt `Gone` for that phone (its
  notice closes and an offered app is dropped); a PIN dialog still open when lanternd stops is
  killed (an async `kill_on_drop` child read into a wiping buffer) instead of holding the
  runtime's shutdown up to systemd's 90 s; `device_test.py`'s `busctl monitor` parser reads header
  keys from header lines only, and item 33 waits on the journal's `unplugged (offline past the
  grace)` instead of sleeping.

## Plan 4b decisions (Sahaj may override)
The design (`docs/superpowers/specs/2026-11-14-lantern-multi-phone-design.md`) left these to
the builder; the plan's numbering:

1. **Primary phone keeps the old names.** The migration picks as primary the phone with the most
   legacy entries pinned in Plasma's task manager (`launchers=` in
   `plasma-org.kde.plasma.desktop-appletsrc`, read only), then the most legacy entries, then the
   smallest serial. On this PC the only pinned Lantern launcher is
   `lantern.com.microsoft.rdc.androidx-u10.desktop`, so the Motorola becomes primary and the
   Xiaomi's apps get new names (re-pin them once). On a fresh install the first phone that starts
   a session is primary. Recorded in `~/.local/state/lantern/menu.json`.
2. **Names.** `tag(serial)` = `[A-Za-z0-9_]` kept, anything else `_`, at most 64 chars. app_id
   `lantern.<pkg>[-u<N>]` (primary) or `…-p<tag>`; `windows.json` key `<pkg>[:<N>]` or
   `…@<serial>`; category `X-Lantern-<tag>`; folder `lantern-phone-<tag>.directory`, a
   **top-level** category of the application menu named after the phone (Ruling R9: Plasma 6
   Kickoff flattens nested submenus, so the planned "Phone" parent showed one mixed list; the
   parent and Lantern's own `lantern-phone.directory` are gone, removed at lanternd's next
   start only if that file is byte-for-byte Lantern's). A second
   serial with the same tag is refused with a warning; the first phone's files stay untouched
   (and a refused phone's legacy files are kept, Ruling R4).
3. **`live` is cleared by** a real unplug (absent past the grace), unchecking, Undo, being
   switched away for another phone (or left waiting while another connects, R5), the tray's
   **Quit**, and lanternd starting while that phone stays absent for the whole grace.
   SIGTERM/SIGINT keep it. (Plan 4c: there is no switching away any more, so those two cases are
   gone; Quit clears every phone's `live`.)
4. ~~**With autoconnect on and another phone live,** a newly plugged phone is not connected but
   gets "… is plugged in", so one click switches to it.~~ **Superseded by Plan 4c decision 4:**
   it connects; other live phones keep their sessions.
5. **`LANTERN_SERIAL`:** lanternd ignores every other serial (not listed, never prompted or
   started); CLI commands naming another serial are refused with "phone <s> is not served:
   lanternd serves only <c> because LANTERN_SERIAL=<c> is set". The bypass applies when the
   phone comes online; an explicit Disconnect still switches it off.
6. **Undo keeps the record:** sets `off`, clears `live`, sets `companion:false` only when the
   phone steps succeeded (so a new setup shows "Lantern set up your phone" again).
7. **No settings part = autoconnect on** (tests and embedders); lanternd always passes its
   settings handle (default off).
8. **`lantern status`** stays additive: top-level fields describe the live phone (`paused` = no
   live phone and the phone switched off most recently is still plugged); optional `phones`
   lists every known or plugged phone.
9. **Refused opens are lanternd's notification** while its connect prompt runs and the
   notification server answers: `error{"phone not connected; Lantern offered to connect it"}`
   and the window shows nothing. Otherwise the old errors and the window's own notice (naming
   only the `--phone` phone).
10. **The two-minute request** opens the app once (`lantern open --phone S [--user N] -- pkg`)
    when S's session becomes ready. The latest phone choice drops every other phone's request
    (R5); Disconnect/Undo drop that phone's own. (Plan 4c decision 5: requests are now
    independent per phone.)
11. ~~**The tray's one-at-a-time note** (row 15) shows while two or more phones are listed.~~
    **Superseded by Plan 4c decision 4:** row 15 is retired and its id never reused.

Also settled during execution (ledger rulings):
- **R3:** `update_record` takes an flock on `devices/.lock` around its read-modify-write, so a
  lost `off` write can't connect a phone without his say-so.
- **R5:** a named serial that is neither plugged in nor known is refused (no record, no tray
  row).
- **R6/R7:** notification titles are plain text (Plasma renders the summary as text); names are
  escaped in bodies only. Every phone that goes offline while not live gets the same 10 s unplug
  grace (also one released mid-grace by a switch, Disconnect or Undo, which keeps the rest of its
  grace): back within it is a blip and never prompts; past it its notice closes.
- **Prompt health:** lanternd offers Connect only while the notification server answered its
  last `Notify`/`GetServerInformation` (probed every 3 s while unhealthy), so a refused open is
  never silently lost.
- **Remove (tray):** "Remove Lantern from a phone…" submenu, one child per known phone; the
  kdialog answer is pinned to the clicked serial and cancelled, with a notice saying why
  (unplugged, already being removed, or no longer listed), if that phone changed meanwhile.

## Plan 3 decisions (Sahaj may override)
- **Menu entries for every phone** (Sahaj, 2026-11-10; spec §9a updated; **superseded by Plan
  4b**: one file per phone, see `docs/protocol.md` "KDE menu"). One `.desktop` per
  app_id, `X-Lantern-Serials=a;b;` lists the phones that have it (a Plan 2 file with only
  `X-Lantern-Serial=` reads as that one phone). A matching full sync from phone S only takes S off
  entries it didn't list, per Android user that sent apps; an entry and its icon go when no phone
  lists it; unplugging changes nothing; `undo-setup` takes one phone off. Name/icon from the phone
  that synced last.
- **One session at a time** (**superseded by Plan 4b's connect rules**). `select_serial`: `LANTERN_SERIAL`, else the phone being served if
  still online, else the first online one; when the live phone goes offline, the next online one
  starts. The personal fallback serial is gone. Choosing between two phones plugged in at once is
  Plan 4.
- **Friendly name** = `settings get global device_name`, else `ro.product.marketname`, else
  `<manufacturer> <model>`, stored as `name` in the device record after setup; used by the tray
  and the "Connect your …" notices. Phone names are cached per serial in the run loop and
  refreshed when a session becomes ready and on Online.
- **Open refusal.** After the session's first matching full catalogue, an `open` of an app whose
  entry doesn't list the live phone gets `error{"app not on this phone"}`; the window shows
  "Connect your <name>" (or "Connect A or B", "Connect one of your phones") and exits 1. Before
  that sync nothing is refused. While paused: `error{"phone disconnected in Lantern"}` →
  "Lantern is disconnected".
- **Settings** in `~/.config/lantern/settings.toml` through `SettingsHandle` (a `watch`, polled
  every 2 s): `clipboard_sync` (applies at once; while off lanternd neither sends nor applies a
  `clip`, the helper is not told, Ruling R6) and `lantern_keyboard` (next connection). Missing file
  or key = default (on); wrong type = that key's default + warning; an unparseable file = defaults,
  never overwritten (the tray shows "Settings file has an error; using defaults"). Writes keep
  unknown keys, regenerate the header comment and drop other comments.
- **Keyboard off** rides on `hello.keyboard:false` (omitted when true, v1 bytes unchanged; golden
  `control_hello_keyboard_off.bin`). The helper then runs a stay-awake-only session (no IME
  setting touched, no `ime_prev`, `ime` dropped, IME policy `HIDE`) and reports
  `companion{ready, msg:"keyboard off in Lantern settings"}`.
- **Daemon control.** The run loop takes `Command`s (Connect, Disconnect, UndoSetup, Quit) and
  publishes a `View` (phone state + name) that the tray renders. Disconnect pauses that serial
  (pause set before the session closes; an Online for a paused serial starts nothing) until
  replug or Connect. UndoSetup ends the session, waits for the previous helpers, runs
  `undo::run_steps` inside lanternd and leaves the phone paused. Quit exits 0 (waits for an undo
  in progress); `Restart=on-failure` doesn't restart it. `lantern connect|disconnect` send a
  host-only `daemon{cmd}` and print the `status_report`; `status_report.state` gained `paused`.
- **Tray** written directly on zbus 5: `org.kde.StatusNotifierItem` (icon `smartphone`, overlay
  `view-refresh` / `media-playback-pause` / `emblem-warning`, `Passive` with no phone) +
  `com.canonical.dbusmenu`, registered with `org.kde.StatusNotifierWatcher` and again whenever
  the watcher gets a new owner. The menu is a pure function of `View` + settings (`tray/menu.rs`,
  fixed row ids 1–12). Start at login is systemd's enable state, not a TOML key. Undo asks first
  (`kdialog --warningcontinuecancel`), pins the phone's serial at the click and cancels with an
  "Undo phone setup cancelled" notification if it changed while the dialog was open (Ruling R9).
  No session bus or no watcher: one warning, lanternd runs on.
- **Desktop commands** lanternd spawns (`kdialog`, `xdg-open`, `notify-send`) get
  `WAYLAND_DISPLAY`/`DISPLAY`/`XDG_CURRENT_DESKTOP` from `systemctl --user show-environment` when
  missing (`desktop::session_env`, shared with the clipboard).
- **`build.py install`** adds the Lantern launcher (`dev.lantern.Lantern.desktop`, runs
  `systemctl --user start lanternd.service`, no `X-Lantern-Serial`, so the catalogue never
  touches it); `uninstall` removes it. `undo-setup`'s refusal now also points at the tray.
- **Cargo.lock** offline-resolution downgrades (clap, wasm-bindgen, js-sys, toml_edit, winnow)
  were accepted for `zbus`/`toml` (Ruling R7); re-resolve when online.

## Plan 5 decisions (Sahaj may override)
The plan's numbering (details in `docs/superpowers/plans/2026-11-18-lantern-field-fixes.md`):

1. **adb lookup order:** `LANTERN_ADB`, each absolute `PATH` entry, `$ANDROID_HOME` and
   `$ANDROID_SDK_ROOT` `platform-tools/adb`, `~/.local/bin/adb`, `~/Android/Sdk/platform-tools/adb`,
   `/usr/lib/android-sdk/…`, `/opt/android-sdk/…`; the first regular executable file wins.
2. **`LANTERN_ADB` is authoritative:** set but unusable, nothing else is tried (also how tests
   forbid a fallback). A bare name (no slash) means `./<name>` (R5), so the checked file is the
   run one.
3. **No unit or `build.py` change:** other installs use a `LANTERN_ADB` drop-in (README).
4. **Missing adb is logged, not notified:** one error per missing stretch naming what was
   searched, one `info` when found or moved; `track-devices` keeps retrying and logs its spawn
   error once per stretch (R5).
5. **Cleaned originals:** the enabled-list original loses the Lantern IME (absent when nothing is
   left); an absent or Lantern IME original becomes the first keyboard of the cleaned list.
6. **No restore leaves the Lantern IME enabled:** a list changed mid-session loses only its
   Lantern entry. A deleted `default_input_method` is followed by selecting the first other
   enabled keyboard, or `ime reset` when none is left (R9).
7. **Field finding 2 is a probe, not a fix:** the helper logs a keyboard changed mid-session.
8. **The key probe ships in the helper jar** (`KeyProbe`, run with `app_process`).
9. **Scan codes:** every keycode `keymap.rs` sends gets its Linux evdev code, others 0;
   `deviceId` stays `VIRTUAL_KEYBOARD`; the unlock path is unchanged.
10. **Keep or partially revert Task 5** on the probe's evidence (R11: only the scan-code
    argument and its two tests; the fail-closed drop stays; see "Plan 5 device acceptance").
11. **Suite settle:** a phone is settled when lanternd isn't told to ignore it, isn't starting
    it, and reports it plugged exactly when adb lists it; up to 45 s.
12. **New suite items** 35 `adb_found_without_path`, 36 `poisoned_ime_original_heals`, 37
    `keyboard_change_is_logged`, all automatic on `SERIAL`.

## Plan 6 decisions (Sahaj may override)
The design (`docs/superpowers/specs/2026-11-18-lantern-notifications-design.md`, accepted by
default: which notifications, nothing while that app's window has the focus, dismissal phone →
PC only, access over adb) left these to the builder; the plan's numbering, as built:

1. **The grant is journaled first.** lanternd writes `notif_access:true` under the record lock
   *before* it runs `allow_listener`, and clears it when the command reports a failure. A crash
   between the two leaves `true`, and the next Remove then disallows (harmless). A grant whose
   read-back doesn't confirm within 3 s writes the record back to false (R15, wave A), so the
   next connection finds the phone listed, adopts it and shows the notice of decision 4.
2. **Remove disallows when the record says so *or* the phone's list holds Lantern's listener**
   (or the list can't be read). The listener is Lantern's own component, and it goes anyway.
3. **The setting decides, at every connection** (R14, which replaced the plan's first rule that
   a recorded grant is granted only once). Each connection reads the phone's listener list once:
   setting on and not listed → grant; setting off and listed → revoke; unreadable → nothing
   changes and status says "notification access not confirmed". The record `notif_access` no
   longer decides whether a grant is tried, so no crash, timeout or companion reinstall can leave
   access stuck off. Access removed in the phone's own settings comes back at the next
   connection, with the notice of decision 4 shown again; the tray row "Show phone
   notifications" is the off switch. The cost: one more adb read per connection.
4. **One-time notice:** a confirmed grant (or adopting a listing Lantern hadn't recorded) on a
   phone that this connection didn't set up for the first time shows "Lantern now shows your
   {name}'s notifications here", naming the tray row. A first setup says it in "Lantern set up
   your phone" instead. There is no extra record key.
5. **Focus loss is a new host-only `blur`.** It goes window → lanternd only, and lanternd never
   forwards it. Before, a window sent only `focus` on gain, so lanternd couldn't know focus left
   Lantern.
6. **Click flow:** if the window exists and is open, lanternd sends it
   `focus{activation_token}` and sends `notif_open` at once. Otherwise it runs `lantern open
   --phone S [--user N] -- pkg` with `XDG_ACTIVATION_TOKEN` in that child's environment only and
   sends `notif_open` when that window's `opened` arrives, within 10 s. A failed open or the 10 s
   drop the click.
7. **Session identity:** the hub numbers each `session_up` (1, 2, … for the run). Every shown
   notification and every click carries that number, and `notif_open` goes out only while the
   phone's link has the same number. A session's end closes that phone's notifications of that
   session and earlier ones, never a later session's.
8. **`NotificationClosed`:** reason 2 (dismissed) and 3 (closed by a call) forget the key.
   Reason 1 (expired) and 4 (undefined) keep it, so a click from Plasma's history and a later
   phone removal still work. Keeping a dead id costs one bounded table entry.
9. **Rate limit:** per phone, package and user, a burst of 5, then 1 every 2 s (token bucket).
   It counts every non-silent `Notify`, new or replacing. A `silent` update skips the limiter but
   only replaces a tracked key; otherwise it is dropped. Each over-limit stretch ends with one
   log line giving the count.
10. **Opaque key** = the first 16 bytes of SHA-256(per-process random salt ‖ Android key) as 32
    lowercase hex. The salt makes a low-entropy tag unguessable from the key.
11. **Texts:** the summary is the title, or the app label when the title is blank. The body is
    the text escaped for markup. With a menu entry: `app_name` = the app label, icon `""`, hint
    `desktop-entry`. Without one: `app_name` = the phone name, icon `smartphone`. Always hint
    `x-kde-origin-name` = the phone name. One action: `default` labelled "Open".
12. **Test seam:** with `LANTERN_TEST_NOTIF_ANY_SENDER=1` in lanternd's environment, its
    notifications task accepts `ActionInvoked`/`ActivationToken` from any sender, so the suite
    can click with `busctl emit`. Unset, only the server that answered `Notify` counts. The
    suite never leaves it set (R18, R19).
13. **Test notification:** the companion's DUMP-only `TEST_NOTIFY` broadcast posts one on channel
    `lantern-test`, only while the test screen is enabled (a cancel works with it off, wave A).
    The companion declares `POST_NOTIFICATIONS`; the suite grants it for its items and records
    the original in `~/.local/state/lantern-device-test/state.json`. No item revokes it (a
    revoke kills the companion's process): `device_test.py --restore-permissions` puts it back
    at the end of the acceptance run, with the phones disconnected in Lantern. The filter skips
    the companion's own notifications, except channel `lantern-test` while the test screen is
    enabled.
14. **`HelloOpts`** replaces the `keyboard`/`screen_off` bool pair in `start`,
    `start_with_companion` and `handshake`.
15. **Titles and texts get a redacting type**, `lantern_proto::NotifText` (as `SecretPin`). Its
    `Debug` prints only the byte count.

Also settled during execution (ledger rulings):
- **R5:** nothing already in the phone's shade is shown at connect, only notifications posted or
  updated while the session is up (no dump of the shade on every connect).
- **R6:** the writer's deviations from the design were accepted (record before the command, the
  `lantern-test` exemption, `blur`, the task's own health probe, `POST_NOTIFICATIONS` in the
  manifest); the design doc's "Amendments from planning" carries them.
- **R8/R9:** no device item revokes `POST_NOTIFICATIONS`; access after Remove is shown by item 38
  on the Motorola and item 39 on the Xiaomi; work-profile delivery is observed passively; the
  `TEST_NOTIFY` broadcast keeps its title/text arguments (shell-only, test screen only,
  synthetic text).
- **R11:** a malformed `notif_open` key from lanternd is a helper protocol error; a well-formed
  key the companion no longer holds is ignored.
- **R16:** a notification id is only used with the server instance that issued it (a restarted
  Plasma numbers from 1 again): on a new unique name every id and token is forgotten without a
  close. Every U+0000 becomes U+FFFD before a D-Bus string.
- **R17:** `PhoneView` has no notifications field; `lantern status` reads
  `phones[].notifications` from the hub (the tray only has the global toggle).
- **R18:** the suite's bus monitors read `busctl --json=short` and keep only Lantern's and the
  run's own notifications; item 42 refuses a locked desktop or Do Not Disturb and ends its
  history step on its observation (10 minute cap).
- **R19:** `LANTERN_UNPLUG_GRACE_MS` is a suite test seam beside the click seam: a value found
  set is never restored, and the preflight removes a leftover one (a killed run in items 24–26
  or 33 would otherwise leave his unplug grace at 0).
- **R20 (wave A):** R10 (companion: clear on link down, `notif_removed` on eviction, cancel with
  the test screen off), R12 (helper: the display re-check before the trampoline start,
  `notif_state` on companion link loss) and R15 (above), plus tests pinning the 5 s access limit
  and the 30 s token wait, built on `plan6-wave` and merged before the final review.

## Next

1. **Merge wave A** (`plan6-wave`: R10, R12, R15) into `plan6-notifications` and run Plan 6's
   final whole-branch review (it triages every `minor (deferred)` line of the ledger and checks
   the run sheet's steps for phone safety and runnability).
2. **Plan 5 + Plan 6 device acceptance** with Sahaj, one desk session (see "Plan 5 + Plan 6
   device acceptance (pending)"): the Motorola heal evidence, Pass A (now with 38, 40 and 41),
   undo-setup once after `adb kill-server` (lanternd running), Pass B, the Ctrl probe and the
   Plan 5 Task 5 keep/partial-revert decision, item 26 (click Connect promptly), item 38 on the
   Motorola, item 39 on the Xiaomi, item 42 (a real click), then the restore with
   `--restore-permissions`. Record the results here in a separate docs commit.
3. **Merge:** Plan 5 first (`plan5-field-fixes`, fast-forward into `main`), then Plan 6
   (`plan6-notifications` contains Plan 5, so it fast-forwards over it). A partial revert at the
   Ctrl probe is made on `plan5-field-fixes` and `plan6-notifications` is rebased onto it first.
4. If the probe shows `scan` doesn't work in Windows App: the "Next" item that step 6's outcome
   names (`input keycombination`'s encoding, deviceId 0, or a real-keyboard source) in a later
   plan (out of Plan 5's scope).

Still open from earlier lists (later plans):

- Drag and drop from PC to phone: copy the file, then use Android share, falling back to Downloads.
- One phone audio stream.
- Gamepads: the helper must re-attach the UHID controller to the display of the active PC window.
  Spikes showed scrcpy keeps it pinned to the first display. On Linux the GameSir must be held
  open, or it reconnects over and over.
- Pausing a window's encoder while it is minimised, within protocol v1 (see `docs/protocol.md`).
- A latency harness, and the target from spec §9a/§11: no more than 5 ms worse than scrcpy.
- A settings window (the tray holds the few settings today), with a per-app mute for phone
  notifications (until then Plasma's per-application notification settings apply).
- Field finding 2: `default_input_method` changed to Gboard mid-session — find the cause from the
  `keyboard: …` log line and logcat around it; consider re-asserting the Lantern keyboard.

App note: in Microsoft Windows App (`com.microsoft.rdc.androidx`), when a remote session is
letterboxed (its resolution differs from the window's aspect), the cursor is offset by the width of
the black strip. That is Windows App's own mapping bug. Fix: set the connection's display resolution
to "Match current display". If that ever isn't enough, add an optional per-app `--aspect W:H` to
Lantern, so the phone display keeps that aspect and the PC window letterboxes instead.

## Android users / work profiles (`lantern open --user N <pkg>`, 2026-11-08)
- CLI `--user N` (default 0; usage errors exit 2). The window sends `open.user`; app_id is
  `lantern.<pkg>` for user 0 (unchanged) and `lantern.<pkg>-u<N>` otherwise (`-` cannot occur in a
  package name, so no collision); title `<label> (work)` for a managed profile, `<label> (user N)`
  for another user (`<pkg>` when the phone sent no label); `windows.json` key `<pkg>` / `<pkg>:<N>`.
  Single-instance focus keys on pkg+user (test `single_instance_is_per_pkg_and_user`).
- CLI rejects package names outside `[A-Za-z0-9_.]` and `--user` values with a sign or leading
  zeros (exit 2).
- Helper: `UserLaunch` (pure policy, host-tested with a fake) over `DeviceUsers` (IUserManager,
  IActivityManager, IPackageManager, ILauncherApps). Resolves before any display is created and
  picks a route:
  - `DIRECT`: launcher activity from that user's PM, `IActivityManager.startActivityAsUser(…, user)`
    with an explicit component and `MULTIPLE_TASK`.
  - `LAUNCHER_APPS`: when the helper is the shell uid (2000; root skips the check) and the user has
    `no_debugging_features`. Requires the user in `ILauncherApps.getUserProfiles()` (the current
    user's profile group: work profile, private space, clone), resolves with
    `getLauncherActivities("com.android.shell", pkg, user)` and starts with
    `ILauncherApps.startActivityAsUser(null, "com.android.shell", null, component, null,
    ActivityOptions.setLaunchDisplayId(id), user)`. LauncherAppsService checks the profile group,
    not the shell's access to the user, so the MDM restriction does not apply. The intent is built
    by LauncherApps (`NEW_TASK|RESET_TASK_IF_NEEDED`, no `MULTIPLE_TASK`).
    `LaunchTasks` (pure, host-tested) records that app+user's tasks on all displays
    (`getTasks(…, INVALID_DISPLAY)`) before launching: a pre-existing task that lands on the Lantern
    display is reported as `opened.moved` (the window prints one stderr line); if none lands within
    3 s, only tasks NOT in the record are removed (e.g. one that started on display 0). Both routes
    do this (singleTask apps reuse their task even with `MULTIPLE_TASK`).
  - `LEGACY`: user 0 when any hidden user/package check throws (other Android releases):
    `getLaunchIntentForPackage`, as before user support.
  - `running` uses `isUserRunning(user, FLAG_AND_UNLOCKED)`, so a RUNNING_LOCKED user is refused.
  - Task lookup/close/app-exit are by display (`getTasks(…, displayId)` / `removeTask`); the shell
    uid sees and removes user-10 tasks even under `no_debugging_features`.
- **Device result, Motorola edge 50 pro (Android 16), user 10 = managed (MDM) work profile
  with `no_debugging_features`:** `am start --user 10` / `pm list packages --user 10` fail ("Shell
  does not have permission to access user 10"), but `lantern open --user 10
  com.google.android.apps.nbu.files` opens work Files in its own KDE window
  (`lantern.com.google.android.apps.nbu.files-u10`; with Plan 1 the title was `… (user 10)`):
  helper log `route=LAUNCHER_APPS`, `dumpsys activity`: `Display #19` → `Task #18475 … U=10`,
  `launchedFromPackage=com.android.shell userId=10`. Closing the KWin window → `removeTask 18475 ->
  true`, 0 user-10 Files tasks and 0 lantern displays left. User 0 Settings still uses `DIRECT`.
  Spike details: `.superpowers/work-profile-spike.md`.
- Still unverified: a second open of a profile app that already has a task on the phone's screen
  (LauncherApps may move that task onto the Lantern display, and closing the window then quits
  it); a profile with a separate work challenge that is currently locked; private space/clone
  profiles; the `LEGACY` path on a real device (host-tested only).

## Decisions made during Plan 1 (Sahaj may override)
- **Helper (phone side)**
  - **Panel off:** uses `SurfaceControl.setDisplayPowerMode`, as scrcpy does, because
    `DisplayManager.requestDisplayPower` doesn't exist on SDK 37.
  - **Session start:** the phone is changed only after a valid `hello`; a wrong token changes nothing.
    The helper replies `hello{version:1, token:""}`.
  - **Version mismatch:** the helper sends `error{code:"version"}`; the daemon then exits with code 3,
    and the unit has `RestartPreventExitStatus=3`.
- **Daemon**
  - **Window ids:** the daemon assigns window id N and forwards `open` on stream N. Every later frame
    carries N. Ids start again at 1 each session.
  - **Activation tokens:** the token reaches the existing window as `focus{activation_token}`. Both
    `focus` and `open` carry it as an optional field, so v1 bytes are unchanged, and the daemon strips
    it before forwarding to the helper.
  - **No phone:** with no session, `open` gets `error{"phone not connected"}` (the window then shows
    "Connect your phone"). When a session ends, every window closes.
  - **Slow windows:** each window client has a queue of 240 frames. A client that overflows it is
    dropped, and its app quits. The daemon never blocks reading from the helper.
- **Window process**
  - **Display size:** `display_request` uses the exact physical pixels, with no rounding to 16; the
    encoder handles alignment.
  - **Rotation:** a rotated window keeps its height, which differs from the spec's "long edge" wording.
    Portrait apps open at the remembered size or 1280×800 and then follow the app's rotation.
  - **Colour:** the colour matrix follows the stream's signalled colourspace. The phone sends BT.601
    limited range.
  - **Process lifetime:** `lantern open` stays alive as the window. If the app is already open, it
    exits 0 after focusing that window.
- **Packaging:** the unit uses `Restart=on-failure`, because SIGTERM means an operator stop.

## Known minor issues (deferred; none leaves the phone changed)
Plan 1's phone-safety items (journal trust, anchored `pgrep`, journal on uninstall, directory
fsync, prune after the wait) were fixed in Plan 2 Task 1.

- **Helper**
  - `taskVanished` may fire wrongly for trampoline apps; require 2 empty polls. Promote this if a
    daily app "opens then closes".
  - `singleTask` apps can pull the user's phone task onto the Lantern display.
  - A failed resize or rotation can leave a frozen window; see also the encoder crash above.
  - Mouse and touch are classified per event, not per gesture. `Input.states` is never cleared.
    Negative stream ids are accepted.
  - The Cleanup restore isn't retried, and `DevicePower` acts on every display.
  - Journal: a failed save can leave a journal behind; lenient int parsing.
  - Companion link: a link that arrives after the 3 s deadline is accepted although lanternd was
    already told `unavailable`; `provider()` catches don't cover `Error` subclasses (release
    skipped); a helper/companion key mismatch shows only as a silent `unavailable`; the Router's
    pre-hello buffer is still unbounded in principle (bulk data no longer goes through it).
  - Catalogue: the labels map is never pruned on resync; the companion doesn't bound label size
    or validate pkg (the host does); a profile toggle triggers two full syncs; the receiver can
    leak if `registerReceiver` throws; `render()` doesn't catch OOM.
  - Keyboard: the fallback triggers on any clean-rollback failure (a misleading "keyboard switch
    failed: Cleanup not ready" is possible); `ime_restored` is logged for a switch that didn't
    throw but didn't take; the IMM binder call runs under the watchdog monitor; the fallback's
    hello reply takes about 9 s of lanternd's 20 s; the stale-armed watchdog if the hello write
    fails (benign); a mid-session keyboard change under `LOCAL` could draw into the video (logged
    since Plan 5, not prevented).
  - Clipboard: the `mHandler` reflection failing shows only in logcat (phone→PC then silently
    off); a clip timestamp of 0 disables the double-fire dedupe.
- **Companion**
  - It logs every `ime` dropped before the IME is created; `LinkReceiver` is misnamed (it only
    toggles TestActivity).
- **Daemon**
  - `Bye` is rarely sent. (The free-port race is fixed in Plan 4c: `adb forward tcp:0`.)
  - A second SIGINT during teardown is ignored; teardown can take up to about 16 s.
  - A synchronous adb call in `Drop` can stall a worker for up to 2 s.
  - No `flock` to stop two daemons running. ANSI colour codes end up in the journal.
  - Companion install: `ensure()` has no overall timeout (worst case about 7 min before a session
    starts); a cancel leaves the pushed APK; retries re-push; the notice says "Installed" for an
    already-current companion with no record; `pm uninstall --user 0` leaves other users' copies;
    the "no daemon" message order in undo-setup.
  - Catalogue: file IO and base64 decoding run on the async loop; an odd serial that doesn't
    round-trip through `escape_value` would self-prune; the host doesn't cap icons at 1 MiB; a
    failed `kbuildsycoca6` spawn is silent; undo-setup rewrites the menu files; a deleted
    profile's entries linger until undo-setup.
  - Clipboard: a stale own-selection offer can briefly bounce older text; Klipper re-owning a
    PC-originated text re-sends it (can overwrite an unsynced phone clip); a Y,Z burst before
    Y's echo can cascade (one-entry echo memory); the read job queue is unbounded; the
    `systemctl show-environment` call has no timeout and retries every 10 s when headless.
- **Window**
  - The phone display is the exact requested size, but the encoder captures only its top-left
    16-aligned part: up to 15 px at the right and bottom are never shown. Input is scaled to the
    captured part (fixed 55996ad; see `.superpowers/mouse-offset.md`). To show everything, request
    16-aligned displays, or encode at the exact size where the codec allows it.
  - On focus loss the synthetic key-up fires key-up actions. (The release order is fixed in
    Plan 6: last pressed first.)
  - A scale-only change doesn't send the new dpi. Decoding runs on the reader thread.
    `windows.json.lock` is left behind.
  - Text: the first character after switching windows may be dropped (the Lantern IME is
    recreated per display, and an `ime` for another display than the IME's is dropped on purpose
    so text never lands in the previous window's editor); a dead key with Ctrl/Alt/Super is swallowed; CapsLock/NumLock
    characters go as text, not keys; the `LANTERN_DEBUG_INPUT` step log prints the typed test text.
  - "Connect your phone" also shows when lanternd isn't running at all.
- **Plan 3** (`minor (deferred)` in the Plan 3 SDD ledger; none leaves the phone changed)
  - Catalogue (multi-phone):
    - A serial with control characters or over 200 chars can't take itself off an entry
      (`escape_value` drops/truncates); real adb serials are unaffected.
    - undo-setup's "removed {n} entries" also counts shared entries kept for another phone
      (`undo.rs`).
    - ~~`upsert` writes the menu files before the entry~~ (fixed in Plan 4b Task 2: entry first).
    - An empty `X-Lantern-Serials=` value makes an entry nobody can remove; fall back to
      `[X-Lantern-Serial]` when it is empty.
  - Phone names and "Connect your …":
    - `read_phone_name` keeps trying after an adb error (worst case about 40 s added to the
      session start); stop on the first error (`companion.rs`).
    - ~~The device record's name temp file isn't fsynced before the rename~~ (fixed in Plan 4b
      Task 1: `write_atomic`).
    - The window's "here" phone can be wrong if the session changes between the refusal and its
      status query.
  - Settings:
    - A broken or half-written settings.toml gives the defaults (sync on) until it parses again.
    - `SettingsHandle::set` does blocking file IO on the async runtime.
  - Keyboard setting (helper):
    - `keyboard:null` or an object in `hello` decodes as absent, i.e. true (only lanternd sends
      it; true is the journaled default path; `Router.java`).
    - `ImeSetup` shares one "drop logged" flag across drop reasons (one extra or missing log
      line).
  - Daemon control:
    - ~~The pause is one slot~~ (fixed in Plan 3's final review, and replaced in Plan 4b by the
      per-phone `off` flag in each device record).
    - The undo future runs inline in the run loop, and `remove_entries`' `block_in_place` stalls
      the loop briefly.
    - Quit during an undo stops serving clients until the undo ends.
    - An Offline of the phone during its undo clears the pause (status `idle` while the view says
      Undoing).
    - After an undo with the phone unplugged and another phone online, the other phone waits for
      the next device event.
    - ~~A first-online phone stuck in start backoff keeps a second phone from starting~~ (gone
      in Plan 4c: every phone has its own run).
  - Tray:
    - Repeated Undo clicks open several kdialogs (the daemon refuses the extra ones while
      undoing).
    - Concurrent Start-at-login enable/disable clicks race (cosmetic).
    - Registration is awaited inline in the tray's select loop (delays a menu refresh up to 5 s).
    - A millisecond race remains between the tray's re-read of the phone and the daemon's
      UndoSetup target pick (Ruling R9 accepted).
- **Plan 4a** (`minor (deferred)` in the Plan 4a SDD ledger, for the final review's triage)
  - Helper lock watch:
    - A re-lock right as a stretch ends can be dropped (narrow window); clear the stretch before
      `onUnlocked` or re-check.
    - `LockWatch` sends (`sendSession`) while holding its monitor; a stalled write delays
      `close()`.
    - A `fromHost` already running when `dropHeld` fires can re-set the held copy (it is never
      written to a locked phone).
  - Helper unlock:
    - `FocusProbe` `contains("Keyguard")` could match an app title with that word; require no
      `/` in the title.
    - The Router builds the PIN as a `String` from JSON before `toCharArray` (a heap copy until
      GC).
    - Ordinary `Input.send` ignoring `setDisplayId`'s result: fixed by Plan 5 Task 5 (`bafd203`,
      input that can't be bound is dropped) if acceptance keeps that commit.
    - `displayIdOf`/`requireBound` wiring is untested on the host (the rule fails closed).
  - Daemon unlock:
    - Unwiped PIN copies (`SecretPin` String, the encoded frame `Vec`): memory only, never
      logged; consider a wiping `Drop` on `SecretPin`. (The dialog's stdout is read into a
      wiping buffer since Plan 4c R10.)
    - Any open error while locked is rewritten to "phone locked" and queued for reopen.
  - Docs (fixed in Task 4): protocol.md's "unknown counts as unlocked" wording and the
    `unlock_result` reasons.
- **Plan 4b** (`minor (deferred)` in the Plan 4b SDD ledger, for the final review's triage; none
  leaves the phone changed)
  - Catalogue and migration:
    - The `keep_old` comment overstates; a kept shared file is invisible in the menu
      (`Categories=X-Lantern` only).
    - Colliding tags: a folder file carrying another serial's marker can be deleted later in the
      same `write_menu` run; a kept file plus a new `-p` file can give an allowed phone two
      entries; a kept unsuffixed file occupies the primary slot; the in-place rewrite drops a
      refused serial (each logs a warning).
    - `X-Lantern-Serial` is truncated at 200 chars, so an overlong serial never matches its own
      files (real adb serials are unaffected).
  - Daemon and CLI:
    - CLI undo-setup's check-then-act window against a lanternd that starts meanwhile
      (pre-existing).
    - Under `LANTERN_SERIAL` a ready phone can be both `off` and `live` (decision 5).
    - Under `LANTERN_SERIAL` the start-up timer (10 s after lanternd starts) clears the `live`
      flag of every other phone, plugged in or not: lanternd ignores the other serials, so they
      never count as plugged in. Lifting `LANTERN_SERIAL` afterwards asks for that phone instead
      of resuming it.
    - An open naming a phone that is already connecting gets "Connect your A" and is lost if not
      clicked; store a pending open instead.
    - Fixed in Task 7: CLI commands for other serials under `LANTERN_SERIAL` now get an explicit
      error saying why (was a misleading "not plugged in or known", and protocol.md said
      "ignored").
  - Tray:
    - A click on a phone row decides check/uncheck at click time, not from what was shown (a
      stale menu can toggle the opposite way, same phone).
    - The tooltip shows no removal state.
    - Fixed in Task 7: the Remove-cancel notice now names its reason (unplugged, already being
      removed, no longer listed), and `tests/tray.rs`'s fake kdialog writes a marker the Remove
      tests assert.
  - Tests:
    - No-runtime scratch dirs left behind; `scratch_xdg` also on usage-error spawns.
    - The ignored test `failed_open_prints_the_error_once_and_exits_1` uses the real Wayland
      session and bus.
- **Plan 4c** (`minor (deferred)` in the Plan 4c SDD ledger, for the final review's triage; none
  leaves the phone changed). Fixed by Plan 4c (and removed above where listed): the first-list cap on the
  start-up check, the `menu.json` rerun, notices on quit, a Connect during Undo, escaped bodies,
  a PIN after the stretch, the free-port race, and item 8's whole-buffer logcat read.
  - Helper: `LockWatch.checkNow`'s pre-check and `onLocked` are not atomic across the read, so a
    brief stale `"session"` prompt can follow an unlock (fix: a stretch counter). The session-up
    `dumpsys trust` read (up to 3 s) delays the first clipboard callbacks on `lantern-clip`.
  - Daemon:
    - Clipboard: a real PC copy equal to an older in-flight phone text whose echo never came
      back, while a newer phone text is in flight, is dropped as a stale echo (bounded by the
      cap of 8).
    - Undo requested again for the phone being undone is only logged (could notify).
    - An offered app is lost when the phone connects without asking: with autoconnect on (or a
      `live` phone), a replug while "Connect your X" shows connects X and closes the offer without
      opening the app; an open during a live phone's reconnect grace gets an offer that the
      grace end or the reconnect closes (fix: keep the refused open as that phone's pending
      request).
    - The tray's Remove-confirm kdialog is a plain child: it stays on screen after Quit (doesn't
      hold shutdown).
    - The PIN dialog's stdout buffer reallocates past 64 bytes (a pasted long password), leaving
      an unwiped copy; a real PIN never gets there (fix: read in chunks capped at 64 bytes).
  - Suite (`device_test.py`):
    - Item 27 failing before the PIN leaves a fresh "Unlock your …" prompt after its cleanup
      restarts lanternd (tell Sahaj).
  - Tests: `fake_adb`'s probe-port can be reused across parallel tests; no
    `live_phone_gone_starts_nothing` variant with autoconnect on and the other phone `off`;
    `wedged_helper_ends_only_its_own_session` pushes ~20 MB through loopback (heaviest ipc
    test).
  - Old lanternd with a new helper would never show a `"session"` stretch (can't happen: the
    jar ships inside `lantern`).
- **Plan 5** (`minor (deferred)` in the Plan 5 SDD ledger, for the final review's triage; none
  leaves the phone changed)
  - Suite: `settle` can overrun its 45 s in the worst case; "not listed" is reported when the
    status read itself failed; item 31's grace check is tested as a source check only;
    `systemd_env` is read on every poll.
  - undo-setup prints an INFO line (`adb found …`) among its step lines (cosmetic).
  - Helper keyboard: `KeyboardCheck`'s "check failed" is logged per stretch; item 36 doesn't
    cover the IME-original path; `hungReadNeverBlocksOnIme`'s < 100 ms includes thread start
    (flake risk under load).
  - Key probe: Backspace isn't released after a mid-injection failure; the message for a
    variant-0-only failure could be clearer.
  - Task 5 (kept by a partial revert too, R11): pointer state is updated even when a motion
    event is dropped (a dropped DOWN then a
    bound UP sends a stray UP); ordinary input checks `setDisplayId`'s result but doesn't read
    the display id back as the PIN path does.
  - Tests: `fake_adb::concurrent_starts_use_distinct_host_jar_paths` flaked in 1 of 3 loaded runs;
    the tracing-capture tests (`adb_locate_tests.rs`, `fake_adb.rs`) flaked when another test
    thread cached a callsite as disabled with no subscriber (~7% of runs); fixed with one global
    test subscriber that writes to a thread-local capture buffer (0/200 and 0/50 runs).
- **Plan 6** (`minor (deferred)` in the Plan 6 SDD ledger, for the final review's triage; none
  leaves the phone changed). Fixed by Plan 6 and removed above: the connect prompt keeping a
  dismissed notice's app (Plan 4c R10(2)), the tray toggle race, and the key-release order on
  focus loss.
  - Companion: the text cut stops at a code point, so it can split a combining sequence or an
    emoji ZWJ sequence; `TestActivity` logs its `notif` extra unchecked (any app may start it
    while it is enabled, test-only screen).
  - Daemon notifications:
    - A replace in flight when the notification server dies gets NoReply, so the server counts
      as unhealthy for up to 3 s and phone notifications and connect offers are dropped
      meanwhile (that update is lost).
    - After a replace is re-sent as new, the `phone notification shown` line still names the
      stale `replaces` id.
    - An `ActivationToken` that arrives after its click is kept for the next click on that id
      (Plasma sends the token first).
    - A click whose phone goes away before the spawned `lantern open` connects ends in a
      "Connect your …" offer (nothing connects without his click).
    - Each phone notification scans the menu directories twice on the run loop (about 90 ms per
      100 notifications at 600 entries); cache it or skip it when the channel is full.
    - `window/mod.rs` still logs Lantern's own notice summaries (phone and app names, never a
      phone notification's text).
  - Settings: the 2 s settings poll can briefly republish the old value over a tray toggle
    (pre-existing).
  - Tests:
    - On failure, `goldenNotifMatchesRust` (Java), `notif_silent_omitted_when_false` and the
      `control_notif` golden test print the synthetic fixture title and text (assert on sizes
      or a redacted form).
    - Companion: no known-answer vector for the opaque key; no user-10 forward case; a lone
      surrogate, the stale-sync order and the per-link sender binding are untested.
- **Tests**
  - Several tests rely on fixed sleeps or timing windows (fake_adb, fake_helper, ipc, the catalogue
    debounce, CompanionLink); some assert little (`setExtrasAcceptsHandler`, the ipc mismatch step,
    the AltGr test, `clipboard_offer_without_session_is_dropped`); untested: the preedit state
    machine in `App`, the helper's icon blanking, the clipboard reader's secret path, a stale
    socket in `check_daemon`.
  - `cli.rs` tests fail under a long `TMPDIR`: the daemon socket path passes the 108-byte
    limit (shorten `scratch()` names).
  - `cli.rs`'s status test has an ETXTBSY risk. The umask stress test is probabilistic.
  - A fresh checkout's `cargo test` needs the helper jar and companion APK built first.
  - `device_test.py` restores only the PC clipboard's text (Klipper's D-Bus), not other mime
    types.
