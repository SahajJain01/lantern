# Lantern — handoff (Plan 8a merged except its step R7, Plan 8b built on its branch, window audio built on top, 2026-11-28)

Start here in a new session. Read this file, then `README.md`, then the spec
`docs/superpowers/specs/2026-11-07-lantern-design.md`.

## Where things stand

### Display sleep / Bluetooth microphone field work (4 Dec 2026)

- **Installed, device acceptance incomplete:** on Motorola `ZD222LMDFV`, an idle Lantern window's
  separate display group dozed and lost its app surface/input. A temporary display-specific wake
  lock restored input; Sahaj confirmed it still worked after minimize/restore. The user approved
  and the session installed a new host binary with per-window, group-checked display wake locks.
  Installed host SHA-256 `ffb33c90472c8b870af57de8737e43a0263e7d57c4026c325291eb7fb8adb65e`;
  running helper SHA-256 `21a1145880fe1a59ea253e54a3d0216230d65fad927fe45591fe22e2b0742227`.
  The helper and companion builds and full offline Rust suite passed on this revision. After
  installation, work-window display 35 remained ON with `lantern:display-35` held for over three
  minutes. Sahaj later confirmed **input works after minimizing the installed build**; his answer
  arrived some time after the test request, so the exact test timing is unknown. Lock release on
  actual window close and multi-window device checks remain. The changes are
  uncommitted in the current main checkout; do not overwrite them. Previous installed host binary
  is temporarily at `$TMPDIR/lantern-wake/lantern-before-install` (scratch may be pruned).
- **Safety limits:** group checks are snapshots, not atomic against OEM group reassignment. If a
  power-service call never returns, or a lock release fails persistently, the exact display/token
  may be retained until helper death; wake operations degrade when their bounded capacity is full.
  No cross-device compatibility is claimed. Check TCS lock, PIN attempts and calls before any
  daemon restart; restarting closes windows and may drop the ADB server.
- **Bluetooth microphone host-side fix installed; end-to-end unverified:** Nothing Ear (3), attached
  to the PC. On 4 Dec confirmed speech through a direct PC capture worked and switched A2DP to HFP.
  With Lantern's exact echo-canceller configuration, confirmed speech yielded all-zero PCM while
  the profile stayed A2DP and WirePlumber 0.5.13 logged `attempt to index a number value (local
  'stream')` in `autoswitch-bluetooth-profile.lua:276`. Manually selecting HFP made the same
  echo setup carry speech. The faulty recursion passed `filter_stream_id` instead of
  `filter_stream_node` at line 318. With Sahaj's approval a one-line user override was installed at
  `~/.local/share/wireplumber/scripts/device/autoswitch-bluetooth-profile.lua` (no prior override)
  and WirePlumber restarted; Lantern and the phone were not restarted or touched. The override's
  SHA-256 is `cc5565261f3e945e07be4a771b2c37ec02c8711a7ea854551a3df99ef1ee5578`; the package script
  SHA-256 was `1631f02a5f95cdd4a9de3a4bac753ccb9d772dd5d23c7e958f512a1b2d43d0d3`. After restart,
  the earbuds' Audio Sink profile was reconnected and original PC default input and output restored.
  With user-confirmed speech, the exact echo configuration then automatically switched A2DP→HFP
  and received a signal; the earlier Lua error did not recur. No audio was saved. This is a real
  PC-host A/B, **not an end-to-end Lantern/Teams test**. The user override remains in effect across
  WirePlumber package updates until removed; compare it with package script updates before leaving
  it in place. Work-profile Windows App had microphone permission. Obtain fresh authorization and
  coordinate with Builder before phone access; W22's Ultimatix login was active during the tests.
  Do not join a call or save private audio without approval. **Safety incident during follow-up:**
  while navigating Teams/Windows settings, a Teams Echo test call opened despite the explicit
  no-call instruction. It was ended as soon as seen; Teams showed its post-call report, the phone
  returned to MODE_NORMAL, and no PC capture stream remained. No audio was saved by the agent;
  whether Teams briefly recorded any audio is unknown. Lantern logged that it refused a monitor
  default input at 22:04:53 IST; the default later returned to the headset. Teams showed the
  redirected `motorola edge 50 pro microphone` selected. This was **not** an end-to-end speech
  success, and further call tests require separate authorization.


**As of 27 Nov** (the paragraphs after this block are older; where they differ, this block wins):

- **Plan 8a** was accepted and merged to local `main` (`87903fb`, 27 Nov), **except its run-sheet
  step R7** (an agent's window on a locked PC), which has **not** run. R7 decides whether Plan 8c
  is needed, so Plan 8c stays gated on it. R7 is run from the Plan 8a sheet below, on its own,
  **after** the Plan 8b sheet (never in the middle of it: both restart lanternd and R7 locks the
  PC), on the build the Plan 8b sheet installed, with a fresh rotation baseline (R7 says how).
- **Plan 8b** (`docs/superpowers/plans/2026-11-25-lantern-mcp-b.md`; design amendments 23–27):
  five more agent tools, `unlock_phone`, `read_clipboard`, `write_clipboard`,
  `list_notifications`, `open_notification`. **Built on branch `plan8b-mcp`** (worktree
  `.worktrees/plan8b`, base `main` `87903fb`), **device acceptance passed on 28 Nov** (see "Plan 8b
  device acceptance (passed 28 Nov)"; item 54 not run: his Remember row was on, so B4 ran). Device steps were deferred to that one run. Tasks 1–4 passed
  review (Task 2 after a rulings round, Task 3 after one fix round); Task 5 passed after one fix
  round; these docs (Task 6) after two fix rounds. The carry-over
  wave A (the clipboard's stamp-0 echo, the pause re-check for a deferred notification open,
  three timing tests) was built on the side branch `plan8b-wave` and merged into `plan8b-mcp` at
  `14259d8`. The whole-branch final review's binding code rulings were built in the final code
  wave (`4f64222`..`d1a35cb`; see "Known minor issues", Plan 8b). What it adds:
  - Proto (v1, new types only): stream-0 `lock_query`/`lock_state`, `clip_read`/`clip_write`/
    `clip_result`, the `locked.reason` value `"agent"`, five `agent_call` ops and four results;
    the redacting `ClipText`; eight new goldens, every old one unchanged.
  - Helper: `lock_query` (a fresh `dumpsys trust` read that opens the stretch with reason
    `agent` on a sure locked read), an agent's clipboard read and write on `lantern-clip`
    (`AgentClip`; sensitive clips returned marked; nothing held while locked; a write over 5 s
    late is `stale`; the write's echo never sent to the PC: skipped once on a phone whose clips
    carry a timestamp, until other text arrives on one whose clips carry none).
  - lanternd: `unlock_phone` through the unlock prompt (never an attempt of its own; outcomes
    and fixed details; 80 s bound), the clipboard tools (that phone only, also with sync off;
    the unlock outcome on a locked phone), the per-session notification list (256, three emptying
    rules) and `open_notification` (no focus or token to the window; his window gets the phone's
    focus back).
  - `lantern mcp`: 20 tools. Suite: items 51–54. `acc.py mcp` runs the five tools (result words
    and counts only); `acc.py phone-lock` reads a phone's own lock.
  - Tests at the branch head: `cargo test --workspace --offline` 1060 passed, 0 failed, 1 ignored;
    helper and companion host-JVM 449; `tools/test_device_test.py` 291; `tools/test_acc.py` 166
    (cargo, JVM and the suite's count from the final code wave's gate at `79ff558`; `test_acc.py`
    after the docs' last fix round).
  - The SDD ledger and reports are in the worktree's gitignored
    `.superpowers/sdd/2026-11-25-lantern-mcp-b/` (copy it to the main checkout before removing
    the worktree).
- **Window audio** (`docs/superpowers/plans/2026-11-27-lantern-window-audio.md`, design
  `docs/superpowers/specs/2026-11-27-lantern-window-audio-design.md`, whose "Amendments from the
  build" 1–9 win over its text; spike S10 in `docs/spikes/RESULTS.md`): while an app is open in a
  Lantern window it plays through the PC as that window's own stream and records the PC's default
  microphone while it records, over Lantern's link, per app uid, no Bluetooth, no root, no phone
  setting. **Built on branch `hermes-subagent/subagent-work-default-w64-4d62de`** (base `main`
  `87903fb` + the plan commits, with Plan 8b's `plan8b-mcp` merged in at `cfcdb3e`), **device
  acceptance not run yet** (see "Window audio device acceptance (pending)": the Motorola only, the
  Xiaomi off-limits). Device steps were deferred to that one run. Stretch 1 (Tasks 1–3: the
  helper's `WindowAudio`/`DeviceAudio`/`AudioBlock`, lanternd's `audio` module with its spawner
  thread and echo canceller plus `tools/audio_leak.py`, the test app `android/testaudio`) and
  Stretch 2 (Tasks 4–7: the wire, lanternd's per-window play and record with three settings, tray
  rows 18–20 and `windows[].audio`, device items 55–60, these docs and `acc.py`). Tasks 1–5 passed
  review (Tasks 2, 4 and 5 after one fix round each); Task 6 after two fix rounds; Task 7 (these docs)
  after its first fix round awaits re-review, then the final whole-branch review. What it adds:
  - Proto (v1, additions only): frame kind 4 (audio), `audio_state` and `recording` (helper →
    lanternd on a window stream), optional `open.sound`/`open.mic` (omitted when true), host-only
    `status_report.windows[].audio`; four new goldens, every old one unchanged.
  - Helper: two audio rules per window's app uid (sound to Lantern, Lantern as its microphone),
    counted per uid, released at close, app exit and session end, none for system apps; recording
    edges per window; a test-only cap file for item 60.
  - lanternd: one `pw-cat --playback` per playing window and one `pw-cat --record` per recording
    window, the echo canceller (`pipewire -c`) while any captures, all forked on one spawner thread
    and killed with lanternd; settings `app_sound`, `pc_microphone`, `echo_cancel` (default on;
    `pc_microphone` off applies at once and is counted per off edge, R6); none for an agent's
    window.
  - Suite: items 55–60 on a test sink and source. Tools: `acc.py audio-defaults`, `audio-watch`,
    `wait-free`, `audio-leftovers` for the run sheet.
  - **Open: the echo canceller's default.** It is on; `tools/audio_leak.py measure` at his desk
    (W6) decides: PASS keeps it on, FAIL or CANNOT_START sets it off in a one-line follow-up,
    NO_LEAK or no measurement leaves it open (the branch merges only after a measurement or his
    word).
  - Tests after the final fix wave: `cargo test --workspace --offline` 1132 passed, 0 failed,
    2 ignored (clippy and fmt clean); helper and companion host-JVM 511;
    `tools/test_device_test.py` 341; `tools/test_acc.py` 191 (166 before Task 7);
    `tools/test_kwin_script.py` 27; `tools/test_key_probe.py` 24; goldens unchanged since Task 4's
    four new ones (gate `final` at bd1a488, 28 Nov).
  - The SDD ledger and reports are in the worktree's gitignored
    `.superpowers/sdd/2026-11-27-lantern-window-audio/` (copy it to the main checkout before
    removing the worktree).

**Plans 5, 6 and 7: device acceptance under way (25 Nov); results are recorded on their own
branches; merge order 5, 6, 7, then 8a.** The Plan 5, 6 and 7 lines below are as this branch
(`plan8-mcp`) took them from `plan7-saved-pin` on 2026-11-23; their acceptance results are not
copied here.
(2026-11-25) The Plan 5 + 6 status lines below (Pass A 27/27, item 39, item 42 part A, "not
committed on any branch yet"), here, in the Plan 7 sheet and under "Next", are as of 23 Nov;
today's acceptance records its results on its own branches, not here.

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
  were deferred by Sahaj's instruction to one acceptance run at the end (see "Plan 5 + Plan 6
  device acceptance (pending)"). Tasks 1–5 passed review (Tasks 3 and 4 after one fix round). Reviewer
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
  (rulings R14, R16, R18). The binding carry-overs R10, R12 and R15 (below) were built as "wave
  A" on the side branch `plan6-wave` and merged into `plan6-notifications` (`e466e37`); they are
  part of Plan 6. Wave A's fix round (branch `plan6-fixw`: the access record's write-back when a
  session start is dropped part-way) was merged as `a15041e`, and the suite's last fix round
  (signals held during every cleanup block, `--restore-permissions` judging "not running" from
  two facts) is `7b222d3`. The final review (two halves, phone side and PC side: ready for device
  acceptance, no Critical or Important finding) was followed by one fix wave, `3faec55..25a1ee6`
  (F5 and M6 deferred, under Known minor issues). What changed:
  - Companion: a notification listener (`Notifs`) that forwards only after the helper's
    link-only `notif_sync`, with spike S8's filter, the caps (title 1 KiB, text 4 KiB) and an
    opaque key per notification (at most 256 per link); a DUMP-only click trampoline
    (`NotifOpen`) that fires the notification's own intent on the window's display and cancels
    it (never on display 0, the phone's own screen: there it fires and cancels nothing); the
    shell-only test hook `TEST_NOTIFY` (channel `lantern-test`; it posts only while the test
    screen is enabled, a cancel works without it).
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
    companion link is lost while notifications are wanted (R12); the record `notif_access` is
    true only once the phone's list was read back holding the companion: every other way out of
    a grant writes it back to false (a refused command, an adb error, a read-back that doesn't
    confirm within 3 s, the 5 s limit, and with the fix round a session start dropped part-way:
    the phone going offline, Disconnect, Remove, lanternd stopping or quitting), so a grant that
    landed late is
    adopted, with the notice, at the next connection (R15). The one accepted gap is a lanternd
    crash between the record write and the read-back. Tests pin the 5 s access limit and the
    30 s token wait.
  - Suite: items 38–42 (38 access granted and taken back with the setting off, 39 explicit
    Remove and set up again, 40 a test notification in KDE, 41 a click through the test seam,
    42 a real click), `--restore-permissions`, session-bus monitors that keep only Lantern's and
    the run's own notifications (`busctl --json=short`), and the test seams
    `LANTERN_TEST_NOTIF_ANY_SENDER` and `LANTERN_UNPLUG_GRACE_MS`, which never outlive a run
    (R19).
  - Final fix wave (`3faec55..25a1ee6`): a phone notification stays on the desktop only while
    the phone can still act on its key. When a phone's `notif_state` goes from ready to
    unavailable within a session (its companion link or its notification listener lost),
    lanternd closes that phone's notifications of the session the way a session end does,
    without ending the session; later ones show as usual. The companion's listener losing its
    connection clears its key table and reports not ready ("notification access not granted")
    on the synced link. A dismissal racing an update no longer makes lanternd forget the
    re-shown popup (ordered by the server's message serial numbers). The `notifications` setting
    is read where it is used (the access step after the companion install, and when the hello
    is built), so switching it off during a long start grants nothing and sends notifications
    off. `lantern status` shows "notifications off in Lantern settings" for every phone
    with a live link (a connected phone) while the setting is off, and the access step's note stands only until the session's first
    ready. `NotifOpen` refuses display 0. The helper's `Msg` prints field names and sizes only.
  - Tests: `cargo test --workspace --offline` 687 passed, 0 failed, 1 ignored, clippy `-D
    warnings` and `cargo fmt --check` clean (final fix wave at `25a1ee6`); `python3
    tools/build.py all` at `25a1ee6`: helper 289 host-JVM tests and companion 65, 0 failed;
    `tools/test_device_test.py` 145 OK and `tools/test_acc.py` (the run sheet's helper
    `tools/acc.py`) 49 OK (Task 7 fix round 4).
  - The SDD ledger and reports are in the worktree's gitignored
    `.superpowers/sdd/2026-11-18-lantern-notifications/` (copy it to the main checkout before
    removing the worktree).
  - **Plan 5 + Plan 6 device acceptance is partly done** (started 2026-11-22, backup directory
    `~/lantern-acceptance`): its step 1 records and the install; on the Xiaomi, Pass A (27/27),
    item 39 and item 42 part A passed. Item 42 B (the click from the notification history) was
    not observed and needs `--only 42` again. Not run: 3c (`undo-probe`), 3d (Pass B), 3e (the
    Ctrl probe), 3f (item 26), step 4 (item 38 on the Motorola), the optional step 8 and the
    step 9 restore. The suite's state file holds the Xiaomi's original notification-permission
    state (not granted), which the restore (9f) must put back. The results are not committed on any branch yet: they are only in the Plan 6
    worktree's gitignored ledger
    (`.worktrees/plan6/.superpowers/sdd/2026-11-18-lantern-notifications/progress.md`); record
    them on `plan6-notifications` before its merge.
- **Plan 7** (`docs/superpowers/plans/2026-11-22-lantern-saved-pin.md`, design
  `docs/superpowers/specs/2026-11-22-lantern-saved-pin-design.md`, whose "Amendments from
  planning" A1–A20 win over its text): a saved phone PIN. **Implemented, device acceptance
  pending**, on branch `plan7-saved-pin` (worktree `.worktrees/plan7`), branched from the
  unmerged `plan6-notifications` (`be7e7f8`). **Merge order: Plan 5, Plan 6, then Plan 7**
  (`plan7-saved-pin` contains every Plan 5 and Plan 6 commit, so each merge fast-forwards over
  the one before). It **reverses Plan 4a's anti-goal "the PIN is stored anywhere"**, at Sahaj's
  request (2026-11-22); the new rule: the PIN is stored only in the desktop's Secret Service
  (KDE Wallet), only for a phone where he ticked the option, and nothing Lantern exposes can
  read it back. Device steps were deferred by ruling R1 to one acceptance run (see "Plan 7
  device acceptance (pending)"). Tasks 1 and 2 passed review without a fix round (their minors
  were folded into Task 3 as binding rulings R4 and R5); Task 3 was amended once before its
  review (design A14) and had three fix rounds after it (plan amendments (c)–(h), design A15,
  merged as `8267f0d`; (i)–(k), A16, `201f082`; (l), A17, `f937009`), all approved; Task 4
  (these docs, `acc.py`) had three fix rounds, approved. The final whole-branch review (three
  angles: seams, a day in the life, the acceptance run) said ready with fixes; its one fix wave
  (plan amendments (m)–(r), design A18–A20) changed the product as below and these docs. What
  changed:
  - `secrets.rs` (new): a Secret Service client over zbus: a `plain` session on its own
    connection per operation, the `default` collection's `Locked` read first (a locked wallet
    is "unavailable", never searched), every call bounded at 5 s and every operation at 10 s,
    never a `Prompt`, never `Unlock`, zbus errors mapped to a D-Bus error name before anything
    logs them. One item per phone (`application = lantern`, `serial = <serial>`, label `Lantern
    PIN for <phone>`); a find uses an item only if its attributes read back that serial, more
    than one match counts as none, and a value that isn't 4–16 digits is deleted.
    `pin_allowed` refuses wireless (`:`, `._adb-tls-`) and generic serials.
  - Record and tray: the device record's `remember_pin` and `pin_rejected` (each removed, never
    written `false`); tray row `100n+3` "Remember {name}'s PIN" (a checkmark; a disabled label
    for a wireless or generic serial) → `Command::RememberPin`; off writes `pin_rejected` before
    the delete; Remove and `lantern undo-setup` forget the PIN too (undo line `saved PIN: none`
    / `forgotten` / `FAILED: <why>`), and after the tray's Remove lanternd also forgets it
    through the prompt's per-phone queue (Decision 14; `lantern undo-setup` runs only while
    lanternd is down).
  - Unlock prompt (`unlock.rs`): on a stretch's first `Locked` for a phone with the option on, a
    wallet lookup off the loop; found → the PIN handed to that phone's session (tagged saved),
    no notice; otherwise today's notice. One automatic attempt per stretch; one attempt in
    flight per phone, typed ones included (a second dialog waits for the first PIN's result),
    and results attributed to it; a typed PIN saved after a clean `ok` in the session it was
    sent in while the option is on; `pin_rejected` written before a saved PIN is handed on and
    cleared as Decision 16 lists; a new session ends the old session's attempts at once (a saved
    PIN forgotten as maybe typed, a typed one dropped unsaved), and within a session a result
    after the 60 s limit belongs to no attempt (Decision 15, design A15). Every PIN, saved or
    typed, carries the number of the session it was asked in and is sent only into that session;
    otherwise it is wiped unsent (design A16), and the "not sent" answer carries the PIN's
    hand-off number, so only the attempt or typed PIN with that number takes it (A18; the
    session number still decides whether lanternd sends). A PIN that finds the run loop's
    one-slot queue full waits up to 2 s for it. A forget sets `pin_rejected` before its delete,
    so a delete that meets a closed wallet stays owed (A19). The wallet is searched only in the
    default collection, and no call starts the Secret Service (A20). The hub reports `NotSent`
    and `Connected` and never drops a lock event (an unbounded queue; a prompt that is gone is
    logged once). An owed delete is also retried at a stretch start with the option off. Folded
    minor: the PIN dialog's stdout is read into a fixed 64-byte buffer.
  - Suite: item 20 also checks the Remember row; new item 43 `saved_pin_unlocks` (manual,
    Motorola). `tools/acc.py saved-pins` and `journal pin` for the run sheet.
  - No protocol wire change (no new message or field, goldens unchanged), no helper or
    companion change.
  - Tests after the final fix wave: `cargo test --workspace --offline` 793 passed, 0 failed, 1
    ignored; helper 289
    and companion 65 host-JVM tests (unchanged by this plan); `tools/test_device_test.py`
    Ran 188; `tools/test_acc.py` Ran 95 (49 before Task 4).
  - The SDD ledger and reports are in the worktree's gitignored
    `.superpowers/sdd/2026-11-22-lantern-saved-pin/` (copy it to the main checkout before
    removing the worktree).
- **Plan 8a** (`docs/superpowers/plans/2026-11-23-lantern-mcp-a.md`, design
  `docs/superpowers/specs/2026-11-22-lantern-mcp-design.md`, whose "Amendments from planning" win
  over its text; spike S9 in `docs/spikes/RESULTS.md`; the outline of Plans 8b and 8c in
  `docs/superpowers/plans/2026-11-23-lantern-mcp-outline.md`): `lantern mcp`, a local stdio MCP
  server for AI agents. **Implemented, device acceptance pending** (acceptance 25 Nov: run 1
  failed 44, 45, 47 (a fresh UiAutomation's first read, fixed `cca4d3a`); run 2 on that fix
  passed 44–47 and 49 and failed 48 twice: an agent's window took KWin's keyboard focus,
  because KWin's default focus stealing prevention activates every new window, token or not.
  Fix round 2: lanternd loads Lantern's own KWin script over `org.kde.KWin /Scripting` at the
  first agent open and unloads it at its stop; the script gives focus back to the window that
  had it, for agents' `lantern open` pids only (design amendment 16, `docs/protocol.md` "An
  agent's window and KWin's focus"). Known costs: the agent's window comes up behind his window
  and gets a keyboard enter/leave at map; without KWin's script API it may take focus as
  before (one warning per lanternd run). Script self-tests (node, fake KWin):
  `LANTERN_NODE=<node> LANTERN_REQUIRE_NODE=1 python3 -m unittest tools/test_kwin_script.py`
  (node is not on the system PATH here: the gate sets `LANTERN_NODE`, e.g.
  `~/.hermes/tools/node-26.12.1-linux-x64/bin/node`; without node the tests skip with one
  `KWIN SCRIPT TESTS SKIPPED: node not found` line, with `LANTERN_REQUIRE_NODE=1` they fail).
  Run 3 on that fix (`ef1ef29`, 26 Nov) passed 44 and 46–49 (48: KWin's active window unchanged) and
  failed 45 three times, `tap: outside`: the agent's Settings window opened at a remembered 900x702
  (KWin had shrunk an agent's 900x900 window to that at map on 25 Nov 19:37, before the script
  existed, and that agent window saved it at close under the same key as his own windows), and
  Battery, listed by Android's tree but below that window's fold, was tapped. Fix round 3:
  `read_tree` marks every element `tap` would refuse with `"offscreen": true` (same test; design
  amendment 17), and item 45 taps only an unmarked target, scrolling the page up while none is
  (offscreen, or not laid out at all). Its fix round 1: a window lanternd opens for an agent never
  writes his saved per-app size (`LANTERN_AGENT_WINDOW=1` in that `lantern open`'s environment only;
  it still starts at his saved size; design amendment 18). **For Sahaj:** his Xiaomi Settings
  window's saved 900x702 came from that agent window (25 Nov 19:37), not from him. To reset it:
  resize his Settings window on the Xiaomi once and close it (not maximized), or, with no Settings
  window of that phone open, delete the key `"com.android.settings@20e9318"` from
  `~/.local/state/lantern/windows.json` (it then opens at the 1280x800 default). Nothing was changed
  for him. Fix round 4, group A: an agent's `open_app` that the phone's lock blocked is reopened
  after the unlock as an agent's window (marker, KWin listing, no token; it was reopened as his),
  the unlock prompt's reopen of his own opens removes an inherited marker or token, and an agent's
  window he reuses stays non-saving (amendment 18). Group B (W34's finding on `ef1ef29`: an agent
  open left the phone's `mTopFocusedDisplayId` on the agent's display while his Lantern window kept
  the PC focus): when his Lantern window of that phone holds the PC focus, lanternd sends `focus`
  for it after the agent window's `opened` and again after that window's map-time enter/leave
  (amendment 19); no PC focus moves; with no Lantern window of the phone focused nothing changes.
  Run-sheet line after item 48 (R1's notes). Its fix round 1: a window counts as an agent's when
  its connection's process is one lanternd spawned for an agent (the pids Lantern's KWin script
  reads), not when an agent waits for its app; no focus-back while an agent action runs on that
  phone (the action's restore does it); an agent's reopen after the unlock reuses an open window of
  its app. Fix round 5 (W34's re-run on `f47bbcd`: the phone's focus moved to the agent's display
  in 3 of 6 opens, and an agent's `type_text` never arrived while his window was focused, 0 of 4):
  (a) his window's own map-time enter no longer disarms the agent window's hand-back (the four
  map-time frames come on two connections in any order; lanternd lost his focused window in
  exactly the failing runs, journal `restore=""`; amendment 20); (b) BLOCKED on a device
  experiment: the loss is on the phone (keyboard binding after `setFocusedTask`; leading
  hypothesis: the agent window's first keyboard bind is refused because lanternd's focus-back
  made his display the top one first), and new item 50 prints the timeline that names it (fix
  round 5 round 1: its log read starts before his window opens and includes Android's
  `InputMethodManagerService` bind lines); (c) item 50 `agent_types_while_his_window_is_focused` (real desktop,
  unlocked; run with 48) and the rewritten hand lines in R1's notes. Fix round 6 (Sahaj's
  decision on (b), 26 Nov: option 1): an agent's `type_text` no longer uses the keyboard. lanternd
  sends the helper one `ui_type`; the helper sets the focused field's text through its
  UiAutomation connection (the one `read_tree` uses: read + append by `ACTION_SET_TEXT`, cursor to
  the end, read back), answering `done`, `not_applied`, `no_field` ("tap a text field first") or
  `ui_in_use`; no `focus`/`ime` frame before it, no keyboard needed; his pause and the phone's
  lock still refuse it (design amendment 21). Fix 6 round 1: Android's accessibility set moves
  the phone's focus to the agent's window for the moment of the type, so a waiting type is the
  phone's one agent action and lanternd hands the focus back to his window after its result (the
  per-action restore); his input on that phone cancels a waiting type, which still holds the
  phone until the helper's real answer and its restore (fix 6 round 2), and the helper sets
  nothing past 1 s from the type's receipt, checked again right before the set (`stale`,
  retryable); empty
  text is refused `bad_request`. Items 46 and 50 (b) now check the text came that way (the
  helper's `ui: type win=<win> done`, no keyboard commit; 50: the focused display his window's
  again within 3 s after the type); item 50's keyboard diagnostics are gone. Fix round 7 (W34's
  re-run on `3b4b74e`: 44–49 pass, item 50 failed 4 of 4, design amendment 22): Lantern's KWin
  script skipped every window activated while it was being added, his new Lantern window
  included, so with the script already loaded (item 48 then 50 in one lanternd run) an agent's
  window handed the focus to the window he had before his (run 1); now only an agent's window
  being added is skipped (reproduced and fixed with scratch windows). Runs 2–4's later
  re-activation of the window he had before (1.02 s and 1.16 s after the hand-back in the two
  watched runs) has a probable cause outside Lantern (fix 7 round 1): the suite makes his
  window active by script, which is no input, so KWin's last input stays with the app he last
  touched, and that app can still get an xdg-activation token and activate itself (a scratch
  client did, 3 of 3; after a real click into the other window it was refused, 3 of 3). What
  makes the app ask ~1 s later is unknown. Decided on the device by item 50's three hands-off
  arms with an input watcher (item 50 notes below). A late type result with no restore now counts
  the phone's focus on its window (re-review Minor). Re-run 47, 48 and 50, then 44–49 as a
  regression. Still open on
  the device: his own typing after switching between his Lantern windows (R6). Item 45 is to be re-run
  (plus 44–50 as a regression), then R1b–R9 with Sahaj). Self-test
  leak, found 26 Nov while gating fix round 2: under `env -i` the self-tests' fake tools had an
  empty `#!` (no `sys.executable`), so `acc run -- …` fell through PATH to the PC's real `systemctl
  --user stop/start lanternd`, `adb … KEYCODE_SLEEP`, `busctl` and `loginctl` (lanternd restarted
  twice at 01:56). Fixed on this branch (`b7e9c2b`, `45b5ed4`: the fakes run under `/proc/self/exe`,
  a tripwire directory sits before `/usr/bin` on every test PATH, the tests use a scratch runtime
  dir); **local `main` (`d2ec5f6`) still has the leak: don't run main's `tools/test_acc.py` until
  Plan 8a is merged.** Run on
  branch `plan8-mcp`
  (worktree `.worktrees/plan8`), built on top of the unmerged `plan7-saved-pin` (`b48bc8d`).
  **Merge order: Plan 5, 6, 7, then 8a** (each fast-forwards over the one before). Device steps
  were deferred to one acceptance run (see "Plan 8a device acceptance (pending)"). Tasks 1–4
  passed review (Task 2 after one fix round: the helper disconnects after any failed
  UiAutomation connect); Task 5 after three fix rounds (`cbf62ac`: a key or touch an agent
  pressed is always released, owed releases are sent first, his window's focus is restored at
  the action's end, `done` carries the window's size then, an oversized screenshot is
  `too_large`); Task 6 after two (`2e08800`: item 49 kills only its own holder, by the pid its
  own shell printed; backstops for item 44's dump file and agent windows by exact recorded id;
  refusals; "cannot judge"); Task 7 (these docs, `acc.py`) was reviewed in two halves (run
  sheet, prose), whose findings went into the final fix wave's docs lane. The final
  whole-branch review (three angles: phone side, seams, a day in use; started early on product
  code stable since `cbf62ac`) was followed by one final fix wave in three lanes (helper, host
  and suite code, docs; `.superpowers/sdd/2026-11-23-lantern-mcp-a/final-fix-contract.md`):
  his held button or key keeps the phone busy (F1); his key, typed text or scroll moves the
  phone's focus back to his window first (S1/D1); owed releases go before a PC clip too (S2);
  `lantern mcp` ends a connection whose write was cut (W3/S3); `DebugStep` redacts typed text
  (W1); the helper stops a refused UiAutomation's thread and waits 1 s after an in-use answer
  (M3); items 44–49 check the rotation keys (F2); `post_permission` refuses an unreadable
  state file (W4); `tests/agent.rs` uses the shared fixture (E3). What it adds:
  - Proto (v1, new types only): host-only `agent`, `agent_call`, `agent_reply`, `shot`,
    `shot_result`; helper `ui_tree`, `ui_tree_result`; redacting `UiText`, `UiTreeJson`,
    `ShotPng` (their `Debug` prints sizes only); seven new goldens, every old one unchanged.
  - Helper: `UiTree` reads a Lantern window's element tree through a UiAutomation (flag 1 only,
    that window's display only, caps 2000 nodes / 1 KiB per text / 3 MiB / 3 s walk), detaches
    2 s after the last read and at session end, reports another tool's hold as `ui_in_use` and
    never retries it, and disconnects after any failed connect.
  - Window: answers lanternd's `shot` with its last decoded frame as a PNG (libavcodec, off the
    reader thread, halved up to twice past 5 MiB).
  - lanternd: agent connections (`ipc_agents.rs`): phones, apps from the session catalogue,
    windows, open (no activation token, reuse, joined spawns) and close, tree and screenshot
    relay by request id, input in the named window only (`agent_input.rs`: one touch pointer,
    keys with whole-phone keys refused, `ime commit`), his input pausing that phone's actions for
    3 s, his window's focus given back.
  - `lantern mcp` (`mcp/`): JSON-RPC 2.0 on stdio (2025-06-18, tools only), 15 tools, element
    ids per tree snapshot, window ids per lanternd connection; stdout carries only protocol.
  - Suite: items 44–50 (all automatic; 48 and 50 on the real, unlocked desktop). Tools: `acc.py a11y`
    (with `--record`/`--compare`), `procs`, `mcp`, `test-screen`, `test-text`, `holder`,
    `kill-holder`, `locked`, `windows-save`, `windows-new`, `suite-state` for the run sheet.
  - Tests (after the final review and its residual fixes, 25 Nov, `0a20268`): `cargo test
    --workspace --offline` 938 passed, 0 failed, 1 ignored (clippy and fmt clean); helper 321 and
    companion 65 host-JVM tests; `tools/test_device_test.py` Ran 246; `tools/test_acc.py` Ran 132
    (also under `env -i`). Existing goldens unchanged; seven new ones.
  - Acceptance run 1 (25 Nov, `.superpowers/acceptance-8a-2026-11-25.md`) FAILED: a fresh
    UiAutomation attach often saw no window yet (items 44, 45, 47 `no_content`), and item 49 began
    inside the pause item 47's input caused; fix round 1: the helper polls `windows()` every 50 ms
    for up to 2 s after a fresh attach (stopping at session end), and items 48/49 wait `HIS_QUIET`
    s after item 47's last step.
  - The SDD ledger and reports are in the worktree's gitignored
    `.superpowers/sdd/2026-11-23-lantern-mcp-a/` (copy it to the main checkout before removing
    the worktree).
- The git remote is `origin` (`https://github.com/SahajJain01/lantern.git`, branch `main`).

Lantern is **installed and running** on the PC from a build at least as new as **Plan 4c**
(`main`): the Plan 4c acceptance (2026-11-16/18) ran items 28–34, which only that build has.
`~/.local/bin/lantern`, user unit `lanternd.service` (enabled when last checked; step 1 of the
run sheet records it). Autoconnect is off: a plugged-in phone shows "<phone> is plugged in" with
Connect, or is switched on from its tray row. While connected it is kept awake, the Lantern keyboard is
selected, and its screen stays on unless `screen_off = true`. Each phone's apps are a top-level
category in the launcher, named after the phone.

### Window audio device acceptance (Motorola run 28 Nov 2026: passed; echo removal stays on)

**Result, 28 Nov 2026 03:02-04:22 (Motorola ZD222LMDFV, Android 16, Sahaj at the desk).**
W1 records (found pinned by W56). W2 install EXIT 0 (the saved PIN unlocked once; no attempt in
flight before any restart). W3 not run (Xiaomi off-limits). W4 items 55-60: all `1/1 PASS` after
two suite fixes found on the phone: `95849ea` (the route run plays at amplitude 1 of 32767: the
helper sends no all-zero block, so an amp 0 run never started the PC player) and `58f607d` (item
56 records 8 s: the PC capture starts about 2 s after the phone reports the recording). Notes: 55
share 1.000, 6 play lines dev=25; 56 6 of 8 rec lines fed; 57 settings restored; 58 no rule, no
capture; 59 rules gone after the helper kill; 60 limit reported. `audio-leftovers` none left;
`audio-defaults check` same. W5 (`bt-call-mode off` on his word): first call `CALL_SEEN yes`,
`ONLY_SUBMIX yes`, `RECORDING_SEEN yes`; he heard the prompt but not his recording: the PC's
default input was the laptop's internal mic at 10% (-60 dB). Retry on the headset mic at 60% (his
pick): heard his recording clearly, no echo; watch verdicts all yes, `echo=on`. W6 `audio_leak.py
measure`: FAIL (1 kHz leak -46.8 dB, with the canceller -80.3, reduction 33.5 dB; 3 kHz -47.2 /
-55.1, reduction 7.9 dB). Sahaj's choice (28 Nov, P80): `echo_cancel` stays on by
default despite the FAIL (it still removes 33.5 dB at 1 kHz and 7.9 dB at 3 kHz, his call had no
echo, and the tray row turns it off); the sheet's FAIL rule (default off) is overridden by him. W7:
input put back (internal mic, 10%), `toml` SAME, leftovers none, flags as found, Quit (tray menu
over D-Bus), `same3` SAME after a hand restore of `default_input_method` (Lantern's IME was left
set after Quit; follow-up), lanternd started (active, as found), Motorola reconnected and live,
W56's pin kept, the Motorola locked. W8: Sahaj keeps `bt-call-mode off` and drops Bluetooth from
scope (a Bluetooth headset connects to the PC; Lantern carries the call over USB). W9 on his yes
(P81): the workaround's files removed (see below); the phone-PC pairing left to him. Removed 28 Nov 04:3x: `bt-call-route.service` (stopped,
disabled, unit file deleted, user daemon reloaded), `~/.local/bin/bt-call-mode`,
`~/.local/share/bt-call-route/` (scopin.dex, cls/, src/), and `/data/local/tmp/scopin.dex` on the
Motorola (one `adb shell rm`; no ScoPin process was running).

**Defects found for a follow-up plan:** (1) each lanternd stop kills the adb server (it runs in
lanternd's cgroup; `* daemon not running; starting now` at every start); three quick restarts
wedged the Motorola's USB adb link at 03:14 (he replugged it). Spaced 45 s apart, it held. (2)
After items 55-60 and a Quit, the Motorola's `default_input_method` stayed Lantern's IME. (3)
`test_two_phones_refuses_before_changing_anything` reaches a real `qdbus6` when two phones are
attached (test isolation; predates window audio).

Not run yet. Run from this worktree (branch `hermes-subagent/subagent-work-default-w64-4d62de`,
Plan 8b merged in), after the full gate passed and after the final review. Sahaj's scope (27 Nov
evening): **the Motorola only; the Xiaomi is off-limits.** The Xiaomi block (W3) is kept for a
later run and is **not run in this acceptance (Xiaomi off-limits)**. It reads the item
descriptions from `tools/device_test.py` (items 55–60) and follows the Plan 8b sheet's rules (one
command per line, result words, `BAD ENV`, the approval gate, raw `adb` never, raw `journalctl`
never) plus its own below.

**When, and the one order.** The Plan 8b sheet (run by workstream W56 from `.worktrees/plan8b`,
its own backup directory `~/lantern-acceptance-8b`) may still be open on the Motorola, with
lanternd installed from Plan 8b's build and pinned to the Motorola (`LANTERN_SERIAL=ZD222LMDFV`,
W56's pin). This sheet never reads or writes `~/lantern-acceptance-8b` and never unsets W56's pin.
Its own marks live in their own top-level directory, `~/lantern-acceptance-audio`. The one order:
W1 (read only) any time; then, **before W2's install, before W4 and before W7's Quit, W56's
go-ahead**: the coordinator relays from W56 that the Plan 8b sheet is finished or paused at a safe
point; the operator writes that go-ahead (its time and words) into `w56-go.txt` in this sheet's
backup directory with its file tool. Without it this sheet never installs, restarts or quits
lanternd: it waits. After this sheet, W56's sheet resumes on the build this sheet installed (tell
the coordinator so).

**Its own backup directory: `~/lantern-acceptance-audio`.** This sheet never reads or writes
`~/lantern-acceptance`, `~/lantern-acceptance-8a` or `~/lantern-acceptance-8b`. Every command is
`python3 tools/acc.py --dir ~/lantern-acceptance-audio <subcommand>`, run from the worktree's top
directory. Its files: W1's `t0.txt`, `before.tgz` (settings.toml included), `unit.txt`,
`ZD222LMDFV.json`, `audio-defaults.json` (the PC's default sink and source names); files the
operator writes from its own notes with its file tool, never through a command line:
`call-app.txt` (the call app's package, one line; never typed into an argument, a chat or this
file), `busy.json` (`{"lock_file": "<the TCS lock file's path>", "pattern": "<a pgrep -af regex
for the TCS runs>"}`, both keys set, else `wait-free` refuses `BAD BUSY FILE`; nothing in the
repository names its contents) and `w56-go.txt`; and the logs `build.log`, `install.log`,
`item55.log` … `item60.log`, `leak.log`.

**The tools for this sheet** (each prints result words, never a device name, a package or a raw
dump, and exits non-zero on an unreadable fact):
- `audio-defaults record|check`: W1 keeps the PC's default sink and source (names stay in the
  file); `check` says `defaults same` or `defaults differ (sink|source|sink, source)`.
- `audio-watch --serial S --package-file call-app.txt --user 10 --secs T`: every 2 s, when it
  changed, `t=<s> mode=<…> inputs=<AUDIO_DEVICE_IN_…> outputs=<AUDIO_DEVICE_OUT_… that play>
  sound=<…> mic=<…> recording=<true|false> echo=<…>` (the window of that package and user from
  `lantern status`; `none` when no such window is open); ends 20 s after the mode went back to
  `MODE_NORMAL` after a call, or at T; then `CALL_SEEN yes|no`, `ONLY_SUBMIX yes|no`,
  `RECORDING_SEEN yes|no` (and `UNREAD: n` with exit 2 when a fact could not be read; an unread
  moment of the call is never counted as seen). It reads no stdin.
- `wait-free --serial S --busy busy.json -- <command>`: polls every 5 s until two reads 5 s
  apart find the phone's audio mode `MODE_NORMAL` (no call), the lock file's pid not running and
  no `pgrep -af` match; then runs the command in its place. An unreadable read is busy. `STILL
  BUSY after N s` (default 7200): nothing ran.
- `audio-leftovers --serial S`: counts of test modules in PipeWire, the two test seams in the
  systemd user environment, the test apps on the phone, the helper's cap file, the suite's FIFO
  directory and lanternd's `lantern-…` streams; `none left`, or what is left and what removes it.
- The rest as in the Plan 8b sheet (`attached`, `phones`, `record-pc`, `record`, `flags`, `env`,
  `toml`, `restore-flags`, `wait-down`, `same3`, `reconnect`, `choices`, `unit`, `run`).

**Rules added for this sheet:**
- **Every command that can start, stop or restart a Motorola session, or opens a window on it,
  goes through `wait-free`**: the install, each item (one `wait-free` per item), the call window,
  W7's `restore-flags`, the Quit (a `wait-free … -- … phones` line right before the click, which is
  made only after its `FREE twice`), lanternd's start and `reconnect`. The Motorola carries Sahaj's
  call audio and supplies TCS codes: never during a call, never while a TCS run holds it. This
  sheet never runs `adb kill-server`, `adb start-server`, `adb reconnect` or a reboot, and never
  asks him to replug the Motorola.
- **W56's pin is the found state.** At W1, `record-pc` ending with exactly `SET:
  LANTERN_SERIAL=ZD222LMDFV …` is W56's pin (another run's, not a leftover): write "found pinned"
  down and go on. Any other `SET:` line (another value, a test seam) is a leftover: stop and ask.
  From then on every `env` read must show what W1 found (`NO LANTERN_ VARIABLES`, or `SET:
  LANTERN_SERIAL=ZD222LMDFV` when found pinned); the suite puts its pin back as it found it.
- **Each of items 55–60 restarts lanternd at its start and at its end** (the suite points lanternd
  at a test sink and source for the item and back): every Lantern window closes (his work window
  on the Motorola too) and the Motorola's Lantern session restarts, twice per item. Before the
  first tone or capture each item reads both test seams in lanternd's own environment and shows
  the window's player linked only to the suite's test sink (the app plays at amplitude 1 of 32767, inaudible, until
  then) and each capture only from the test source; a link anywhere else fails the item at once,
  a route not shown refuses it (nothing played, nothing recorded). Their tones play only into
  that test sink; nothing plays on his speakers or records his microphone. A lanternd the suite
  found stopped (no unit MainPID and no `lantern daemon` process) ends running.
- **The approval gate:** a `systemctl --user start|stop|restart` from the operator's own shell
  (W7's start) can be held for his approval; nothing else in the step runs until `unit` shows
  lanternd `active` again and `phones` answers, and the sheet never works around the gate. The
  install's and the suite's restarts run inside their own child processes (`build.py`,
  `device_test.py`), which the operator's gate never sees.
- **No PIN is typed by this sheet.** The Motorola's PIN is asked only if it is locked when a step
  needs it unlocked (the items refuse a locked phone): he unlocks it himself on the phone (one PIN
  or a fingerprint) per such step. With his "Remember edge 50 pro's PIN" row on, Lantern may type
  the saved PIN once by itself at each Motorola session start while the phone is locked (Plan 7):
  free while that PIN is right. Count on the all-pass path: none if the phone stays unlocked; at
  most one per step W2, W4, W5 and W7 otherwise.
- **The Xiaomi:** no command of this sheet names it except W3 (not run). Under W56's pin it is not
  served anyway; the sheet never connects or disconnects it.

> **If you stop before the end** (any step, any reason), from the worktree, in this order:
>
> 1. A suite run still running: stop it as the Plan 5 + 6 sheet's "Stopping a suite run" says
>    (its cleanup, held against signals: the test apps stopped, settings.toml as the item found
>    it, the cap file removed, lanternd restarted without the seams, its test modules unloaded
>    once lanternd runs without them, the test apps uninstalled; item 57's record in the suite's
>    state file lets the next run's preflight put a leftover back only while the file still holds
>    exactly what item 57 wrote).
> 2. An `audio-watch` still running: stop it by its PID (it changes nothing). The background
>    `lantern open` of W5: its window is his call app's; it closes at W6's start or W7's Quit (or
>    he closes it, which quits the app); stop the process by its PID only once its window is gone.
> 3. `audio-leftovers --serial ZD222LMDFV`, and do what it prints (a module unload, the test apps'
>    uninstall, the cap file's removal, the FIFO directory's removal; for the seams: unset them,
>    then restart lanternd through a `wait-free` line, with W56's go-ahead, which closes every
>    Lantern window). Read it again until `none left`.
> 4. `toml`, and `toml --put-back` only on his word if it says `DIFFERENT` (his settings from W1).
> 5. `audio-defaults check`: `defaults differ (…)`: he puts that default back in KDE's audio
>    settings (the recorded names are in `audio-defaults.json`).
> 6. Then W7 and W8 as written (each phone's choice as W1 found it; lanternd running if W1 found
>    it running; W56's pin as W1 found it; his call audio's route as he had it before W5).
>
> Nothing here switches a Lantern option on; the three audio settings stay as W1 found them.

W0. **Tell Sahaj first** (one message, a clarify card, before W1):
   > This checks window audio on your Motorola: an app in a Lantern window plays through the PC
   > and records the PC's microphone. The Xiaomi is not used. **From the install on (step W2), any
   > app you open in a Lantern window plays on the PC and uses the PC's default microphone while it
   > records** (the tray's "Play window apps' sound on this PC" and "Use this PC's microphone in
   > window apps" rows turn either off). A call app in a Lantern window while your Bluetooth call
   > route (`bt-call-route`) is on would have both carrying its audio, so don't take a call in a
   > Lantern window until we have done the test call. What it costs you: Lantern restarts at the
   > install and twice per test item (six items): every Lantern window closes, your work window
   > on the Motorola too, and the Motorola's Lantern session restarts each time; I run them only
   > while no call runs and no TCS run holds the phone, after the Plan 8b run's go-ahead, and I
   > ask first whether the Motorola is free for about 10 minutes. The test tones play only into a
   > test device on the PC, never your speakers. Then one Teams test call with you (about 5
   > minutes: you switch your call audio off the Bluetooth route for it), and one measurement with
   > your earphones plugged in but out of your ears (it plays two short test tones into them). No
   > PIN unless the Motorola is locked when a step needs it (you unlock it yourself). While the
   > test items run, please don't change Lantern's settings: each item puts settings.toml back to
   > what it found at its start, so a tray change made during an item is undone. Everything
   > ends as found, your Bluetooth call route included unless you say otherwise; your three new
   > audio settings are yours to keep or switch off at the end. The Xiaomi is not touched tonight
   > (no command connects or disconnects it); but if it is connected in Lantern when we start,
   > the items' restarts leave it disconnected: your tick on its row in the tray reconnects it.
   - **Sahaj:** says go. **PIN:** none.

W1. **Records** (read only on the phone; writes only the backup directory):

   ```sh
   python3 tools/acc.py --dir ~/lantern-acceptance-audio attached ZD222LMDFV
   python3 tools/acc.py --dir ~/lantern-acceptance-audio record-pc
   python3 tools/acc.py --dir ~/lantern-acceptance-audio record ZD222LMDFV
   python3 tools/acc.py --dir ~/lantern-acceptance-audio audio-defaults record
   python3 tools/acc.py --dir ~/lantern-acceptance-audio phones
   python3 tools/acc.py --dir ~/lantern-acceptance-audio flags
   python3 tools/acc.py --dir ~/lantern-acceptance-audio audio-leftovers --serial ZD222LMDFV
   ```

   - `record-pc`: `NO LANTERN_ VARIABLES`, or exactly `SET: LANTERN_SERIAL=ZD222LMDFV …`: "found
     pinned" (W56's pin, the rule above). Any other `SET:` line: stop and ask. Write down whether
     it says lanternd `active` (W7 starts lanternd only then). A `REFUSED` first run means an
     earlier attempt's records: show their time, and move `~/lantern-acceptance-audio` aside only
     with his OK.
   - `record ZD222LMDFV`: `RECORDED: …` (`NOT RELEASED`: run it again in a few seconds). Write
     down its `choice` (W7's target).
   - `audio-defaults record`: `RECORDED: the default sink and source …`.
   - `audio-leftovers`: `none left` (anything left is an earlier run's: do what it prints, with
     his OK, before going on).
   - Then write `call-app.txt` and `busy.json` into the backup directory with the file tool, from
     the operator's own notes (never a command line, never the chat).
   - **Sahaj:** nothing. **PIN:** none.

W2. **Build and install** (W56's go-ahead in `w56-go.txt` first; the install restarts lanternd
   and closes every Lantern window):

   ```sh
   python3 tools/acc.py --dir ~/lantern-acceptance-audio run --log build.log -- python3 tools/build.py all
   python3 tools/acc.py --dir ~/lantern-acceptance-audio run --log build.log -- python3 tools/build.py testaudio
   python3 tools/acc.py --dir ~/lantern-acceptance-audio wait-free --serial ZD222LMDFV --busy busy.json -- python3 tools/acc.py --dir ~/lantern-acceptance-audio run --log install.log -- python3 tools/build.py install
   python3 tools/acc.py --dir ~/lantern-acceptance-audio phones
   python3 tools/acc.py --dir ~/lantern-acceptance-audio env
   ```

   - Each `EXIT 0`; `build.py testaudio` prints two `BUILT` lines (the test apps). The install
     runs only after `FREE twice …`; then `phones` lists the Motorola as W1 found it (`settle
     ZD222LMDFV ready` if it was live); `env` as W1 found it.
   - **If it fails:** `EXIT` not 0: stop and report (the old build keeps running).
   - **Sahaj:** nothing. **PIN:** only if the Motorola connects locked (his saved PIN, if on).

W3. **The Xiaomi: not run in this acceptance (Xiaomi off-limits).** Kept for a later run on
   Android 17 (with lanternd pinned to it by the suite's own `LANTERN_SERIAL`):

   ```sh
   python3 tools/acc.py --dir ~/lantern-acceptance-audio run --log items55-60-x.log -- env LANTERN_SERIAL=20e9318 python3 -u tools/device_test.py --only 55 56 57 58 59 60
   python3 tools/acc.py --dir ~/lantern-acceptance-audio audio-leftovers --serial 20e9318
   ```

   - Recorded as "W3 not run: the Xiaomi is off-limits"; everything on Android 17 stays
     unverified (below).

W4. **Items 55–60 on the Motorola** (automatic; about 10 minutes; restarts lanternd twice per
   item). W56's go-ahead still standing (ask the coordinator again if it was given more than an
   hour ago), then one clarify card: "Is the Motorola free for about 10 minutes? Your Lantern
   windows will close." Only on his yes, one item per line, each behind its own `wait-free`:

   ```sh
   python3 tools/acc.py --dir ~/lantern-acceptance-audio attached ZD222LMDFV
   python3 tools/acc.py --dir ~/lantern-acceptance-audio wait-free --serial ZD222LMDFV --busy busy.json -- python3 tools/acc.py --dir ~/lantern-acceptance-audio run --log item55.log -- env LANTERN_SERIAL=ZD222LMDFV python3 -u tools/device_test.py --only 55
   python3 tools/acc.py --dir ~/lantern-acceptance-audio wait-free --serial ZD222LMDFV --busy busy.json -- python3 tools/acc.py --dir ~/lantern-acceptance-audio run --log item56.log -- env LANTERN_SERIAL=ZD222LMDFV python3 -u tools/device_test.py --only 56
   python3 tools/acc.py --dir ~/lantern-acceptance-audio wait-free --serial ZD222LMDFV --busy busy.json -- python3 tools/acc.py --dir ~/lantern-acceptance-audio run --log item57.log -- env LANTERN_SERIAL=ZD222LMDFV python3 -u tools/device_test.py --only 57
   python3 tools/acc.py --dir ~/lantern-acceptance-audio wait-free --serial ZD222LMDFV --busy busy.json -- python3 tools/acc.py --dir ~/lantern-acceptance-audio run --log item58.log -- env LANTERN_SERIAL=ZD222LMDFV python3 -u tools/device_test.py --only 58
   python3 tools/acc.py --dir ~/lantern-acceptance-audio wait-free --serial ZD222LMDFV --busy busy.json -- python3 tools/acc.py --dir ~/lantern-acceptance-audio run --log item59.log -- env LANTERN_SERIAL=ZD222LMDFV python3 -u tools/device_test.py --only 59
   python3 tools/acc.py --dir ~/lantern-acceptance-audio wait-free --serial ZD222LMDFV --busy busy.json -- python3 tools/acc.py --dir ~/lantern-acceptance-audio run --log item60.log -- env LANTERN_SERIAL=ZD222LMDFV python3 -u tools/device_test.py --only 60
   python3 tools/acc.py --dir ~/lantern-acceptance-audio audio-leftovers --serial ZD222LMDFV
   python3 tools/acc.py --dir ~/lantern-acceptance-audio audio-defaults check
   python3 tools/acc.py --dir ~/lantern-acceptance-audio env
   ```

   - Expect `1/1 PASS` per item. Item notes to record: 55 the tone's share at the test sink, the
     window's player gone after close; 56 no capture before the app records, one while it records
     (linked only from the test source), none after; 57 the settings table unchanged and no rule
     with both settings off; 58 no audio and no capture for an agent's window; 59 the rules gone
     within 2 s of the helper's kill; 60 with the cap at 1 the second window opens with
     `the phone's limit of audio rules is reached`. **Item 60 note (R2):** Android answers `-1`
     for any failed registration, not only for no room; a `-1` there is reported as the limit
     either way, so a 60 that passes with a cap of 1 proves the refusal path, not the cause.
   - `SKIP <n> … (REFUSED: …)` (not attached, locked or unreadable, a call, a missing test APK,
     `pactl` not answering, an audio setting off, the route not shown): nothing played or
     recorded; fix that and re-run that item's line. `FAIL … linked to a non-test device`: stop
     and report. `audio-leftovers` `none left`; `audio-defaults check` `defaults same`; `env` as
     W1 found it.
   - **Sahaj:** keeps away from the Motorola's Lantern windows. **PIN:** only if the phone locks
     itself mid-run (an item then refuses: he unlocks it, the item is re-run).

W5. **The real call** (Motorola, with Sahaj; about 5 minutes).
   **External prerequisite, his word on a clarify card, not scripted here:** his call audio must
   be off the Bluetooth route for the test (today his workaround `bt-call-route.service` holds the
   phone's call route on the PC's Bluetooth headset). Card: "For the test call your call audio
   must leave the Bluetooth route: may I run `bt-call-mode off` (or you do), and you switch
   Bluetooth between the phone and the PC off? To switch back afterwards: `bt-call-mode on` and
   Bluetooth on (I ask you at the end, W8)." Write down whether `bt-call-route` was on before
   (W8's "as found"). `bt-call-mode` is his own script (`~/.local/bin/bt-call-mode
   on|off|restart|status`), not part of this repository: `acc.py` never runs it and no Lantern
   code touches it; the operator runs it only with his yes on that card, outside this sheet's
   tool. Then, in the background (`terminal(background=true)`), the call app's window (his own
   open, so Lantern gives it the PC's sound and microphone; never through `mcp open_app`, whose
   windows get no audio):

   ```sh
   python3 tools/acc.py --dir ~/lantern-acceptance-audio wait-free --serial ZD222LMDFV --busy busy.json -- sh -c 'lantern open --phone ZD222LMDFV --user 10 -- "$(cat "$HOME/lantern-acceptance-audio/call-app.txt")"'
   ```

   and, also in the background (`terminal(background=true, notify=true)`), the watch:

   ```sh
   python3 tools/acc.py --dir ~/lantern-acceptance-audio audio-watch --serial ZD222LMDFV --package-file call-app.txt --user 10 --secs 1200
   ```

   - **The open worked**, judged only after the open's own `FREE twice …` line has appeared in
     its output (before it the open has not run, and the watch's rows read `sound=none
     mic=none`: no window yet, expected): within 30 s after that line, a watch row shows
     `sound=` or `mic=` with one of the allowed words, `pending`, `on`, `off`, `unavailable` or
     `undecided` (the call app's window is listed in `lantern status`). `?` means `lantern
     status` could not be read: not proven, it does not count. Still `sound=none mic=none` (or
     only `?`) 30 s after that line: the open is not shown: stop the watch by its PID, read the
     `lantern open` output, and do not go on to the call.
   Tell him (one message): "In the work window on your PC, Teams: Settings > Devices > Make a
   test call. Listen through your PC earphones, speak into the PC microphone, wait for the
   playback. Then tell me three answers: did you hear the prompt on the PC (yes/no), did you hear
   your own recording played back (yes/no), any echo of the prompt in your recording (yes/no)."
   - Record the watch's three verdict lines and his three answers (one step per prompt; nothing
     reads stdin). Expect `CALL_SEEN yes`, `ONLY_SUBMIX yes`, `RECORDING_SEEN yes`; the rows show
     `sound=on mic=on`, `recording=true` during the call and the `echo=` word (`on` with the echo
     canceller, `unavailable` if it could not start).
   - **`RECORDING_SEEN no`: stop, do not accept.** The PC microphone never opened for that
     work-profile app (the phone did not report its recording). Take it to Sahaj with the design's
     B3 and "open the PC microphone while the window is open" as the ways out.
   - `ONLY_SUBMIX no`: record which row showed another device; the feature is not accepted
     until that is explained. `UNREAD`: read the rows; re-run the call if the call's moment was
     unread.
   - Also note (not measured, his impression): delay in conversation, crackles when the picture
     is busy; whether the phone's ringtone or an ordinary phone call behaved during the hold.
   - The window stays open until W6 closes it, first thing (closing a window quits its app);
     W7's Quit closes it if a stop skipped W6.
   - **Sahaj:** the test call and three answers. **PIN:** none (the work profile may ask for its
     own unlock on the phone, his act).

W6. **The leak** (with Sahaj; decides the echo default). His earphones plugged into the PC, out
   of his ears; the call over. **First W5's call window is closed** (he closes it, or the
   operator with his OK; closing it quits the app): a window's PC player stays alive once it has
   played, and the measurement refuses any `lantern-sound-…` player. Then the leftovers read
   must say `none left` (no `lantern-sound-…` player, capture or echo canceller left) before the
   measurement:

   ```sh
   python3 tools/acc.py --dir ~/lantern-acceptance-audio audio-leftovers --serial ZD222LMDFV
   python3 tools/acc.py --dir ~/lantern-acceptance-audio run --log leak.log -- python3 tools/audio_leak.py measure
   python3 tools/acc.py --dir ~/lantern-acceptance-audio audio-defaults check
   ```

   - Record the tone lines and the verdict. **PASS:** `echo_cancel` stays on by default. **FAIL**
     or **CANNOT_START:** a one-line follow-up commit makes `echo_cancel` default off (settings
     default, header, README) and the result goes to Sahaj with the design's two other ways out
     (the laptop's built-in microphone as the default input; a lower capture gain). **NO_LEAK** or
     no measurement: the default stays open; the branch merges only after a measurement or his
     word. **REFUSED:** a Lantern window plays or records (close it) or the default input is a
     monitor: fix and run again.
   - `defaults same`.
   - **Sahaj:** earphones out of his ears when told; the tool plays two short tones into them.
     **PIN:** none.

W7. **Restore** (also the end after any stop; W56's go-ahead before the Quit):

   ```sh
   python3 tools/acc.py --dir ~/lantern-acceptance-audio toml
   python3 tools/acc.py --dir ~/lantern-acceptance-audio audio-defaults check
   python3 tools/acc.py --dir ~/lantern-acceptance-audio audio-leftovers --serial ZD222LMDFV
   python3 tools/acc.py --dir ~/lantern-acceptance-audio env
   python3 tools/acc.py --dir ~/lantern-acceptance-audio wait-free --serial ZD222LMDFV --busy busy.json -- python3 tools/acc.py --dir ~/lantern-acceptance-audio restore-flags
   python3 tools/acc.py --dir ~/lantern-acceptance-audio wait-free --serial ZD222LMDFV --busy busy.json -- python3 tools/acc.py --dir ~/lantern-acceptance-audio phones
   ```

   - `toml` `SAME`; `DIFFERENT` means settings.toml changed before, between or after the items:
     during a run each item's cleanup puts settings.toml back to the bytes it found at the item's
     start (a tray change he makes mid-item is reverted); only the next run's preflight puts a
     leftover back conditionally. Show him, and `toml --put-back` only on his word. His choice for the three new audio keys (absent keys mean on): kept as they are,
     or switched off in the tray. `defaults same`; `none left`; `env` as W1 found it;
     `restore-flags` as the Plan 5 + 6 sheet's 9b.
   - Right after the last line's `FREE twice`: Lantern's **Quit** from the tray (the operator
     clicks it: screenshot, confirm the menu, click Quit; a pinned suite run left the Motorola
     connected, and only Quit clears that; it also closes W5's call window if still open). Then:

   ```sh
   python3 tools/acc.py --dir ~/lantern-acceptance-audio wait-down ZD222LMDFV
   python3 tools/acc.py --dir ~/lantern-acceptance-audio flags
   python3 tools/acc.py --dir ~/lantern-acceptance-audio same3 ZD222LMDFV
   ```

   - `DOWN AND RELEASED`; `same3` `SAME`. Then, **only if W1's `record-pc` said lanternd
     `active`** (otherwise lanternd stays down, as found):

   ```sh
   python3 tools/acc.py --dir ~/lantern-acceptance-audio wait-free --serial ZD222LMDFV --busy busy.json -- python3 tools/acc.py --dir ~/lantern-acceptance-audio run -- systemctl --user start lanternd
   python3 tools/acc.py --dir ~/lantern-acceptance-audio unit
   python3 tools/acc.py --dir ~/lantern-acceptance-audio wait-free --serial ZD222LMDFV --busy busy.json -- python3 tools/acc.py --dir ~/lantern-acceptance-audio reconnect
   python3 tools/acc.py --dir ~/lantern-acceptance-audio choices
   python3 tools/acc.py --dir ~/lantern-acceptance-audio env
   ```

   - The start through `wait-free` (the approval gate may hold it; go on only once `unit` says
     `SAME`); `reconnect` and `choices` `AS FOUND` for the Motorola; `env` as W1 found it (W56's
     pin kept). The Xiaomi: left as the run left it; it is never connected or disconnected here
     (ticking its row in Lantern's tray connects it, his act).
   - The final report to him comes after W8.
   - **Sahaj:** nothing unless a hand restore is needed. **PIN:** only if the Motorola reconnects
     locked (his saved PIN, if on).

W8. **His call audio's route, with his word, as its own step; default: as found.** If
   `bt-call-route` was on before W5 (W5's note), the default is to put it back: `bt-call-mode on`
   and Bluetooth between phone and PC on. Ask him on a card: "Keep your call audio on Lantern
   (`bt-call-mode off` stays), or back to Bluetooth (`bt-call-mode on`)?" With his word only,
   the operator runs the one command (outside `acc.py`; Lantern's code never reads, starts, stops
   or deletes any of it). **Back to Bluetooth** (`bt-call-mode on`): if he keeps using call apps
   in Lantern windows over Bluetooth, he unticks the tray rows "Play window apps' sound on this
   PC" and "Use this PC's microphone in window apps" (else both routes carry the call's audio).
   **Stays off** (he accepts the feature): `bt-call-mode off` stops `bt-call-route.service` and
   clears the held route; the unit has no install section, so nothing starts it again.
   Then the final report: which phones are connected, W56's pin as found, the three audio
   settings' values, his call route, and anything left different with the one action that gets
   it back. After the branch is merged, `rm -rf ~/lantern-acceptance-audio` (it holds his
   records).

W9. **A separate offer, with its own word:** removing the workaround's files,
   `~/.config/systemd/user/bt-call-route.service`, `~/.local/bin/bt-call-mode`,
   `~/.local/share/bt-call-route/` and `/data/local/tmp/scopin.dex` on the Motorola, and
   unpairing the PC from the phone. `rec` (his OBS recorder, which records the default output and
   default input) needs no change either way.

**Still unverified, and where each is found out:**
- Everything on Android 17, `setLooper` on the audio policy included: W3 (the Xiaomi), not run in
  this acceptance.
- The recording notice for a work-profile app: W5's `RECORDING_SEEN` (no: stop, see W5).
- `module-pipe-sink`/`-source` on his PipeWire, and that loading them leaves his defaults alone:
  W4 (the rig refuses and puts a changed default back; `audio-defaults check` after it). WirePlumber
  may remember a default the rig put back as a chosen one (Task 6 M8).
- That `bt-call-route`'s held route leaves the audio mode at `MODE_NORMAL` (else `wait-free`
  waits until `--secs`), and how items 55–60 behave while it holds the route: W4.
- `lantern open` from the operator's background terminal getting a display: W5 (the watch's first
  rows).
- The echo canceller's effect: W6 (that it starts is verified on this PC).
- What a running capture does when the default input changes mid-call (it follows it; a monitor is
  checked only at the next recording start): not run.
- Latency, drift over an hour-long call, the phone's ringtone and an ordinary phone call while
  rules are held: W5's notes, not measured.
- That `-1` from Android always means "no room": not checkable; item 60 reports any `-1` as the
  limit (R2).

### Plan 8b device acceptance (passed 28 Nov)

**Result (27-28 Nov, operator W56, build `plan8b-mcp` `48f1723`/`681a3b0`, docs-only between):**
- B1 (27 Nov 20:34): Xiaomi found unlocked, Motorola locked; both live; Motorola `remember_pin=True`,
  1 saved, so B4 ran and B3 (item 54) was skipped ("item 54 not run: the Remember row is on").
  The install was pinned to the Motorola (`LANTERN_SERIAL`) while another workstream held the
  Xiaomi; the pin came off and `plan8b-mcp` was reinstalled before B2 (28 Nov 04:28).
- B4 PASS: locked after 2 s; `unlock_phone` `outcome=unlocked detail=none` in 7.3 s; one
  `saved PIN: handed to the session`, `unlock result ok=true`, `saved PIN: unlocked the phone`, no
  forgotten; no unlock notice on screen; the second call `already_unlocked` (0.36 s); 1 saved.
- B2: item 53 PASS; item 51 PASS (after his OK to seed: the Xiaomi's clipboard held no text);
  item 52 PASS on four consecutive runs after one FAIL on its first run ("KWin's active window
  changed after the second open_notification"; lanternd's journal shows no open, activation or
  token at that reused open, and the check compares with a sample taken about 7 s earlier, so a
  desktop activation in between fails it; known minor). Klipper's text was unchanged throughout.
- Checked while there: `getPrimaryClip()` works outside a change callback; `KEYCODE_PASTE` pastes
  into the test screen; item 52's focused display was the notification's display at once and 3 s
  later (no other window of his was open); a 409600-char clip wrote and read back whole (no
  binder failure at 400 KB).
- B5: every compare `SAME`/`AS FOUND` (flags, 1 saved, `same3`, `a11y`, `toml`, `choices`, `unit`,
  both phones' lock after locking the Motorola back with the one `KEYCODE_SLEEP` line). The
  Quit was the tray's own Quit row (sent through the tray menu's D-Bus `Event`). The sheet missed
  one step, run as the Plan 5 + 6 sheet's 9f right after the Quit: `device_test.py
  --restore-permissions` (item 52 grants the Xiaomi's `POST_NOTIFICATIONS`; it was revoked, not
  granted before). The Xiaomi's clipboard holds the disposable seed text.

Run from `.worktrees/plan8b` (branch `plan8b-mcp`, on `main` `87903fb` with Plan
8a; wave A merged at `14259d8`), after its final review and the full gate passed. It follows the
Plan 8a sheet's rules and adds its own below. It reads the item descriptions from the code of
`plan8b-mcp` (items 51–54 in `tools/device_test.py`).

**When, and the one order.** Plan 8a's sheet ran and its restore is done, except its step R7
(the locked PC), which is still open. The one order: the full gate on `plan8b-mcp` (`cargo test
--workspace --offline`, `python3 tools/build.py all`, both suite self-tests); then this sheet, B0
to B5; then, on its own and never interleaved with this sheet, Plan 8a's R7 and its restore (R7
locks the PC; this sheet restarts lanternd). R7 run after this sheet runs on the build B1
installed (from `plan8b-mcp`), and its rotation compare uses the fresh baseline R7 reads first
(the Plan 8a sheet's R7 says how): Plan 8a's R1 baseline is stale (see below) and would give a
known false `DIFFERS`.

**Its own backup directory: `~/lantern-acceptance-8b`**, a top-level directory of its own. This
sheet never reads or writes `~/lantern-acceptance` or `~/lantern-acceptance-8a` (R7 still uses
the latter). Every command is `python3 tools/acc.py --dir ~/lantern-acceptance-8b <subcommand>`,
run from the worktree's top directory. B1's `record-pc`, `record` and `a11y --record` write this
sheet's own step-1 records there; B5 restores to them. Its other files: `install8b.log`,
`items51-53.log`, `item54.log`, `windows-b1.json`, `opened.txt`, `phone-lock-<serial>.json` (each
phone's lock as B1 found it), `b2-seed` and `b2-big` (only if B2 seeds) and the marks `b3`, `b4`.

**Known facts this sheet starts from (27 Nov):**
- The Xiaomi's `accelerometer_rotation` read 1 on 27 Nov, while Plan 8a's R1 baseline recorded 0.
  It changed between the runs, not through Lantern. So B1 takes **its own** baseline (`a11y
  --record`) before anything of Lantern's attaches, and every compare in this sheet is against
  that baseline, never against Plan 8a's.
- **The Motorola is shared:** it supplies TCS codes, and another workstream runs a live adb
  helper on it for his call audio. This sheet never runs `adb kill-server`, `adb start-server`,
  `adb reconnect` or a reboot, and never asks him to replug the Motorola. Before **every**
  Motorola step, and before every step that restarts lanternd (B1's install, each suite run,
  B5's Quit and start), the Motorola gate:

  ```sh
  sh -c 'f=$HOME/.hermes/state/tcs_login.lock; p=$(cut -d" " -f1 "$f" 2>/dev/null); if [ -n "$p" ] && kill -0 "$p" 2>/dev/null; then echo "TCS BUSY (pid $p)"; elif pgrep -f "[t]cs_(mail|login|timesheet)\.py|[b]ridge_run\.py" >/dev/null; then echo "TCS BUSY (a tcs run)"; else echo "TCS FREE"; fi'
  ```

  `TCS FREE` is needed; on `TCS BUSY` wait and read it again (never stop the TCS run). Then ask
  on the workstream's card whether a call is running on the Motorola (the call-audio helper is
  in use); there is no tool check for it, and this sheet never looks for, stops or restarts that
  helper. Go on only with "no call".

**The tools added for this sheet** (each prints a result word; numbers only):
- `mcp unlock_phone '{"serial": "<S>"}'` → `unlock_phone: ok`, `outcome=<already_unlocked |
  unlocked | waiting>`, `detail=<none | one of Lantern's fixed details>`. `mcp read_clipboard
  '{"serial": "<S>"}'` → `read_clipboard: ok` and `chars=<n> sensitive=<yes|no>` or `empty`
  (never the text). `mcp write_clipboard '{"serial": "<S>"}' --text-file <file>` → `written` (the
  text only from a file in this backup directory). `mcp list_notifications '{"serial": "<S>"}'`
  → `notifications=<n>`. `mcp open_notification '{"serial": "<S>"}' --notif-title <exact title>`
  → `window=<id> reused=<yes|no>` (never a key or a title printed). An error prints
  `<tool>: <code>` only. `unlock_phone`, `read_clipboard` and `write_clipboard` wait up to 100 s
  by default (lanternd may wait 80 s for Plan 7's attempt; never pass a shorter `--secs`).
- `phone-lock <serial> [--wait-locked <s> | --record | --compare]`: the phone's own lock from
  `dumpsys trust` (`PHONE LOCKED`, `PHONE UNLOCKED`, `PHONE LOCK UNKNOWN (…)`; read only on the
  phone). `--wait-locked` polls until it reads locked (an UNKNOWN read never counts);
  `--record` keeps the found word once (B1), `--compare` says `AS FOUND` or `DIFFERS: found …,
  now …` (B5).
- The rest as in the Plan 8a sheet (`attached`, `phones`, `settle`, `zen`, `flags`,
  `saved-pins`, `journal pin`, `mark`, `a11y`, `windows-save`/`windows-new`, `test-screen`,
  `suite-state`, `restore-flags`, `wait-down`, `same3`, `toml`, `reconnect`, `choices`, `unit`).

**Rules added for this sheet** (the Plan 8a sheet's rules apply too: one command per line, result
words, `BAD ENV`, settle, the approval gate, raw `adb` only through `run --` and only as written
here, never a raw `journalctl`):
- **Every step starts with `attached <serial>`** for each phone it uses. `NOT ATTACHED`: that
  phone's part is skipped (recorded "not run: <phone> not attached", with what stays unverified),
  never failed; B5 still runs.
- **The operator does every click.** The suite's `>>>` lines that say "click" or "dismiss" are
  done by the operator with computer_use: screenshot first and confirm the intended popup or tray
  menu is in front, then click; never send a click you couldn't confirm. Sahaj's only own actions
  are typing the Motorola's PIN into Lantern's dialog (B3) and his answers. No cable is pulled in
  this sheet.
- **No lock, sleep, disconnect, restart or Quit while `journal pin` says `ATTEMPT IN FLIGHT` or
  `UNKNOWN`** for the Motorola (wait 60 s and read it again; three such reads: stop and report,
  restore nothing, as the Plan 7 sheet's stop rule).
- **A fresh `journal pin` right before every line that can start a Motorola session or stop
  lanternd:** the install, each suite run, each `connect`, `restore-flags`, the Quit, the start
  and `reconnect`. The line just before each of them is `journal pin`, and it must show no
  attempt in flight for ZD222LMDFV (`NO ATTEMPT IN FLIGHT`, `NO HAND-OFF SINCE THE MARK` or `NO
  PIN LINE`) before the next line runs (the rule above when it doesn't). Why: a lanternd restart
  while Plan 7's saved-PIN attempt awaits its result counts that attempt as maybe typed and makes
  Lantern **forget his saved PIN** (Plan 7 decision 2).
- **Raw `adb` in this sheet:** only `run -- adb -s ZD222LMDFV shell input keyevent KEYCODE_SLEEP`
  (B4 once, B5 at most once, to lock the Motorola back as found). Every argument is one word,
  so nothing needs quoting for the phone's shell.

**PIN attempts, per path** (say this up front, B0). The Xiaomi has a swipe lock: no PIN there.
On the Motorola:
- B3 (item 54, only when its Remember row is off): he types the PIN **once**, in Lantern's dialog
  at item 54's step 6. Each re-run of item 54 costs one more. If the Motorola is locked when B3
  starts (item 54 refuses a locked phone), he unlocks it first on the phone (one PIN, or a
  fingerprint, which costs none). A mistyped PIN is the only way B3 costs a wrong-PIN attempt
  (it counts toward the phone's lockout; "Try again" brings the dialog back). Nothing in B3
  types a PIN by itself.
- B4 (only when his Remember row is on, as B1 found it): **he types nothing**. Lantern types the
  saved PIN once by itself. That costs nothing when the saved PIN is still the phone's PIN; if he
  changed the phone's PIN since saving it, that one attempt is a wrong-PIN attempt and Lantern
  forgets the saved PIN (the row stays ticked with nothing stored; his next PIN typed in
  Lantern's dialog saves it again). If B4 ends with the phone still locked, he unlocks it when
  he likes (one PIN or a fingerprint, his choice).
- **Lantern's automatic saved-PIN attempts** (only while his Remember row is on with a saved
  PIN; none on B3's path): Plan 7 types the saved PIN once each time a Motorola session starts
  while the phone is locked. This sheet starts Motorola sessions at B1's install, at the start
  and the end of B2's suite run (both restart lanternd), at B4's `connect`, at B5's
  `restore-flags`, start and `reconnect` (only if B1 found it live), and at every re-run of
  these. So: at most one automatic attempt per such start that finds the Motorola locked, plus
  B4's own one (its deliberate lock). Each is free when the
  saved PIN is still the phone's PIN, and each leaves the phone unlocked (B5 locks it back if B1
  found it locked). If he changed the phone's PIN since saving it, the first one is **one wrong
  attempt** (it counts toward the phone's lockout) and Lantern forgets the saved PIN, so no later
  one types anything.
- No step types a wrong PIN on purpose. At most on the all-pass path: one PIN (B3) or none (B4).

> **If you stop before the end** (any step, any reason), do this, in this order:
>
> 1. If item 54 or the items 51–53 run is still running, stop it as the Plan 5 + 6 sheet's
>    "Stopping a suite run" says (its cleanup puts back the PC clipboard, settings.toml and the
>    phone's clipboard, closes its windows, cancels its test notifications and switches the test
>    screen off).
> 2. `journal pin --since-mark b4` (once B4 has marked it) until `ZD222LMDFV: NO ATTEMPT IN
>    FLIGHT` or `NO HAND-OFF SINCE THE MARK` (the rule above).
> 3. `windows-new b1` (once B1 saved it): close with `mcp close_window '{"window": <W>}'` each
>    window marked `(opened by this sheet)`; ask him about one marked `(not opened by this
>    sheet)` and close it only when he says he didn't open it.
> 4. `test-screen 20e9318 off`.
> 5. Then B5 as written (it also puts each phone's lock back as B1 recorded it: `phone-lock
>    <serial> --compare`; a Motorola found locked and now unlocked is locked again with the one
>    `KEYCODE_SLEEP` line; one found unlocked and now locked: tell him, he unlocks it himself).
>
> Nothing here switches the Remember row, stores or deletes a saved PIN, or unlocks a phone, so
> a stop leaves no option on that wasn't on before.

B0. **Tell Sahaj first** (one message, before B1):
   > This checks Plan 8b's agent tools (unlock, clipboard, notifications) on your phones. What it
   > costs you: on the Motorola you type its PIN once, in Lantern's dialog during item 54 (B3),
   > once more per re-run of item 54, and never anywhere else, unless the Motorola is locked when
   > B3 starts (then unlock it on the phone first, a fingerprint is fine). B3 runs only if your
   > "Remember edge 50 pro's PIN" row is off. If that row is on, B3 is skipped and B4 runs
   > instead: I lock the Motorola and an agent call makes Lantern type your saved PIN once by
   > itself, which costs nothing when that PIN is right (if you changed the phone's PIN since,
   > that is one wrong attempt and Lantern forgets the saved PIN). This sheet never switches the
   > row on or off. With that row on, Lantern also types your saved PIN once by itself whenever
   > this sheet starts a Motorola session while the phone is locked (the install, each Lantern
   > restart, a connect; each is listed in the sheet); free when the saved PIN is right, and if you changed the phone's
   > PIN since saving it, the first of them is one wrong attempt and Lantern forgets the saved
   > PIN. I never restart Lantern while such an attempt is running. I note whether each phone is
   > locked before anything and leave it so at the end (I lock the Motorola again myself if it
   > was locked; if it ends locked and you found it unlocked, you unlock it yourself). The
   > Xiaomi's clipboard is replaced by a test text and put back afterwards when it held plain
   > text; if it holds nothing, a picture or something marked sensitive, I'll ask before
   > replacing it with a disposable text (what it held is then lost). Your PC clipboard is not
   > changed (the items check that; if I write that disposable text, I'll ask you to check your
   > PC clipboard right after) — please don't copy on the PC during items 51 and 54.
   > Test notifications pop up on your desktop during item 52 and Lantern's "Unlock your edge 50
   > pro" during item 54; I click those (dismiss, tray row) myself. Each phone's own Do Not
   > Disturb must be off (I read it first; you switch it off yourself if it's on), and the PC's
   > Do Not Disturb too. Lantern restarts at the install and each suite run (its windows close on
   > both phones), never during a call on the Motorola, and each phone ends as found.
   - **Sahaj:** says go, whether the Motorola takes part, and confirms no call is running. **PIN:**
     none.

B1. **Records, install** (restarts lanternd; the Motorola gate first, and ask whether he is using
   a Lantern window):

   ```sh
   python3 tools/acc.py --dir ~/lantern-acceptance-8b attached 20e9318
   python3 tools/acc.py --dir ~/lantern-acceptance-8b attached ZD222LMDFV
   python3 tools/acc.py --dir ~/lantern-acceptance-8b phone-lock 20e9318 --record
   python3 tools/acc.py --dir ~/lantern-acceptance-8b phone-lock ZD222LMDFV --record
   python3 tools/acc.py --dir ~/lantern-acceptance-8b record-pc
   python3 tools/acc.py --dir ~/lantern-acceptance-8b record 20e9318
   python3 tools/acc.py --dir ~/lantern-acceptance-8b record ZD222LMDFV
   python3 tools/acc.py --dir ~/lantern-acceptance-8b procs 20e9318
   python3 tools/acc.py --dir ~/lantern-acceptance-8b procs ZD222LMDFV
   python3 tools/acc.py --dir ~/lantern-acceptance-8b a11y 20e9318 --record
   python3 tools/acc.py --dir ~/lantern-acceptance-8b a11y ZD222LMDFV --record
   python3 tools/acc.py --dir ~/lantern-acceptance-8b flags
   python3 tools/acc.py --dir ~/lantern-acceptance-8b saved-pins ZD222LMDFV
   python3 tools/acc.py --dir ~/lantern-acceptance-8b zen 20e9318
   python3 tools/acc.py --dir ~/lantern-acceptance-8b zen ZD222LMDFV
   python3 tools/acc.py --dir ~/lantern-acceptance-8b suite-state
   ```

   - `phone-lock --record`: `RECORDED: <serial> PHONE LOCKED` or `PHONE UNLOCKED`, first, before
     anything else (B5 puts each phone back to it; the Xiaomi's swipe lock reads unlocked).
     `NOT RECORDED: … UNKNOWN`: read it again; still unknown: record "lock not recorded" and B5
     leaves that phone's lock to him.

   - `record-pc`/`record` as in the Plan 8a sheet's R1 (a `REFUSED` first run means an earlier
     attempt's records: show their time and move `~/lantern-acceptance-8b` aside only with his
     OK). `record-pc` must end `NO LANTERN_ VARIABLES`. Write down each phone's choice: B5's
     targets.
   - `procs`: `uiautomator: NONE` on both, read **before** `a11y --record`; a uiautomator pid on
     either (Lantern's UiAutomation detaches 2 s after an agent's last tree read): wait 5 s and
     read it again; still there: ask him (as the Plan 8a sheet's R10) and record the baseline only
     with `NONE` on both.
   - `a11y --record`: `RECORDED: …` per phone. This is this sheet's baseline (see "Known facts":
     never compare with Plan 8a's values), taken before the install and any agent item.
   - `flags`: write down the Motorola's `remember_pin` (B3 runs when `False`, B4 when `True`) and
     both phones' `remember_pin`/`pin_rejected` (B5's targets). `saved-pins`: write down `wallet:
     …` and the count (B4 needs `wallet: open` and `ZD222LMDFV: 1 saved`; B5 compares).
   - `zen`: `DND OFF` for each phone that takes part; `DND ON`: he switches it off himself (item
     52 needs the Xiaomi's off, item 54 the Motorola's); this sheet never changes it.
     `suite-state`: `NONE` or `READS CLEANLY`.

   Then the install:

   ```sh
   python3 tools/acc.py --dir ~/lantern-acceptance-8b journal pin
   python3 tools/acc.py --dir ~/lantern-acceptance-8b run --log install8b.log -- python3 tools/build.py install
   python3 tools/acc.py --dir ~/lantern-acceptance-8b phones
   python3 tools/acc.py --dir ~/lantern-acceptance-8b windows-save b1
   ```

   - Expect `EXIT 0`; then `settle <serial> ready` for each phone connected before the install.
     `windows-save b1` ends `SAVED: windows-b1.json: N windows`.
   - `journal pin` first: nothing in flight for ZD222LMDFV (the rule above).
   - **Sahaj:** nothing. **PIN:** if the Motorola connects locked, its notice shows as always, or
     with the row on Lantern types the saved PIN once (counted in B0); nothing here needs it
     unlocked.
   - **If it fails:** `EXIT` not 0: stop and report (the old build keeps running).

B2. **Items 51–53 on the Xiaomi** (automatic; restarts lanternd; the Motorola gate first).
   First the Xiaomi's clipboard, connected and ready, and the PC's Do Not Disturb:

   ```sh
   python3 tools/acc.py --dir ~/lantern-acceptance-8b attached 20e9318
   python3 tools/acc.py --dir ~/lantern-acceptance-8b phones
   python3 tools/acc.py --dir ~/lantern-acceptance-8b mcp read_clipboard '{"serial": "20e9318"}'
   python3 tools/acc.py --dir ~/lantern-acceptance-8b run -- busctl --user get-property org.freedesktop.Notifications /org/freedesktop/Notifications org.freedesktop.Notifications Inhibited
   ```

   - The Xiaomi not `ready` in `phones`: `connect 20e9318` (a test-step connect; B5 puts his
     choice back). The `busctl` line must print `b false` (`b true`: he switches the PC's Do Not
     Disturb off).
   - `chars=<n> sensitive=no`: plain text item 51 can put back; go on. `empty` or
     `sensitive=yes` (empty, a picture, a file link, or a clip marked sensitive): item 51 would
     refuse it. Ask him: "Item 51 can't put back what your Xiaomi's clipboard holds now (nothing,
     a non-text clip, or a sensitive one). May I replace it with a disposable text? What it holds
     is then lost." Only on his yes:

     ```sh
     sh -c 'printf "%s" "lantern-acceptance-8b seed" > $HOME/lantern-acceptance-8b/b2-seed'
     python3 tools/acc.py --dir ~/lantern-acceptance-8b mcp write_clipboard '{"serial": "20e9318"}' --text-file b2-seed
     python3 tools/acc.py --dir ~/lantern-acceptance-8b mcp read_clipboard '{"serial": "20e9318"}'
     ```

     Expect `written`, then `chars=26 sensitive=no`. Right after, ask him to check that his PC
     clipboard still holds what he last copied there (an agent's write never reaches the PC:
     wave A's fix, merged; nothing else checks the seed's write); a change: stop and report. On
     his no to the seed: skip item 51 (run `--only 52 53` below) and record "item 51 not run: the
     Xiaomi's clipboard can't be restored".

   Tell him: "For the next few minutes please don't open Settings or Lantern's test screen on the
   Xiaomi and don't copy anything on the PC; test notifications will pop up." Then (one run):

   ```sh
   python3 tools/acc.py --dir ~/lantern-acceptance-8b journal pin
   python3 tools/acc.py --dir ~/lantern-acceptance-8b run --log items51-53.log -- python3 -u tools/device_test.py --only 51 52 53
   python3 tools/acc.py --dir ~/lantern-acceptance-8b settle 20e9318 ready
   python3 tools/acc.py --dir ~/lantern-acceptance-8b a11y 20e9318 --compare
   python3 tools/acc.py --dir ~/lantern-acceptance-8b mcp read_clipboard '{"serial": "20e9318"}'
   ```

   - Expect `3/3 PASS`. Item 51 notes: the write and read-back, Klipper unchanged (twice), the
     paste into the test screen, the helper's one write line and no phone-copy line, the same
     with `clipboard_sync = false`, and its cleanup putting back Klipper's text only when Klipper
     holds the item's own `lantern-agent-` text (a passing run writes no PC clipboard; a copy he
     made during the item is never overwritten), settings.toml and the Xiaomi's earlier text.
     Klipper's history keeps a leaked `lantern-agent-` entry even after a restore (item 51
     restores only the current text): if a run shows a leak, delete that entry from Klipper's
     history by hand (with his OK; it is the item's marker, not his text). Item 52
     notes: the
     test notification listed, opened on a Lantern display (not 0), KWin's active window
     unchanged, the key gone from the list, the second opened `reused` on the same display, and
     the phone's focused display after each open, read at once and again 3 s later (ruling P2;
     an observation, not judged: record both, the focus-back may come before the companion's
     open has landed; if the 3 s read still shows the notification's display, record that
     explicitly: a later fix would send the focus-back again after the open lands). Item 53: `already_unlocked` twice, `lock: agent
     query: unlocked` with no stretch.
   - `a11y --compare`: `SAME AS RECORDED` (B1's values). A `DIFFERS` on a rotation key: record it
     and tell him which; he sets it himself (the sheet never writes it).
   - The last `read_clipboard`: the same `chars=` as before the run (his text put back), or
     `chars=26` when B2 seeded it (tell him the Xiaomi's clipboard holds the disposable text).
   - **A large clip (observation, safe either way):** only when B2 seeded the Xiaomi (it then
     holds the disposable text, never his own; otherwise skipped, recorded "large clip:
     unverified"). A clip of a few hundred KB may exceed Android's 1 MB binder limit and answer
     `clip_unavailable` instead of `too_large` (or read back whole):

     ```sh
     sh -c 'head -c 409600 /dev/zero | tr "\0" a > $HOME/lantern-acceptance-8b/b2-big'
     python3 tools/acc.py --dir ~/lantern-acceptance-8b mcp write_clipboard '{"serial": "20e9318"}' --text-file b2-big
     python3 tools/acc.py --dir ~/lantern-acceptance-8b mcp read_clipboard '{"serial": "20e9318"}'
     python3 tools/acc.py --dir ~/lantern-acceptance-8b mcp write_clipboard '{"serial": "20e9318"}' --text-file b2-seed
     python3 tools/acc.py --dir ~/lantern-acceptance-8b mcp read_clipboard '{"serial": "20e9318"}'
     ```

     Record the first write's word and the first read's answer (`chars=409600 sensitive=no`,
     `read_clipboard: clip_unavailable`, or another code): an observation, not judged. The
     last two lines put the disposable text back: `written`, `chars=26 sensitive=no`; then
     `rm -f ~/lantern-acceptance-8b/b2-big` with B5's cleanup.
   - **Sahaj:** keeps his hands off the Xiaomi and the PC clipboard during the run. **PIN:** none
     on the Xiaomi; with the Motorola's row on, the run's two lanternd restarts may each make
     Lantern type its saved PIN once (counted in B0; `journal pin` before the run).
   - **If it fails:** re-run that item alone after settling (`--only <n>`, its own `--log`).
     `SKIP 51 … (cannot judge: …)`: its clip could not be restored; see the seed step above.
     Item 52 refuses a locked desktop or an open companion window: fix that and re-run it.

B3. **Item 54 on the Motorola** (manual, with him; only when B1's `flags` showed its
   `remember_pin=False`; skipped otherwise, recorded "item 54 not run: the Remember row is on";
   restarts lanternd; the Motorola gate first):

   ```sh
   python3 tools/acc.py --dir ~/lantern-acceptance-8b attached ZD222LMDFV
   python3 tools/acc.py --dir ~/lantern-acceptance-8b flags
   python3 tools/acc.py --dir ~/lantern-acceptance-8b zen ZD222LMDFV
   python3 tools/acc.py --dir ~/lantern-acceptance-8b phones
   ```

   - `remember_pin=False` for ZD222LMDFV (else skip to B4), `ZD222LMDFV DND OFF`. In `phones`,
     the Motorola is not `ready` after B2's run (the pinned run cleared its `live` flag), and
     item 54 refuses a phone that isn't ready. Not `ready` (B5 puts his choice back):

   ```sh
   python3 tools/acc.py --dir ~/lantern-acceptance-8b journal pin
   python3 tools/acc.py --dir ~/lantern-acceptance-8b connect ZD222LMDFV
   python3 tools/acc.py --dir ~/lantern-acceptance-8b settle ZD222LMDFV ready
   ```

   Then, the Motorola `ready`:

   ```sh
   python3 tools/acc.py --dir ~/lantern-acceptance-8b phone-lock ZD222LMDFV
   python3 tools/acc.py --dir ~/lantern-acceptance-8b mark b3
   python3 tools/acc.py --dir ~/lantern-acceptance-8b journal pin
   ```

   - `PHONE UNLOCKED` (`PHONE LOCKED`: he unlocks it on the phone; **PIN:** possibly, or a
     fingerprint; the row is off, so the connect typed nothing). `journal pin`: nothing in
     flight (the item restarts lanternd).
   - Start a `>>>` watcher, `terminal(background=true, notify=['>>>'])` on `tail -n0 -F
     ~/lantern-acceptance-8b/item54.log`, then the item in the background
     (`terminal(background=true, notify=true)`):

   ```sh
   python3 tools/acc.py --dir ~/lantern-acceptance-8b run --log item54.log -- env LANTERN_SERIAL=ZD222LMDFV python3 -u tools/device_test.py --manual --only 54
   ```

   Tell him, in one message: "Keep the Motorola at hand and unlocked, and don't touch it: the
   suite locks it and asks Lantern to unlock it. Don't copy on the PC meanwhile. When I tell you,
   type the Motorola's PIN once in Lantern's dialog (I open it for you). A mistype counts toward
   the phone's lockout; the dialog comes back with 'Try again'. Don't unlock the phone by hand."
   Then, as the watcher reports each `>>>`:
   - `>>> Dismiss 'Unlock your edge 50 pro' now …`: screenshot, confirm the popup, click its ×
     (or remove it from the notification history, bell in the tray). Never click Enter PIN… or
     the notice itself: that opens Lantern's PIN dialog and item 54 ends at once (the Motorola
     stays locked: one more PIN to unlock it, then a re-run, one more).
   - `>>> Click 'Unlock edge 50 pro…' in Lantern's tray menu …`: screenshot, open Lantern's tray
     menu, confirm the row, click it (and **Enter PIN…** if asked); when Lantern's PIN dialog is
     in front, tell him "type the PIN now".
   Stop the watcher (by PID) when the run prints `EXIT`. Then:

   ```sh
   python3 tools/acc.py --dir ~/lantern-acceptance-8b journal pin --since-mark b3
   python3 tools/acc.py --dir ~/lantern-acceptance-8b phone-lock ZD222LMDFV
   python3 tools/acc.py --dir ~/lantern-acceptance-8b flags
   ```

   - Expect `1/1 PASS` with the notes: step 1 `already_unlocked`; step 2 locked after
     `KEYCODE_SLEEP`; step 3 `waiting (no saved PIN)`, one Notify, the helper's `lock: phone
     locked (agent)` before `lock: agent query: locked`, `list_phones: locked`; step 4 no second
     notice and no unlock sent; step 5 `read_clipboard -> locked` with `phone locked; unlock
     attempted: waiting`; step 5a dismissed, `waiting`, no notice back, the tray row there (a
     click on the notice seen after its quiet wait ends the step as a click, not a dismissal); step 6 the helper's `unlock: ok in …`; step 7
     `already_unlocked` and `read_clipboard` answers. `journal pin`: `PIN handed to the session`
     and `unlock result ok=true` for ZD222LMDFV (his typed PIN), no `saved PIN: handed to the
     session`, then `NO ATTEMPT IN FLIGHT`. `PHONE UNLOCKED`. `flags`: `remember_pin=False` as B1 found it.
   - Record also (open facts): step 2's lock time after `KEYCODE_SLEEP`, and how long step 3's
     call took (the `dumpsys trust` read on a sleeping Motorola against `LOCK_LIMIT` 8 s).
   - **Sahaj:** types the PIN once when told. **PIN:** once in Lantern's dialog (plus once on the
     phone if it was locked at the start); a mistype costs one wrong attempt.
   - **If it fails** (a re-run costs one more PIN: ask first): a refusal before step 1 changes
     nothing: fix it and re-run. A failure before step 6 leaves the phone locked with its notice
     or the tray row: he unlocks it through Lantern's dialog (one PIN) or on the phone.

B4. **The saved PIN through an agent** (Motorola; only when B1's `flags` showed its
   `remember_pin=True` and `saved-pins` showed `wallet: open` and `ZD222LMDFV: 1 saved`; skipped
   otherwise and recorded "the saved-PIN path through an agent was not run on a phone"; this
   sheet never switches the row on). The Motorola gate first; nothing in flight:

   ```sh
   python3 tools/acc.py --dir ~/lantern-acceptance-8b attached ZD222LMDFV
   python3 tools/acc.py --dir ~/lantern-acceptance-8b flags
   python3 tools/acc.py --dir ~/lantern-acceptance-8b saved-pins ZD222LMDFV
   python3 tools/acc.py --dir ~/lantern-acceptance-8b phones
   ```

   - Still `remember_pin=True` **and `pin_rejected=False`** for ZD222LMDFV (a set `pin_rejected`
     blocks the saved PIN: skip B4, recorded "the saved-PIN path through an agent was not run on
     a phone: pin_rejected"), `wallet: open`, `ZD222LMDFV: 1 saved`. Nothing is asked of him; a
     PIN he changed on the phone since it was saved makes B4's attempt one wrong attempt (said
     in B0). The Motorola not `ready` in `phones` (after B2's run it never is; B5 puts his choice
     back); this connect can make Lantern type the saved PIN once if the phone is locked
     (counted in B0):

   ```sh
   python3 tools/acc.py --dir ~/lantern-acceptance-8b journal pin
   python3 tools/acc.py --dir ~/lantern-acceptance-8b connect ZD222LMDFV
   python3 tools/acc.py --dir ~/lantern-acceptance-8b settle ZD222LMDFV ready
   ```

   Then:

   ```sh
   python3 tools/acc.py --dir ~/lantern-acceptance-8b journal pin
   python3 tools/acc.py --dir ~/lantern-acceptance-8b phone-lock ZD222LMDFV
   ```

   - `journal pin` ends `ZD222LMDFV: NO ATTEMPT IN FLIGHT` (or `NO HAND-OFF …`); `PHONE UNLOCKED`
     (a locked phone: he unlocks it first, or skip B4). Tell him: "I'm locking the Motorola now and an agent asks
     Lantern to unlock it; please leave the phone alone for two minutes and don't copy on the
     PC." Then:

   ```sh
   python3 tools/acc.py --dir ~/lantern-acceptance-8b mark b4
   python3 tools/acc.py --dir ~/lantern-acceptance-8b run -- adb -s ZD222LMDFV shell input keyevent KEYCODE_SLEEP
   python3 tools/acc.py --dir ~/lantern-acceptance-8b phone-lock ZD222LMDFV --wait-locked 30
   python3 tools/acc.py --dir ~/lantern-acceptance-8b mcp unlock_phone '{"serial": "ZD222LMDFV"}'
   python3 tools/acc.py --dir ~/lantern-acceptance-8b journal pin --since-mark b4
   python3 tools/acc.py --dir ~/lantern-acceptance-8b mcp unlock_phone '{"serial": "ZD222LMDFV"}'
   python3 tools/acc.py --dir ~/lantern-acceptance-8b phone-lock ZD222LMDFV
   python3 tools/acc.py --dir ~/lantern-acceptance-8b saved-pins ZD222LMDFV
   ```

   - `PHONE LOCKED after N s` (`NOT LOCKED`: the phone's own lock delay; record it, unlock nothing,
     skip the rest of B4). The first `unlock_phone`: `outcome=unlocked`, `detail=none`. `journal
     pin`: for ZD222LMDFV one `saved PIN: handed to the session`, its `unlock result ok=true` and
     `saved PIN: unlocked the phone`, no `saved PIN: forgotten`, and `ZD222LMDFV: NO ATTEMPT IN
     FLIGHT`. Right after, take a screenshot of his desktop's notifications (or the history): no
     "Unlock your edge 50 pro" from this lock (he may confirm). The second `unlock_phone`:
     `outcome=already_unlocked`. `PHONE UNLOCKED`; `ZD222LMDFV: 1 saved`.
   - `outcome=waiting`: record its `detail` (`saved PIN already tried`, `wrong PIN`, `busy`, …),
     read `journal pin --since-mark b4` until `NO ATTEMPT IN FLIGHT` before anything else, then
     `saved-pins` (a `wrong PIN` forgets the saved PIN: `0 saved`, the row still ticked; tell
     him). The phone stays locked: he unlocks it when he likes.
   - No step locks, disconnects or restarts anything while the attempt is in flight.
   - **Sahaj:** leaves the phone alone. **PIN:** none typed by him (Lantern types the saved one
     once).

B5. **Restore** (also the end after any stop). Each phone as B1 found it. With lanternd running:

   ```sh
   python3 tools/acc.py --dir ~/lantern-acceptance-8b env
   python3 tools/acc.py --dir ~/lantern-acceptance-8b windows-new b1
   python3 tools/acc.py --dir ~/lantern-acceptance-8b test-screen 20e9318 off
   python3 tools/acc.py --dir ~/lantern-acceptance-8b suite-state
   python3 tools/acc.py --dir ~/lantern-acceptance-8b journal pin
   python3 tools/acc.py --dir ~/lantern-acceptance-8b restore-flags
   python3 tools/acc.py --dir ~/lantern-acceptance-8b journal pin
   ```

   - `NO LANTERN_ VARIABLES`; `windows-new b1` as in the stop box; `TEST SCREEN OFF`;
     `suite-state` `NONE` or `READS CLEANLY` with no agent record owed (the agent items closed
     their windows and cancelled their notifications; anything owed: stop and show the
     controller, never edit the file); each `journal pin` `NO ATTEMPT IN FLIGHT` for the
     Motorola (the rule above; `restore-flags` may connect it, the second read is the Quit's);
     `restore-flags` as the Plan 5 + 6 sheet's 9b.
   - Then Lantern's **Quit** from the tray (the Motorola gate first), right after that second
     `journal pin`: the operator clicks it (screenshot, confirm the menu, click Quit), as the
     Plan 5 + 6 sheet's 9c (its fallback if the tray can't be reached, and the approval gate).
     Then:

   ```sh
   python3 tools/acc.py --dir ~/lantern-acceptance-8b wait-down 20e9318 ZD222LMDFV
   python3 tools/acc.py --dir ~/lantern-acceptance-8b run -- python3 tools/device_test.py --restore-permissions
   python3 tools/acc.py --dir ~/lantern-acceptance-8b flags
   python3 tools/acc.py --dir ~/lantern-acceptance-8b saved-pins ZD222LMDFV
   python3 tools/acc.py --dir ~/lantern-acceptance-8b same3 20e9318
   python3 tools/acc.py --dir ~/lantern-acceptance-8b same3 ZD222LMDFV
   python3 tools/acc.py --dir ~/lantern-acceptance-8b a11y 20e9318 --compare
   python3 tools/acc.py --dir ~/lantern-acceptance-8b a11y ZD222LMDFV --compare
   python3 tools/acc.py --dir ~/lantern-acceptance-8b toml
   python3 tools/acc.py --dir ~/lantern-acceptance-8b journal pin
   python3 tools/acc.py --dir ~/lantern-acceptance-8b run -- systemctl --user start lanternd
   python3 tools/acc.py --dir ~/lantern-acceptance-8b journal pin
   python3 tools/acc.py --dir ~/lantern-acceptance-8b reconnect
   python3 tools/acc.py --dir ~/lantern-acceptance-8b choices
   python3 tools/acc.py --dir ~/lantern-acceptance-8b unit
   python3 tools/acc.py --dir ~/lantern-acceptance-8b journal pin
   python3 tools/acc.py --dir ~/lantern-acceptance-8b phone-lock 20e9318 --compare
   python3 tools/acc.py --dir ~/lantern-acceptance-8b phone-lock ZD222LMDFV --compare
   ```

   - `DOWN AND RELEASED`; `flags` with `remember_pin` and `pin_rejected` as B1 found them (a B4
     `wrong PIN`: `pin_rejected` may differ; say so); `saved-pins` the count B1 found (or `0
     saved` after a B4 `wrong PIN`: tell him his next PIN in Lantern's dialog saves it again);
     `same3` `SAME` on both; `a11y --compare` `SAME AS RECORDED` on both (B1's baseline); `toml`
     `SAME` (item 51 switched `clipboard_sync` off and back); the start and `reconnect` as the
     Plan 8a sheet's R10 (only the phones B1 found live); `choices` `AS FOUND` per phone; `unit`
     `SAME`.
   - Each phone's lock, after the last session start (the start and `reconnect` may have made
     Lantern type the saved PIN, which unlocks the Motorola) and with the last `journal pin`
     showing nothing in flight: `phone-lock --compare` `AS FOUND` on both. `ZD222LMDFV DIFFERS:
     found PHONE LOCKED, now PHONE UNLOCKED`: lock it back (this sheet's lock line; a plain lock
     opens no stretch, so Lantern types nothing; a later PC copy may get it unlocked by his
     saved PIN, as on any day with Lantern running):

   ```sh
   python3 tools/acc.py --dir ~/lantern-acceptance-8b run -- adb -s ZD222LMDFV shell input keyevent KEYCODE_SLEEP
   python3 tools/acc.py --dir ~/lantern-acceptance-8b phone-lock ZD222LMDFV --wait-locked 30
   python3 tools/acc.py --dir ~/lantern-acceptance-8b phone-lock ZD222LMDFV --compare
   ```

     ending `AS FOUND: PHONE LOCKED` (`NOT LOCKED`: tell him the Motorola is unlocked and
     unattended, he locks it himself). `DIFFERS: found PHONE UNLOCKED, now PHONE LOCKED`: tell
     him; he unlocks it himself when he likes (this sheet never types his PIN). A Xiaomi
     `DIFFERS` (swipe lock, not expected): record it and tell him. `NOT COMPARED` (UNKNOWN):
     read it again; still unknown: tell him to check the phone's lock himself.
   - His PC clipboard: nothing in this sheet writes it; item 51 checked Klipper unchanged and puts
     back only its own text if it ever landed there (its notes). The Xiaomi's clipboard holds his earlier text (item
     51 put it back) or, after B2's seed, the disposable text: tell him which.
   - Tell him which phone is connected, the Remember row's state, and anything left different
     with the one action that gets it back. Then `rm -f ~/lantern-acceptance-8b/b2-seed
     ~/lantern-acceptance-8b/b2-big`; after
     Plan 8b is merged, `rm -rf ~/lantern-acceptance-8b` (it holds his records).
   - **Sahaj:** nothing unless a hand restore is needed. **PIN:** none typed by him unless he
     chooses to unlock a phone left locked; with the row on, the start and `reconnect` may make
     Lantern type the saved PIN once (counted in B0).

**Check while you're there** (record each answer, or "unverified" with why):
- Whether the shell-uid helper's `getPrimaryClip()` returns the clip at any moment, not only
  inside a change callback (item 51's read-back).
- Whether `KEYCODE_PASTE` pastes into the test screen's field (item 51 step 3; if it does not,
  that step is dropped and step 2 stands alone).
- How long `dumpsys trust` takes on the Motorola while it sleeps: inside `LOCK_LIMIT` 8 s or not
  (item 54 step 3's call time).
- Whether Plasma shows Lantern's unlock notice at all while the PC is locked (it is in the
  history after he unlocks): not run here (no step locks the PC); unverified until a locked-PC
  run.
- Whether the phone's focused display is his window's after `open_notification` on an open
  window (item 52; the focus-back may precede the companion's open landing). If it stays on the
  notification's display, record it: a later fix would send the focus-back again after the
  open lands.
- A large clip: whether a clip of a few hundred KB answers `clip_unavailable` instead of
  `too_large` or reading back whole (B2's large-clip observation; Android's 1 MB binder limit can
  fail the read before Lantern's own 1 MiB limit is reached).
- What an `open_notification` on an **already open** window of a locked Motorola does: the
  agent is answered `opened` (`reused`) with no lock check; record whether the phone opened
  anything (not run by this sheet's steps; unverified until a run with the Motorola locked).

### Plan 8a device acceptance (pending)

Not run yet. Run from `.worktrees/plan8` (branch `plan8-mcp`, which contains Plans 5, 6 and 7),
with the desktop unlocked, both phones plugged in and Sahaj at the desk for R2, R5–R9 (R1 and R3
need nobody; R4 maybe). Nothing here touches the PC clipboard or a phone's clipboard. It reads
the item descriptions from the code of `plan8-mcp` (items 44–49 in `tools/device_test.py`).

**When, and the one order.** Plans 5, 6 and 7: device acceptance under way (25 Nov); results are
recorded on their own branches; merge order 5, 6, 7, then 8a. This sheet runs after the Plan 7
sheet (in the same desk session if he likes), never while another acceptance run is using the
phones or lanternd:

1. Finish the Plan 5 + 6 sheet and the Plan 7 sheet, including their restores, as their own
   branches' HANDOFF says.
2. Merge Plans 5, 6 and 7 as those sheets say; if any of their fixes landed on `plan7-saved-pin`
   after `plan8-mcp` branched, rebase (or merge) `plan8-mcp` onto the result first.
3. Run the full gate on the Plan 8a tree (`cargo test --workspace --offline`, `python3
   tools/build.py all`, both suite self-tests, and the KWin script's self-tests with node:
   `LANTERN_NODE=<node> LANTERN_REQUIRE_NODE=1 python3 -m unittest tools/test_kwin_script.py`,
   which fail rather than skip when node isn't found).
4. Then this sheet.

**Its own backup directory: `~/lantern-acceptance-8a`**, a top-level directory of its own, not
inside `~/lantern-acceptance`. The earlier sheets' last step (the Plan 5 + 6 sheet's 9j, and the
Plan 7 sheet after it) deletes `~/lantern-acceptance` once their merge is done, which can happen
during or after this sheet: nothing of this sheet is in there, so their delete never takes R10's
restore targets. This sheet never reads or writes `~/lantern-acceptance`. Every command is
`python3 tools/acc.py --dir ~/lantern-acceptance-8a <subcommand>`, run from the worktree's top
directory. R1's `record-pc`, `record` and `a11y --record` write this sheet's own step-1 records
there (his PC files, the unit's state, each phone's on/off choice and settings, the
accessibility and rotation values); R10 restores to them and compares with them. Its other
files: `windows-r1.json`, `windows-r7.json`, `opened.txt` (every window this sheet's `mcp
open_app` opened, id and lanternd's pid), `install8a.log`, `passA8a.log`, `item48.log`,
`holder.log`, `r2-package`, `r6d.txt`, `r7.txt`. Delete `~/lantern-acceptance-8a` only after R7
and its restore have run (R10's last line; R7 gates Plan 8c and still needs this directory,
although Plan 8a is merged).

**The tool for agent calls.** `acc.py mcp <tool> [<json-args>]` is one MCP session through
`lantern mcp`, like an AI agent's: for a tool that names a window it first calls `list_windows` in
the same session (`lantern mcp` takes only window ids listed on its own connection), then the
tool. It prints `<tool>: ok` and fixed counts (window ids, sizes, node counts, `truncated`, the
PNG's size from its header), or `<tool>: <error code>`, never a screen text, a label, an app's
package (Settings' and the companion's excepted) or the picture. Other words: `ABSENT` (the phone
named, or the phone owning the window, is not `ready` in `lantern status`; nothing sent), `NO
WINDOW` (lanternd lists no such window; nothing sent), `NO ELEMENT` (below; nothing tapped),
`TIMEOUT` (`lantern mcp` didn't answer within 60 s; it was stopped), `REFUSED`, `UNKNOWN`. A
screenshot of a big window with busy content (a photo or video maximised on a 4K screen) can take
longer than the 5 s screenshot limit: expect `screenshot: timeout` there, not a hang.
- **`--element-text <exact text>`** (for `tap`, `long_press`, `scroll`): the same session reads
  the window's tree, picks the first element whose text is exactly that (a password field never),
  prints only its id (`element 1:17 …`) and taps it. No such element: `NO ELEMENT`, nothing
  tapped. Only Settings' top-page texts and button labels such as `Cancel` are ever passed (the
  repository is public); never a text of his apps.
- **`open_app … --package-file <file>`** reads the package from a file in this backup directory
  (R2: one of his work apps). The package goes only into `lantern mcp`'s input: never in a
  command line, never printed. The controller never reads that file aloud or with `cat`.
- `<W>` in a command is the window id the step's `open_app` printed (`window <W> reused=false`;
  the same id goes into `opened.txt`). Each step closes every window it opened with `mcp
  close_window '{"window": <W>}'` before it ends.
- An `open_app` answering `reused=true` in R1b, R3–R6d or R8 means his own Settings window is
  open: stop, ask him to close it, and run the step again (never tap in or close that id).

**The other Plan 8a subcommands** (each prints a result word for both outcomes; numbers only):
- `a11y <serial>`: `accessibility_enabled`, the number of his bound accessibility services, and
  the two rotation keys `accelerometer_rotation` and `user_rotation` (Android writes both back
  itself each time a UiAutomation connection closes; Lantern never writes them). `--record` keeps
  the four values once (R1; bound services alone `UNKNOWN` is kept as `UNKNOWN`); `--compare`
  prints `SAME AS RECORDED` or a `DIFFERS: <key> was …, now …` line per value, and `<key>: not
  compared (unknown at R1)` for a value recorded as `UNKNOWN`.
- `holder <serial>`: the pid R1b's holder printed for itself (`holder pid N`, the last such line
  of `holder.log`) against `pidof uiautomator`: `SAME PID`, `LISTED WITH OTHERS`, `DIFFERENT
  PID` or `NOT RUNNING`. `kill-holder <serial>` kills that pid only, and only while `pidof`
  lists it, then waits up to 5 s for it to go (`KILLED HOLDER PID N`); it never kills another
  pid (`NOTHING KILLED`, `NOTHING TO KILL`, `NO HOLDER PID`).
- `locked [--wait <s>]`: the PC's lock state now, with the time (`HH:MM:SS LOCKED`, `NOT
  LOCKED` or `UNKNOWN`), read from logind (`loginctl show-session … -p LockedHint` of his
  graphical session; read only). `--wait` polls until `LOCKED` or the seconds pass.
- `windows-save <name>` keeps the window ids lanternd lists now and lanternd's pid (once per
  name); `windows-new <name>` prints `NO NEW WINDOWS since <name>`, or `NEW WINDOWS since
  <name>: N` and one line per window that came since (all of them after a lanternd restart,
  which closes every window), each marked `(opened by this sheet)` (in `opened.txt`) or `(not
  opened by this sheet)`.
- `suite-state`: whether the suite's state file (the permission originals and what the agent
  items owe) reads cleanly: `NONE`, `READS CLEANLY (…)` or `UNREADABLE (…)`.

**Rules added for this sheet** (the Plan 5 + 6 sheet's "Rules for the whole session" apply too:
one command per line, result words, `BAD ENV`, settle, the approval gate, re-running one item
alone, stopping a suite run, the PIN rules):

- **Every step starts with `attached <serial>`** for each phone it uses. `NOT ATTACHED`: skip
  that phone's part of the step (record "not run: <phone> not attached"), never fail it; the
  restore (R10) still runs.
- **A step that needs a phone connected** reads `phones`; a phone not `ready` there is connected
  with `connect <serial>` (a test-step connect; R10 puts each phone's choice back as R1 recorded
  it). After every suite run, `settle 20e9318 ready` (a pinned run leaves the Motorola
  `waiting`).
- **Another project's UI test or `uiautomator` must not run on either phone during R1–R5**
  (it would crash while Lantern's UiAutomation is attached, or make the reads fail `ui_in_use`):
  check `procs <serial>` prints `uiautomator: NONE` at each step's start; otherwise wait.
- **Nothing is typed into his apps.** The only typing is his, into the companion's test screen
  (R6, R6c); the only agent taps are on Settings' top page and a Settings dialog's Cancel (R8).
- **A check that can't see what it checks says so.** Where R1 recorded `accessibility_enabled: 1`
  (one of his accessibility services is on), Lantern's attach and release can't be seen in that
  value: record "cannot judge (an accessibility service is on)" for those checks (R1b, R3),
  never a pass. The same for R3's "stay bound" with `bound services: 0`. The suite does the same:
  `SKIP <n> <name> (… cannot judge: …)` is not a pass (see R1).
- **Restarts.** R1 (install, each suite run) restarts lanternd, which closes every Lantern window
  on both phones; R10's Quit ends every session. Ask before each whether he is using a Lantern
  window.
- **Raw `adb` only through `run --`**, and only the commands written here (R1b's holder; R10's
  kill of a leftover only with his OK). Never read the phone's log or dump its screen's elements
  by hand: their output holds screen text.

**PIN attempts, per path: none planned.** The Xiaomi has a swipe lock. R2 starts with the
Motorola unlocked by him, and R3's Motorola part comes right after it. If the Motorola locks
during R2 or R3, `open_app` answers `locked` and meets Plan 7's path: with "Remember edge 50
pro's PIN" kept on, the saved PIN is tried once by itself, which costs nothing when it is right;
otherwise "Unlock your edge 50 pro" shows and he types the PIN only if he chooses to (a mistype
counts toward the phone's lockout), or skips the Motorola part of that step. A `connect` of the
Motorola (R2, R10) may show the same notice: his choice, nothing here needs it. At most: one
PIN per Motorola lock he chooses to undo, none on the all-pass path.

> **If you stop before the end** (any step, any reason), do this, in this order:
>
> 1. `kill-holder 20e9318` (it reads the holder's own pid from `holder.log`, so it works after a
>    lost transcript; `NOTHING TO KILL` or `NO HOLDER PID` is fine). If R1b's, R6d's or R7's
>    background command still runs, stop it (the agent's process tool).
> 2. `windows-new r1` (once R1 saved it): close with `mcp close_window '{"window": <W>}'` each
>    window marked `(opened by this sheet)`; a window marked `(not opened by this sheet)`: ask
>    him whether he opened it; close it only when he says no (an open whose answer was lost).
> 3. `test-screen 20e9318 off` (prints `20e9318 TEST SCREEN OFF`).
> 4. Then R10 as written.
>
> Nothing of this sheet stays on his PC or phones after R10: no window he didn't have, the test
> screen off, no `uiautomator` left, each phone's choice as R1 found it.

R0. **Tell Sahaj first** (one message, before R1):
   > This checks the AI-agent server (Plan 8a) on your phones. What it costs: Lantern windows
   > open and close on your desktop (Settings and Lantern's test screen on the Xiaomi; in R2 one
   > work app of your choice on the Motorola), and Lantern restarts during the install and each
   > suite run (its windows close on both phones). No other project's UI test may run on either
   > phone until R5 is done. While a tree is read, the phone's `accessibility_enabled` setting
   > reads 1 for about 2 s, and when that reading ends Android puts the phone's screen-rotation
   > settings back to what they were when it began (Android does both; Lantern never writes
   > them). Nothing is typed into your apps (only you type, into Lantern's test screen in R6 and
   > R6c), nothing touches either clipboard, and no PIN is planned: if the Motorola locks in R2
   > or R3 you may unlock it or not. You are needed for R2 (pick a work app, say what the phone
   > shows), R5 (resize a window), R6 and R6c (type short texts), R6b (scroll once), R6d (hold
   > the mouse button still for 15 s), R7 (lock the PC for 5 minutes), R8 (open a Settings
   > dialog) and R9 (one answer), and for the tray's Quit at the end.
   - **Sahaj:** says go, and whether the Motorola takes part. **PIN:** none.

R1. **Records, install, the suite's agent items** (Xiaomi; restarts lanternd).

   ```sh
   python3 tools/acc.py --dir ~/lantern-acceptance-8a attached 20e9318
   python3 tools/acc.py --dir ~/lantern-acceptance-8a attached ZD222LMDFV
   python3 tools/acc.py --dir ~/lantern-acceptance-8a record-pc
   python3 tools/acc.py --dir ~/lantern-acceptance-8a record 20e9318
   python3 tools/acc.py --dir ~/lantern-acceptance-8a record ZD222LMDFV
   python3 tools/acc.py --dir ~/lantern-acceptance-8a procs 20e9318
   python3 tools/acc.py --dir ~/lantern-acceptance-8a procs ZD222LMDFV
   python3 tools/acc.py --dir ~/lantern-acceptance-8a a11y 20e9318 --record
   python3 tools/acc.py --dir ~/lantern-acceptance-8a a11y ZD222LMDFV --record
   python3 tools/acc.py --dir ~/lantern-acceptance-8a suite-state
   ```

   - `record-pc` and `record` behave as in the Plan 5 + 6 sheet's step 1 (its text says what each
     choice means, `NOT RELEASED`, `UNKNOWN … run this again in 15 s`, and a `REFUSED` first run:
     an earlier attempt's records; move `~/lantern-acceptance-8a` aside only with his OK).
     `record-pc` must end `NO LANTERN_ VARIABLES`. Write down each phone's choice: R10's targets.
   - `procs`: `uiautomator: NONE` on both (else another tool holds UiAutomation: stop and ask).
   - `a11y --record` ends `RECORDED: <serial>: accessibility_enabled …, bound services …,
     accelerometer_rotation …, user_rotation …` per phone (R1b, R3 and R10 compare with these).
     These are his values: no UiAutomation of Lantern's has been attached yet, and no Lantern
     session ever writes them. `NOT RECORDED` (a value `UNKNOWN`): run it again once; an
     `UNKNOWN` for bound services that stays means the phone's `dumpsys accessibility` has a
     layout the tool doesn't know: `--record` still records the other three (`bound services
     UNKNOWN`), and every later `--compare` prints `bound services: not compared (unknown at R1)`
     and judges the other three, so R10's `SAME AS RECORDED` still holds them (R3's count:
     "cannot judge"). `accessibility_enabled: 1`: one of his services is on; see "A check that can't see
     what it checks".
   - `suite-state` (before the first item that writes the suite's state file: items 44–49 record
     what they owe there, and the notification items their permission originals) must print
     `NONE` or `READS CLEANLY`. `UNREADABLE`: stop and show the controller; never edit or delete
     it (it may hold the Xiaomi's notification-permission original for the Plan 5 + 6 sheet's
     restore); the suite's items refuse to run with it anyway.

   Then install the Plan 8a build and run the agent items (each line is a separate run; settle
   after each). Tell him first: "While the next two runs go (a few minutes), please don't open
   Settings or Lantern's test screen on the Xiaomi by hand, and during the second one (items 48
   and 50) please don't type or click anywhere on the desktop." (Items 48 and 50 make a Lantern
   window KWin's active one: his keys would go into the phone's Settings and pause the agent,
   failing the item. The suite closes any such window
   that an item opened and that wasn't there before the item, so a window he opened during an
   item would be closed under him; and items 44, 45 and 47–50 refuse to start while Settings
   already has a Lantern window on the Xiaomi.)

   ```sh
   python3 tools/acc.py --dir ~/lantern-acceptance-8a run --log install8a.log -- python3 tools/build.py install
   python3 tools/acc.py --dir ~/lantern-acceptance-8a phones
   python3 tools/acc.py --dir ~/lantern-acceptance-8a run --log passA8a.log -- python3 -u tools/device_test.py --only 44 45 46 47 49
   python3 tools/acc.py --dir ~/lantern-acceptance-8a settle 20e9318 ready
   python3 tools/acc.py --dir ~/lantern-acceptance-8a run --log item48.log -- python3 -u tools/device_test.py --only 48 50
   python3 tools/acc.py --dir ~/lantern-acceptance-8a settle 20e9318 ready
   python3 tools/acc.py --dir ~/lantern-acceptance-8a a11y 20e9318 --compare
   python3 tools/acc.py --dir ~/lantern-acceptance-8a windows-save r1
   ```

   - A separate `--only 48` or `--only 49` run must start at least 4 s after an earlier run's
     item 47 ended (his input pauses agents for 3 s; the in-run wait doesn't cross runs).
   - Expect `EXIT 0` for the install, `5/5 PASS` in `passA8a.log` and `2/2 PASS` in
     `item48.log` (items 48 and 50). The suite serves only the Xiaomi (its preflight pins `LANTERN_SERIAL`) and
     puts lanternd back as before; the Motorola then reads `waiting` if it was connected. After a
     lost transcript, the result lines are read back with:

     ```sh
     grep -E '^(PASS|FAIL|SKIP) [0-9]|^[0-9]+/[0-9]+ PASS|holder running' ~/lantern-acceptance-8a/passA8a.log
     ```

   - **`SKIP 44 …` or `SKIP 49 … (cannot judge: …)`** (R1's `accessibility_enabled` read 1: one
     of his accessibility services is on): not a pass, not a failure, and the summary then reads
     fewer than `5/5 PASS`. Ask him: switch that service off on the Xiaomi for a re-run of `--only
     44 49` (he switches it back on himself afterwards), or accept 44 and 49 as "unjudged: an
     accessibility service is on". Record his choice and the result.
   - **Item 49's holder pid:** its log line `holder running (pid N, printed by its own shell)` is
     the pid the holder's own shell printed (`echo $$; exec uiautomator events`), and item 49
     passes only when `pidof uiautomator` lists that pid while the holder runs. So item 49's
     `PASS` records `item 49: SAME PID`. A `FAIL` at "the uiautomator holder running": record
     its line and use R1b's `holder` check of the same rule.
   - `a11y --compare` must print `SAME AS RECORDED` (items 44–49 also compare
     `accessibility_enabled` and both rotation keys before and after each item and fail when one
     differs). `DIFFERS: user_rotation …` or `accelerometer_rotation …`: the finding; record it,
     and tell him which one: he puts the phone's rotation back the way he wants it himself (the
     sheet never writes a phone setting).
   - `windows-save r1` (after the last restart of this sheet, so its ids stay valid until R10)
     ends `SAVED: windows-r1.json: N windows (…)`: the windows he has open now.
   - Item notes to copy into the results (counts only): 44's element count and
     `accessibility_enabled` readings, 45's PNG size and its `scrolled N time(s)` note if printed (a
     Settings window shorter than the page: the target row starts offscreen), 49's `ui_in_use`. Item
     48 needs the real, unlocked desktop. If it fails after fix round 2 (Lantern's KWin script),
     record what `python3 tools/acc.py --dir ~/lantern-acceptance-8a run -- qdbus6 org.kde.KWin
     /Scripting org.kde.kwin.Scripting.isScriptLoaded lantern-agent-focus` prints, run while item
     48's agent window is open or right after an `acc.py mcp open_app` that opened a new window (no
     lanternd restart in between; an `open_app` that reuses an open window loads nothing, so on a
     fresh lanternd it still prints `false`): `true` then; `false` there means lanternd could not
     load it (its log then has one warning "Lantern's KWin script is not loaded"). Run after a
     `device_test.py` run it prints `false`, and that is expected: lanternd loads the script at its
     first agent open and unloads it at every stop, and the suite restarts lanternd at its start and
     end (LANTERN_SERIAL is pinned, then put back), so the lanternd running afterwards has had no
     agent open. After R10's Quit the same command must print `false`.
   - **Item 50: his focused window while an agent opens and types (fix rounds 4, 5 and 6, design
     amendments 19, 20 and 21).** Item 50 opens "his" Settings window the way he does (`lantern
     open --phone 20e9318`, started by the suite, which `acc.py run` starts with the clean
     environment: no agent marker, no activation token), makes it KWin's active window (by
     script; run as `--only 50 --manual` by his click on its title bar, fix 7 round 1), and
     checks (a) that the phone's top focused display (`mTopFocusedDisplayId`) is his window's
     again within 5 s of an agent's `open_app` of the test screen and stays there 2 s, (b) that
     after the agent's `tap` (his window has the phone's focus again within 3 s: the tap's
     restore) its `type_text` into its own test window arrives (`LanternTest: text=`, as item 46)
     through UI automation (the helper's `ui: type win=<B> done`, no keyboard commit) and the
     phone's focused display is his window's again within 3 s after the type (lanternd's restore;
     the set may move it to the agent's display for a moment), KWin's active window his
     throughout. An (a) failure no longer stops it: (b) runs too and the failure names
     both. Copy its `(a)` and `(b)` notes, its `through UI automation` note and its six
     `timeline: +N ms <step>: focused display D` lines (the one right after the type is a
     diagnostic: Android may show the agent's display there) (ms from a phone clock read taken before
     his window opened). On `FAIL 50 … (b) …` also copy the merged block it printed after them:
     every `timeline:` and `helper: +N ms ui: type win=…` line (the helper's type outcomes since
     before his window opened, numbers and outcome words only), or its `helper: no \`ui: type
     win=…\` line` line.
   - **Item 50 after fix round 7 (amendment 22): three hands-off arms, with an input watcher.**
     Run it in runs 2–4's order, item 50 on its own (the suite restarts lanternd with
     `LANTERN_SERIAL` at the start; Lantern's KWin script then loads at the agent's open, after his
     window mapped), 2–3 runs per arm, each through the sheet's logged form: `python3 tools/acc.py
     --dir ~/lantern-acceptance-8a run --log item50-armN-K.log -- python3 -u tools/device_test.py
     --only 50` (arm 3: `--only 50 --manual` in place of the last two words). Sahaj touches
     neither keyboard nor mouse from the run's start to its summary, except arm 3's one click. Just
     before each run, in a second terminal in the worktree, start `bash
     .superpowers/sdd/2026-11-23-lantern-mcp-a/kwin_watch_input.sh 150` for arms 1 and 2 and with
     `900` in place of `150` for arm 3 (its click waits for him; if the watcher ends before the item's
     summary, that arm-3 run can't be read: run it again) (read-only: one scratch
     KWin script printing every `act <class> desktop=… pid=…`, `added`/`removed` and `attention
     <class> true|false`, plus `input_watch.py`'s `input` line for any user input, keyboard
     included, after ≥ 100 ms without any; it unloads its script and prints `watcher loaded after
     unload: false`). `input` cannot tell a key from a click or a pointer move or whose it was,
     and a program's activation request is no input. Copy the watcher's lines from item 50's
     start to its end and lanternd's journal lines of that time with `agent action started`
     (their `restore="…"`) and `Lantern's KWin script loaded`/`unloaded`.
     Arms: (1) as before: his PC focus in the app he was using (Conduit or Chrome), the suite
     activates his Settings window by script. (2) Just before the run he clicks once inside a
     passive scratch `konsole --separate` (it never asks for activation), so it is both the
     active window and the holder of KWin's last input; then hands off. (3) `--only 50 --manual`:
     the suite resets KWin's focus to no window and prints `>>> Click the title bar of your new
     Settings window …`; he clicks that title bar once (not its content: that taps the phone),
     then hands off; his window then holds KWin's last input as in real use.
     Each run reads as: (R0) `act …companion…`, at once `act …settings…`, no other `act` until
     the item ends, item passes. (R1) a later `act <a window>` with no `input` line since the
     `quiet` before it: a program activated it, nobody touched the desktop. (R2) a later `act`
     after an `input` line: undecided, re-run that arm. (R4) the hand-back goes to another
     window than his Settings window: the fix is not installed (check the sha) or a new case.
     Outcome: arm 3 R0 while arm 1 R1 (arm 2 R0 expected too) = an artefact of the scripted
     activation (his window holds no input, the app he last touched activates itself; design
     amendment 22): real use is fine; item 50 is accepted on arm 3 (`--only 50 --manual`) and the result
     goes into amendment 22, but only if the same session also shows the app asking: arm 1 R1 at
     least once, or an `attention <its class> true` line from Conduit/Chrome in arm 2 or 3 (asked
     and refused). Without either, arm 3 R0 shows nothing (the app did not ask that session): run
     arm 1 again until it reproduces or report all arms R0 as they are. R1 in arm 2 (the Konsole
     or another window re-activated with no input) or in arm 3, or R1 in every arm: a
     KWin/Lantern/suite path, a product bug: send the lines back for another round. Arm 1 R0
     alone proves nothing about the cause (the app did not ask that time).
   - **The same by hand** (only if item 50 can't run, e.g. no KDE scripting; no lanternd restart
     in between, no Settings window of the Xiaomi open first: a reused window is not a new one).
     His window is opened the way he opens it, never through an agent: he clicks Settings in the
     Xiaomi's Lantern menu folder, or start `python3 tools/acc.py --dir ~/lantern-acceptance-8a
     run -- lantern open --phone 20e9318 com.android.settings` in the background (it runs until
     that window closes); then he clicks that window so it holds the PC focus. `test-screen
     20e9318 on`. Read the phone's focused display with `python3 tools/acc.py --dir
     ~/lantern-acceptance-8a run -- sh -c "adb -s 20e9318 shell dumpsys window | grep -m1 -o
     'mTopFocusedDisplayId=[0-9]*'"` (a read only; it prints `mTopFocusedDisplayId=N`, `N` his
     window's display), run `mcp open_app '{"serial": "20e9318", "package":
     "dev.lantern.companion"}'` (it prints the test window's id `<B>`) and read it again 3 s
     later. Expect the same `N` and KWin's active window still his; a different `N` (the agent's
     display) is the finding. Record both numbers. With no Lantern window of the Xiaomi focused
     (item 48 run from a terminal), `N` may stay the agent's display: expected.
   - **Typing check, by hand** (right after the line above, his window still focused): `mcp
     type_text '{"window": <B>, "text": "r1 his focus"}'` (the test screen's field has the focus
     already), then `test-text 20e9318 'r1 his focus'` and the `mTopFocusedDisplayId` read
     again 3 s after the type. Expect `type_text: ok`, `SEEN: the test screen's last text is 'r1
     his focus'` and `N` his window's display again (the agent's text is set through UI
     automation, which may move the phone's focus to the agent's display for a moment; lanternd
     hands it back after the type). `NOT SEEN`, a `not_applied`/`no_field` answer or another `N`
     is the finding. Then `mcp close_window '{"window": <B>}'`, `test-screen 20e9318
     off`, and his Settings window closed (he closes it, or stop the background `acc.py run`).
   - The agent's window comes up covered by his window: the agent's `screenshot` of it and the
     window's first frames must still work while it is covered (no blank or stale picture from
     render throttling of hidden surfaces). Record either result.
   - **Sahaj:** keeps the desktop unlocked; leaves the Xiaomi alone. **PIN:** none (the Xiaomi).
   - **If it fails:** an install `EXIT` not 0: stop (the old build keeps running). An item
     `FAIL`: record its line, then re-run it alone once (the Plan 5 + 6 sheet's "Re-running one
     item alone"); a second `FAIL` is the finding. An item that refuses (a Settings window open,
     a `uiautomator` running, the state file unreadable): its line says what to fix; fix it,
     then re-run that item alone. `NOT SETTLED` after a run: `connect 20e9318`.

R1b. **Review-found checks on the Xiaomi** (helper threads at refused reads; the UiAutomation
   released after a failed connect). With the Xiaomi `ready`:

   ```sh
   python3 tools/acc.py --dir ~/lantern-acceptance-8a attached 20e9318
   python3 tools/acc.py --dir ~/lantern-acceptance-8a mcp open_app '{"serial": "20e9318", "package": "com.android.settings"}'
   python3 tools/acc.py --dir ~/lantern-acceptance-8a a11y 20e9318 --compare
   python3 tools/acc.py --dir ~/lantern-acceptance-8a procs 20e9318
   ```

   `a11y --compare` must print `SAME AS RECORDED` (Lantern's connection released; a `DIFFERS:
   accessibility_enabled was 0, now 1`: wait 5 s and run it again). Write down `helper threads:
   T0 (pid H)`. Then start the other tool, in the background (`terminal(background=true)`; its
   output goes to `/dev/null` on the phone, so no screen text reaches the log; its shell prints
   its own pid first and keeps it across `exec`):

   ```sh
   python3 tools/acc.py --dir ~/lantern-acceptance-8a run --log holder.log -- adb -s 20e9318 shell 'echo holder pid $$; exec uiautomator events >/dev/null 2>&1'
   ```

   After 5 s:

   ```sh
   python3 tools/acc.py --dir ~/lantern-acceptance-8a holder 20e9318
   ```

   - `HOLDER PID N: SAME PID (uiautomator: pids N)`: go on; this sheet only ever kills `N`.
   - `NOT RUNNING (uiautomator: NONE)`: the holder crashed at start (Lantern still attached?):
     wait 5 s and start it once more (the new pid is appended to `holder.log`; `holder` reads the
     last one); a second `NOT RUNNING`: record it and skip to the window's close.
   - `DIFFERENT PID` or `LISTED WITH OTHERS`: another `uiautomator` runs (not this sheet's):
     record the word, `kill-holder 20e9318` (it kills `N` only if listed, never another pid),
     stop the background command, and ask him about the other tool before going on.
   - `NO HOLDER PID`: the holder's shell printed nothing (adb failed): record it, stop the
     background command and skip to the window's close.

   Then two batches of five refused reads, each batch as one terminal call (the 2 s gaps let
   every read reach a real connect, past the helper's 1 s quiet time after an in-use answer):

   ```sh
   python3 tools/acc.py --dir ~/lantern-acceptance-8a mcp read_tree '{"window": <W>}'
   sleep 2
   python3 tools/acc.py --dir ~/lantern-acceptance-8a mcp read_tree '{"window": <W>}'
   sleep 2
   python3 tools/acc.py --dir ~/lantern-acceptance-8a mcp read_tree '{"window": <W>}'
   sleep 2
   python3 tools/acc.py --dir ~/lantern-acceptance-8a mcp read_tree '{"window": <W>}'
   sleep 2
   python3 tools/acc.py --dir ~/lantern-acceptance-8a mcp read_tree '{"window": <W>}'
   sleep 3
   python3 tools/acc.py --dir ~/lantern-acceptance-8a procs 20e9318
   ```

   Write down `helper threads: T1 (pid …)`; then the same call again and write down `T2`.

   - Expect `read_tree: ui_in_use` ten times and `procs` still listing the holder's pid (the
     other tool keeps running).
   - **Thread check** (the helper now stops the half-made connection's own thread after an
     in-use answer, so no thread is expected per refused read): `H` must be the same pid in all
     three `procs` lines (otherwise the helper restarted: record "cannot judge"). A leak is
     `T1 − T0` and `T2 − T1` both 4 or more (a thread per refused connect grows by 5 per
     batch); anything else passes (a pool thread or two that appears in the first batch and
     stays is not a leak). Record `T0`, `T1`, `T2` either way.

   Then stop the holder and check the release, in one terminal call (the `sleep 3` times the
   "within 3 s"):

   ```sh
   python3 tools/acc.py --dir ~/lantern-acceptance-8a kill-holder 20e9318
   sleep 3
   python3 tools/acc.py --dir ~/lantern-acceptance-8a a11y 20e9318 --compare
   python3 tools/acc.py --dir ~/lantern-acceptance-8a procs 20e9318
   ```

   Expect `KILLED HOLDER PID N (uiautomator: NONE)`, the background command's `EXIT` within 10 s
   of the kill (none: stop that background process with the agent's process tool), `SAME AS
   RECORDED` 3 s after the kill (with the holder gone, `accessibility_enabled` at 1 means a
   connection Lantern left registered after a refused connect: the finding; where R1 recorded
   1, "cannot judge"), and `uiautomator: NONE`. `NOT KILLED`: run `kill-holder 20e9318` once
   more; still `NOT KILLED`: record it, and tell him which pid is left (`holder 20e9318`). Then
   a read works again, and the window is closed:

   ```sh
   python3 tools/acc.py --dir ~/lantern-acceptance-8a mcp read_tree '{"window": <W>}'
   python3 tools/acc.py --dir ~/lantern-acceptance-8a mcp close_window '{"window": <W>}'
   ```

   `read_tree: ok` with a node count (and `truncated false`), then `close_window: ok`.
   - **Sahaj:** nothing. **PIN:** none.
   - **If it fails:** a `read_tree: ok` while the holder runs: record it (the holder may not hold
     UiAutomation on this Android build).

R2. **A work-profile app on the Motorola** (with him; the Motorola unlocked).

   ```sh
   python3 tools/acc.py --dir ~/lantern-acceptance-8a attached ZD222LMDFV
   python3 tools/acc.py --dir ~/lantern-acceptance-8a phones
   ```

   `ZD222LMDFV` not `ready`: `connect ZD222LMDFV`. Ask him, in one message: "Please unlock the
   Motorola, then type the package name of one work-profile app you don't mind an agent opening
   and reading (for example from its Play Store page) into the file
   `~/lantern-acceptance-8a/r2-package`, one line, and tell me when it's there. I won't read
   it out; it only goes to Lantern." When he says done:

   ```sh
   python3 tools/acc.py --dir ~/lantern-acceptance-8a mcp list_apps '{"serial": "ZD222LMDFV"}'
   python3 tools/acc.py --dir ~/lantern-acceptance-8a mcp open_app '{"serial": "ZD222LMDFV", "user": 10}' --package-file r2-package
   python3 tools/acc.py --dir ~/lantern-acceptance-8a mcp read_tree '{"window": <W>}'
   python3 tools/acc.py --dir ~/lantern-acceptance-8a mcp close_window '{"window": <W>}'
   ```

   - Expect `list_apps: ok` with a `user 10` count above 0 and `synced=true`; `open_app: ok`
     (`window <W> reused=false`, or `reused=true` if he had it open: then don't close it, it is
     his); `read_tree: ok`: record only `nodes N, with text M` (whether any text came through:
     `M` above 0) and `truncated`. Ask him whether the phone showed anything from the work profile
     or Intune (a notice, a prompt): record yes or no only, never its words.
   - **Sahaj:** unlocks the Motorola; writes the file; answers yes/no. **PIN:** possibly, on the
     phone, his choice (see "PIN attempts").
   - **If it fails:** `REFUSED: the package file does not hold one package name`: ask him to fix
     the file. `open_app: not_on_phone`: the app isn't listed for user 10: ask for another.
     `open_app: locked`: the Motorola locked; he unlocks it (his choice), then run `open_app`
     again. `read_tree: ui_unavailable` or `ui_in_use`: record it (the work profile may refuse
     accessibility), close the window.

R3. **His accessibility services stay bound** (both phones; counts only). On each attached phone
   in turn (`20e9318`, then `ZD222LMDFV` if it takes part, right after R2 while it is still
   unlocked: if it locked, "PIN attempts" applies, and he may skip the Motorola part), with it
   `ready`:

   ```sh
   python3 tools/acc.py --dir ~/lantern-acceptance-8a attached 20e9318
   python3 tools/acc.py --dir ~/lantern-acceptance-8a a11y 20e9318 --compare
   python3 tools/acc.py --dir ~/lantern-acceptance-8a mcp open_app '{"serial": "20e9318", "package": "com.android.settings"}'
   ```

   then these lines in one terminal call (the first `a11y` starts right after the read returns,
   well within 1 s of it; the `sleep 3` times the second):

   ```sh
   python3 tools/acc.py --dir ~/lantern-acceptance-8a mcp read_tree '{"window": <W>}'
   python3 tools/acc.py --dir ~/lantern-acceptance-8a a11y 20e9318
   sleep 3
   python3 tools/acc.py --dir ~/lantern-acceptance-8a a11y 20e9318 --compare
   python3 tools/acc.py --dir ~/lantern-acceptance-8a mcp close_window '{"window": <W>}'
   ```

   (The same with `ZD222LMDFV`.) Expect: `bound services` the same number before, right after
   and 3 s after the read (his enabled services stay bound; with `bound services: 0` in R1:
   "cannot judge"); `accessibility_enabled` `1` right after and `SAME AS RECORDED` 3 s after (with
   R1's `accessibility_enabled: 1`: "cannot judge" for the flip). A changed count, or a
   `DIFFERS` 3 s after: record it; that is the finding.
   - **Sahaj:** nothing (the Motorola: unlocks it only if he chooses). **PIN:** see "PIN
     attempts" (Motorola part only).

R4. **A phone that dozes: not reachable while a session runs.** A Lantern session keeps the phone
   awake (it journals `stay_on_while_plugged_in`), so a plugged phone with a session never sleeps
   by its own timeout; record "not reachable (stay-awake while connected)". Ask him whether
   **Turn the phone's screen off** is ticked in Lantern's tray (`screen_off = true`). Only if it
   is, on the Xiaomi (its panel is then off while connected):

   ```sh
   python3 tools/acc.py --dir ~/lantern-acceptance-8a attached 20e9318
   python3 tools/acc.py --dir ~/lantern-acceptance-8a mcp open_app '{"serial": "20e9318", "package": "com.android.settings"}'
   python3 tools/acc.py --dir ~/lantern-acceptance-8a mcp read_tree '{"window": <W>}'
   python3 tools/acc.py --dir ~/lantern-acceptance-8a mcp screenshot '{"window": <W>}'
   python3 tools/acc.py --dir ~/lantern-acceptance-8a mcp close_window '{"window": <W>}'
   ```

   Record the result codes (`ok` expected; spike S9 already read a tree with the panel off).
   - **Sahaj:** answers. **PIN:** none.

R5. **A resized window** (Xiaomi; with him):

   ```sh
   python3 tools/acc.py --dir ~/lantern-acceptance-8a attached 20e9318
   python3 tools/acc.py --dir ~/lantern-acceptance-8a mcp open_app '{"serial": "20e9318", "package": "com.android.settings"}'
   python3 tools/acc.py --dir ~/lantern-acceptance-8a mcp read_tree '{"window": <W>}'
   ```

   Ask him: "Please resize the Settings window on your desktop by dragging a corner (make it
   clearly bigger or smaller), and tell me when." When he says done:

   ```sh
   python3 tools/acc.py --dir ~/lantern-acceptance-8a mcp list_windows
   python3 tools/acc.py --dir ~/lantern-acceptance-8a mcp tap '{"window": <W>}' --element-text Battery
   ```

   - Expect `list_windows` to show window `<W>` with a size other than `read_tree`'s; `element
     …` then `tap: ok`; he says the Battery page is showing in that window (the tap landed where
     the entry is after the resize). Then:

   ```sh
   python3 tools/acc.py --dir ~/lantern-acceptance-8a mcp press_key '{"window": <W>, "key": "back"}'
   python3 tools/acc.py --dir ~/lantern-acceptance-8a mcp close_window '{"window": <W>}'
   ```

   - The `stale_tree` half (a tap by an element of a tree read before the resize is refused) is
     not checked on the phone: one `acc.py mcp` session can't span his resize. It is proven by
     the host test `tests/mcp.rs` `end_to_end_tree_tap_by_element` (and lanternd's own size
     check by Task 5's tests).
   - **Sahaj:** resizes; says what the window shows. **PIN:** none.
   - **If it fails:** `NO ELEMENT`: Battery isn't on the page (scrolled?): he scrolls Settings to
     the top, then the `tap` again (4 s after his scroll, or it is `user_active`).

R6. **His typing after an agent action** (Decision 11; Xiaomi; with him). B is the companion's
   test screen, A is Settings, both on the Xiaomi:

   ```sh
   python3 tools/acc.py --dir ~/lantern-acceptance-8a attached 20e9318
   python3 tools/acc.py --dir ~/lantern-acceptance-8a settle 20e9318 ready
   python3 tools/acc.py --dir ~/lantern-acceptance-8a test-screen 20e9318 on
   python3 tools/acc.py --dir ~/lantern-acceptance-8a mcp open_app '{"serial": "20e9318", "package": "com.android.settings"}'
   python3 tools/acc.py --dir ~/lantern-acceptance-8a mcp open_app '{"serial": "20e9318", "package": "dev.lantern.companion"}'
   ```

   The first `open_app` printed A's id `<A>`, the second B's id `<B>`. Ask him: "Click into the
   text field of the Lantern test window and type `r6 one`, then tell me, and leave the mouse and
   keyboard alone until I ask again." 4 s after he says done:

   ```sh
   python3 tools/acc.py --dir ~/lantern-acceptance-8a mcp tap '{"window": <A>}' --element-text Battery
   ```

   `tap: ok` (`user_active`: he was still typing; wait 4 s, run it again). Then ask him: "Now
   type ` two` (a space, then two), without clicking anywhere first, and tell me." When he says
   done:

   ```sh
   python3 tools/acc.py --dir ~/lantern-acceptance-8a test-text 20e9318 'r6 one two'
   python3 tools/acc.py --dir ~/lantern-acceptance-8a mcp close_window '{"window": <A>}'
   python3 tools/acc.py --dir ~/lantern-acceptance-8a mcp close_window '{"window": <B>}'
   python3 tools/acc.py --dir ~/lantern-acceptance-8a test-screen 20e9318 off
   ```

   - Expect `20e9318 SEEN: the test screen's last text is 'r6 one two'` (his second part landed
     in B after the agent's tap in A); `TEST SCREEN ON` and, at the end, `TEST SCREEN OFF`.
     `NOT SEEN`: the finding (his text went elsewhere or was dropped); ask him what the field
     shows (`r6 one` only?).
   - **Sahaj:** types the two parts, says when. **PIN:** none.

R6b. **A touch released after an agent action stopped by his input** (review-found; Xiaomi; with
   him):

   ```sh
   python3 tools/acc.py --dir ~/lantern-acceptance-8a attached 20e9318
   python3 tools/acc.py --dir ~/lantern-acceptance-8a mcp open_app '{"serial": "20e9318", "package": "com.android.settings"}'
   ```

   Ask him: "Watch that Settings window: I'll start a 5-second press on its Battery entry. While
   the entry shows pressed, scroll the mouse wheel once over the same window, then leave the
   mouse alone; tell me what you saw." When he is ready, start it in the background
   (`terminal(background=true)`):

   ```sh
   python3 tools/acc.py --dir ~/lantern-acceptance-8a mcp long_press '{"window": <W>, "ms": 5000}' --element-text Battery
   ```

   When it has printed its result, 4 s after his scroll:

   ```sh
   python3 tools/acc.py --dir ~/lantern-acceptance-8a mcp tap '{"window": <W>}' --element-text Battery
   python3 tools/acc.py --dir ~/lantern-acceptance-8a mcp press_key '{"window": <W>, "key": "back"}'
   python3 tools/acc.py --dir ~/lantern-acceptance-8a mcp close_window '{"window": <W>}'
   ```

   - Expect `long_press: user_active (retry_ms …)` (his scroll stopped it and lifted the touch);
     then `tap: ok`, he sees the Battery page open (a touch left pressed would make the tap a
     drag or nothing), and his own scrolling and clicking work normally. If his scroll came
     after the 5 s, the press answers `ok` (the long press may have opened something: he says
     what, and presses back himself): run R6b again once. A key left pressed is the same rule
     for keys; it is host-tested only (a key press is too short to interrupt by hand).
   - **Sahaj:** scrolls once; says what he sees. **PIN:** none.

R6c. **His typing during an agent action** (final review: his window gets the phone's focus back
   before his typing is forwarded, whatever ended the action; Xiaomi; with him). B is the test
   screen, A Settings:

   ```sh
   python3 tools/acc.py --dir ~/lantern-acceptance-8a attached 20e9318
   python3 tools/acc.py --dir ~/lantern-acceptance-8a settle 20e9318 ready
   python3 tools/acc.py --dir ~/lantern-acceptance-8a test-screen 20e9318 on
   python3 tools/acc.py --dir ~/lantern-acceptance-8a mcp open_app '{"serial": "20e9318", "package": "com.android.settings"}'
   python3 tools/acc.py --dir ~/lantern-acceptance-8a mcp open_app '{"serial": "20e9318", "package": "dev.lantern.companion"}'
   ```

   Ask him: "Click into the text field of the Lantern test window, type `r6c one` and tell me;
   then keep your eyes on the Settings window: a few seconds after your message I'll start a
   5-second press on its Battery entry. While the entry shows pressed, type ` two` (a space, then
   two) into the test window without clicking anywhere first, then leave the mouse and keyboard
   alone and tell me what you saw." 4 s after he says he typed `r6c one` (his typing would
   otherwise stop the press at once), start in the background (`terminal(background=true)`):

   ```sh
   python3 tools/acc.py --dir ~/lantern-acceptance-8a mcp long_press '{"window": <A>, "ms": 5000}' --element-text Battery
   ```

   When it has printed its result and he says done:

   ```sh
   python3 tools/acc.py --dir ~/lantern-acceptance-8a test-text 20e9318 'r6c one two'
   python3 tools/acc.py --dir ~/lantern-acceptance-8a mcp close_window '{"window": <A>}'
   python3 tools/acc.py --dir ~/lantern-acceptance-8a mcp close_window '{"window": <B>}'
   python3 tools/acc.py --dir ~/lantern-acceptance-8a test-screen 20e9318 off
   ```

   - Expect `long_press: user_active (retry_ms …)` (his typing stopped it) and `SEEN: … 'r6c one
     two'`. `NOT SEEN`: ask him what the field shows. The keyboard needs about 300 ms to move
     back to his window, so his first character or two after the press may be lost: record
     "first characters lost" when only the start of ` two` is missing; anything more (nothing of
     ` two`, or text in Settings) is the finding. `long_press: ok` (he typed after the 5 s; the
     press may have opened something: he says what and presses back himself): run R6c again
     once.
   - **Sahaj:** types the two parts, says what he sees. **PIN:** none.

R6d. **A mouse button he holds still keeps the phone busy** (final review; Xiaomi; with him):

   ```sh
   python3 tools/acc.py --dir ~/lantern-acceptance-8a attached 20e9318
   python3 tools/acc.py --dir ~/lantern-acceptance-8a settle 20e9318 ready
   python3 tools/acc.py --dir ~/lantern-acceptance-8a test-screen 20e9318 on
   python3 tools/acc.py --dir ~/lantern-acceptance-8a mcp open_app '{"serial": "20e9318", "package": "com.android.settings"}'
   python3 tools/acc.py --dir ~/lantern-acceptance-8a mcp open_app '{"serial": "20e9318", "package": "dev.lantern.companion"}'
   ```

   A is Settings, B the test screen. Start the agent's probe in the background
   (`terminal(background=true)`; about a minute; a scroll of 0 notches in A every 3 s, which
   moves nothing and is paused like any action; result lines and times only, into `r6d.txt`):

   ```sh
   sh -c 'A="python3 tools/acc.py --dir $HOME/lantern-acceptance-8a"; F=$HOME/lantern-acceptance-8a/r6d.txt; : > $F; i=0; while [ $i -lt 20 ]; do date +%T >> $F; $A mcp scroll "{\"window\": <A>, \"dy\": 0}" --element-text Battery >> $F 2>&1; sleep 2; i=$((i+1)); done; echo R6D-DONE >> $F'
   ```

   Ask him right away: "Press and hold the left mouse button on an empty part of the Lantern test
   window (not on its text field), keep the mouse completely still for about 15 seconds, then let
   go, and tell me." When the background command has ended:

   ```sh
   cat ~/lantern-acceptance-8a/r6d.txt
   python3 tools/acc.py --dir ~/lantern-acceptance-8a mcp close_window '{"window": <A>}'
   python3 tools/acc.py --dir ~/lantern-acceptance-8a mcp close_window '{"window": <B>}'
   python3 tools/acc.py --dir ~/lantern-acceptance-8a test-screen 20e9318 off
   ```

   - Expect a run of consecutive `scroll: user_active (retry_ms …)` lines whose times span his
     hold plus 3 s (10 s or more), with `scroll: ok` before and after it: while his button is
     down lanternd keeps the phone busy, and for 3 s after he lets go. `user_active` for only
     about 3 s right after his press, then `ok` while he still held: the finding. No
     `user_active` at all: he held outside the minute (or moved the mouse: any movement also
     keeps it busy, which doesn't show the rule); run R6d again once.
   - **Sahaj:** holds the button still, then says done. **PIN:** none.

R7. **The locked PC** (decides whether Plan 8c is needed; Xiaomi; with him). **Run on its own,
   after the Plan 8b sheet** (the one order, in that sheet's "When"): it then runs on the build
   the Plan 8b sheet's B1 installed (from `plan8b-mcp`), and R10 after it restores to R1's
   records except the rotation keys: the Xiaomi's `accelerometer_rotation` changed between the
   runs, not through Lantern (R1 recorded 0, it read 1 on 27 Nov), so R1's values give a known
   false `DIFFERS`. Its fresh baseline is the plain `a11y` reads of both phones below, taken
   before he locks: write down both rotation values; R10's rotation compare is against those,
   and a `DIFFERS` against R1 on a rotation key that matches them is not a finding (he is not
   asked to set it back). Before he locks, check the phone and save the window list, then start
   the third command in the background from the worktree's top directory
   (`terminal(background=true)`). It waits up to 5 minutes for the
   lock (`locked --wait`; `NOT LOCKED` at the end: it does nothing more), then 15 s more, then
   makes each call with the time and the lock state before and after it, writing result lines
   only to `r7.txt`:

   ```sh
   python3 tools/acc.py --dir ~/lantern-acceptance-8a attached 20e9318
   python3 tools/acc.py --dir ~/lantern-acceptance-8a a11y 20e9318
   python3 tools/acc.py --dir ~/lantern-acceptance-8a a11y ZD222LMDFV
   python3 tools/acc.py --dir ~/lantern-acceptance-8a windows-save r7
   sh -c 'A="python3 tools/acc.py --dir $HOME/lantern-acceptance-8a"; F=$HOME/lantern-acceptance-8a/r7.txt; $A locked --wait 300 > $F 2>&1 || exit 0; sleep 15; $A locked >> $F 2>&1; $A mcp open_app "{\"serial\": \"20e9318\", \"package\": \"com.android.settings\"}" >> $F 2>&1; $A locked >> $F 2>&1; W=$(sed -n "s/^window \([0-9]*\) reused=.*/\1/p" $F); [ -n "$W" ] || W=0; $A mcp read_tree "{\"window\": $W}" >> $F 2>&1; $A locked >> $F 2>&1; $A mcp screenshot "{\"window\": $W}" >> $F 2>&1; $A locked >> $F 2>&1; $A mcp tap "{\"window\": $W}" --element-text Battery >> $F 2>&1; $A locked >> $F 2>&1; echo R7-DONE >> $F'
   ```

   Ask him right away: "Lock the PC now (Meta+L), and unlock it after 5 minutes (not before);
   then tell me whether a Settings window from the Xiaomi is on your desktop and whether it
   reacts to a click." When he is back and the background command has ended, read the file
   (result lines and times only), then find and close what R7 opened:

   ```sh
   cat ~/lantern-acceptance-8a/r7.txt
   python3 tools/acc.py --dir ~/lantern-acceptance-8a windows-new r7
   python3 tools/acc.py --dir ~/lantern-acceptance-8a mcp close_window '{"window": <W>}'
   ```

   - **Which calls count:** a call counts only when the `locked` lines right before and right
     after it both read `LOCKED`. The file starts with `HH:MM:SS LOCKED (after N s)`; a first
     line `NOT LOCKED (waited 300 s)`: he didn't lock; nothing ran: run R7 again (with a new
     `windows-save` name, `r7b`); a first line `HH:MM:SS UNKNOWN (…)`: logind's lock state
     couldn't be read; nothing ran: he locks again and R7 runs again (the same way). A call with a `NOT LOCKED` or `UNKNOWN` beside it ran while
     the PC was unlocked (or its state is unknown): "not judged".
   - Expect, all counted: `open_app: ok` with `window <W> reused=false`, `read_tree: ok`,
     `screenshot: ok` with a PNG size, `element …` and `tap: ok`, then `R7-DONE`; and from him:
     the window is on his desktop and responds. **All pass: Plan 8c is not needed** (the outline
     says what remains). **Any counted failure** (`open_app: timeout`, `screenshot: no_picture`
     or `timeout`, a window missing or frozen after the unlock): record which, and Plan 8c is
     written. Too few counted calls to judge (he unlocked early): close the window and run R7
     again once.
   - `windows-new r7` lists R7's window even when the open's answer was lost (`open_app:
     timeout`, `W=0`): close each new Settings window on `20e9318` it lists with that id as
     `<W>` (he was locked, so none is his; ask him if unsure). `NO NEW WINDOWS`: nothing to
     close.
   - **Sahaj:** locks, unlocks after 5 minutes, says what he sees. **PIN:** none (the PC's own
     password is his, at his lock screen).

R8. **A dialog not at 0,0** (Xiaomi; with him):

   ```sh
   python3 tools/acc.py --dir ~/lantern-acceptance-8a attached 20e9318
   python3 tools/acc.py --dir ~/lantern-acceptance-8a mcp open_app '{"serial": "20e9318", "package": "com.android.settings"}'
   ```

   Ask him: "In that Settings window, open any dialog that has a Cancel button and doesn't change
   anything by opening it (for example a list of choices such as the screen timeout); before you
   open it, note what it is set to now; leave the dialog open and tell me." 4 s after he says
   done:

   ```sh
   python3 tools/acc.py --dir ~/lantern-acceptance-8a mcp tap '{"window": <W>}' --element-text Cancel
   python3 tools/acc.py --dir ~/lantern-acceptance-8a mcp close_window '{"window": <W>}'
   ```

   - Expect `element …`, `tap: ok`; he says the dialog closed and the setting still shows what
     he noted. A choice in the list is never tapped on purpose; Cancel exercises the same bounds.
     If the setting changed (the tap landed on a choice: wrong dialog bounds), he sets it back to
     what he noted himself, and that is the finding: record which setting (its name only) and
     that he put it back. `NO ELEMENT`: the button's label differs: ask him for its exact label
     and use it in `--element-text` (a button label, never another text).
   - **Sahaj:** notes the setting, opens the dialog, says what he sees (and puts the setting
     back if it changed). **PIN:** none.

R9. **His answer on Home** (Decision 9): agents are refused HOME (and the other whole-phone keys).
   Ask him: "Keep Home refused for agents (recommended), or try it once with a throwaway build to
   see where it lands?" Record his answer (recommended: keep the refusal); the throwaway build is not part of this
   sheet.
   - **Sahaj:** answers. **PIN:** none.

R10. **Restore** (also the end after any stop). Everything goes back to what R1 recorded. First,
   with lanternd running:

   ```sh
   python3 tools/acc.py --dir ~/lantern-acceptance-8a env
   python3 tools/acc.py --dir ~/lantern-acceptance-8a windows-new r1
   python3 tools/acc.py --dir ~/lantern-acceptance-8a test-screen 20e9318 off
   python3 tools/acc.py --dir ~/lantern-acceptance-8a holder 20e9318
   python3 tools/acc.py --dir ~/lantern-acceptance-8a procs 20e9318
   python3 tools/acc.py --dir ~/lantern-acceptance-8a procs ZD222LMDFV
   python3 tools/acc.py --dir ~/lantern-acceptance-8a restore-flags
   ```

   - `env`: `NO LANTERN_ VARIABLES` (else as the Plan 5 + 6 sheet's 9a). `windows-new r1`: `NO
     NEW WINDOWS`, or close each window marked `(opened by this sheet)` with `mcp close_window`;
     for one marked `(not opened by this sheet)`, ask him whether he opened it, and close it only
     when he says no (an open whose answer was lost). `TEST SCREEN OFF`.
   - `holder 20e9318`: `SAME PID` or `LISTED WITH OTHERS`: `kill-holder 20e9318`. `procs`:
     `uiautomator: NONE` on both. Any other pid is most likely a holder a killed suite run left
     behind (item 49 refuses to start while any `uiautomator` runs on the phone): ask him first
     whether another tool of his is running a UI test on that phone; only when he says no, end
     it by the pid `procs` printed (its `pidof uiautomator`) with `run -- adb -s <serial> shell
     kill <pid>`, then `procs <serial>` again must print `uiautomator: NONE`; if he says yes,
     leave it and record it. `restore-flags` as the Plan 5 + 6 sheet's 9b.
   - Then his **Quit** from the tray, exactly as the Plan 5 + 6 sheet's 9c (the message to him,
     the fallback if he can't reach the tray, the approval gate). When he says done:

   ```sh
   python3 tools/acc.py --dir ~/lantern-acceptance-8a wait-down 20e9318 ZD222LMDFV
   python3 tools/acc.py --dir ~/lantern-acceptance-8a flags
   python3 tools/acc.py --dir ~/lantern-acceptance-8a same3 20e9318
   python3 tools/acc.py --dir ~/lantern-acceptance-8a same3 ZD222LMDFV
   python3 tools/acc.py --dir ~/lantern-acceptance-8a a11y 20e9318 --compare
   python3 tools/acc.py --dir ~/lantern-acceptance-8a a11y ZD222LMDFV --compare
   python3 tools/acc.py --dir ~/lantern-acceptance-8a toml
   python3 tools/acc.py --dir ~/lantern-acceptance-8a run -- systemctl --user start lanternd
   python3 tools/acc.py --dir ~/lantern-acceptance-8a reconnect
   python3 tools/acc.py --dir ~/lantern-acceptance-8a choices
   python3 tools/acc.py --dir ~/lantern-acceptance-8a unit
   ```

   - `DOWN AND RELEASED`; `same3` `SAME` on both (as the Plan 5 + 6 sheet's 9d: `put-back` for a
     `DIFFERENT`); `a11y --compare` `SAME AS RECORDED` on both (`accessibility_enabled`, his
     bound services and both rotation keys as R1 recorded them; after R7 run on its own, the
     rotation keys are judged against R7's fresh reads instead: a `DIFFERS` against R1 that
     matches them is the known change, not a finding; any other `DIFFERS` on a rotation key:
     tell him which, he sets the phone's rotation the way he wants it himself; the sheet never
     writes it); `toml` `SAME`; the start and `reconnect` as 9h (only the phones R1 found live
     are connected); `choices` `AS FOUND` per phone and `unit` `SAME` (Start at login: as 9i,
     `run -- systemctl --user disable lanternd` if R1 recorded it disabled). Then delete his
     package file, and tell him which phone is connected, and anything left different with the
     one action that gets it back:

   ```sh
   rm -f ~/lantern-acceptance-8a/r2-package
   ```

   - Only after R7 and this restore have run (R7 gates Plan 8c and needs this directory; Plan 8a
     being merged is not enough): `rm -rf ~/lantern-acceptance-8a` (it names his apps' records).
   - **Sahaj:** clicks Quit; nothing else unless a hand restore is needed. **PIN:** only at a
     Motorola connect (`reconnect`), optional.

**Check while you're there** (open facts; record each answer, or "unverified" with why):
- Whether a refused UiAutomation connect still leaves a helper thread (R1b's `T0`, `T1`, `T2`).
- Whether a work-profile app's tree comes through, and whether Intune reacts to Lantern's
  UiAutomation (R2).
- Whether `accessibility_enabled` flips while a tree is read on the Motorola (R3), and whether
  his own accessibility services stay bound (the `bound services` count, R3).
- Whether `dumpsys accessibility` on each phone has the layout `acc.py a11y` reads (an
  `UNKNOWN` for `bound services` in R1 says no).
- Whether the rotation keys stay as found after Lantern's reads (R1, R10). Not run: a read with
  his rotation lock on while an app turns the phone's own screen to landscape (where Android
  would put `user_rotation` back to the turned value): it would itself leave his setting
  changed; unverified.
- Whether his typing reaches his window after an agent action his input stopped (R6c), and
  whether a mouse button he holds still keeps the phone busy (R6d).
- Whether an agent's window comes up, decodes and takes input while the PC is locked (R7; it
  decides Plan 8c).
- Whether Android's long-press timeout on these phones is at most 2 s (R6b's 5 s press is a long
  press either way).
- Not run on a device (host-tested): a 4K screenshot past the 5 s limit (`timeout`); lanternd
  killed with a `read_tree` pending (`not_connected` at once, then `no_window` for an old id);
  his mouse hovering over a window during an agent's long press or swipe (it may cancel the
  agent's gesture, never his).

### Plan 7 device acceptance (pending)

Not run yet. Run from `.worktrees/plan7` (the Plan 7 build contains Plans 5 and 6), with the
desktop unlocked, both phones plugged in and Sahaj at the desk for steps 4, 5 and 7. It uses the
Plan 5 + Plan 6 sheet's tool, its backup directory and **all of its "Rules for the whole
session"** (one command per line, result words, `BAD ENV`, settle, the approval gate, re-running
one item alone, stopping a suite run, the PIN rules). It reads the item descriptions from the
code at `f937009`.

**Where the Plan 5 + 6 acceptance stands, and the one order.** That sheet was started on
2026-11-22 with the backup directory `~/lantern-acceptance` (its step 1 records were written
then). On the Xiaomi, Pass A (27/27), item 39 and item 42 part A passed; item 42 B (the click
from the notification history) was not observed and needs `--only 42` again. Not run: 3c, 3d,
3e, 3f, step 4, the optional step 8 and the step 9 restore. The suite's state file holds the
Xiaomi's original notification-permission state, which the restore (9f) must put back. None of
its results is committed on a branch yet; they are in the Plan 6 ledger only. So, in this
order:

1. Finish the Plan 5 + 6 sheet in `~/lantern-acceptance`: its open steps (42 B, 3c, 3d, 3e,
   3f, step 4, optionally step 8), then its step 9. Never re-run its step 1 there (it refuses,
   and those records are the only originals).
2. Record its results and merge Plans 5 and 6. Keep `~/lantern-acceptance` until this sheet's
   step 7 has finished (that sheet's 9j says to delete it after the merge: not yet).
3. If its step 3e ended in its partial revert, rebase `plan7-saved-pin` onto the result.
4. Run the full gate on the Plan 7 tree.
5. Then this sheet, in the same backup directory with its own marks and logs.

What each sheet owns in `~/lantern-acceptance`: the Plan 5 + 6 sheet owns the step 1 records
(`record-pc`, `record` and `zen` of both phones), its logs and its marks; this sheet only reads
those records (they are its restore targets too) and adds `install7.log`, `item20.log`,
`item43.log` and the marks `item43`, `pin5` and `reboot7`. If step 1 below finds the PC or a
phone no longer as recorded, stop and ask him: with his OK move the directory aside (`mv
~/lantern-acceptance ~/lantern-acceptance.p56`) and run the Plan 5 + 6 sheet's step 1 as
written into a fresh `~/lantern-acceptance`, which this sheet then owns.

> **If you stop before the end** (any step, any reason: a failure, his time, the turn ends),
> do this, in this order, before anything else:
>
> 1. If item 43 is still running: stop it as "Stopping a suite run" says (its cleanup, or its
>    final cleanup's backstop, switches the row off and waits up to 75 s for lanternd's
>    delete; anything left is printed as a `WARNING:` line in words, see step 4).
> 2. If item 43 has started: `journal pin --since-mark item43` until it prints `ZD222LMDFV: NO
>    ATTEMPT IN FLIGHT` or `ZD222LMDFV: NO HAND-OFF SINCE THE MARK` (on `ATTEMPT IN FLIGHT` or
>    `UNKNOWN`: wait 60 s and read it again; lock, unplug, disconnect and restart nothing
>    meanwhile); the stop rule (Rules below) ends the wait.
> 3. `flags` and `saved-pins ZD222LMDFV 20e9318`. A `remember_pin=True` that step 1 didn't find
>    and that he hasn't chosen to keep: he unticks **Remember edge 50 pro's PIN** in the tray,
>    then read both again. The Remember row is listed only while the Motorola is plugged in; if
>    lanternd is down, start it first (`run -- systemctl --user start lanternd`) and let it
>    settle (`phones` answers). If he keeps the Motorola out: he deletes `Lantern PIN for edge
>    50 pro` in KDE Wallet Manager now, and `saved-pins ZD222LMDFV` must then print `ZD222LMDFV:
>    0 saved`; record "row still ticked, nothing stored" and tell him to untick the row the next
>    time he plugs the Motorola in, before he types a PIN into Lantern's dialog (a PIN typed
>    with the row ticked is saved again). A count above 0 with the row unticked: ask him to
>    delete `Lantern PIN for edge 50 pro` in KDE Wallet Manager, then `saved-pins` must print `0
>    saved`. `wallet: LOCKED`: ask him to open his wallet himself, then read again.
> 4. Then step 7 (his choice, then the restore) as written.
>
> Nothing of this sheet stays on his PC or phones except what he chose in step 7 and, if he
> kept the Motorola out, its row still ticked with nothing stored (he unticks it when he next
> plugs the phone in).

**Rules added for this sheet:**

- **KDE Wallet is read only as counts.** The one tool that reads it is `acc.py saved-pins`: it
  resolves the default collection (`ReadAlias`), reads its `Locked` property first and
  searches only an open wallet, and it never starts the Secret Service. It prints `wallet:
  open`, `wallet: LOCKED` or `wallet: UNKNOWN (…)` (no default wallet, no secret service, or an
  answer it can't read), then `<serial>: N saved` per phone (a count of item paths; never a
  path, a label or a PIN). Never run `secret-tool`, `kwallet-query`, a bus monitor or anything
  else against the Secret Service, never open or lock his wallet, never ask him for the PIN in
  chat. Only Sahaj looks inside KDE Wallet Manager.
- **lanternd's journal is read through `journal pin`**, never raw. It reads the unit's journal
  as JSON and takes only the daemon process's entries (their command line is compared with the
  unit file's `lantern daemon`, never printed); the windows lanternd opens log into the same
  unit and are never read. It prints only lanternd's saved-PIN lines (time, a serial a device
  record names or `?`, the fixed phrase and the `ok`, `reason`, `why`, `count`, `on` fields with
  known values only, `?` otherwise) and lanternd's starts and stops, then per phone `ATTEMPT IN
  FLIGHT`, `NO ATTEMPT IN FLIGHT` or `UNKNOWN`. An attempt ends with its `unlock result`, `saved
  PIN: no unlock result in time`, `saved PIN: not used`, `saved PIN: a new session before its
  result` or a lanternd stop or start (systemd's line for the unit, or a new invocation id
  between two of lanternd's entries; when neither is seen the attempt stays in flight). A
  hand-off line whose process the journal didn't record makes that phone `UNKNOWN`; a journal
  it can't read as JSON is `REFUSED`. Lines of other processes are never read. The verdict
  covers only hand-offs after the mark: mark a start time first (`mark <name>`) and read with
  `--since-mark <name>`.
- **No lock, sleep, disconnect, reboot or restart while `journal pin` says `ATTEMPT IN FLIGHT`
  or `UNKNOWN`** for the Motorola (wait 60 s, the attempt's limit, and read it again). Go on
  with `NO ATTEMPT IN FLIGHT` or `NO HAND-OFF SINCE THE MARK`: the second means no PIN line
  names the phone since the mark, and each mark of this sheet is written when no attempt can be
  in flight, so none was handed on since. Steps 2 and 3 run while nothing is saved (step 1), so
  no attempt can be in flight then; item 43 checks it itself before its restart; steps 5 and 7
  read it first.
- **Stop rule.** On `REFUSED` from `journal pin` (other than step 7's missing `item43` mark), on
  an `UNKNOWN: …` line in place of the report (its journal read failed), or on `ATTEMPT IN
  FLIGHT` / `UNKNOWN` still there after three reads 60 s apart: stop; restart, lock, disconnect
  and restore nothing; tell him what is still on (the row, a saved PIN) and let him decide.
- **Restarts.** Step 2 (install), step 3 (item 20), step 4 (item 43: its preflight, its own
  step 4 and its cleanup each restart lanternd) and step 7 (the restore's Quit and start) close
  every Lantern window on both phones. Step 5's `disconnect` closes the Motorola's windows and
  its `reboot` restarts his phone. Ask before each whether he is using a Lantern window, and
  wait for his OK.
- **PIN.** The Motorola's PIN is entered only by Sahaj: in Lantern's own dialog (step 4 once,
  step 5 once) or on the phone itself when a step asks him to unlock it (step 4 and step 5,
  each only if it is locked then). Every wrong PIN counts toward the Motorola's lockout; a
  successful unlock resets its count. Before every re-run of item 43 or a dialog fallback, tell
  him it costs one more PIN and ask.
- **The Motorola unplugged or kept out.** If `phones` at step 1 doesn't list `ZD222LMDFV`, or
  he keeps the Motorola out, skip steps 4 and 5 (record them "not run", as the Plan 5 + 6 sheet
  does for its Motorola steps) and go to step 7. Unverified then: the saved PIN on a real
  phone and wallet (item 43), the open facts below and the first unlock after a reboot.

0. **Tell Sahaj first** (one message, before step 1):
   > This adds the Plan 7 checks (the saved PIN) on the Motorola. What it costs you there if
   > everything passes: you enter its PIN up to four times. Twice in Lantern's dialog (item 43
   > in step 4, and step 5 only if you agree to step 5, which reboots the phone), and up to
   > twice on the phone itself, when I ask you to unlock it before step 4 and before step 5 (a
   > fingerprint unlock there costs no PIN). Each re-run of item 43 is one more PIN in the
   > dialog (and one on the phone if it is locked by then); if Lantern can't unlock the phone by
   > itself after the reboot, you type it once more in the dialog. Every mistype counts toward
   > the phone's lockout, as in item 21 (a successful unlock resets the count). Lantern also
   > unlocks the phone by itself: three times if all passes (twice in item 43, once after the
   > reboot) and at any lock while "Remember edge 50 pro's PIN" is ticked, always with a PIN the
   > phone accepted minutes earlier, so these cost nothing unless you change the PIN meanwhile
   > (then one failed attempt, and Lantern forgets it). A wrong saved PIN on purpose is not run.
   > While the row is ticked, anyone or anything using this PC can get the phone unlocked.
   > Lantern puts one item, "Lantern PIN for edge 50 pro", into KDE Wallet; nothing else there
   > is read. At the end you choose whether the row stays ticked (default: as now, off, and the
   > item removed). In step 4, item 43 replaces your PC clipboard (only text is put back
   > afterwards) and step 5 replaces it once more (I'll say when); those copies also reach the
   > Motorola's clipboard. KDE Wallet must be open and the PC's Do Not Disturb off. Steps 2–4
   > and 7 restart Lantern (its windows close on both phones) and step 5 reboots the Motorola.
   > If the Motorola is unplugged or you keep it out, steps 4 and 5 are skipped.
   - **Sahaj:** says whether step 5 may run, and whether the Motorola takes part. **PIN:** none.

1. **Before installing** (the step 1 records stand; nothing is changed here):

   ```sh
   python3 tools/acc.py --dir ~/lantern-acceptance choices
   python3 tools/acc.py --dir ~/lantern-acceptance unit
   python3 tools/acc.py --dir ~/lantern-acceptance phones
   python3 tools/acc.py --dir ~/lantern-acceptance saved-pins ZD222LMDFV 20e9318
   python3 tools/acc.py --dir ~/lantern-acceptance flags
   ```

   - Expect `AS FOUND` for both phones and `unit` `SAME` (the Plan 5 + 6 restore ran; else see
     "the one order" above). `phones` lists `ZD222LMDFV` (else: the Motorola is out; skip steps 4
     and 5). `wallet: open`, `ZD222LMDFV: 0 saved`, `20e9318: 0 saved`, exit 0. Write down each
     phone's `remember_pin` and `pin_rejected` from `flags`: they are step 7's targets (the
     build before Plan 7 has no such keys, so both read `False`; both rows **off**).
   - **Sahaj:** nothing. **PIN:** none.
   - **If it fails:** `wallet: LOCKED`: stop; ask him to open his wallet himself (any app that
     uses it, or KDE Wallet Manager), then run `saved-pins` again; never open it from the
     agent's shell. `wallet: UNKNOWN (no secret service)` or `(no default wallet)`: KDE Wallet
     is disabled or has no default wallet: stop and ask him. A count other than 0: an earlier
     attempt left an item, which a later build would type at the first lock: he deletes
     `Lantern PIN for …` in KDE Wallet Manager, and `saved-pins` must print `0 saved` for both
     **before step 2**. `remember_pin=True` or `pin_rejected=True`: stop and ask him (an earlier
     Plan 7 build left it); record what he says as step 7's target.

2. **Install the Plan 7 build** (restarts lanternd: ask about open windows first):

   ```sh
   python3 tools/acc.py --dir ~/lantern-acceptance run --log install7.log -- python3 tools/build.py install
   python3 tools/acc.py --dir ~/lantern-acceptance phones
   ```

   Then `settle <serial> ready` for each phone that was connected before the install (as in the
   Plan 5 + 6 sheet's step 2).
   - Expect `EXIT 0`. Nothing about PINs changes until a Remember row is ticked; each phone's
     tray slot now has a "Remember {phone}'s PIN" row, unticked.
   - **Sahaj:** nothing. **PIN:** if the Motorola connects while locked, "Unlock your edge 50
     pro" shows; he may ignore it (nothing before step 4 needs it unlocked).
   - **If it fails:** `EXIT` not 0: stop and report (the old build keeps running).
     `LANTERND NOT ANSWERING`: `journal errors`, report, don't go on.

3. **Item 20 on the Xiaomi** (the tray, with the Remember row; restarts lanternd):

   ```sh
   python3 tools/acc.py --dir ~/lantern-acceptance run --log item20.log -- python3 -u tools/device_test.py --only 20
   python3 tools/acc.py --dir ~/lantern-acceptance settle 20e9318 ready
   ```

   - Expect `PASS` and the note `row <100n+3> "Remember Xiaomi 11T Pro's PIN" is off (not
     clicked)` in `item20.log`. The run serves only the Xiaomi (the Motorola then reads
     `waiting`, as after Pass A).
   - **Sahaj:** keeps the desktop unlocked. **PIN:** none (the Xiaomi).
   - **If it fails:** re-run it alone after settling ("Re-running one item alone"). `no
     "Remember Xiaomi 11T Pro's PIN" checkmark row`: the installed build isn't Plan 7's; check
     step 2's log.

4. **Item 43 on the Motorola** (manual; restarts lanternd three times; skipped when the
   Motorola is out). First both Do Not Disturbs and the wallet:

   ```sh
   python3 tools/acc.py --dir ~/lantern-acceptance zen ZD222LMDFV
   python3 tools/acc.py --dir ~/lantern-acceptance run -- busctl --user get-property org.freedesktop.Notifications /org/freedesktop/Notifications org.freedesktop.Notifications Inhibited
   python3 tools/acc.py --dir ~/lantern-acceptance saved-pins ZD222LMDFV
   python3 tools/acc.py --dir ~/lantern-acceptance mark item43
   ```

   `zen` must print `ZD222LMDFV DND OFF` (he switches it off himself otherwise); the `busctl`
   line must print `b false` (`b true`: ask him to switch the PC's Do Not Disturb off; the item
   refuses it anyway); `saved-pins` must print `wallet: open` and `ZD222LMDFV: 0 saved` (`mark
   item43` is written with the row off and nothing saved, so no attempt can be in flight). The
   item refuses a locked Motorola: ask him to unlock it on the phone if it is locked (**PIN:**
   possibly, on the phone). Then start a `>>>` watcher before the run,
   `terminal(background=true, notify=['>>>'])` on `tail -n0 -F ~/lantern-acceptance/item43.log`,
   and run the item in the background (`terminal(background=true, notify=true)`):

   ```sh
   python3 tools/acc.py --dir ~/lantern-acceptance run --log item43.log -- env LANTERN_SERIAL=ZD222LMDFV python3 -u tools/device_test.py --manual --only 43
   ```

   Send him its steps in one message, in the item's own words:
   > 1. Keep the Motorola (ZD222LMDFV) at hand and unlocked; the suite switches its "Remember
   >    edge 50 pro's PIN" row on, locks the phone and copies on the PC.
   > 2. Type the PIN once, only when item 43's step 2 prints '>>> Click 'Enter PIN…'': click
   >    'Enter PIN…' on 'Unlock your edge 50 pro' (the dialog says 'Lantern will remember it').
   >    If its popup has gone, it is in the notification history (bell in the tray), or use the
   >    tray's 'Unlock edge 50 pro…' row; a dismissed notice is not detected.
   > 3. After a mistyped PIN nothing is saved: click 'Try again' on 'That PIN didn't unlock edge
   >    50 pro' and the dialog comes again; each mistype counts toward the phone's lockout, as in
   >    item 21.
   > 4. Then leave the phone alone until item 43 ends (steps 3 and 4): Lantern unlocks it by
   >    itself twice (once after a lanternd restart); don't unlock it yourself.
   > 5. Nothing to answer: the suite reads the journal, the phone and KDE Wallet's item count.

   Relay its `>>>` prompt when the watcher reports it. When the run has printed `EXIT`:

   ```sh
   python3 tools/acc.py --dir ~/lantern-acceptance journal pin --since-mark item43
   python3 tools/acc.py --dir ~/lantern-acceptance saved-pins ZD222LMDFV
   python3 tools/acc.py --dir ~/lantern-acceptance flags
   ```

   - Expect `PASS` (step 2: `journal: saved PIN: stored`, `one item in KDE Wallet`; step 3:
     `journal: unlock result ok=true`, `journal: saved PIN: unlocked the phone`, `no unlock
     notice in step 3`, the copy on the phone; step 4: `lanternd restarted; ready …`, the same
     two journal notes, `no unlock notice after the restart`; cleanup: `restored the PC
     clipboard text`, `journal: saved PIN: forgotten`, `no item left in KDE Wallet`, `the
     record's keys as found`). `journal pin` shows, in order, with lanternd's stops and starts
     between them: `remember PIN switched in Lantern on=true`, `saved PIN: not used why=no saved
     PIN` (the first lock, nothing saved yet), `PIN handed to the session` and `unlock result
     ok=true` (his typed PIN), `saved PIN: stored`, then twice `saved PIN: handed to the
     session`, `unlock result ok=true`, `saved PIN: unlocked the phone`, then `remember PIN
     switched in Lantern on=false`, `saved PIN: forgotten count=1`, and last `ZD222LMDFV: NO
     ATTEMPT IN FLIGHT`. `saved-pins`: `ZD222LMDFV: 0 saved`; `flags`: `remember_pin=False` and
     `pin_rejected` as step 1 found it. After the run lanternd serves the phones as before it
     (the suite puts `LANTERN_SERIAL` back); the Xiaomi reads `waiting` (a pinned run).
   - **Sahaj:** keeps the Motorola at hand, unlocked at the start, then leaves it alone; types
     the PIN once at the `>>>` prompt. **PIN:** possibly once on the phone (before the run),
     once in Lantern's dialog; a mistype gives "That PIN didn't unlock edge 50 pro" with **Try
     again** and costs one attempt (the item waits for the unlock).
   - **If it fails** (a re-run costs him one more PIN in the dialog: ask first):
     - A refusal before step 1 (`item 43: the Motorola is locked: unlock it first`, its lock
       state unreadable, Do Not Disturb, a locked desktop, `KDE Wallet is locked`, no default
       wallet, `a saved PIN for ZD222LMDFV is already in KDE Wallet`, the row already on,
       clipboard sync off): nothing changed; fix that and re-run (settle first, "Re-running one
       item alone").
     - `Abort: the wallet refused without a prompt: see the run sheet`, with `journal pin`
       showing `saved PIN: not stored why=a wallet prompt is needed`: this answers the open fact
       below (ksecretd wants a prompt for `CreateItem` while the wallet is open). Nothing was
       saved; ask him whether any KDE Wallet dialog popped up and record it. Lantern can't save
       a PIN on this PC then: skip step 5, go to step 7, and put it to him as a design
       decision. The cleanup still unticks the row.
     - `saved PIN: not stored why=wallet locked`, `why=timed out` or `why=no secret service`
       instead: the wallet closed or stalled during the run; record it, ask him to open it, and
       re-run the item only with his OK.
     - `deviceLocked=1` not reached within 15 s (steps 2–4): the phone didn't lock; Smart Lock
       (a trusted place or device) can keep it unlocked. Nothing was typed; ask him (he may
       pause Smart Lock), and re-run only with his OK, or skip to step 7.
     - Step 2 times out waiting for the Notify "Unlock your edge 50 pro" (13 s) after `phone
       locked … after KEYCODE_SLEEP`: nothing was typed; record it, check both Do Not
       Disturbs, re-run only with his OK.
     - `the saved PIN was forgotten (journal: saved PIN: … forgetting it)` in step 3 or 4:
       read `journal pin`. `saved PIN: rejected by the phone; forgetting it` means one real
       failed attempt on the phone (he sees "The saved PIN didn't unlock edge 50 pro / Lantern
       forgot it."); `saved PIN: unlock not confirmed; forgetting it` or `saved PIN: a new
       session before its result` means the PIN may have been typed ("Couldn't unlock edge 50
       pro"). Record it and have him check the phone before any re-run.
     - A cleanup failure `the Remember row for edge 50 pro did not read off within 15 tries …`
       or `N item(s) in KDE Wallet after the row-off; the final cleanup checks again`: the
       final cleanup's backstop then switches the row off, waits up to 75 s for lanternd's
       confirmed delete, and prints what is still left as `WARNING:` lines, in words, never
       a command. Relay them as they are:
       - `WARNING: "Remember edge 50 pro's PIN" is still on: untick it in Lantern's tray
         menu.`: he unticks it.
       - `WARNING: A saved PIN for edge 50 pro is still in KDE Wallet: lanternd deletes it at
         edge 50 pro's next connection, or tick and untick "Remember edge 50 pro's PIN" in
         Lantern's tray menu once.`: he does the second (or leaves it for the next
         connection); then `saved-pins ZD222LMDFV` must print `0 saved`.
       - Either line may end with `Plug edge 50 pro in first: its row is not listed while it
         is off adb.`
       - `WARNING: KDE Wallet unreadable (…): a saved PIN for edge 50 pro may still be
         there.`: ask him to open his wallet, then `saved-pins`.
       - The item's own failure `KDE Wallet unreadable (…): the final cleanup checks again`:
         the wallet closed during the run; the final cleanup's line above tells what is left.
       Never run a tray click for him. `ATTEMPT IN FLIGHT` or `UNKNOWN` in `journal pin`: wait
       60 s and read it again, then check `saved-pins` and `flags`.
     - Step 4's `Abort: an automatic attempt is still in flight: a restart now forgets the PIN
       by design (Decision 16)` (before its restart): nothing was forgotten; the cleanup
       still ran. Re-run the item only with his OK.

5. **Optional, only with Sahaj's explicit OK: the first unlock after a Motorola reboot.**
   Without his OK, or with the Motorola out, skip it and keep it under "Still unverified".
   Before the reboot part, the phone must have a saved PIN again. With lanternd serving the
   Motorola:

   ```sh
   python3 tools/acc.py --dir ~/lantern-acceptance phones
   python3 tools/acc.py --dir ~/lantern-acceptance connect ZD222LMDFV
   python3 tools/acc.py --dir ~/lantern-acceptance saved-pins ZD222LMDFV
   python3 tools/acc.py --dir ~/lantern-acceptance flags
   python3 tools/acc.py --dir ~/lantern-acceptance mark pin5
   ```

   (`connect` on a phone already `ready` changes nothing.) `saved-pins` must print
   `ZD222LMDFV: 0 saved` and `flags` `remember_pin=False` with `pin_rejected` as step 1 found
   it; else stop (an item 43 cleanup left something: see its failure list). (`mark pin5` is
   written with the row off and nothing saved, so no attempt can be in flight.) Then, in one
   message to him: "Unlock the Motorola on the phone if it is locked, then tick **Remember edge
   50 pro's PIN** in Lantern's tray menu (in the edge 50 pro slot)." When he says done:
   ```sh
   python3 tools/acc.py --dir ~/lantern-acceptance flags
   python3 tools/acc.py --dir ~/lantern-acceptance run -- adb -s ZD222LMDFV shell input keyevent KEYCODE_SLEEP
   ```

   `flags` must show `ZD222LMDFV … remember_pin=True` (else he ticks it again). The `adb` line
   turns the Motorola's screen off, which locks it. Then, in one message, before he copies:
   "Copying on the PC now replaces your PC clipboard, and Lantern sends it to the Motorola: copy
   a word you don't mind losing (copy your own text again afterwards). Wait five seconds, copy
   it (Ctrl+C). When 'Unlock your edge 50 pro' shows, click **Enter PIN…** and type the PIN
   once (the dialog says 'Lantern will remember it')." If no notice shows within 15 s of his
   copy, the phone didn't lock: Smart Lock (a trusted place or device) can keep it unlocked.
   Then don't force it: record "first unlock after a reboot: unverified (the phone didn't
   lock)" and go to step 7. When he says done:

   ```sh
   python3 tools/acc.py --dir ~/lantern-acceptance journal pin --since-mark pin5
   python3 tools/acc.py --dir ~/lantern-acceptance saved-pins ZD222LMDFV
   ```

   Expect `remember PIN switched in Lantern on=true`, `saved PIN: not used why=no saved PIN`
   (the lock, nothing saved yet), `PIN handed to the session`, `unlock result ok=true`, `saved
   PIN: stored` and `ZD222LMDFV: NO ATTEMPT IN FLIGHT`; `ZD222LMDFV: 1 saved`. **Run the reboot
   part only then** (after `saved PIN: stored`, with `NO ATTEMPT IN FLIGHT`): a session ended
   mid-attempt forgets the PIN by design (Decision 16), and the reboot would only show the
   notice. Then:
   ```sh
   python3 tools/acc.py --dir ~/lantern-acceptance disconnect ZD222LMDFV
   python3 tools/acc.py --dir ~/lantern-acceptance reboot ZD222LMDFV
   python3 tools/acc.py --dir ~/lantern-acceptance mark reboot7
   python3 tools/acc.py --dir ~/lantern-acceptance connect ZD222LMDFV
   ```

   `reboot` refuses (`REFUSED`, no reboot) unless lanternd lists the phone `off` and it is
   released, then waits for `BOOTED`. `mark reboot7` is written right after the disconnect and
   the reboot; no attempt can be in flight then because `disconnect` ran only after the gate
   read `NO ATTEMPT IN FLIGHT` (or `NO HAND-OFF SINCE THE MARK`) and the phone has not been
   connected since. After `connect`
   prints `SETTLED`, wait 20 s, then (`NOT SETTLED`: wait 60 s and run `connect ZD222LMDFV`
   once more; still `NOT SETTLED`: the stop rule):

   ```sh
   python3 tools/acc.py --dir ~/lantern-acceptance journal pin --since-mark reboot7
   ```

   - Expect, with no PIN from him and no "Unlock your edge 50 pro" on the desktop: `saved PIN:
     handed to the session`, `unlock result ok=true`, `saved PIN: unlocked the phone`,
     `ZD222LMDFV: NO ATTEMPT IN FLIGHT` (the first unlock after a boot needs the PIN, which is
     what is saved). `ATTEMPT IN FLIGHT` or `UNKNOWN`: wait 60 s and read again. The row stays
     ticked and the item saved until step 7 (his choice).
   - The Motorola's on/off choice: `connect` left it connected and `live`. Step 7 (the Plan 5 +
     6 sheet's 9b–9i) puts it back as step 1 recorded it; nothing else here. Never leave a
     `connect` in place for a phone step 1 didn't find live other than through that restore.
   - **Sahaj:** gives the OK; unlocks the phone if needed; ticks the row; copies a word; types
     the PIN once. **PIN:** possibly once on the phone, once in Lantern's dialog (before the
     reboot); a mistype costs one attempt.
   - **If it fails:** `NOT BOOTED`: ask him to look at the phone (never `adb reconnect`). Once
     `attached ZD222LMDFV` prints `ATTACHED`: if step 1 found the Motorola **live**, `connect
     ZD222LMDFV`; otherwise leave it as it is (step 7 restores it). After the reboot, a notice
     instead of the unlock: read `journal pin`, record what it shows, and tell him each
     fallback costs one more PIN in the dialog:
     - `saved PIN: rejected by the phone; forgetting it`: one real failed attempt was spent and
       the PIN is forgotten; he sees "The saved PIN didn't unlock edge 50 pro / Lantern forgot
       it.". He checks the phone first, then types the PIN once in the dialog.
     - `saved PIN: not typed, kept reason=lock screen not reached` (or `lock state unknown`):
       nothing was typed and the PIN is kept; he types the PIN in the dialog.
     - `saved PIN: unlock not confirmed; forgetting it` or `saved PIN: no unlock result in
       time`: the PIN is forgotten and may have been typed ("Couldn't unlock edge 50 pro"); he
       checks the phone before he types it.
     - A reconnect (a cable blip) while it was unlocking: no `unlock result`. `saved PIN: a new
       session before its result`, then `saved PIN: unlock not confirmed; forgetting it` and
       `saved PIN: forgotten count=1`: the PIN is forgotten, typed or not (a PIN meant for the
       old session is never sent into the new one); he checks the phone, then types it in the
       dialog. `saved PIN: not used why=not sent` instead: the PIN never left the PC and is
       kept; he types it in the dialog this time.
     - `saved PIN: not used why=…`: record the `why` (`wallet locked` means the wallet locked
       itself meanwhile: an open fact below).
     Skipped or failed: record "first unlock after a reboot: unverified" with why.

6. **Not on the phone by default:** a deliberately wrong saved PIN costs one real failed
   attempt toward the lockout; the host tests cover it
   (`wrong_saved_pin_is_forgotten_record_first`, `maybe_typed_reasons_forget` in
   `host/lantern/tests/unlock.rs`). Only if he asks for it.

7. **His choice, then the restore** (also the end after any stop). First, with lanternd still
   running:

   ```sh
   python3 tools/acc.py --dir ~/lantern-acceptance journal pin --since-mark item43
   python3 tools/acc.py --dir ~/lantern-acceptance flags
   python3 tools/acc.py --dir ~/lantern-acceptance saved-pins ZD222LMDFV 20e9318
   ```

   Go on only with `ZD222LMDFV: NO ATTEMPT IN FLIGHT` or `ZD222LMDFV: NO HAND-OFF SINCE THE
   MARK`; `ATTEMPT IN FLIGHT` or `UNKNOWN`: wait 60 s and read again (the stop rule ends the
   wait). When item 43 never ran, `journal pin` prints
   ``REFUSED: no mark 'item43': run `mark item43` first``: don't run that `mark` (no attempt
   can be in flight then); go on. Then ask him: "Should
   **Remember edge 50 pro's PIN** stay ticked? If you don't say, it goes back to how it was
   before this sheet (off)."
   - **Off (the default, as step 1 found it):** if `flags` shows `ZD222LMDFV …
     remember_pin=True`, he unticks the row in the tray; then read the three again. The Remember
     row is listed only while the Motorola is plugged in; if lanternd is down, start it first
     (`run -- systemctl --user start lanternd`) and let it settle (`phones` answers). If he
     keeps the Motorola out: he deletes `Lantern PIN for edge 50 pro` in KDE Wallet Manager now,
     and `saved-pins ZD222LMDFV` must then print `ZD222LMDFV: 0 saved`; record "row still
     ticked, nothing stored" and tell him to untick the row the next time he plugs the Motorola
     in, before he types a PIN into Lantern's dialog (a PIN typed with the row ticked is saved
     again). Otherwise expect `remember PIN switched in Lantern on=false` and (if step 5 saved
     one) `saved PIN: forgotten count=1`; `ZD222LMDFV: 0 saved`; `remember_pin=False`.
   - **On (his choice):** if the row is unticked, he ticks it; his next PIN typed in Lantern's
     dialog is saved (not now: nothing more is asked of him here). Expect `remember_pin=True`
     and `ZD222LMDFV: 1 saved` (step 5 ran) or `0 saved` (until he next types it). Record
     "Remember PIN on for the Motorola, by his choice". With the row kept, any lock during the
     restore makes an automatic attempt, so: run `journal pin --since-mark item43` again right
     before 9b and right before 9c's Quit (and before any other step of 9 that restarts, quits
     or disconnects), and go on only with `ZD222LMDFV: NO ATTEMPT IN FLIGHT` (or `NO HAND-OFF
     SINCE THE MARK`). After 9h (whose
     reconnect of a locked phone can start an attempt), run `journal pin --since-mark item43`
     once more and, only once it says `ZD222LMDFV: NO ATTEMPT IN FLIGHT` (or `NO HAND-OFF
     SINCE THE MARK`; on `ATTEMPT IN
     FLIGHT` or `UNKNOWN`: wait 60 s and read again), read `flags` and `saved-pins ZD222LMDFV`
     again and report those, not the reads above: if the count is now `0 saved` where it was
     `1 saved` (an attempt during the restore failed and Lantern forgot it), tell him so: he
     types it once more at the next unlock and it is saved again.
   - The Xiaomi's row is never ticked by this sheet: `20e9318: 0 saved`, its keys as step 1
     found them.
   - `pin_rejected` must be as step 1 found it. `pin_rejected=True` where step 1 found
     `False` is a delete still owed: tell him the one way it clears: with the row unticked and
     KDE Wallet open, the Motorola's next connection (or its next lock) retries the delete and
     clears the key once `saved PIN: forgotten` is logged. 9h reconnects it if step 1 found it
     live; otherwise it clears the next time he connects it. A count above 0 with the row
     unticked: the delete failed (wallet locked?); ask him to delete `Lantern PIN for edge 50
     pro` in KDE Wallet Manager, then `saved-pins` again.

   Then run the Plan 5 + 6 sheet's step 9 (9a–9j) as written; 9j also tells him which
   Remember rows are ticked and whether KDE Wallet holds a Lantern item.
   - **Sahaj:** answers the question; unticks (or ticks) the row; the 9c Quit. **PIN:** none
     (as in step 9).

**Check while you're there** (open facts; record each answer, or "unverified" with why):
- Whether `CreateItem` into the default collection (and `Item.Delete`) needs a prompt while the
  wallet is open (step 4 answers it: `saved PIN: not stored why=a wallet prompt is needed`, or
  a `saved PIN: forget failed why=a wallet prompt is needed` at the cleanup; Lantern fails safe
  either way).
- Whether ksecretd shows anything for `SearchItems`/`ReadAlias`/`Properties.Get` while the
  wallet is locked (Lantern never calls `Unlock`; finding out means locking his wallet, so it
  stays unverified unless he wants to try).
- Whether the wallet locks itself after idle, suspend or a locked screen on this PC (then the
  fallback notice shows; `journal pin` would show `saved PIN: not used why=wallet locked`). If
  it stays open while the screen is locked, a phone plugged into the locked PC with the row
  ticked is unlocked too.
- Whether ksecretd is up before lanternd's first connection at login (a `why=no secret
  service` or `why=timed out` right after login would say no).
- The helper attempt's duration against `ATTEMPT_LIMIT` (60 s): the time between `saved PIN:
  handed to the session` and its `unlock result` in `journal pin`; typically a few seconds, the
  worst case from the code about 50 s. An attempt over the limit only forgets the PIN (its late
  result is logged as `unlock result for no attempt`, and a PIN typed meanwhile is dropped
  unsaved). A reconnect mid-attempt ends it at once with `saved PIN: a new session before its
  result` (no `unlock result`).
- The first unlock after a phone reboot with the saved PIN (step 5).

### Plan 5 + Plan 6 device acceptance (pending)

Partly run (started 2026-11-22 in `~/lantern-acceptance`; what passed and what is still open:
"Where things stand" above; its results are in the Plan 6 ledger, not yet committed). Finish it
from its open steps, never re-running its step 1. Written as one desk session with Sahaj:
desktop unlocked, both phones plugged in, run from `.worktrees/plan6` (the Plan 6 build contains
Plan 5). It joins Plan 5's sheet (Task 6 Steps 2–8 of that plan, its steps kept as written where
nothing changed) with Plan 6's (Task 7). Every step gives its command, what to expect, whether
Sahaj has to act, whether a PIN can be asked, and what to do when it fails.

**The tool.** Every step runs `python3 tools/acc.py --dir ~/lantern-acceptance <subcommand>`
from the worktree's top directory (`python3 tools/acc.py --help` lists the subcommands; its
self-tests are `tools/test_acc.py`). `~/lantern-acceptance` is the backup directory: step 1
records his PC files, the unit's state and each phone's choice and settings there, once, and
every later step compares with it. It must stay outside the repository (the tool refuses a
directory inside it): the records name his keyboards and his notification listeners. Nothing
is carried in a shell variable from one command to the next.

**Rules for the whole session:**

- **One command per line, each on its own.** The agent's shell keeps no variable from one call
  to the next, and other tools' scratch `XDG_*`/`DBUS_*`/`LANTERN_*` exports can be left in it.
  The tool gives every process it starts a clean environment (his own `XDG_RUNTIME_DIR` and
  session bus, no scratch `XDG_*_HOME`, no `LANTERN_*` variable). A command that isn't the
  tool's own check (`systemctl`, the suite, `build.py`) runs through `python3 tools/acc.py
  --dir ~/lantern-acceptance run [--log <file>] -- <command>`, which starts it with that
  environment, prints its output, appends it to `<file>` in the backup directory when `--log`
  is given, and ends with `EXIT <code>`.
- **Every check prints a result word for both outcomes** (`RELEASED` / `NOT RELEASED`, `SAME` /
  `DIFFERENT`, `SETTLED` / `NOT SETTLED`, `AS FOUND` / `DIFFERENT`, …) and exits non-zero on the
  bad one. `UNKNOWN` means the fact couldn't be read (adb or lanternd didn't answer, the output
  was cut or couldn't be parsed); it is never a pass. `REFUSED` means a guard didn't hold and
  nothing was changed. Empty output is never a pass.
- **What the tool never does.** It never writes a phone setting while a session is live on
  that phone (a helper process or a session journal on the phone, or lanternd listing it
  `starting`, `ready`, `retrying`, `reconnecting` or `undoing`), and it checks that again right
  before each write. Every value it writes goes to the phone in one quoted `adb shell`
  argument (a keyboard list holds `;`, which the phone's shell would otherwise take as the end
  of the command) and is read back whole (`OK` or `MISMATCH`). It never writes back Lantern's
  keyboard. It never runs `lantern connect` for a phone that step 1 didn't find connected. Step
  1 records a phone only while lanternd and the phone agree on whether a session is live there,
  checked before and again after its reads (otherwise `NOT RELEASED`, nothing stored). It never
  prints a notification's title or text, never another app's package from the journal, never a
  keyboard id (`record`, `show` and `same3` print counts, `same`/`differs` and the record
  file's path) and never a listener list (only counts). Those values stay in the backup
  directory, which is his: never paste them into the ledger or a report.
- **`BAD ENV`.** The tool refuses to start (`BAD ENV`, exit 2, nothing run) when `HOME` isn't
  his own home, or a scratch, stub or fake directory comes before the system directories on
  `PATH` (its `adb` and `lantern` would be stand-ins). It names what to unset or remove; fix the
  shell (a leftover export of another tool) and run the command again. Never work around it.
- **Every failure is a word.** A failure the tool didn't foresee prints `UNKNOWN: <subcommand>
  stopped on an unexpected <error type>` (no value in it), never a traceback: show it to the
  controller.
- **Settle** after every lanternd restart (install, the end of each suite run, a step's own
  restart): `settle <serial> ready` for the phone the next step needs (or the state the step
  names). A run that pins `LANTERN_SERIAL` (Pass A, step 4, step 6) does not resume the other
  phone: under `LANTERN_SERIAL` lanternd clears every other phone's `live` flag 10 s after it
  starts (Plan 4b known minor), so afterwards that phone shows "<phone> is plugged in" and reads
  `waiting`; waiting longer never makes it `ready`. When the next step needs it, `connect
  <serial>` (that notice is expected).
- **The approval gate.** A `systemctl --user` command (start, stop, restart, set-environment,
  unset-environment, disable), also inside `run --`, can be held for Sahaj's approval. Then
  wait for him to approve that command; never work around it (no `kill`, no other route to the
  same effect). Nothing else in that step runs until `unit` shows the expected state (`SAME:
  lanternd active` or `inactive`, as the step says).
- **Re-running one item alone** right after another run can fail in its own setup with
  "<serial> released: not within 20 s" before it needs him (the suite's settle race, not a
  product failure). Settle the way the preflight wants first, run the item, then put it back:

  ```sh
  python3 tools/acc.py --dir ~/lantern-acceptance run -- systemctl --user set-environment LANTERN_SERIAL=20e9318
  python3 tools/acc.py --dir ~/lantern-acceptance run -- systemctl --user restart lanternd
  python3 tools/acc.py --dir ~/lantern-acceptance settle 20e9318 ready
  ```

  (run the item), then:

  ```sh
  python3 tools/acc.py --dir ~/lantern-acceptance run -- systemctl --user unset-environment LANTERN_SERIAL
  python3 tools/acc.py --dir ~/lantern-acceptance run -- systemctl --user restart lanternd
  python3 tools/acc.py --dir ~/lantern-acceptance settle 20e9318 ready
  ```

  For a Motorola item use `ZD222LMDFV` in all three places.
- **Stopping a suite run** (only when a step says so, or a run hangs):

  ```sh
  kill $(pgrep -f '^python3 (-u )?tools/device_test[.]py')
  ```

  sends SIGTERM to the suite's own process only. The pattern is anchored at the start of the
  command line, so it doesn't match the `acc.py run` wrapper (its command line starts with
  `python3 tools/acc.py`): the wrapper keeps copying the suite's output into its `--log` file
  to the end of the suite's cleanup, then prints `EXIT <code>`. The suite holds SIGTERM and
  SIGHUP while one of its cleanup blocks runs and acts on them when that block has finished
  (inside its final cleanup it drops them), so a kill can take as long as the cleanup step that
  is running (a lanternd restart and settle can take a minute or more). Wait until

  ```sh
  pgrep -af '^python3 (-u )?tools/device_test[.]py' || echo 'NO SUITE RUNNING'
  ```

  prints `NO SUITE RUNNING` and the log ends with the wrapper's `EXIT` line. Never use Ctrl-C:
  SIGINT is not held and can cut a cleanup short. Afterwards run `env` (step 9a) and `phones`.
- Cable pulls are asked one at a time, one per message, never "pull twice". Never use `adb
  reconnect` (it once left the Xiaomi in a USB mode without adb until a real replug).
- `--only` runs items in item order, whatever order they are listed in. `--pair` items need
  `--manual`, because the Motorola (PIN phone) takes part.
- A click step says "click now, leave the cable alone".
- Pass A needs no one at the desk, but the desktop must stay unlocked. Step 7 is passive. Item 42
  (step 6) needs Sahaj at the desk until it ends: both of its clicks are his.
- Never a real app's notification: every test notification is a synthetic `Lantern test …` one.
  Never record titles or texts of real notifications, or the names or packages of his apps,
  anywhere in this repository: listener lists, keyboard ids and journal lines that name his apps
  stay in the backup directory.
- **PINs.** The Xiaomi has a swipe lock and never asks. The Motorola shows "Unlock your edge 50
  pro" whenever it connects while locked. Sahaj types its PIN only where a step says it is
  needed; everywhere else he may ignore the prompt. Every wrong PIN counts toward the
  Motorola's lockout (too many lock it for a while), and a mistype counts like any wrong PIN. If
  the result can't be read, Lantern says "Couldn't unlock" instead of "wrong PIN": check the
  phone before he tries again.

**How each phone's on/off choice moves** (read from the code at `7b222d3`; the lines cited are
unchanged at `25a1ee6`; step 9 relies on it):

| What | `live` flag | `off` flag | Sessions |
|---|---|---|---|
| `lantern connect <serial>` (or its tray row) | set once the session is ready (`daemon/mod.rs:1025`) | cleared (`:1219`) | starts |
| `lantern disconnect <serial>` (or unchecking its row) | cleared (`:1269`) | set (`:1268`) | that phone's ends |
| Remove / `lantern undo-setup` | cleared (`:1316`) | set (`:1315`) | that phone's ends |
| Tray **Quit Lantern** (`tray/mod.rs:340` → `Command::Quit`) | cleared on every phone lanternd is serving or starting (`:832-835`, `:1159-1166`) | kept | all end through `close_all` (`:239-253`: bye, each helper restores its phone); lanternd exits 0 and systemd doesn't restart it (`Restart=on-failure` in `packaging/lanternd.service`) |
| `systemctl --user stop lanternd` (SIGTERM) | kept (`:829` only ends the loop; `clear_live` stays false) | kept | all end the same way |
| A connected phone unplugged for longer than the unplug grace (10 s) | cleared (`:952-956`) | kept | its session ended at the unplug |
| `systemctl --user restart lanternd`, or a start | the stop keeps them; at the start each plugged phone gets `on_plug` (`phones.rs:52-75`, `mod.rs:899-921`): `live` → it connects; otherwise, with autoconnect off (his setting), "<phone> is plugged in" and it waits, **also when it is `off`** (it stays off until he clicks Connect); 10 s after the start (once adb's first device list is in) a phone that isn't plugged in, or isn't `LANTERN_SERIAL`'s, loses `live` (`mod.rs:1000-1013`) | kept | the `live` phones start |

So `lantern connect` is the one command that clears `off`, and it sets `live`; a phone gets
back to **waiting** (neither flag) only when something then clears `live` without setting `off`:
Quit, or a cable pull longer than the grace. Step 9 uses Quit (no cable pull), and never
connects a phone that step 1 didn't find connected: a phone found waiting that ends switched
off stays off, and the tool prints the one action that gets it back.

1. **Before installing** (nothing on the phones or in Lantern is changed in this step).
   - Check that no other project is using the phones: `ps -eo pid,lstart,args | grep -E
     'gradle|cargo'`, and foreign debug packages with `adb -s 20e9318 shell pm list packages`
     and `adb -s ZD222LMDFV shell pm list packages`. If one is, wait.
   - Record the start time, back up his PC files, and record lanternd's unit:

     ```sh
     python3 tools/acc.py --dir ~/lantern-acceptance record-pc
     ```

     It prints `RECORDED: start time …; lanternd active, Start at login enabled; PC files
     backed up in …/before.tgz` (launcher files, menus, Lantern state and settings, the suite's
     state, Plasma's panel config; a missing path is listed as `absent`), then the suite's state
     file: `NO SUITE STATE FILE` is expected; `SUITE STATE FILE PRESENT …` holds originals an
     earlier run recorded before its first grant, which `--restore-permissions` uses in step 9f:
     keep it and write down its entries. Last it must print `NO LANTERN_ VARIABLES`; `SET:
     LANTERN_SERIAL=…` is a leftover of an earlier run: ask Sahaj before going on. Run again, it
     prints `REFUSED: step 1 was recorded already (…, started <time>)` and overwrites nothing.
     If it refuses on this session's **first** run, the directory holds an earlier attempt's
     backup, whose restore targets and choices are that attempt's: show the start time it
     printed to the controller, and move the directory aside (`mv ~/lantern-acceptance
     ~/lantern-acceptance.old`) only with Sahaj's OK, then run `record-pc` again. Never restore
     from an earlier attempt's records.
   - **Each phone's on/off choice, his phone settings, his listener list and
     `POST_NOTIFICATIONS`**, once per phone:

     ```sh
     python3 tools/acc.py --dir ~/lantern-acceptance record 20e9318
     python3 tools/acc.py --dir ~/lantern-acceptance record ZD222LMDFV
     ```

     Each writes `<serial>.json` in the backup directory and prints `RECORDED` with:
     - **choice**, one of four:
       - **live**: lanternd lists it `ready`, or the record has `live: true`. It reconnects by
         itself after a restart or a replug.
       - **off** (switched off): the record has `off: true`.
       - **waiting**: neither: plugged in, not connected, asked about on plug-in.
       - **unplugged**: not on adb. Its flags are kept as found; ask Sahaj to plug it in (one
         step), then run the same `record` again, which adds the phone's values and keeps the
         choice `unplugged` (until then it prints `NOT ATTACHED`). If he doesn't want it in the
         session, leave it unplugged: its steps are skipped and recorded as not run (the
         Motorola: 3a, 3d, 3e, 4 and the Motorola lines of 9; the Xiaomi: Pass A and steps
         3c–3f, 5, 6 and 8 need it, so ask the controller whether to hold the session at all),
         and its restore is a no-op: `same3`, `put-back`, `listeners` and `post` print
         `REFUSED: … no phone values from step 1 (it stayed unplugged) …`, 9b and 9h keep its
         flags as found, and 9c's `wait-down` and 9f name only the plugged phone.
     - **His three settings (the restore targets).** With no session on the phone they are
       read live. With a session live, or a dead one's journal left, the live values of
       journaled settings are Lantern's (stay-awake `7`, keyboard
       `dev.lantern.companion/.LanternIme`), so each comes from the `orig` of its entry in
       `/data/local/tmp/lantern-session.json` (`null` = the key was absent); a setting with no
       entry was not changed by that session and is read live. `source:` says which.
     - **The Motorola's leftover:** if his enabled-keyboards list holds
       `dev.lantern.companion/.LanternIme`, it prints `leftover Lantern keyboard: yes` and
       records his list *without* that entry (every other entry as it was, in order); if his
       default keyboard is Lantern's, his keyboard is the first entry of the cleaned list.
       Lantern's keyboard is never a restore target. Don't clear the leftover now: step 3a must
       heal it.
     - His listener list (stored, printed as a count only) and the companion's
       `POST_NOTIFICATIONS` for user 0 (`granted`, `not granted`, or `absent` when the companion
       isn't installed).
     - Run again, it prints `REFUSED: … was recorded at step 1 …; not overwritten` and shows
       what step 1 recorded (`show <serial>` shows it too): counts and the record file's path,
       never the keyboard ids themselves.
     - `NOT RELEASED: …; nothing recorded`: lanternd and the phone don't agree yet on whether a
       session is live (lanternd lists it `starting`, `retrying`, `reconnecting` or `undoing`;
       or `ready` with no helper on the phone; or a helper runs while lanternd doesn't serve
       it), or that changed while `record` read the phone. Its live values may be Lantern's
       then, so nothing is stored. Read `phones`, wait a few seconds, run it again.
     - `UNKNOWN: <serial> is not on adb but lanternd lists it reconnecting …: run this again in
       15 s`: the phone dropped off adb inside the unplug grace. Run it again after 15 s; a
       phone that stays away is then recorded `unplugged`.
   - Each phone's own Do Not Disturb (read only):

     ```sh
     python3 tools/acc.py --dir ~/lantern-acceptance zen 20e9318
     python3 tools/acc.py --dir ~/lantern-acceptance zen ZD222LMDFV
     ```

     `DND OFF` is what the notification items need. `DND ON` (or `DND UNKNOWN`): ask Sahaj to
     switch Do Not Disturb off on that phone himself (the companion skips notifications Do Not
     Disturb holds back, so items 40–42 would fail for that reason, not a bug); the sheet never
     changes it.
   - Ask Sahaj whether a Lantern window is open that he is using (`phones` lists phones, not
     windows): `build.py install` restarts lanternd (those windows close) and re-enables Start
     at login. Ask him to switch the PC's Do Not
     Disturb off for the session (item 42 refuses with it on).
   - **Sahaj:** answers the windows question; switches Do Not Disturb off (PC, and a phone
     where it is on); plugs in a phone that `record` found `unplugged`, if he wants it in the
     session. **PIN:** none. **If
     it fails:** a missing path is fine (it shows as `absent`). `UNKNOWN` (adb failed, or a
     helper runs but its journal can't be read yet) records nothing: run it again after a few
     seconds; a phone it still can't reach: ask him to replug it (one step) and run it again.
2. **Install** the Plan 6 build:

   ```sh
   python3 tools/acc.py --dir ~/lantern-acceptance run --log install.log -- python3 tools/build.py install
   python3 tools/acc.py --dir ~/lantern-acceptance phones
   python3 tools/acc.py --dir ~/lantern-acceptance journal access
   ```

   - Expect: `EXIT 0`; lanternd restarts and starts a session for each phone that step 1 found
     **live**; a **waiting** phone shows "<phone> is plugged in" (autoconnect off) and waits; a
     **switched off** phone stays off, and with autoconnect off it also shows "<phone> is
     plugged in" (the start-up rule asks for every plugged phone that isn't live; nobody clicks
     Connect on it). Then settle each phone step 1 found **live** (one line per live phone;
     skip the others):

     ```sh
     python3 tools/acc.py --dir ~/lantern-acceptance settle 20e9318 ready
     python3 tools/acc.py --dir ~/lantern-acceptance settle ZD222LMDFV ready
     ```

   - `journal access` prints the journal's notification-access lines since step 1 (time,
     serial, which line; `NO ACCESS LINE` while there is none yet): `notification access
     granted` for each phone at its first session on this build. Each phone set up before this
     build gets "Lantern now shows your <name>'s notifications here" at that first session: the
     Xiaomi now if it was live, else in Pass A (3b); the Motorola now if it was live, else at
     3a's heal (if it had the leftover), else in Pass B (3d). Under the rule that the setting
     decides at every connection (R14), the notice shows again after every later confirmed
     grant on an already set-up phone: item 38's cleanup (3b and step 4); item 39 instead shows
     "Lantern set up your phone". Tell him these notices are expected.
   - **Sahaj:** nothing. **PIN:** if the Motorola was live, "Unlock your edge 50 pro" may show;
     nothing before 3d needs it unlocked, so he may ignore it. **If it fails:** a build error
     (`EXIT` not 0): stop and report (the old build keeps running). `phones` printing
     `LANTERND NOT ANSWERING`: read lanternd's warnings and errors since step 1 (each as time,
     level and message, with every app name and every app, user, title or text field masked;
     never a raw journal read, which would print his apps' packages), report, and don't run the
     suite:

     ```sh
     python3 tools/acc.py --dir ~/lantern-acceptance journal errors
     ```
3. **Plan 5's steps, as written** (its steps 2–8):
   - **3a. Motorola leftover heal evidence** (before Pass A/B), only if step 1 printed
     `leftover Lantern keyboard: yes` for the Motorola (`show ZD222LMDFV` shows it again).
     Connect it and read its new journal, then disconnect it and compare with step 1:

     ```sh
     python3 tools/acc.py --dir ~/lantern-acceptance connect ZD222LMDFV
     python3 tools/acc.py --dir ~/lantern-acceptance heal-check ZD222LMDFV
     python3 tools/acc.py --dir ~/lantern-acceptance disconnect ZD222LMDFV
     python3 tools/acc.py --dir ~/lantern-acceptance same3 ZD222LMDFV
     ```

     (`connect` on a phone that is already `ready` changes nothing.) Expect `SETTLED`, then
     `HEALED` (the session journal's originals of `enabled_input_methods` and
     `default_input_method` hold no `LanternIme`), then `SETTLED` (off) and `RELEASED`, then
     `SAME` (his list from step 1, without the leftover, and his keyboard). If step 1 printed
     `leftover Lantern keyboard: no`, record that and skip.
     - Expect, if the Motorola wasn't live at install: its grant and the one-time notice (its
       first connection on this build).
     - **Sahaj:** nothing. **PIN:** "Unlock your edge 50 pro" may show at the connect; the heal
       needs no unlock, so he may ignore it.
     - **If it fails:** `NOT HEALED`, or `same3` printing `DIFFERENT` with
       `enabled_input_methods: differs` (the tool prints no keyboard ids; the record file holds
       his list): stop, record it as a Plan 5 failure (the heal didn't work); then put his
       keyboards back so Pass B's baseline can pass:

       ```sh
       python3 tools/acc.py --dir ~/lantern-acceptance put-back ZD222LMDFV
       ```

       It refuses (`REFUSED`, nothing written) while a session can be live on the phone; else,
       when only Lantern's entry differs, it runs `ime disable dev.lantern.companion/.LanternIme`
       (his own keyboard stays default), reads the list back (`OK`) and must leave `same3` at
       `SAME`. Then go on. `NOT RELEASED` after 60 s at the disconnect: the restore hung; stop
       and report.
   - **3b. Pass A** (both phones attached, the preflight pins `LANTERN_SERIAL=20e9318`). The
     Xiaomi's Do Not Disturb must be off, and (added by Plan 8a's final fix wave) the suite's
     state file must read cleanly before its first notification item records a permission
     original there: `suite-state` prints `NONE` or `READS CLEANLY`; `UNREADABLE`: stop and show
     the controller (never edit or delete it; the items refuse to run with it). Then the run:

     ```sh
     python3 tools/acc.py --dir ~/lantern-acceptance zen 20e9318
     python3 tools/acc.py --dir ~/lantern-acceptance suite-state
     python3 tools/acc.py --dir ~/lantern-acceptance run --log passA.log -- python3 -u tools/device_test.py
     python3 tools/acc.py --dir ~/lantern-acceptance settle 20e9318 ready
     ```

     Run the suite line in the background (`terminal(background=true, notify=true)`) and read
     `~/lantern-acceptance/passA.log`. Expect every automatic item to pass, **27/27**: 1–7,
     9–13, 15–20, 22, 23, 34–38, 40 and 41. Item 35 shows `adb found … ~/.local/bin/adb` with
     PATH `/usr/bin:/bin`, 36 a cleaned journal over a pre-enabled Lantern keyboard, 37 the
     `keyboard: …` log lines. Item 38's cleanup grants the access again, so "Lantern now shows
     your Xiaomi 11T Pro's notifications here" appears on his desktop during the pass
     (expected). Items 40 and 41 pop `Lantern test …` notifications: he must not click them (a
     click makes those items fail); they close by themselves. Item 41 restarts lanternd with
     the click seam and puts it back. At the end the suite puts `LANTERN_SERIAL` back and
     restarts lanternd. The Motorola is not resumed (see Settle).
     - **Sahaj:** no input; keeps the desktop unlocked (items 20, 40 and 41) and leaves the
       `Lantern test …` popups alone. **PIN:** none (only the Xiaomi is served).
     - **If it fails:** re-run a failed item alone with `--only N` after settling (see
       "Re-running one item alone"). 40 or 41 failing with no popup: check both Do Not Disturbs.
       41 failing with `notif_open refused: caller uid` in logcat is the open fact about
       `getLaunchedFromUid()` (below), not a regression.
   - **3c. undo-setup's bounded `adb devices` against a killed adb server, once** (Plan 5 Task
     2 concern, R5). lanternd must be **running**: it is the guard. With both phones plugged in:

     ```sh
     python3 tools/acc.py --dir ~/lantern-acceptance undo-probe
     python3 tools/acc.py --dir ~/lantern-acceptance settle 20e9318 ready
     ```

     `undo-probe` refuses (`REFUSED`, nothing run) when a `LANTERN_` variable is set in the
     systemd user environment or lanternd doesn't answer; it checks that lanternd answers
     again right after `adb kill-server` and immediately before `lantern undo-setup` (no
     `--serial`). In `main.rs` the serial is resolved first, with the bounded (10 s) `adb
     devices`, and only then does `undo::run` call `check_daemon`, which refuses while lanternd
     answers on its socket, before any phone step. It prints undo-setup's output lines and
     `REFUSED AS EXPECTED after N s (exit 1, no phone step)` when undo-setup exits 1 within
     10 s with `several phones connected (…); pass --serial <serial>` (with one phone it would
     print `stop lanternd first (systemctl --user stop lanternd), or use "Remove Lantern from a
     phone…" in Lantern's tray menu` instead) and no `helper --forget:`, `notifications:` or
     `companion:` line. Note: `adb kill-server` drops both live sessions (their Cleanup
     restores the phones) and lanternd's own `track-devices` may restart the server first;
     either way the bounded call must return at once.
     - **Sahaj:** nothing. **PIN:** a live Motorola reconnecting after the kill may show
       "Unlock your edge 50 pro"; ignore it.
     - **If it fails:** `PHONE STEP RAN`: a phone step ran: stop, tell him which phone, check it
       (`adb -s <serial> shell pm list packages dev.lantern.companion`, and `same3 <serial>`
       once `released <serial>` prints `RELEASED`), and set it up again with `connect <serial>`
       only with his OK. `UNEXPECTED` after 10 s or more: the started server held the pipe: a
       bug.
   - **3d. Pass B** (two phones):

     ```sh
     python3 tools/acc.py --dir ~/lantern-acceptance run --log passB.log -- python3 -u tools/device_test.py --pair --manual --only 28 29 30 31
     python3 tools/acc.py --dir ~/lantern-acceptance settle 20e9318 ready
     ```

     (runs 28, 29, 30, 31 in that order; in the background, relaying each `>>>` prompt from
     `passB.log`). Expect 4/4 with no `ime disable` by hand; afterwards the Motorola's enabled
     keyboards have no `LanternIme`. Item 31 needs the cable out at least 15 s: ask for the one
     pull only when the suite prints its `>>>` prompt (one pull per message). The pass puts
     both phones' records back and leaves lanternd serving the Xiaomi.
     - **Sahaj:** types the Motorola's PIN when the suite asks him to unlock it (it waits for
       an unlocked phone), and pulls the Xiaomi's cable once for item 31 when asked.
     - **PIN:** yes, in Lantern's PIN dialog (or on the phone); a wrong one counts toward the
       lockout.
     - **If it fails:** `adb: device '<serial>' not found` in a cleanup: the other phone
       dropped off USB during his cable handling. Check `lsusb` (Motorola `22b8`), ask him to
       replug that phone (one step) and confirm it's unlocked, then re-run the four items
       together. A baseline failing with "Lantern keyboard is still selected or enabled … with
       no session" on the Motorola: `put-back ZD222LMDFV` as in 3a's "If it fails", then
       re-run.
   - **3e. Ctrl probe** (Motorola served, Windows App window open, remote Notepad focused with
     `start` typed). Pass B left only the Xiaomi served, so first:

     ```sh
     python3 tools/acc.py --dir ~/lantern-acceptance connect ZD222LMDFV
     ```

     Sahaj opens that window from the launcher. Then, each through `run` (so no stray export
     reaches the probe):

     ```sh
     python3 tools/acc.py --dir ~/lantern-acceptance run -- python3 tools/key_probe.py --serial ZD222LMDFV
     ```

     then `python3 tools/acc.py --dir ~/lantern-acceptance run -- python3 tools/key_probe.py
     --readout "<his line>"` (add the `--variants` the probe printed). Then Sahaj tries Ctrl+A,
     Ctrl+C and Ctrl+V in that Notepad by hand.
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
     it. Then run the gate on the rebased Plan 6 (`python3 tools/build.py all`, then in
     `host/`: `cargo test --workspace --offline`, `cargo clippy --workspace --offline
     --all-targets -- -D warnings`, `cargo fmt --check`) and record both branches' new commit
     ids in the ledger (the final review saw the old ones). Then, **before step 4**: rebuild
     and reinstall (the install line of step 2, then `settle 20e9318 ready`) and re-run
     `--only 12 13 40 41` through `run`. Record the verdict and the hand check in field finding
     3.
     - **Sahaj:** opens that window, focuses the remote Notepad, types `start`, reads the
       probe's line back, tries the three shortcuts.
     - **PIN:** "Unlock your edge 50 pro" shows at the connect if the phone is locked. He types
       the PIN if the work app needs the phone unlocked; a wrong one counts toward the lockout.
     - **If it fails:** the probe refuses without `--serial` or with the Motorola not served:
       connect it and re-run. A gate failure after the rebase: stop; don't reinstall.
   - **3f. Item 26** (Motorola unplugged, Xiaomi only). Ask him to unplug the Motorola (one
     step), then:

     ```sh
     python3 tools/acc.py --dir ~/lantern-acceptance attached ZD222LMDFV
     python3 tools/acc.py --dir ~/lantern-acceptance run --log item26.log -- python3 -u tools/device_test.py --manual --only 26
     ```

     `attached` must print `ZD222LMDFV NOT ATTACHED` (`ATTACHED`: wait and read again) before
     the run. Sahaj clicks **Connect** on "Connect your Xiaomi 11T Pro" at once and leaves the
     cable alone (if the popup has gone, it is in the notification history, the bell in the
     tray). Read `Connect clicked … open=` in the journal before calling a result a Lantern
     bug. Then ask him to plug the Motorola back in (one step), and:

     ```sh
     python3 tools/acc.py --dir ~/lantern-acceptance attached ZD222LMDFV
     python3 tools/acc.py --dir ~/lantern-acceptance settle 20e9318 ready
     ```

     (`ATTACHED`, `SETTLED`).
     - **Sahaj:** unplugs the Motorola, clicks Connect at once, plugs the Motorola back in.
       **PIN:** none (the Xiaomi).
     - **If it fails:** no `Connect clicked` in the journal means the click never reached
       Lantern: after two such misses stop retrying, record item 26 as untested by procedure,
       and ask him whether to retry later (the skill's rule). The item refuses while another
       phone is attached: the Motorola is still plugged in.
   - **3g. Items 35–38, 40 and 41** are part of Pass A; re-run any that fails alone with
     `--only` (after lanternd settled).
4. **Item 38 on the Motorola** (the Motorola plugged in, its leftover healed by 3a, else the
   item's baseline fails):

   ```sh
   python3 tools/acc.py --dir ~/lantern-acceptance run --log item38-moto.log -- env LANTERN_SERIAL=ZD222LMDFV python3 -u tools/device_test.py --only 38
   python3 tools/acc.py --dir ~/lantern-acceptance listeners ZD222LMDFV --want-companion
   ```

   The suite serves only the Motorola for the run (the Xiaomi's session ends and its Cleanup
   restores it), then puts `LANTERN_SERIAL` back and restarts lanternd. Its cleanup grants the
   access again, so "Lantern now shows your edge 50 pro's notifications here" appears on his
   desktop (expected). `listeners` must print `SAME PLUS COMPANION`: the step 1 list plus
   only the companion's entry (`dev.lantern.companion/dev.lantern.companion.Notifs`), every
   other entry byte-identical and in order. The Xiaomi is not resumed (a pinned run): it reads
   `waiting` with "Xiaomi 11T Pro is plugged in" (expected); step 5 connects it.
   - **Sahaj:** nothing. **PIN:** the item needs no unlock, and no step of it waits for one,
     but the item and its cleanup connect the Motorola several times (the preflight's restart,
     its Disconnect and Connect, the cleanup's Connect), so "Unlock your edge 50 pro" can show
     each time: he ignores those prompts. Typing the PIN there only risks a mistype, which
     counts toward the lockout.
   - **If it fails:** the baseline failing on the Lantern keyboard: `put-back ZD222LMDFV` as in
     3a. A setup failure before it touches anything: "Re-running one item alone". `listeners`
     printing `DIFFERENT`: stop and tell him (Lantern never writes that setting; only
     `allow_listener`/`disallow_listener`); it saved the list it read in the backup directory
     beside step 1's for a comparison by hand (never in a commit).
5. **Item 39 on the Xiaomi** (removes Lantern from the Xiaomi and sets it up again).
   - Before: check that nothing of his is pinned to a Xiaomi entry (counts only, no names):

     ```sh
     python3 tools/acc.py --dir ~/lantern-acceptance pins 20e9318
     ```

     `NOTHING PINNED (panel 0, favourites 0)`: go on. `PINNED (…)`: tell him a pin may
     disappear when the entries are rewritten, and run the item only if he agrees. `FAVOURITES
     UNREADABLE`: ask him to look at his Kickoff favourites instead. (It counts `p20e9318` in
     Plasma's applets config and in kactivitymanagerd's `ResourceLink` table, opened
     read-only.)
   - Ask him first: undo-setup uninstalls the companion (its stored data and the
     `POST_NOTIFICATIONS` the suite granted go with it), removes the Xiaomi's menu entries and
     leaves its record switched off until the item's own Connect sets the phone up again; the
     menu entries are then written again.
   - The Xiaomi must be served (after step 4 it waits):

     ```sh
     python3 tools/acc.py --dir ~/lantern-acceptance connect 20e9318
     python3 tools/acc.py --dir ~/lantern-acceptance run --log item39.log -- python3 -u tools/device_test.py --only 39
     python3 tools/acc.py --dir ~/lantern-acceptance listeners 20e9318 --want-companion
     python3 tools/acc.py --dir ~/lantern-acceptance settle 20e9318 ready
     ```

     The item refuses before any change unless `20e9318` is attached and, once lanternd has
     settled, served ready; it runs `lantern undo-setup --serial 20e9318` with lanternd
     stopped, after checking the phone is still attached. Expect `notifications: access
     removed` and `companion: uninstalled`, then "Lantern set up your phone" (which mentions
     notifications) on his desktop and the access granted again; `listeners` prints `SAME
     PLUS COMPANION`.
   - **Sahaj:** says yes (or no) before it runs. **PIN:** none (the Xiaomi).
   - **If it fails:** a refusal changed nothing. A failure after the undo-setup ran (companion
     uninstalled, record off): `adb -s 20e9318 shell pm list packages dev.lantern.companion`;
     `connect 20e9318` sets the phone up again (he already agreed to the re-setup).
6. **Item 42** (manual, desktop unlocked, Do Not Disturb off on the PC and on the Xiaomi; the
   item refuses a locked desktop or the PC's Do Not Disturb by itself):

   ```sh
   python3 tools/acc.py --dir ~/lantern-acceptance zen 20e9318
   python3 tools/acc.py --dir ~/lantern-acceptance run --log item42.log -- python3 -u tools/device_test.py --manual --only 42
   ```

   `zen` must print `20e9318 DND OFF`. Run the item in the background. Send him its steps
   in one message, in the item's own words (it prints them up front and again with `>>>` when
   the item starts):
   > 1. Leave every 'Lantern test …' popup of items 40 and 41 alone: they close by themselves
   >    (a click there makes those items fail).
   > 2. Only when item 42 prints '>>> Click the notification 'Lantern test 42 …' now', click
   >    that one notification once: in its popup or, if the popup has gone, in the
   >    notification history (bell in the tray).
   > 3. When it prints '>>> Let 'Lantern test 42 …' close by itself', wait until that popup has
   >    gone, then open the notification history (bell in the tray) and click it there.

   Step 1 doesn't apply when item 42 runs alone (no item 40 or 41 popups): tell him so. Then
   relay its two asks from `item42.log` as each appears (`<marker>` is the run's marker):
   `>>> Click the notification 'Lantern test 42 <marker>' now, once: in its popup or, if the
   popup has gone, in the notification history (bell in the tray). Leave the earlier 'Lantern
   test …' ones alone (waiting up to 3600 s).` and `>>> Let 'Lantern test 42 <marker>' close by
   itself, then click it in the notification history (bell in the tray) (waiting up to 600
   s).` The item ends on its observation of the second one (at most 10 minutes). Verify from
   the log, the journal and logcat (`notif=` lines; the item reads them):

   ```sh
   python3 tools/acc.py --dir ~/lantern-acceptance journal click
   ```

   It prints each `phone notification clicked` line since step 1 as time, serial, `token=`
   and whether the package is the companion's (another app's package is never printed).
   - Record: whether the click carried a token (`journal: click carried a token: …`), whether
     the window came to the front (`active window …`), A's close reasons, the expired popup's
     `NotificationClosed` reasons (`observation: B's close reasons …`), and whether the history
     click worked (`observation: B …`). Then apply the rule: if the history click didn't reach
     lanternd, Decision 8's "keep on 1/4" is harmless (a kept id costs one table entry); note
     it.
   - **Sahaj:** stays at the desk until the item ends; makes both clicks. **PIN:** none (the
     Xiaomi).
   - **If it fails:** item 42 A asserts that the companion's window becomes active after the
     click. A FAIL at "the active window …" can be an open fact, not a Lantern bug: Plasma may
     send no `ActivationToken` before `ActionInvoked`, and KWin's focus-stealing prevention then
     keeps the window back. Read `token=` from `journal click`: `token=false` with `notif=` in
     logcat records the fact; `token=true` and still not active is a finding. A refusal for
     the locked desktop or Do Not Disturb: fix that and re-run. No popup at all: check `zen
     20e9318`.
7. **Passive, no item:** if a work-profile app's notification arrives on the Motorola while it
   is connected during the session, the journal shows a `phone notification shown … user=10`
   line. Record only that such a line appeared and its time, never its package (it names his
   work app) and never its title or text. The tool prints the times only:

   ```sh
   python3 tools/acc.py --dir ~/lantern-acceptance journal user10
   ```

   Nothing is posted into user 10.
   - **Sahaj:** nothing. **PIN:** none. **If it fails:** `NO USER10 LINE` is "not observed",
     not a failure (it depends on his work apps posting while the Motorola is connected).
8. **Optional, only with Sahaj's explicit OK: notification access survives a phone reboot
   (Xiaomi only).** It checks that the listener entry and the record survive a reboot and the
   listener binds again; it does not test a fresh grant after a reboot (the list stays listed,
   so the access step does nothing). Without his OK, skip it and keep it under "Still
   unverified".

   ```sh
   python3 tools/acc.py --dir ~/lantern-acceptance disconnect 20e9318
   python3 tools/acc.py --dir ~/lantern-acceptance reboot 20e9318
   ```

   `reboot` refuses (`REFUSED`, no reboot) unless lanternd lists the phone `off` and the phone
   is released, checked right before `adb -s 20e9318 reboot`; then it waits for the phone to
   leave adb and come back with `sys.boot_completed` 1 (`BOOTED`, up to 3 minutes). Then:

   ```sh
   python3 tools/acc.py --dir ~/lantern-acceptance mark reboot
   python3 tools/acc.py --dir ~/lantern-acceptance connect 20e9318
   python3 tools/acc.py --dir ~/lantern-acceptance listeners 20e9318 --want-companion
   python3 tools/acc.py --dir ~/lantern-acceptance flags
   python3 tools/acc.py --dir ~/lantern-acceptance phones
   python3 tools/acc.py --dir ~/lantern-acceptance journal access --since-mark reboot
   ```

   - Expect: `SAME PLUS COMPANION`; the Xiaomi's record still has `notif_access=True`;
     `phones` shows its notifications `ready`; `journal access --since-mark reboot` shows no
     `notification access granted` line (`NO ACCESS LINE`, or only `already granted`).
   - **Sahaj:** gives the OK; nothing else. **PIN:** none (swipe lock). **If it fails:** `NOT
     BOOTED`: ask him to look at the phone (never `adb reconnect`). Once it is back on adb
     (`attached 20e9318` prints `ATTACHED`): if step 1 found the Xiaomi **live**, `connect
     20e9318` (the `disconnect` above switched it off); if step 1 found it waiting or off, leave
     it as it is (no `lantern connect` for a phone that wasn't live: 9b then prints `LEFT OFF`
     with the action for a waiting one, and 9j tells him). Notifications not `ready`: record the
     state and its reason; that is the finding.
9. **Restore.** Everything goes back to what step 1 recorded: his phone settings, his PC files,
   and each phone's on/off choice. The way back to each choice comes from the table above: the
   flags are set while lanternd runs (9b), Lantern is quit from the tray, which ends every
   session, clears `live` and keeps `off` (9c), the phones' settings are checked with no session
   left (9d–9g), and lanternd is started again with `lantern connect` only for the phones step 1
   found **live** (9h). Ask Sahaj first whether windows are open that he is using: 9c closes
   them.
   - **9a. No pin, no seam:**

     ```sh
     python3 tools/acc.py --dir ~/lantern-acceptance env
     ```

     must print `NO LANTERN_ VARIABLES`. `SET: …`: for each name it printed, `run --
     systemctl --user unset-environment <name>`, then `run -- systemctl --user restart
     lanternd`, then `env` again and settle. (Under `LANTERN_SERIAL` lanternd refuses the other
     phone's commands.)
   - **9b. Each phone's `off` flag as step 1 found it**, with lanternd running:

     ```sh
     python3 tools/acc.py --dir ~/lantern-acceptance restore-flags
     ```

     Per phone, by step 1's choice: **off** (or unplugged and off) → `lantern disconnect` if it
     isn't off, `SET OFF`; **live** → `lantern connect` if it reads off, `CONNECTED`; **waiting**
     (or unplugged and not off) that reads off now → `LEFT OFF` with the one action that gets it
     back (only Connect clears `off`, and the tool never connects a phone step 1 didn't find
     live); otherwise `AS RECORDED`. On the Motorola, a connect may show "Unlock your edge 50
     pro" (**PIN:** his choice; nothing here needs it).
   - **9c. Quit Lantern from the tray**, so no session is left on either phone and every `live`
     flag is cleared. Ask Sahaj, in one message: "Please click Lantern's phone icon in the
     system tray and choose **Quit Lantern** (the last row). Every Lantern window closes, the
     icon leaves the tray and Lantern's notices close; your phones put their own settings back
     by themselves. Nothing on the phones needs you." (No command reaches Quit: it is a tray
     row, `device-acceptance.md` §7.2 names no command for it, and a `systemctl --user stop`
     keeps `live`, so a phone that step 1 found waiting would reconnect at 9h.) When he says
     done:

     ```sh
     python3 tools/acc.py --dir ~/lantern-acceptance wait-down 20e9318 ZD222LMDFV
     python3 tools/acc.py --dir ~/lantern-acceptance flags
     ```

     Expect `DOWN AND RELEASED after N s`: lanternd's socket under `/run/user/<uid>` doesn't
     answer and no lanternd process of his runs (the two facts `--restore-permissions` checks in
     9f), and both phones have no helper and no journal (their helpers restored them). `flags`
     shows `live=False` on every record and `off` as 9b left it.
     - **If he can't reach the tray** (no icon, the menu doesn't open):

       ```sh
       python3 tools/acc.py --dir ~/lantern-acceptance prepare-stop
       python3 tools/acc.py --dir ~/lantern-acceptance run -- systemctl --user stop lanternd
       python3 tools/acc.py --dir ~/lantern-acceptance wait-down 20e9318 ZD222LMDFV
       ```

       A stop keeps `live`, so `prepare-stop` first disconnects each phone that step 1 didn't
       find live but that has `live` now (`DISCONNECTED`, with the action back): it ends
       switched off, the less-connected state; tell him in 9j. The approval gate rule applies to
       the stop.
     - **If it fails:** `NOT DOWN AND RELEASED after 60 s` with lanternd `UP`: the Quit didn't
       arrive; ask him to try once more. With a phone `NOT RELEASED`: record what it listed
       (`left: <pid> …` is a helper still running; `/data/local/tmp/lantern-session.json` alone
       is the journal left without a helper) and tell him that phone may still have Lantern's
       keyboard selected and stay-awake on. While the journal is there, `put-back` refuses and
       9f must not run on that phone. The way back, then repeat 9c's `wait-down`:
       - **A helper listed:** its restore is still running or hung. Run `wait-released <serial>
         --secs 120`; `RELEASED` → repeat `wait-down` and go on with 9d. Still `NOT RELEASED`:
         treat it as the journal case below once `left:` lists the journal alone, else stop and
         report.
       - **The journal alone:** only a session's helper restores from it (when it ends).
         Start lanternd (`run -- systemctl --user start lanternd`), then `connect <serial>`:
         without asking if step 1 found that phone **live**, otherwise only with Sahaj's OK (a
         test-step connect; the Quit clears `live` again). Then repeat from 9b (its `off` as
         found), ask him for the Quit again (9c) and run `wait-down`. Without his OK: leave it,
         record it, and tell him in 9j that the next time that phone connects Lantern puts his
         settings back from that journal when the session ends.
   - **9d. His settings, now, before anything reconnects:**

     ```sh
     python3 tools/acc.py --dir ~/lantern-acceptance same3 20e9318
     python3 tools/acc.py --dir ~/lantern-acceptance same3 ZD222LMDFV
     ```

     Each must print `SAME` (the Motorola's list without the leftover, never with it). A
     `DIFFERENT` setting is a Lantern defect: record it, then put his values back on that
     phone:

     ```sh
     python3 tools/acc.py --dir ~/lantern-acceptance put-back ZD222LMDFV
     ```

     (or `20e9318`). It writes only the settings that differ, the enabled keyboards first, then
     the keyboard, then stay-awake, each to his step 1 value (`null` is deleted), each in one
     quoted `adb shell` argument, each right after checking again that no session can be live
     there, each read back whole (`OK` / `MISMATCH`); it refuses a recorded value that holds
     Lantern's keyboard. A `MISMATCH`, or `same3` still `DIFFERENT`: stop and tell him what
     differs.
   - **9e. Listener lists:**

     ```sh
     python3 tools/acc.py --dir ~/lantern-acceptance listeners 20e9318 --want-companion
     python3 tools/acc.py --dir ~/lantern-acceptance listeners ZD222LMDFV --want-companion
     ```

     Each prints `SAME PLUS COMPANION`: its step 1 list plus exactly the companion's entry (the
     setting is on and both phones connected on this build), every other entry byte-identical
     and in order. `DIFFERENT`: stop and tell him (Lantern only ever adds or removes its own
     entry).
   - **9f. `POST_NOTIFICATIONS` as found** (lanternd is down, so no session can start while the
     revoke kills the companion):

     ```sh
     python3 tools/acc.py --dir ~/lantern-acceptance pid 20e9318
     python3 tools/acc.py --dir ~/lantern-acceptance run -- python3 tools/device_test.py --restore-permissions
     python3 tools/acc.py --dir ~/lantern-acceptance pid 20e9318
     ```

     (The two `pid` lines, `COMPANION RUNNING pid N` or `COMPANION NOT RUNNING`, show whether
     the revoke kills the companion: an open fact.) It reads the suite's state file and, on
     each recorded phone that is attached, revokes the permission where it was not granted
     before the suite, then clears that entry, but only while lanternd will not start a session
     there: lanternd **not running**, which it judges from two facts that must both hold (the
     socket under `/run/user/<uid>` does not answer, and no `lantern daemon` process of this
     user exists), or lanternd listing the phone `off`. It checks again right before each
     revoke. Only the Xiaomi has an entry (items 40–42 ran on it), unless step 1 found an older
     state file. Expected output (the first line shows the file's absolute path):

     ```
     suite state file: <home>/.local/state/lantern-device-test/state.json
     POST_NOTIFICATIONS originals recorded: 1
       20e9318: not granted before the suite
     20e9318: android.permission.POST_NOTIFICATIONS revoked (not granted before)
     entries left: 0
     EXIT 0: python3 tools/device_test.py --restore-permissions
     ```

     (`20e9318: granted before; left granted` instead, if it was granted before; with no state
     file at all only `POST_NOTIFICATIONS originals recorded: 0` and `EXIT 0`.) Other lines,
     each with `EXIT 1` and nothing touched on that phone:
     - `<serial>: REFUSED: lanternd reports it <state> (a revoke kills the companion);
       disconnect it in the tray first. Nothing touched.`, or `<serial>: SKIPPED: lanternd now
       reports it <state>; nothing touched, entry kept`: lanternd runs again (`down` prints
       `UP`). Find out why (a start at login, someone started it), redo 9c, run it again.
     - `<serial>: REFUSED: cannot tell whether lanternd may start a session on it: unreadable
       (its socket under /run/user/<uid> does not answer, but lanternd runs: pid <n>) (a revoke
       kills the companion). Nothing touched.`: lanternd is still exiting; run `wait-down
       20e9318 ZD222LMDFV` again, then this. Any other `unreadable (…)`: show it to the
       controller.
     - ``<serial>: REFUSED: lanternd is running and does not list this phone (it serves other
       phones only), so it can't be disconnected there; stop lanternd (`systemctl --user stop
       lanternd`) and run this again. Nothing touched.``: lanternd runs under `LANTERN_SERIAL`;
       redo 9a and 9c instead of that stop.
     - `<serial>: not attached; entry kept`: ask him to replug that phone, then run it again.
     - `<serial>: revoke failed: …; entry kept`: read `post <serial>` (9g) and show it to the
       controller.
     - `cannot use the suite state file: <why>; nothing touched` or `adb devices failed: …;
       nothing touched`: don't edit the file by hand; show it to the controller and ask him.

     Item 39's uninstall already dropped the Xiaomi's grant; item 42 granted it again.
   - **9g. Read it back, and his PC settings file:**

     ```sh
     python3 tools/acc.py --dir ~/lantern-acceptance post 20e9318
     python3 tools/acc.py --dir ~/lantern-acceptance post ZD222LMDFV
     python3 tools/acc.py --dir ~/lantern-acceptance toml
     ```

     Each `post` prints `SAME` (user 0's `granted` as step 1 found it; a companion that was
     absent at step 1 counts as `not granted`). `DIFFERENT`: tell him. `toml` must print `SAME`
     (items 17, 18, 24, 25, 38 and 40 edit `settings.toml` and put it back). `DIFFERENT`:
     `toml --put-back` puts the backup's copy back (or removes the file when it was absent at
     step 1) and reads it back (`OK`); tell him.
   - **9h. Start lanternd again** if step 1 found it `active` (`show` and `unit` say so):

     ```sh
     python3 tools/acc.py --dir ~/lantern-acceptance run -- systemctl --user start lanternd
     python3 tools/acc.py --dir ~/lantern-acceptance reconnect
     ```

     `reconnect` lets each plugged phone settle in what its flags give (after the Quit no phone
     is `live`, so none connects by itself: `WAITING` or `OFF`), then runs `lantern connect`
     **only for each phone step 1 found live** (`CONNECTED`). A phone step 1 didn't find live
     that connects by itself is disconnected (`DISCONNECTED`, less connected, with the action
     back). A waiting phone shows "<phone> is plugged in" (expected); so does a switched-off
     phone (the start-up rule asks for every plugged phone that isn't live; nobody clicks
     Connect). On the Motorola, "Unlock your edge 50 pro" may show (**PIN:** his choice;
     nothing here needs it). A live phone's listener list stays as in 9e (the access step finds
     it listed; nothing changes).
     - If step 1 found lanternd **not running**: when step 1 found no phone live, leave it
       stopped. Otherwise run the two lines above (the live phones' records get `live: true` at
       ready), then `run -- systemctl --user stop lanternd` (a stop keeps `live`) and
       `wait-down 20e9318 ZD222LMDFV`.
   - **9i. Start at login as recorded, and the check:** if step 1 recorded Start at login
     `disabled` (`build.py install` enabled it), `run -- systemctl --user disable lanternd` (it
     won't start at his next login) and tell him. Then:

     ```sh
     python3 tools/acc.py --dir ~/lantern-acceptance choices
     python3 tools/acc.py --dir ~/lantern-acceptance unit
     ```

     `choices` prints `AS FOUND` per phone: live phones `ready` with `live=True off=False`,
     waiting phones `waiting` with both false, switched-off phones `off` with `off=True`, a
     phone that step 1 found unplugged with its `off` as found and `live=False` (its state is
     whatever its flags give now). When lanternd was left stopped (not running at step 1) it
     compares the flags only. A phone that isn't as found prints `DIFFERENT` and the one action
     that gets it back (for a waiting phone left switched off: `LESS CONNECTED`, "check its row
     in Lantern's tray, or `lantern connect <serial>`; it then asks on plug-in again once it has
     been unplugged for more than 10 s"). `unit` prints `SAME` for lanternd running and for
     Start at login.
   - **9j. Tell him:** which phone is connected; a phone left switched off that was waiting
     (`LEFT OFF`, `DISCONNECTED` or `LESS CONNECTED` above), and the one action that gets it
     back as the tool printed it; a phone that was unplugged when the session started may be
     unplugged again (its flags are as found); that Lantern now shows his phones' notifications
     (the tray row "Show phone notifications" switches it off); Start at login as he had it.
     The backup directory `~/lantern-acceptance` names his apps: delete it once the merge is
     done, but not before the Plan 7 sheet's step 7 has finished (it uses the same records),
     or keep it outside any repository.
   - **Sahaj:** answers the windows question; clicks Quit in 9c; nothing else unless a hand
     restore or a replug is needed. **PIN:** only at a Motorola connect (9b, 9h), optional.
     **If it fails:** each sub-step says what to do; anything left changed is told to him in
     9j, with what still differs.

**Check while you're there** (open facts; record each answer, or "unverified" with why):
- Whether Plasma sends `ActivationToken` for a default-action click before `ActionInvoked`
  (item 42's `token=` from `journal click`), and whether the window then comes to the front
  (item 42 A fails if it doesn't; see step 6).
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
- Whether revoking `POST_NOTIFICATIONS` kills the companion on these phones (step 9f, with
  lanternd quit: the companion's pid before and after).
- The Motorola's one-time-code redaction, and whether Android 17's
  `redact_otp_from_untrusted_listeners` affects the Xiaomi (only if a real code arrives; record
  "redacted or not", never the code).
- Whether notification access survives a phone reboot (step 8, optional).
- The final fix wave's device checks, which have no item of their own (each is host-tested;
  record what the run shows, or "not observed"):
  - F2 (a listener that loses its connection reports not ready): no item unbinds the listener
    during a session. After every connection of the run (install, 3a, Pass A, steps 4, 5 and
    8), `phones` must show that phone's notifications `ready` 30 s after the connection (the
    listener may not have bound yet right after `settle`); `unavailable (notification access not
    granted)` still shown then while `listeners <serial> --want-companion` prints `SAME PLUS
    COMPANION` is the finding.
  - F3 (`NotifOpen` refuses display 0): items 41 and 42 open through the trampoline on a
    Lantern window's display and pass only if that refusal leaves a window's display alone; no
    item sends `notif_open` for display 0 (`NotifRulesTest.openRefusesThePhonesOwnDisplay`).
  - M1 (a dismissal racing an update keeps the re-shown popup): no item races the two; item
    42 B's expired popup clicked in the history (its `observation: B …` line and `journal
    click`) shows a kept id still works after a close.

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
  `menu.json` `{"primary":"ZD222LMDFV","version":2}`; the pinned launcher of a work-profile app
  (`lantern.<pkg>-u10.desktop`) unchanged; 18 `…-p20e9318.desktop` entries; no
  `X-Lantern-Serials=` left; `dev.lantern.Lantern.desktop` byte-identical. The pre-migration
  menu was backed up outside the repository first.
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
- **All of Plan 8b on a device** (pending acceptance above): host-tested against a fake helper,
  a fake prompt side and a fake MCP client only. Open until the run: that the shell-uid helper's
  `getPrimaryClip()` returns the clip at any moment, not only inside a change callback (item 51);
  that `KEYCODE_PASTE` pastes into the test screen's field (item 51; if it does not, the item's
  step 3 is dropped and step 2 stands alone); how long `dumpsys trust` takes on the Motorola
  while it sleeps (inside `LOCK_LIMIT` or not: item 54 step 3); whether Plasma shows Lantern's
  unlock notice at all while the PC is locked (it is in the history after he unlocks; the sheet
  doesn't lock the PC); the saved-PIN path through an agent on a real phone (B4, only when his
  Remember row is on); and whether the phone's focused display is his window's after an agent's
  `open_notification` on an open window (item 52; the focus-back may precede the companion's
  open landing); what an `open_notification` on an already open window of a locked phone does
  (the agent is answered `opened` with no lock check); whether a clip of a few hundred KB
  answers `clip_unavailable` (Android's 1 MB binder limit) rather than `too_large` or reading back
  whole (B2's large-clip observation). Not checked on a device, by design: an `unlock_phone` at
  the moment he unlocks (m-PC1, host-tested only; a forced race could type his PIN into the app
  in front).
- **Lantern's KWin script on his desktop** (fix round 2 for item 48): host-tested against a fake
  KWin on a private bus and under node with a fake `workspace`; a throwaway copy of the same
  mechanism kept a test window from taking focus in the live KWin, but that run was on a locked
  screen, so item 48's re-run on the unlocked desktop is the proof.
- **All of Plan 8a on a device** (pending acceptance above): agents are host-tested only against
  a fake helper and a fake MCP client. The open facts the run sheet records: whether the
  helper's stop of a refused UiAutomation's own thread works on these phones, so no thread is
  left per refused connect (R1b's two batches; the reflection is best effort, and the 1 s
  in-use cool-down bounds a leak to one thread a second otherwise); whether the UiAutomation is
  released after a failed connect (R1b); whether the rotation keys stay as he had them after
  Lantern's reads (R1, R10, items 44–49; not run: his rotation lock on while an app turns the
  phone's own screen, which would itself leave his setting changed); whether a work-profile app's tree comes through and
  whether Intune reacts (R2); whether his enabled accessibility services stay bound while a tree
  is read, and whether `dumpsys accessibility` has the layout `acc.py a11y` counts (R1, R3);
  whether a tap by element lands after a real resize (R5; the `stale_tree` refusal is
  host-tested only, `tests/mcp.rs` `end_to_end_tree_tap_by_element`); whether his typing in one
  window survives an agent tap in another (R6) and an agent action his typing stopped (R6c);
  whether a mouse button he holds still keeps the phone busy (R6d); whether his input lifts an
  agent's touch on a real phone (R6b; a pressed key's release is host-tested only); whether his
  mouse hovering over a window cancels an agent's long press or swipe (not run; hurts only the
  agent); whether a 4K busy screenshot passes the 5 s limit (not run; `timeout` either way);
  whether an agent's window comes
  up, decodes and takes input while the PC is locked (R7, decides Plan 8c); taps on a dialog not
  at 0,0 (R8); where HOME would land on a Lantern display (R9, not tried unless he asks); and the
  helper's real read time against `TREE_LIMIT` on a large tree.
- **All of Plan 7 on a device and a real wallet** (pending acceptance above): the saved PIN is
  host-tested only, against a fake Secret Service on a private bus. The open facts the run sheet
  records: whether `CreateItem` into the default collection (and `Item.Delete`) needs a prompt
  while the wallet is open (item 43 answers it; Lantern fails safe either way: nothing saved,
  the normal notice); whether ksecretd shows anything for
  `SearchItems`/`ReadAlias`/`Properties.Get` while the wallet is locked (Lantern reads `Locked`
  first and never calls `Unlock`; finding out means locking his wallet, so it stays unverified
  unless he wants to try); whether the wallet locks itself after idle, suspend or a locked
  screen on this PC (then the fallback notice shows; if it stays open, a phone plugged into the
  locked PC with the row ticked is unlocked too); whether ksecretd is up before lanternd's first
  connection at login; the helper attempt's duration against `ATTEMPT_LIMIT` (60 s): typically a
  few seconds, but from the code the worst case is about 50 s (`Unlocker.unlock`: a lock read,
  the focus dump and a second lock read, each `dumpsys` bounded at 3 s, plus 1.5 s of waits,
  then 12 polls of 250 ms each with a read of up to 3 s); an attempt over the limit only forgets
  the PIN, and its late result is logged and otherwise ignored, except that it drops a typed PIN
  still awaiting its own result (Decision 15); and the first unlock after a phone reboot with
  the saved PIN (run sheet step 5, optional). `acc.py saved-pins`, item 43 and lanternd all
  resolve the collection through `ReadAlias("default")` and read its `Locked` property; since
  A20 lanternd searches only that collection (`acc.py saved-pins` and item 43's own count still use the
  service-wide `SearchItems`; his PC has one wallet collection today, read 2026-11-23, so A20
  changes nothing visible for him and the counts agree; with several wallets a Lantern item in
  another one would be counted, which stops the sheet's `0 saved` checks and fails item 43 at
  "exactly one after the save": the safe direction, at the cost of a re-run). The real service
  answers the default collection's own `SearchItems` (read-only check on his PC, 2026-11-23:
  no Lantern item, no dialog); the real save and delete are still item 43's to show.
- **What `journal pin` assumes about his real journal** (the run sheet's step 4 read after item
  43 shows each: lanternd's stop and start lines and the hand-offs must appear there): JSON
  entries with `_CMDLINE`, `_COMM=systemd` on systemd's own lines and its `Started`/`Stopped
  lanternd.service - …` wording, a new `_SYSTEMD_INVOCATION_ID` per lanternd start, and
  `MESSAGE` as a byte array when it holds ANSI colour codes. Verified (2026-11-23, read-only):
  of the unit's last 20000 entries, 25 carry the command line `lantern open` with 4 pids of
  their own (transport `stdout`), and adb children carry their own command lines too, so the
  windows lanternd opens are told apart from the daemon by command line. Also unverified:
  `saved-pins`' reading of busctl's wording for "no secret service" (step 1 shows the open case
  only).
- **Checks only his real PC, wallet and phone can show** (from the final review; the run sheet
  step that shows each, or "not run" when none does): a closed wallet gives the plain notice
  within about 10 s and `saved PIN: not used why=wallet locked`, a PIN typed then is `not
  stored`, and the next lock with the wallet open unlocks by itself (not run by default: it
  means closing his wallet); ksecretd not running: no KDE Wallet window and no ksecretd started
  by lanternd (not run: it means quitting ksecretd); the real `plain` secret comes back as
  exactly the digits (step 4: item 43's automatic unlocks pass; a value that isn't the digits
  would be deleted and its unlock fail); `CreateItem` and `Delete` without a prompt on the open
  wallet (step 4); a suspend during an attempt credits its result or forgets it as maybe typed,
  never a second attempt (not run); KDE Wallet's own auto-close settings (the sheet's "Check
  while you're there": whether the wallet locks itself); the unit's `LimitCORE` (DAY-3; a read,
  not run); logout with lanternd running stops it within 90 s (not run); the journal volume of
  one automatic lock and unlock, about 7 lanternd info lines (not run: `journal pin` shows only
  the saved-PIN lines); a real attempt's duration against the 60 s limit (steps 4 and 5: `handed
  to the session` to `unlock result`); two PIN phones locking together (needs a second PIN
  phone: unverifiable on his desk); whether `Locked` reads true on a closed wallet without a
  dialog (not run).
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
  whether access survives a phone reboot (run sheet step 8, optional); a fresh grant after a
  reboot and a reboot mid-session are not in the sheet.
- **Plan 4c on a device:** its acceptance passed 33/34 (above). Still open from it: item 26
  (Connect on "Connect your …" opening the app; run sheet step 3f) and the hand checks of the
  two tray rows and the Remove dialog's rendering.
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
| `android/helper/` | Java helper. It runs as the shell user via `app_process` and owns the virtual displays, encoders, input, power, settings, the companion link, the phone clipboard and (Plan 8a) a window's element tree (`UiTree.java`, the UiAutomation behind it `DeviceUiSource.java`). Built with `source ~/.local/opt/pd-toolchain/env.sh && python3 tools/build.py helper`; host-JVM tests run as part of the build. |
| `android/companion/` | Companion APK `dev.lantern.companion`: `LinkProvider` (the link), `LanternIme` (the invisible keyboard), the launcher catalogue, the notification listener `Notifs` (pure rules in `NotifRules`, `NotifTable`, `NotifGate`) and the click trampoline `NotifOpen`, `LinkReceiver` (test-only `TEST_ACTIVITY` and `TEST_NOTIFY`) and the disabled `TestActivity`. Built without Gradle by `python3 tools/build.py companion`. |
| `host/proto/` | Rust crate `lantern-proto`: the wire protocol v1 and golden vectors that both sides test against. |
| `host/lantern/` | Rust crate `lantern`. `lantern daemon` is lanternd: device tracking, helper and companion deploy, session, window IPC, KDE menu catalogue for every phone (`daemon/catalog.rs`), commands and the published view (`daemon/control.rs`), PC clipboard (`clipboard/`), settings file (`settings.rs`), the tray (`tray/`: `menu.rs` pure menu model, fixed row ids 1, 4–12, 14, 15 (retired), 16 (screen off) and 17 (Show phone notifications) plus `100n`, `100n+1`, `100n+2`, `100n+3` (Remember {name}'s PIN, Plan 7) per phone slot and `100n+50` Remove children, `sni.rs`, `dbusmenu.rs` with submenus, `mod.rs`), desktop command env (`desktop.rs`), the unlock prompt (`unlock.rs`: PIN dialog, `Pin`, the tray's `Request` handle, and the saved-PIN attempt per stretch), the saved PIN in the desktop's Secret Service (`secrets.rs`: one item per phone, `pin_allowed`), notifications with actions (`notices.rs`), the connect prompt (`connect.rs`: "… is plugged in" / "Connect your …" / "Plug in your …"), phone notifications in KDE (`notifs/`: the task, `table.rs` per-phone table and rate limiter; the access step is in `daemon/companion.rs`), the pure connect rules (`daemon/phones.rs`), per-phone names and `menu.json` (`naming.rs`). `lantern open [--phone S] <pkg>` is one process per window (winit/wgpu, VA-API decode, text input; `window/resolve.rs` picks the phone without `--phone`). `lantern status` prints the daemon state; `lantern connect`/`disconnect [<serial>]` switch a phone on and off. `lantern undo-setup` reverses the phone setup. Plan 8a: `lantern mcp` (`mcp/`: `rpc.rs` JSON-RPC framing, `tools.rs` the tool list, arguments, rendering and tree snapshots, `link.rs` the agent connection to lanternd, `mod.rs` the stdio loop), lanternd's agent clients (`daemon/ipc_agents.rs`) and agent input and pause (`daemon/agent_input.rs`), and the window's screenshot (`window/shot.rs`). |
| `docs/protocol.md` | The wire spec, including the companion link. Keep it in step with both sides. |
| `docs/spikes/RESULTS.md` | Risk-spike measurements, plus the Plan 2 IME display policy finding. |
| `tools/build.py` | Targets: `helper`, `companion`, `all`, `install` (also the Lantern launcher `dev.lantern.Lantern.desktop`), `uninstall` (runs `lantern undo-setup` best effort, removes the launcher). |
| `tools/acc.py` | The device-acceptance run sheet's helper ("Plan 5 + Plan 6 device acceptance" and "Plan 7 device acceptance"): `--dir <backup dir>` (outside the repository) then a subcommand (`--help` lists them). Records each phone's on/off choice and settings and his PC files once, checks them during the session, and puts them back; it never writes a phone setting while a session is live there, and reads every write back. Plan 7's `saved-pins` reads KDE Wallet only as counts (the collection's `Locked`, then `SearchItems` paths, never a secret) and `journal pin` lanternd's saved-PIN lines. Plan 8a's `a11y` (`--record`/`--compare`: `accessibility_enabled`, bound services and the two rotation keys), `procs`, `mcp` (one agent call through `lantern mcp`, result words and counts only; `open_app` ids go to `opened.txt`), `test-screen`, `test-text`, `holder`/`kill-holder` (R1b's holder by the pid its own shell printed, never another), `locked` (logind's `LockedHint`, read only), `windows-save`/`windows-new` and `suite-state` serve the "Plan 8a device acceptance" sheet (backup directory `~/lantern-acceptance-8a`). Plan 8b: `mcp` also runs the five new tools (`write_clipboard` text from `--text-file`, `open_notification` by `--notif-title`; counts only; 100 s default limit for unlock and the clipboard) and `phone-lock` (the phone's own `deviceLocked`, read only) serve the "Plan 8b device acceptance" sheet (`~/lantern-acceptance-8b`). Self-tests: `python3 -m unittest tools/test_acc.py`. |
| `tools/key_probe.py` | Ctrl-shortcut probe for Windows App (field finding 3): types four encodings of Ctrl+Backspace through the helper jar's `KeyProbe` into the focused remote field, then `--readout "<line>"` judges which work. Needs `--serial`; never runs on its own. |
| `tools/device_test.py` | On-device acceptance suite, items 1–54 (see its docstring; 51–54 are Plan 8b's: 51 clipboard, 52 notifications on the real desktop, 53 unlock of an unlocked phone, 54 the PIN phone with `--manual` on the Motorola; 44–50 are Plan 8a's agent items through `lantern mcp`, 48 and 50 on the real desktop; each checks `accessibility_enabled` and the rotation keys at its end; 49 kills only its own holder, by the pid its own shell printed; 44 and 49 `SKIP … (cannot judge: …)` with an accessibility service on, not a pass; a later run's cleanup closes only exact recorded agent window ids and deletes item 44's dump file; the list below dates from items 1–26; 38–42 are Plan 6's notification items, 39 runs only when named in `--only`, 42 and 43 need `--manual`, 43 is Plan 7's saved PIN on the Motorola; `--restore-permissions` puts back the companion's `POST_NOTIFICATIONS` after a run): `--manual` adds the manual items (8, 14, 21, 24–27, 33, 42, 43: replugs, PIN, clicks; each wait for Sahaj prints `>>>` and lasts up to `LANTERN_MANUAL_WAIT`, default 3600 s; the suite never uses `adb reconnect`), `--only N…` (numbers or names), `--nested` (headless KWin for a locked desktop; items 20 and 26 still need the real session bus), `--state`. The preflight pins `LANTERN_SERIAL` (restored afterwards), so other phones may stay plugged in, except for items 24–26: they lift it and refuse to run while another phone is attached (run them as their own pass). |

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
   smallest serial. On this PC the only pinned Lantern launcher is a work-profile app's
   (`lantern.<pkg>-u10.desktop`), so the Motorola becomes primary and the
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
    argument and its two tests; the fail-closed drop stays; see step 3e of "Plan 5 + Plan 6
    device acceptance (pending)").
11. **Suite settle:** a phone is settled when lanternd isn't told to ignore it, isn't starting
    it, and reports it plugged exactly when adb lists it; up to 45 s.
12. **New suite items** 35 `adb_found_without_path`, 36 `poisoned_ime_original_heals`, 37
    `keyboard_change_is_logged`, all automatic on `SERIAL`.

## Plan 6 decisions (Sahaj may override)
The design (`docs/superpowers/specs/2026-11-18-lantern-notifications-design.md`, accepted by
default: which notifications, nothing while that app's window has the focus, dismissal phone →
PC only, access over adb) left these to the builder; the plan's numbering, as built:

1. **The grant is journaled first.** lanternd writes `notif_access:true` under the record lock
   *before* it runs `allow_listener`. The record stays true only for a grant read back listed
   (R15, wave A): every grant not read back listed writes it back to false, whether the command
   reported a failure, adb failed, the 3 s read-back didn't confirm, the 5 s limit cut in, or the
   session start was dropped part-way (the phone going offline, Disconnect, Remove, lanternd
   stopping or quitting; wave A's fix round). A grant that landed after all is then found listed at the next
   connection, adopted, and announced with the notice of decision 4. A lanternd crash between
   the record write and the read-back leaves `true` unconfirmed (accepted): the next connection
   still makes the phone match the setting, and the next Remove disallows (harmless); only the
   notice can be missed.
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
    at the end of the acceptance run, only on a phone `lantern status` lists `off` or with
    lanternd not running, which it judges from two facts that must both hold: its socket under
    `/run/user/<uid>` does not answer and no `lantern daemon` process of this user exists
    (re-checked before each revoke; the run sheet quits Lantern from the tray first). The
    filter skips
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

## Plan 7 decisions (Sahaj may override)
The design (`docs/superpowers/specs/2026-11-22-lantern-saved-pin-design.md`, approved
2026-11-22; its "Amendments from planning" A1–A17 win over its text) chose the Secret Service,
one attempt per stretch, and forgetting a rejected PIN. The plan's numbering, as built:

1. **`"unlock failed"` and any unknown reason count as "maybe typed"** (A1): the helper returns
   `"unlock failed"` for any throw inside the attempt, which can come after digits or ENTER. For
   a saved PIN they are handled like `"unlock not confirmed"` (forgotten). Only `"lock screen not
   reached"`, `"lock state unknown"` and `"busy"` keep the item.
2. **An automatic attempt with no result** (A2, A16, A17): one lanternd never sent (stretch
   over, phone not live, helper wedged, the channel full, or the session it was asked in no
   longer live) is reported back as `NotSent`, carrying that PIN's session number and its
   hand-off number (A18), and keeps the item; a `NotSent` whose hand-off number matches no
   attempt in flight changes nothing. One sent with no `unlock_result` within 60 s, or whose
   phone starts a new session before its result (an `unlock` queued to the ended session counts
   as sent; amendment (c)), counts as maybe typed and is forgotten. When the new session is
   already live as the PIN is refused, its `Connected` has reached the prompt first, so the
   attempt is forgotten even though its PIN was wiped unsent (A16's cost); with no session live,
   the refusal keeps the item.
3. **`pin_rejected` also means "forgotten on request"** (A3): unticking the row, Remove and
   `lantern undo-setup` write it (and drop `remember_pin`) before the delete, so an owed delete
   survives a failed wallet call and a lanternd restart. It is cleared by a typed PIN that is
   saved while the option is on (A14), and once a delete is confirmed while the option is off.
   The record never says whether an item exists.
4. **The owed delete is retried** at every session start of that phone (`Connected`) and at the
   start of every stretch, only while `pin_rejected` is set, never while that phone's own
   automatic attempt is in flight (Decision 16).
5. **The dialog says "Lantern will remember it." whenever the option is on** (A4): every typed
   PIN that cleanly unlocks the phone with the option on is saved over the old item (this also
   covers a PIN he changed on the phone).
6. **A save deletes every existing match first, then `CreateItem(replace = true)`** (A5), so a
   duplicate left by another tool can't keep a phone "ambiguous".
7. **Untyped failures of a saved-PIN attempt show today's locked notice** ("Unlock your {name}"
   with **Enter PIN…**, A6); the reason goes to the journal only.
8. **One attempt in flight per phone** (A7, A15): a dialog click during a saved-PIN lookup or
   attempt, or while a typed PIN awaits its result (amendment (e)), waits and opens when it
   ends, if the stretch is still open; so a result is never credited to a PIN typed after it. A
   new stretch that starts while an earlier attempt still awaits its result gets the notice, not
   an automatic attempt.
9. **Use needs both sides:** a saved PIN is used only while the tray's view says the option is
   on, the record says `remember_pin` and not `pin_rejected`, and the prompt's in-memory reject
   set doesn't hold the serial; the view is checked again right before the hand-off. A typed PIN
   is saved while the view and the record say `remember_pin`.
10. **Wireless and generic serials can't enable it** (A8): a serial containing `:` or
    `._adb-tls-`, starting `emulator-`, empty, or (case-insensitive) `0123456789ABCDEF`,
    `0123456789`, `0000000000000000`, `1234567890ABCDEF`, `unknown`. The row is then a disabled
    label "Remember {name}'s PIN: not for a wireless connection" / "… not for a generic serial".
11. **Remove and `lantern undo-setup` also turn the option off** (the phone is no longer set up).
12. **Wallet operations for one phone run one at a time, in start order** (A9; a fair per-serial
    `tokio::sync::Mutex`), so a rejection's delete can't remove a PIN saved right after it.
13. **The wallet client opens its own bus connection per operation** (A9), never the prompt's
    notification connection; every call is bounded at 5 s, every operation at 10 s; every
    operation reads the default collection's `Locked` first and does nothing on a locked
    wallet (A13).
14. **Remove vs a save in flight (A10):** after the tray's Remove the run loop also asks the
    prompt to forget the item through the phone's wallet queue (`lantern undo-setup` runs only
    while lanternd is down, so no save can be queued then), unless the undo's own line said
    `saved PIN: none`, so a typed PIN's save queued before the undo can't survive it. Best
    effort when the undo runs as lanternd stops: the next Remove or untick deletes such an item.
15. **No result crosses a session; a late one belongs to no attempt (A11, A15):** a phone's new
    session (`Connected`) ends its old session's attempts at once: a saved PIN still awaiting
    its result is forgotten as maybe typed, a typed PIN awaiting its result is dropped unsaved,
    and neither marks the phone (amendment (c)). Within one session a 60 s expiry marks the
    phone; its next `unlock_result` is logged (`unlock result for no attempt`, with `reason`
    and `serial`), saves and forgets nothing, drops a typed PIN still awaiting its own result
    (amendment (d)), and shows no notice (an `ok` still ends the stretch). A `"busy"` result
    doesn't use up the marker (the helper answers `"busy"` at once for the newer PIN). The
    marker is cleared by the next session start, not by `unlocked`.
16. **`pin_rejected` is written before a saved PIN is handed on (A12):** in the prompt's own
    loop, right before the hand-off; if the write fails the PIN is wiped and not sent (locked
    notice). It is cleared again, only while the record still has `remember_pin`, by an unlock
    (`ok`, any reason), an untyped result, a `NotSent` with that attempt's hand-off number, a
    failed hand-off, or a typed PIN's save; and, only once the option is off, by a confirmed
    delete (Decision 3). So a lanternd that crashes or is killed mid-attempt never sends that
    PIN again: the next lookup or connection deletes the item (cost: a correct PIN is forgotten
    and typed once more). The attempt holds the phone's wallet queue until it ends, so an owed
    delete never reads the phone's own pre-written flag (cost: an untick or Remove during an
    attempt deletes the item only after it: about a minute at most, at once when the phone
    reconnects meanwhile).

Amendments after the first build of Task 3 (design A14):
- **(a)** A typed PIN's save clears `pin_rejected` only while `remember_pin` is still set, so an
  untick or Remove that lands during a save leaves its delete owed until it is confirmed.
- **(b)** The save reads the record again once it holds the phone's wallet queue and stores
  nothing when the option was switched off meanwhile (journal `saved PIN: not stored (option
  off)`).

Amendments after Task 3's review (design A15; the plan's Task 3 (c)–(h)):
- **(c)** A new session ends the old session's attempts at once (Decisions 2 and 15). Cost: a
  cable blip in the seconds an automatic unlock takes forgets a correct PIN, and Sahaj types it
  once more.
- **(d)** The late-result marker never re-arms itself: a result it swallows also drops a typed
  PIN that was waiting.
- **(e)** One attempt in flight per phone, typed ones included (Decision 8).
- **(f)** The hub hands lock events to the prompt on an unbounded queue: no `Locked`,
  `Unlocked`, `Result`, `NotSent`, `Connected`, `Reopen` or `Forget` is ever dropped while the
  prompt runs (they carry no PIN; most are edges, `Unlocked` and `Result` go out once per
  helper frame); the `pins` channel stays bounded. Once the prompt has stopped, events go
  nowhere and that is logged once (`unlock prompt gone; lock events are dropped from now on`,
  amendment (j)).
- **(g)** Riders: a save's completion lifts the in-memory rejection only when no rejection of
  that phone was recorded since the save started; tests for `send_unlock`'s full-queue paths
  and for the dead-bus `undo-setup`.
- **(h)** Device item 43 awaits each automatic attempt's result before its "no notice" check,
  resolves the wallet through `ReadAlias("default")`, refuses a locked phone, and leaves the
  option off and no item on every exit path (a final-cleanup backstop for the row; see (k)).
- Also in that fix round: `unlock result for no attempt` carries `serial`; an owed delete is
  retried at a stretch start while the option is off (Decision 4's text stays: the code now
  matches it).
- Not changed: the shutdown-time forget after an undo stays best effort (A10).

Amendments after Task 3's second and third reviews (design A16, A17; the plan's Task 3
(i)–(l)):
- **(i)** A PIN, saved or typed, carries the number of the session it was asked in; lanternd
  sends it only while that phone's live session has that number, otherwise wipes it, sends no
  frame and answers "not sent". A "not sent" for a phone with no matching attempt changes
  nothing; a result for a phone with no attempt in flight clears no `pin_rejected` and touches
  no item (it still ends the stretch on `ok` or shows the failure notice, as before Plan 7).
  Cost (A16): a correct saved PIN caught by a cable blip in the moment of the wallet lookup is
  forgotten without having been typed, and Sahaj types it once more.
- **(j)** Riders: the lock-event channel's comment says the truth; a prompt that is gone is
  logged once.
- **(k)** Item 43 never prints a command that clicks the Remember row (a dbusmenu click
  toggles it). A leftover is reported only after the final cleanup's backstop, in words: the
  row still on (untick it in Lantern's tray, after plugging the phone in if its row is not
  listed), or an item with the row off (lanternd deletes it at the phone's next connection, or
  tick and untick the row once). The backstop waits (up to 75 s) for lanternd's confirmed
  delete before it counts wallet items and before the final cleanup's restart.
- **(l)** A "not sent" names the session number of the PIN it refused; the prompt applies it
  only to the attempt, or the typed PIN awaiting its result, with that number (A17); any other
  is logged at debug level and changes nothing. Replaced by (m).

Amendments after the final whole-branch review (design A18–A20; the plan's Task 3 (m)–(r)):
- **(m)** The prompt numbers every PIN it hands to the run loop (its own counter, never reused
  in a run); `PinFor` carries that hand-off number next to the session number, the prompt keeps
  it with the saved attempt and with a typed PIN awaiting its result, and the hub echoes it
  unchanged in `NotSent`. The hub still decides whether to send by the session number only
  (A16); the prompt applies a `NotSent` only to the attempt or typed PIN with that hand-off
  number (A18). This closes B-R3-1.
- **(n)** The queue to the run loop keeps one slot; a saved or typed PIN that finds it full
  waits up to 2 s for it, then takes the full-queue path (saved: its pre-write is lifted and the
  lookup reports `busy`; typed: dropped). So two phones locking together both get their
  automatic attempt, the second up to 2 s later.
- **(o)** A forget sets `pin_rejected` first (when the record exists), then deletes; the
  existing rules clear it once the delete is confirmed with the option off. A forget that
  meets a closed wallet stays owed and is retried at the phone's next session start or stretch
  start (A19).
- **(p)** The wallet search is `Collection.SearchItems` on the default collection just read
  unlocked, never the service-wide search; every Secret Service call carries the no-auto-start
  flag, and no owner of the name is the existing "no secret service" outcome (A20).
- **(q)** When a phone's record file exists but can't be read, Remove and `lantern
  undo-setup` still try the wallet delete and print its outcome instead of `saved PIN: none`.
- **(r)** Item 43's cleanup and final backstop count wallet items only after reading the
  default collection unlocked; all its Secret Service calls pass `--auto-start=no`; its
  instruction tells him not to unlock the phone himself once the suite has locked it.

## Plan 8a decisions (Sahaj may override)
The design (`docs/superpowers/specs/2026-11-22-lantern-mcp-design.md`; its "Spike S9 result",
"Settled after the builder check", "Locked PC" and "Amendments from planning" win over the text
above them) chose a local stdio server, actions in his visible Lantern windows, and his input
winning over the agent's. The plan's numbering, as built:

1. **Three plans.** 8a (this) is everything an agent needs with the PC unlocked; 8b adds the
   unlock tool, the clipboard and notifications on 8a's request machinery; 8c (locked PC) is
   written only if acceptance R7 shows an agent-opened window does not come up or decode on a
   locked PC.
2. **Tool names** (snake_case): `list_phones`, `connect_phone`, `disconnect_phone`, `list_apps`,
   `open_app`, `close_window`, `list_windows`, `read_tree`, `screenshot`, `tap`, `long_press`,
   `swipe`, `scroll`, `press_key`, `type_text`. Phones by serial, windows by lanternd's window id.
3. **Coordinates** are whole window pixels (the phone display's pixels, the tree's bounds and the
   screenshot's space); lanternd normalizes by the captured video size; a point outside it is
   `outside`.
4. **Element ids** `"<snapshot>:<node>"`, numbered per `lantern mcp` process, only the latest
   snapshot per window; an older one is `stale_tree`, and lanternd refuses an element point when
   the window's size changed since the tree (`stale_tree`). Window ids are accepted only when
   lanternd returned them on the current connection (they restart with each lanternd run); after
   a reconnect: `no_window` "list windows again". Residual (accepted): a resize applied after
   lanternd's size check scales the tap to the new size, in the same window.
5. **Tree cap:** 2000 nodes, 1 KiB per `text`/`desc`, 3 MiB of node list JSON (the frame escapes
   it again, so it stays under the 8 MiB payload), 3 s walk; past any: `truncated`. A password
   field's text is never read.
6. **Idle detach 2 s** after the last tree read (spike S9).
   After another tool's hold answers `ui_in_use`, the helper stops the refused connection's own
   looper thread (by reflection, best effort; class name only in logs) and answers new reads
   `ui_in_use` for 1 s without connecting, so no thread is left per refusal (final review M3).
   `ui: detached` is logged only when a connection was attached or a timed-out connect was
   really unregistered (W2-N1). Android itself writes `accessibility_enabled` and, at each
   detach, `accelerometer_rotation` and `user_rotation` (design amendment 12); Lantern writes
   none of them, and items 44–49 and the run sheet check all three.
7. **His input is derived, not reported:** lanternd marks a phone in use from the input frames
   his windows send through it (pointer down/up/move/cancel, scroll, key, `ime`; not hover).
   What he holds pressed (a pointer from down to up or cancel, per pointer id and window; a key
   from down to up) keeps the phone in use for as long as he holds it; a window's release or the
   session's end clears it (final review F1, design amendment 13).
8. **The pause:** actions on a phone (`open_app`, `close_window`, `disconnect_phone` and every
   gesture, key and typing) are `user_active` until 3 s after his last input there; reads and
   `connect_phone` always run. A running gesture is stopped by the hub, which queues the agent's
   pointer cancel (and key up) to the helper before his frame. Owed releases go before every
   later frame to that helper, the PC clipboard's `clip` included (S2).
9. **Whole-phone keys are refused** (`refused_key`): HOME, call keys, volume, power, camera,
   media, brightness, sleep/wake, assistant, app switch and the rest listed in
   `docs/protocol.md` "Refused keys", and anything outside 1..=316. HOME is refused because a
   Lantern display has no home and where Android sends it is unverified; Sahaj's answer is asked
   at R9 (recommended: keep the refusal).
10. **Typing** (design amendment 21, fix round 6): one `ui_type` to the helper per `type_text`;
    the helper sets the input-focused field's text through its UiAutomation connection (its text
    plus the new text, cursor at the end, read back): `done`, `not_applied`, `no_field` (tap a
    field first), `ui_in_use` or `stale` (over 1 s past its receipt right before the set; nothing
    set, retry). No `focus`/`ime` frame before it; the keyboard is not needed. The set may move the
    phone's focus to the agent's window, so a waiting type is the phone's one agent action and is
    followed by the same restore as an action (11). Refused `user_active` while he uses the phone
    (his input after the send cancels it but keeps it as the phone's one action until the
    helper's real answer, then the restore; the helper sets nothing past 1 s from its receipt,
    checked again right before the set; a late result after the timeout or a gone agent still
    restores), `busy` while
    another action on that phone runs, `locked` while its lock stretch is open, `bad_request` for
    empty text.
11. **His window keeps the phone's focus:** when an agent action on window A ends, lanternd sends
    `focus` for the window B of the same phone that has his PC focus at that moment (a `type`
    gets the same after its result: amendment 21, fix 6 round 1), so his next typing in B lands (acceptance R6); if his
    own input came after the action's last frame, the restore is dropped.
    Whatever ended the action (stopped by him, the restore dropped), his key, `ime` or scroll from
    B while the phone's last focused window is another one first sends `focus` for B (after any
    owed releases); his pointer down moves the focus itself (final review S1/D1, design amendment
    14; acceptance R6c).
12. **Locked PC is deferred, with evidence:** on a locked desktop `lantern open` still got
    `opened` and a display in Plan 2's acceptance (only frames were missing), and the window
    decodes independently of drawing; 8a opens apps the same way whatever the screen lock. Until
    R7 has run, an agent's `open_app` on a locked PC gets `opened` (likely) or `timeout` after
    20 s, never a hang.
13. **PNG through libavcodec** (already linked; `AV_CODEC_ID_PNG` on RGB24 converted with the
    shader's own matrix). No new crate; fallback `png = "0.18"` (proven offline).
14. **Screenshot cap 5 MiB:** over it the window halves the picture, at most twice (`scale` 1,
    2, 4); still over: `too_large`.
15. **Apps come from the session's catalogue in memory** (`synced` when a matching full sync
    arrived); no disk read on the run loop.
16. **`open_app`** spawns `lantern open --phone S [--user N] -- pkg` with no activation token and
    answers at its `opened` (20 s); an app open on that phone is reused with nothing sent to it;
    a second open of a spawn on its way joins it. A package the catalogue doesn't list is opened
    anyway (the helper's error answers); one listed only for other users is `not_on_phone`.
    Residual (accepted): if he opens the same app by hand while the agent's spawn is on its way,
    his window gets a token-less `focus`, which only asks for attention.
17. **Limits:** tree 10 s, screenshot 5 s, open 20 s, close 5 s, 16 agent connections, 8 waiting
    requests per connection, 4 waiting tree reads in the helper (a read that waited 10 s is
    `busy`); long press 2000 ms by default (Android's long-press timeout can be 1.5 s), swipe
    300 ms, both 10–5000 ms, a move every 16 ms; `lantern mcp` waits the call's limit plus 5 s,
    and takes stdin lines up to 1 MiB (superseded by Plan 8b: `MAX_MCP_LINE` = 6 × `MAX_CLIP` + 64
    KiB, Plan 8b decision 10). A call whose frame could not be written whole (failed,
    or cut by its limit or a cancel) ends that `lantern mcp` connection: every waiting call gets
    `not_connected` at once and the next call reconnects (W3/S3). A 17th agent connection is
    refused with lanternd's `error` and closed (`lantern mcp`: `not_connected`).
18. **The agent's pointer is one touch** (id 1, no buttons, pressure 1.0); scroll is the existing
    scroll event.
19. **"In Cleanup" is met by the system:** Cleanup is a separate process and can't hold the
    helper's UiAutomation; the registration dies with the helper (S9: `accessibility_enabled`
    back to 0 about 155 ms after `kill -9`), and the helper detaches itself at session end.

## Window audio decisions (Sahaj may override)
The plan's "Decisions made in this plan" as built, with the pre-flight rulings and the review
rulings folded in (the design's "Amendments from the build" hold the reasons):

1. **Names.** Frame kind 4 (audio: `u64 pts_us`, `u8 format` 1 = s16le 48 kHz stereo, whole
   stereo frames of 4..=9600 bytes); `audio_state`, `recording`, `open.sound`/`open.mic`,
   `windows[].audio`; settings `app_sound`, `pc_microphone`, `echo_cancel` (all default on); tray
   rows 18 "Play window apps' sound on this PC (new windows)", 19 "Use this PC's microphone in
   window apps (on: new windows; off: at once)", 20 "Remove echo from the microphone".
2. **Stream 0 is reserved** for a later whole-phone sound: audio on it is a protocol error at the
   helper and dropped (debug line) at lanternd.
3. **Only app uids get rules:** an app id below 10000 (Settings and other system apps) gets
   neither rule: "a system app's sound stays on the phone".
4. **Rules per uid:** windows sharing a uid share its rules; the sound goes to the lowest window id.
5. **The helper always feeds the microphone rule** (10 ms of zeros after 20 ms without a PC block).
6. **The capture follows the PC's default input** (no `--target`; a monitor or unreadable default
   is refused); the player follows the default output.
7. **The echo canceller** is a child `pipewire -c` (webrtc AEC, the default output's monitor as
   reference, its source `lantern.echo-cancel.source` with the lowest priority, passive streams),
   started with the first capture that wants it and ended with the last; up when its source is
   listed (3 s). Its **default is open** until W6 measures it.
8. **Numbers:** player `--latency 40ms` with a 10-block ring that drops the oldest; capture
   `--latency 20ms`, sent only while the helper queue keeps 16 free slots; helper microphone queue
   10 blocks; a child stuck 2 s is killed; restarts at most once per window and direction per
   minute.
9. **KDE naming:** "‹label› — ‹phone›", the tray's icon, `node.name` `lantern-sound-<win>` /
   `lantern-mic-<win>`.
10. **No audio part, no audio:** a lanternd without it sends `sound:false, mic:false`.
11. **Test seams:** `LANTERN_DEBUG_AUDIO_SINK`, `LANTERN_DEBUG_AUDIO_SOURCE` (no echo canceller with
    it), `LANTERN_AUDIO_TOOLS`; on the phone `/data/local/tmp/lantern-test-audio-cap` (1..5, read
    once per session, refuses like Android's `-1`).
12. **Device items 55–60** (not 57–62: Plan 8c was not built; ruling A12) and the run sheet above.
13. **An agent's window gets no PC sound and no PC microphone** ("opened by an agent").
14. **`pc_microphone` off is counted per off edge** before it is published (G1, R6): an off and an
    on in quick succession still end every capture and block every window open then. Two hand
    edits inside one 2 s file poll are one change (an off undone within it has no effect).

## Plan 8b decisions (Sahaj may override)
The plan's "Decisions made in this plan", as built, with the pre-flight rulings (P1–P4) and the
review rulings folded in (design amendments 23–27 hold the reasons):

1. **Tool names:** `unlock_phone {serial}`, `read_clipboard {serial}`, `write_clipboard {serial,
   text}`, `list_notifications {serial}`, `open_notification {serial, key}`: twenty tools with
   8a's fifteen. None names a window (sent on whatever lanternd connection `lantern mcp` has).
2. **The helper sends `locked{reason:"agent"}`, not lanternd,** in answer to `lock_query` on a
   sure locked read with no stretch open, so the stretch ends on the helper's own poll like any
   other. Protocol v1: one new value, one new golden.
3. **`unlock_phone` never makes an attempt and is bounded.** `already_unlocked`, `unlocked`, or
   `waiting` with a fixed `detail` (`no saved PIN`, `saved PIN already tried`, `wrong PIN`,
   `unlock not confirmed`, `lock screen not reached`, `lock state unknown`, `busy`, `unlock
   failed`). With `waiting`, a Lantern unlock notice for that phone is on screen unless he
   dismissed it; the tray's Unlock row remains (an agent's ask shows "Unlock your <phone>" only
   when no Lantern notice for that phone is on screen, never replacing Plan 7's failure
   notices). Results are credited per lock stretch; `busy` means the saved PIN could not be tried
   at this lock because an older attempt still ran, and calling again does not make Lantern try
   it. A late result with no attempt answers `unlock not confirmed`; a gone prompt answers
   `unlock_unavailable` at once. `UNLOCK_LIMIT = 80 s` (P3): `OP_LIMIT` 10 s + `HANDOFF_WAIT` 2 s
   + `ATTEMPT_LIMIT` 60 s ≈ 72 s plus a possible wallet-mutex wait; on the rare `timeout` the late
   answer is dropped, and a retry (a fresh lock read) answers `already_unlocked`, `unlocked`, or
   `waiting` with the stretch's detail (usually `saved PIN already tried`; the attempt's own
   reason if it was still running, `no saved PIN` if the wallet handed nothing on). The agent's
   `waiting` note and the tool's description say the same (final code wave `02a8f38`, ruling C5:
   "its unlock notice is shown unless the user dismissed it, and the tray's Unlock row
   remains"). With no prompt, `unlock_unavailable` comes before any lock read.
   *Unlock at the moment he unlocks (final review m-PC1, not changed, a known minor):* a call
   whose lock read still saw the phone locked may start Plan 7's wallet lookup and hand the saved
   PIN to the helper, which re-reads the lock, finds the phone unlocked and types nothing (no
   second attempt), unless his unlock lands after the helper's last lock read, a few ms before
   it types. lanternd's journal then shows `unlock result ok=true reason=already unlocked`
   then `saved PIN: unlocked the phone`. Host-tested only; no sheet step checks it.
4. **`unlock_phone` is not paused by his input** (it injects nothing into a Lantern window).
5. **Clipboard on a locked phone waits for the unlock outcome** and answers the error `locked`,
   `phone locked; unlock attempted: unlocked` or `… waiting (<detail>)` (the prompt's own
   detail). Nothing is written and nothing is held for later.
6. **A sensitive phone clip is returned, marked `sensitive: true`** (`AgentClip.RETURN_SENSITIVE`);
   clipboard sync still never sends one to the PC.
7. **The agent's write never reaches the PC** (`ClipSync`'s own skip of the change that echoes
   it, not the PC echo memory). On a phone whose clips carry a timestamp the skip is spent once
   (his later copy of the same text is sent); on one whose clips carry none (timestamp 0) it holds
   until other text arrives (wave A, `67a0f01`, ruling C1), at a cost: his own copy of the very
   same text on that phone is not sent to the PC until he copies something else. A null or empty
   read between two fires leaves the skip as it is (final code wave `120ae4f`). An agent's
   write drops a PC copy held for after
   the unlock (T2-R1: cost, that PC copy is lost). A write more than 5 s past its receipt is
   refused `stale`, retryable (`retry_ms` 500; P1), checked again right before the set (T2-R2).
8. **Notification list:** per live session, at most 256, oldest dropped first, an update replaced
   in place; emptied at session end, at `notif_state` ready → unavailable, and when the
   `notifications` setting reads off. Never on disk or in a log.
9. **`open_notification` sends nothing to the notification's window** (no `focus`, no token); it
   answers `open_app`'s `Opened` (P4). On an already open window it then gives his PC-focused
   Lantern window of that phone the phone's focus back (P2). On an already open window it answers
   `opened` at once with no lock check (Plan 6's click behaviour: on a locked phone the intent may
   not have gone through). When the window has to be spawned, an open the lock blocked answers
   `locked` and reopens the app after the unlock but not the notification: the agent calls again.
   A spawned open is checked against his input once more at the window's first `opened` (wave A,
   `5fb5525`, ruling C3): his input within the 3 s pause then (or something held) answers
   `user_active` with `retry_ms` and nothing is sent; a notification gone by then answers
   `no_notification` first.
10. **Limits:** `LOCK_LIMIT` 8 s, `CLIP_LIMIT` 8 s, `UNLOCK_LIMIT` 80 s; a notification open uses
    `OPEN_LIMIT` 20 s; `lantern mcp` adds its 5 s (93 s for unlock and the clipboard calls);
    `acc.py mcp` waits 100 s for those three by default. `lantern mcp` takes stdin lines up to
    `MAX_MCP_LINE` = 6 × `MAX_CLIP` + 64 KiB (Task 5 fix round: so a 1 MiB `write_clipboard`
    fits even with every byte JSON-escaped).
11. **Device items 51–54** (8a owns 50) and the run sheet "Plan 8b device acceptance".

## Next

**As of 27 Nov:**

A. **Plan 8b:** the code and these docs are built and reviewed (Tasks 1–6, wave A, the final
   whole-branch review and its code wave). Next: the 5 gate runs on `plan8b-mcp`.
B. **Plan 8b device acceptance** with Sahaj, after his go-ahead (see "Plan 8b device acceptance
   (pending)", B0–B5); record the results here in a separate docs commit; then merge Plan 8b into
   local `main`.
C. **Plan 8a's R7** (the locked PC), from the Plan 8a sheet, on its own; then **Plan 8c** only if
   R7 shows it is needed.
D. **Window audio** (28 Nov): Tasks 1–7 built and reviewed (Task 6 after two fix rounds, Task 7
   after two); next the final whole-branch review, then its device acceptance on the Motorola ("Window audio device acceptance (pending)", W0–W9), whose W6
   decides the echo canceller's default; then merge after Plan 8b.

The list below is as of 25 Nov (Plan 8a then still unmerged); A–E there are superseded by the
three lines above.

**Plan 8a (this branch):**

A. Merge the final fix wave's three lanes (helper `plan8-final-helper`, host and suite code
   `plan8-final-host`, docs on `plan8-mcp`), run the full gate, check the docs' statements that
   depend on the code lanes, one scoped re-review; then fill the test counts in "Where things
   stand" (the Task 6 fix rounds are merged, `2e08800`; the final whole-branch review is done).
B. Plans 5, 6 and 7: their acceptance (under way, 25 Nov) and merges, in that order, as their
   own branches' HANDOFF says; then rebase or merge `plan8-mcp` onto the result and run the full
   gate.
C. **Plan 8a device acceptance** with Sahaj (see "Plan 8a device acceptance (pending)", R0–R10),
   then record the results here in a separate docs commit, then merge Plan 8a.
D. **Plan 8c** only if R7 fails (an agent's window on a locked PC); otherwise the outline's
   remainder.
E. **Plan 8b** (unlock tool, clipboard, notifications for agents; outline
   `docs/superpowers/plans/2026-11-23-lantern-mcp-outline.md`), branched from `plan8-mcp` or
   `main` after its merge.

Earlier items (as of this branch's base; Plans 5–7's own branches hold their current state):

1. **Plan 6's final review is done** (phone side and PC side: ready for device acceptance, no
   Critical or Important finding); its findings were fixed in the final fix wave
   (`3faec55..25a1ee6`; F5 and M6 deferred), and the run sheet and `tools/acc.py` in Task 7's
   fix rounds (the last is round 4).
2. **Finish the Plan 5 + Plan 6 device acceptance** with Sahaj (see "Plan 5 + Plan 6 device
   acceptance (pending)"; started 2026-11-22 in `~/lantern-acceptance`, whose step 1 records
   stand: never re-run step 1 there). Done: the install; on the Xiaomi, Pass A (27/27), item 39
   and item 42 part A. Open: 42 B (the click from the notification history, not observed:
   `--only 42` again), 3c (`undo-probe`), 3d (Pass B), 3e (the Ctrl probe and the Plan 5 Task 5
   keep/partial-revert decision), 3f (item 26, click Connect promptly), step 4 (item 38 on the
   Motorola), the optional step 8 reboot, then the step 9 restore (each phone's flags, his click
   on Quit, his settings, `--restore-permissions`, whose 9f puts back the Xiaomi's original
   notification-permission state held in the suite's state file, lanternd started with only the phones he had connected). Record the
   results (the 2026-11-22 ones are only in the Plan 6 ledger) on `plan6-notifications` in a
   separate docs commit.
3. **Merge:** Plan 5 first (`plan5-field-fixes`, fast-forward into `main`), then Plan 6
   (`plan6-notifications` contains Plan 5, so it fast-forwards over it). A partial revert at the
   Ctrl probe is made on `plan5-field-fixes` and `plan6-notifications` is rebased onto it first.
4. If the probe shows `scan` doesn't work in Windows App: the "Next" item that step 3e's outcome
   names (`input keycombination`'s encoding, deviceId 0, or a real-keyboard source) in a later
   plan (out of Plan 5's scope).
5. **Plan 7:** all four tasks are built and approved (Task 3 after three fix rounds, Task 4
   after three); the final whole-branch review (three angles, ready with fixes) is done and its
   one fix wave built (HOST: (m)–(r) in `host/` and item 43; DOCS: `acc.py`, the run sheet,
   these docs). The wave's two halves are merged (`3fbb168`) and its one scoped re-review is done (all
   findings addressed, nothing blocking; the minors it left are in Known minor issues). Next:
   the acceptance run (item 6).
6. **Plan 7 device acceptance** with Sahaj (see "Plan 7 device acceptance (pending)"): only
   after item 2's restore, items 3's merges, a rebase of `plan7-saved-pin` if 3e ended in its
   partial revert, and a full gate; in `~/lantern-acceptance` with its own marks. Item 20 on the
   Xiaomi, item 43 on the Motorola (he types the PIN once in the dialog), the optional reboot
   (once more), then his choice for the Remember row and the restore. Record the results here
   in a separate docs commit. If item 43 shows that ksecretd wants a prompt for `CreateItem`, the
   design needs his decision before merging.
7. **Merge Plan 7** after Plans 5 and 6 (`plan7-saved-pin` fast-forwards over
   `plan6-notifications`; rebase it first if Plan 5 or 6 changed at their acceptance).
8. **The MCP server's plan:** written and built as Plan 8a (see A–E above).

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
- **Window audio (deferred by the task reviews' rulings; the final review may add or fold):**
  - (Task 1 M6, R2) Android's `-1` from `registerAudioPolicy` means any failure, not only "no
    room": every `-1` is reported as "the phone's limit of audio rules is reached".
  - (Task 2 A5) A monitor default-input seam warns at every `recording(on)` (not once a minute);
    a changed `echo_cancel` applies at the next capture start, never to a running capture.
  - (Task 2 fix round limits) A record spawn already in flight at a stop starts and is then
    killed at once; forks are serialized on the one spawner thread; a queued start already counts
    as `Running` ("started or starting"); the child-exit watch needs Linux 5.3+ (pidfd).
  - (Task 2 B7, B-N3) `audio_leak.py` checks its refusal once (lanternd starting a window's sound
    during its ~20 s run would mix in), and its "another canceller runs" refusal comes after the
    tones played. (B8) its child's death signal has no parent re-check. (B-N1) its 1 dB
    floor-limited threshold is not pinned by a test. (B-N2) a second signal while it prints
    `stopped:` gives a traceback and exit 1 (its children still die).
  - (Task 3 R4: M4, M5) the test app's `error where=start` wording; its `POST_NOTIFICATIONS`
    sanity anchor.
  - (Task 4 A-N1) audio shutdown at session end can take up to twice the close limit (~4 s).
    (A-N2) one helper test finds "the closer waits" by a stack method name (fails loud if renamed).
  - (Task 5 limit) Two hand edits of `settings.toml` inside one 2 s poll are one change: an off
    undone within it has no effect (README says so; the tray applies at once).
  - (Task 6 M6) Item 59's REFUSED for a helper-pid count other than one comes after its setup
    (undone, nothing stays changed). (M8) the rig's put-back of a default changed at module load
    may make WirePlumber remember it as chosen, and a lanternd the suite found stopped (no unit
    MainPID and no `lantern daemon` process) ends running (the run sheet records and checks the
    defaults, and its W7 starts lanternd only if W1 found it running).
  - (Final review m3) Audio rules are per uid: two packages sharing one uid share them, so a
    second package an agent opens that shares a uid with an app in his window (rare: shared uids
    are deprecated) plays through that window's PC player and can use the PC microphone through
    his window while its capture runs. README "Limits" says so.
  - (Task 7 re-review B-N1, final review m4) The behavioural R6 test catches one revert shape (a
    read before its seam, then a replace); the static test of `write_key` guards the other.
- **Plan 8b (deferred after the final review: every minor the task reviews, wave A's review and
  the final reviews called OK-TO-DEFER):**
  - Carried from the plan, in code it extends (none made worse): `LockWatch.checkNow`'s read and
    `onLocked` are not atomic, and `LockWatch.query` has the same window (a notice can show for up
    to 2 s after an unlock that races the read); the session-up `dumpsys` read delays
    `lantern-clip` by up to 3 s (a `lock_query` or `clip_read` then waits behind it, inside the
    limits); any open error while locked is rewritten (an agent's notification open sees the same
    `locked`).
  - (W-m1) `ClipSync` does not record the agent clip's own timestamp: if the echo of an agent's
    write never fires on a stamped phone, his own copy of the same text right after (a new stamp)
    is skipped once instead of sent; and on a phone whose clips carry no timestamp an empty read
    now keeps the skip held too (`120ae4f`), so his same-text copy stays unsent until other text
    arrives. Never a leak.
  - (W-m2) A `user_active` answered at a deferred notification open's `opened` does not name the
    window that opened (it stays open; the agent's retry finds it reused).
  - (F2) An agent's write clears `ClipSync`'s memory of a PC text still queued on `lantern-clip`,
    so that PC text's own phone fire is sent back to the PC once (a duplicate in Klipper and to
    the other phones; never the agent's text).
  - (F3) `lock_query` and `clip_read` carry no receipt time: queued past lanternd's 8 s limit,
    each still runs its `dumpsys`, and `lantern-clip`'s queue is unbounded.
  - (F4) Any throw from the agent write's set clears the echo skip: a set that lands and then
    throws (practically only a `system_server` death) would let its fire reach the PC.
  - (F6) A clip of several hundred KB may exceed Android's 1 MB binder buffer: the agent then gets
    `clip_unavailable`, not `too_large`, for text under `MAX_CLIP` (safe; the message misleads).
    A device observation in the Plan 8b sheet's B2.
  - `PhoneClipboard`'s listener-read and PC-write catch lines log the full exception (only its
    catch-all was made class-only, `8d39f44`); no agent text goes through either path today.
  - (RR-1) Item 51 ending early right after a write: a leak that reaches Klipper after the
    cleanup's single read is neither restored nor reported.
  - (m-PC1) An `unlock_phone` at the moment he unlocks may start Plan 7's wallet lookup and hand
    the saved PIN on; the helper finds the phone unlocked and types nothing (no second attempt;
    unless his unlock lands after its last lock read, a few ms before it types):
    `unlock result ok=true reason=already unlocked` then `saved PIN: unlocked the phone`
    (Plan 8b decision 3). Host-tested only; no sheet step checks it.
  - (Plan 7 test, not 8b) `tests/unlock.rs` `pin_never_logged_on_wallet_paths` can fail under
    heavy load at its `saved PIN: stored` check: lanternd logs that line after the wallet save and
    the state-file write, and the test drops its rig once it sees the item, which can cancel the
    task before the line (a missing log line, never a PIN in the log). Fix: wait for the line
    before dropping the rig. Seen once in six gate runs on 27 Nov.
  - (Item 52) Its "KWin's active window unchanged" check after the second open compares with a
    sample taken before the first open (about 7 s earlier), so an unrelated desktop activation
    in that span fails it (seen once in five runs on 28 Nov). Fix: sample right before the
    second open.
  - (Self-test) `test_device_test.py`'s `test_two_phones_refuses_before_changing_anything`
    reached the real `qdbus6` (a Klipper read) on 28 Nov with both phones attached and lanternd
    live, on `681a3b0` as well (passed in the five gates on 27 Nov): the leak guard caught it;
    its fake world misses the PC-clipboard read for that state. Found by W64.
  - (m-PC2) `lantern mcp`'s `tools/call` tasks are unbounded: each 6 MiB `write_clipboard` holds
    about 13 MiB of the agent's own process until lanternd answers (lanternd refuses past 8 in
    flight).
  - (m-PC3) With no unlock prompt, `unlock_phone` answers `unlock_unavailable` even on an
    unlocked phone (it never does the lock read; as the plan says).
  - (T3-R1) A stale locked read with no saved PIN can answer `waiting` (`no saved PIN`) while the
    phone is already unlocked, and show the notice for up to 2 s; a retry answers
    `already_unlocked`. A dismissed agent-shown notice is never shown again by later asks in that
    stretch (the tray row and the history keep it). Asks of a newer stretch wait up to 60 s for an
    older stretch's attempt. A prompt that is alive but hung is covered only by the 80 s limit; the
    refused-event sweep without a closed channel is a backstop with no own test.
  - (M3) `RouterTest`'s throwing-handler test covers `clip_write` only.
  - (Task 1 m2) The doc lines on `ReadClip`/`ListNotifs` are thin (cosmetic).
  - Task 4: the list is emptied by the setting only when something reads it while off (a `notif`,
    a list or an open call): an off→on flip with none in between keeps the list (nothing new was
    listed while off; removals still applied). While an agent action runs on that phone, an
    `open_notification` on an open window sends no focus-back (the action's own restore covers
    it). Plan 8a's `open_app` checks his pause only at the call, not again at its window's
    `opened` (out of Plan 8b's scope; only the notification open got the re-check, built in wave
    A, `5fb5525`).
  - (F7, docs only) An empty clipboard and a non-text clip (a picture, a file link) give the agent
    the same answer, no text; the docs never say a read tells them apart.
  - Built in the final code wave (no longer minors): C4 (`biased;` in the prompt's loop,
    `4f64222`: a tray click queued behind its phone's `Locked` is honoured), phone F1
    (`120ae4f`), F5 (`8d39f44`), C5 (`02a8f38`), and the suite's S-N1 (`6693f88`, item 54 step 5a
    looks for a late click), S-N2 (`53e2ff4`, item 51 restores Klipper only when its text holds
    the item's `lantern-agent-` tag) and S-N3 (`d1a35cb`).
- **Plan 8a (after the final review: every `minor (deferred)` line of the ledger that the three
  final reviews called OK-TO-DEFER; the final fix wave fixed Task 2 M3 and Task 3 M3):**
  - Task 1: the size-omitted check is tested on `tap` only (the serde attribute is the same on
    every variant); the runtime test proves the tree's bound at about 5/3x, the 2x bound is held
    by a const assert; `UiNode.f` is an unvalidated free string that `Debug` prints (the helper
    writes it from fixed letters only); a tree past `MAX_UI_NODES` is found only after building
    every node (about 22 MB peak, bounded by the 3 MiB check); `phones[].name` and
    `windows[].label` serialize `null` when unknown.
  - Task 2: `TestCodec` (the helper's host-test JSON reader) drops integers of 1e15 and above
    that the phone's decoder keeps (no test affected); the Router's reader may wait behind a big
    tree frame for its own reply (about 0.2 s per read at the 6 MB worst case).
  - Task 3: the RGB test uses one fixed chroma (the code was checked by the reviewer's probe);
    `shot.rs`'s comment says "as the shader does" though chroma is taken per 2×2 block, not
    bilinear.
  - Task 4: an agent's spawn meeting his own window of the same app sends it a token-less
    `focus` (Decision 16's accepted residual); a spawn after its phone's session ended can
    trigger an unasked connect offer (it only offers).
  - Task 5: `focused_on_phone` is set at an action's start even if its first frame never goes
    out (A6); the deadline may answer `timeout` for a finished action whose `done` is still
    queued (L4; `timeout` means "outcome unknown"); a committed `type` is answered
    `window_closed`/`session_ended` if its window or session ends during the 300 ms restore
    wait (A-R2-N1); the run loop's flush of owed releases is verified by reading only (A-N2).
  - Task 6: `lantern mcp`'s gesture limits are `ms` + 1 s rather than `ACT_MARGIN` (H-M5; the
    real margin is still at least 4 s); a failed state-file write in an agent item's own
    cleanup skips its closes (S-R2-N1; only a lost-answer window stays open, warned).
  - Final review: his mouse hovering over a window during an agent's long press or swipe may
    cancel the agent's gesture, never his (F3; device check only); a screenshot of a maximised
    window with busy content on a 4K screen can take longer than the 5 s limit and answer
    `timeout` (D2; never a hang); `lantern mcp` keeps one tree snapshot per window it has read
    until its connection changes (D3); an agent's reply queue in lanternd is capped by frame
    count, not bytes, and `lantern mcp`'s stdout queue is unbounded (D4; a screenshot is the
    largest frame).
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
    characters go as text, not keys.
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
  focus loss. Ledgered and since fixed by wave A: no test pinned the production 5 s access
  limit or `TOKEN_KEEP` (30 s); both are pinned now.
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
  - Access record (wave A): a lanternd crash between the `notif_access` write and the read-back
    leaves the record true unconfirmed; the phone still matches the setting at the next
    connection, only the one-time notice can be missed (m1). A first setup whose grant is
    unconfirmed shows two notices: "Lantern set up your phone", then "Lantern now shows …" at the
    next connection (m2).
  - Companion link (wave A, pre-existing): an old link's thread paused after its handshake can
    call `Notifs.linkUp` late, move the gate to the dead link and clear the new link's table;
    nothing is forwarded until the next relink (m4).
  - Suite (`device_test.py`): once the terminal is gone, the cleanup's output is discarded, not
    saved to a file; a SIGINT (Ctrl-C) during the final cleanup still cuts it (SIGTERM and
    SIGHUP are held). A signal that lands in the few bytecodes between a `finally:` and its
    cleanup block can still skip that block (theoretical). A test seam whose unset succeeded
    but whose lanternd restart was cut (Ctrl-C, or a failed restart with `LANTERN_SERIAL`
    already pinned) stays in the running lanternd's environment until its next restart.
  - Code comment: the `GrantGuard` doc comment in `daemon/companion.rs` still names "a switch
    to another phone" as a way a session start is dropped; nothing switches a phone away since
    Plan 4c.
  - Final review and its fix wave:
    - Golden vectors: none for a NUL, a lone surrogate or a 4-byte character ending at the cap,
      and the Java golden tests use the test codec, not the device's org.json (F5).
    - At quit the notifications task shows every queued notification before closing them; a
      backlog with a slow server can use up the 3 s bound and leave dead popups (M6).
    - A plain listener restart (a rebind) shows "notification access not granted" in `lantern
      status` during the gap (the existing message is reused).
    - No test for "no notification event overtakes a pending session end": the race needs a
      concurrent consumer and can't be triggered reliably.
    - `cli::daemon_finds_adb_in_home_local_bin_without_path` failed once under load (its marker
      file can be read between its creation and its write) and passed in every later run; add
      it to the known-flaky tests, or wait for non-empty content.
    - Run sheet step 1's `pm list packages` check prints his installed packages into the
      controller's transcript (console only, nothing in the repository).
    - Test gaps in `tools/test_acc.py` (the code is right): the after-reads re-check's journal
      comparison and its helper/journal flags, `reboot`'s write guard, and an unplugged-and-off
      phone through `restore-flags` survive a deliberate break.
- **Plan 7** (triaged by the final whole-branch review; Tasks 1 and 2's review minors were
  folded into Task 3 as binding rulings R4 and R5; the ledger's `minor (deferred)` lines R3-1,
  R3-2 (Task 4's third review) and C-R3-1 (Task 3's) were fixed in the final fix wave; none of
  these can send a PIN or leave a phone changed):
  - Unticking the Remember row of a phone that has no device record yet (plugged, never set up)
    writes a record holding only `pin_rejected`, so the phone becomes a "known" phone (as
    Connect and Disconnect already do). Accepted at Task 2's review.
  - In the undo, if the wallet delete succeeds but clearing `pin_rejected` fails, the undo line
    still says `saved PIN: forgotten` (a warning is logged; the flag only causes one more,
    harmless delete later). Accepted at Task 2's review.
  - B3 (Task 3's review, not changed by ruling): the extra forget lanternd queues after an undo
    is best effort when the undo runs as lanternd stops (its chore is aborted; design A10); the
    next Remove or untick deletes such an item.
  - B4 (Task 3's review, not changed; its cost is written into A15 and A16): an `unlock` frame
    queued to a session that then ends counts as sent, and a PIN wiped unsent because a new
    session was already live is forgotten too (that session's `Connected` reached the prompt
    first), so a cable blip in those seconds forgets a correct saved PIN and he types it once
    more.
  - B-R3-1 (Task 3's third review): closed by A18 (amendment (m)). It was: two lock stretches
    of one session carried the same stamp, so after a run-loop stall of 60 s or more an old "not
    sent" answer could end the tracking of a PIN typed later. Unchanged by A18: an earlier
    stretch's saved PIN can be typed at the next lock of the same session when he unlocks and
    relocks the phone by hand while the wallet lookup runs (up to 10 s on a slow wallet); it is
    then that lock's only automatic PIN and its result is credited to it, which is harmless (the
    same phone, its own PIN, one attempt). The one visible difference: that lock shows the plain
    "Unlock your {name}" notice until the result comes, where an automatic attempt otherwise
    shows none.
  - From the final fix wave's re-review (Minor, recorded, not fixed): (1) the phone's
    `unlock_result` carries no hand-off number, so when two attempts of one session both run
    out their 60 s, they share one late-result marker and a stale result can be credited to the
    later attempt: usually a correct saved PIN is forgotten and he types it once more, at worst
    one extra wrong attempt toward the lockout. (2) An untick that arrives while a PIN waits its
    up to 2 s for the run loop can still have that lock's one automatic PIN sent after it; the
    item is deleted after the result and the record ends clean. (3) A new session of the phone
    during that wait forgets a correct saved PIN that lanternd then refuses unsent (A16's cost,
    its window up to 2 s longer when the queue is full). (4) With an unreadable device record,
    Remove and `lantern undo-setup` print `saved PIN: forgotten` also when there was nothing to
    delete. (5) DAY-5's unwiped copies are two to three buffers per automatic unlock, not one.
  - DAY-3 (final review, ruled not fixed): the unit sets no `LimitCORE`, so a crash dump of
    lanternd could hold the PIN's unwiped copies. With the option on the PIN is already
    readable in KDE Wallet by any program running as him (README), and switching core dumps
    off would cost crash diagnosis.
  - DAY-5 (final review, ruled not fixed; known since Plan 4a): the `SecretPin` string and the
    encoded `unlock` frame are not wiped; with the option on there is one such copy per
    automatic unlock.
  - From Task 4's reviews (out of scope there): an extra device record left by a wireless-adb
    trial phone on 2026-11-22 (Lantern knows that phone as switched off; Remove it from the
    tray or leave it); `acc.py saved-pins` tells a missing Secret Service from other errors
    by busctl's error wording, unverified on his bus (any other wording still reads
    `UNKNOWN`, which stops the sheet's step 1); `journal pin` recognises a lanternd start by
    systemd's unit line or a new invocation id among the daemon's own entries (read as JSON;
    the windows lanternd opens are never read), and otherwise keeps the attempt in flight.
  - (Q1, the hub's `try_send` for lock events, is closed by amendment (f): an unbounded queue.)
  - The final review's F5 (the windows' journal entries not told apart by command line) was
    ruled wrong: see "Still unverified" for the fact read on his PC.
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
