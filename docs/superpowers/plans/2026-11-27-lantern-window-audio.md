# Lantern Window Audio Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

> **Standing instruction for execution:** device steps are DEFERRED to one acceptance run with
> Sahaj at the end (Task 7's run sheet). Implementers write and run every host test, the helper
> and companion builds (needed before `cargo test` in a fresh worktree) and the suite's
> self-tests, and write each task's `device_test.py` items. They run no `build.py install`, no
> `device_test.py`, no `adb` (the one exception is the fingerprint check's read-only `adb
> devices`) and nothing against a phone, the real lanternd, the real session bus or KDE Wallet.
> They report each device step as DEFERRED, never as done.

> **Audio rule for implementers (binding, every task):** no test, probe or check plays or records
> sound, loads or unloads a PipeWire module, or starts the real `pw-cat`, `pipewire` or `pactl`.
> Every test reaches those programs only as stubs in a scratch directory. Nothing touches
> Bluetooth, `bt-call-route.service` or `bt-call-mode`. The Motorola is in daily use for work
> meetings.

**Goal:** While an app is open in a Lantern window, everything it plays comes out of the PC as
that window's own stream (its own entry in KDE's volume applet), and the PC's default microphone
is that app's microphone, opened only while the app is recording; over Lantern's own link, per app
uid, with no Bluetooth, no root and no phone setting.

**Architecture:**
- **Helper:** `WindowAudio` (pure logic over a `Backend` interface) registers, per window and app
  uid, a sound rule and a microphone rule through Android's dynamic audio policy (`DeviceAudio`,
  reflection copied from spike S10's `AudioMix.java`), after `opened`; removes them at close, app
  exit and session end; counts them per uid. It sends the app's sound as audio frames (new frame
  kind 4) on the window's stream in 10 ms blocks, feeds PC microphone blocks into the app's
  recordings, and tells lanternd per window when the app starts and stops recording.
- **lanternd:** a new `audio` module owns one `pw-cat --playback` per playing window and one
  `pw-cat --record` per recording window, plus a `pipewire -c <generated conf>` child running
  PipeWire's echo canceller while any capture runs. Nothing it does can block the relay, the
  hub or a helper queue: bounded queues that drop the oldest audio, stuck or dead children killed
  and reported, restarted at most once per window per minute, every child killed with lanternd.
- **Wire:** protocol v1, additions only: frame kind 4 (audio), `audio_state` and `recording`
  (helper to lanternd, window stream), optional `open.sound` / `open.mic` (omitted when true),
  host-only `status_report.windows[].audio`.

**Tech Stack:** Rust (tokio processes, serde; no new crate: `tokio::process::Command::pre_exec` +
`libc::prctl(PR_SET_PDEATHSIG)` proven offline on 2026-11-27 in a scratch crate with this
workspace's `Cargo.lock`), Java (helper, `app_process`, hidden `android.media.audiopolicy` API by
reflection; a throwaway test APK built without Gradle), Python 3 (`tools/device_test.py`,
`tools/acc.py`, new `tools/audio_leak.py`, `unittest`), PipeWire 1.6 CLIs (`pw-cat`, `pipewire`,
`pactl`) as child processes (no audio crate is in the offline registry).

**Spec:** `docs/superpowers/specs/2026-11-27-lantern-window-audio-design.md` (binding; its
"Decisions" are Sahaj's, its "Planner's calls" are his to overturn; what planning found is already
folded into it. Task 7 adds an "Amendments from the build" section only for what the build
changes, which then wins over the text above it). Also read `docs/spikes/RESULTS.md` "S10" (the
binding phone numbers), `spikes/probe-shell/src/dev/lantern/probeshell/AudioMix.java` (the
working reflection), `spikes/probe-audio/` (the tone app this plan's test app copies),
`docs/protocol.md` ("Wire format", "Session rules", "Window IPC", "Status") and
`~/.hermes/skills/software-development/lantern-development/references/{host-test-isolation,device-acceptance}.md`.

**Spike:** S10 (2026-11-27, Motorola only; rows 13 and 14 are the helper's looper situation and
two holders for one uid). Unverified on Android 17 (the Xiaomi); the device items run there first.

## Base, order and the two stretches

Sahaj decided this is built right after Plans 8b and 8c. 8b is being built on branch
`plan8b-mcp` (worktree `.worktrees/plan8b`); 8c may or may not be built. Both edit the files this
plan's wiring needs (`host/proto/src/lib.rs`, `golden.rs`, `Msg/Router/Main.java`,
`RouterTest/ProtoTest.java`, `daemon/{ipc.rs,ipc_agents.rs,mod.rs}`, `window/*`,
`tools/device_test.py`, `tools/acc.py`, the docs). So the plan has two stretches:

- **Stretch 1 (Tasks 1–3) may start now, from `main` `87903fb`.** They add new files only, plus
  two lines in files no other plan touches: `pub mod audio;` in `host/lantern/src/lib.rs` and a
  `testaudio` target in `tools/build.py` (neither 8b's nor 8c's plan names `build.py`; checked).
  Nothing in Stretch 1 is reachable from the product until Stretch 2 wires it.
- **Stretch 2 (Tasks 4–7) starts only after 8b is merged into `main`** (and 8c, if it is built by
  then). Before Task 4 the controller rebases the plan branch onto the new `main`, runs the whole
  gate, records the new baseline counts, and checks every row of "What this plan assumes" below
  against the code as it then is, writing each difference into the ledger as a ruling. An
  implementer who finds a name changed follows the code and says so in its report.

**Baseline:** the controller runs the whole gate at the plan's base before Task 1 and writes the
counts into the ledger (cargo passed/failed/ignored, helper and companion host-JVM tests,
`test_device_test.py` and `test_acc.py` `Ran N`); every later count is compared with those, and
again after the Stretch 2 rebase. (Plan 8b's ledger gives cargo 985 passed at `main`; its helper
count 444 is after its own Task 2, so read the helper count at `87903fb` itself.)

## What this plan assumes (check before Task 4, after the rebase)

| # | Assumed (source at `87903fb`) | Used by |
|---|---|---|
| A1 | `Kind` has exactly `Control = 1, Video = 2, Input = 3`; `Kind::try_from` refuses others; the exhaustive `match frame.kind` sites are `window/mod.rs` (reader, ~line 174), `daemon/agent_input.rs` `counts_as_his_input` (~281) and `daemon/ipc.rs` `client_frame_for_helper` (~386). **8c edits `window/*`.** | Task 4 |
| A2 | Every `Control::Open { .. }` literal or full pattern is in `proto/src/lib.rs`, `proto/tests/golden.rs`, `lantern/src/daemon/{ipc.rs,ipc_agents.rs,ipc_phones_tests.rs,ipc_notif_tests.rs}`, `lantern/src/window/mod.rs`, `lantern/tests/{ipc.rs,common/agent_fixture.rs}` (`grep -rn 'Control::Open {' host`). **8c Task 3 (held windows, "open without a window") may add one.** | Task 4 |
| A3 | `WindowInfo { id, pkg, user, phone }` literals: `proto/src/lib.rs` (3), `daemon/ipc.rs` (1), `daemon/ipc_phones_tests.rs` (1), `tests/ipc.rs` (4) | Task 4 |
| A4 | `Hub::on_open`'s `Claim::New` arm knows `agents = self.agents_pid(pid)` before it builds and forwards the helper's `Control::Open` (`ipc.rs` ~2056–2091). **8c's held windows add a second open path; it must also send `sound:false, mic:false`.** | Task 5 |
| A5 | `Hub::release(win)` is the one place every window leaves the hub (client gone, `closed`, `session_down`) (`ipc.rs` ~1645). **8c's held windows may release elsewhere.** | Task 5 |
| A6 | `Hub::on_helper` handles window streams after the stream-0 block, drops the listed stream-0/host-only types, then forwards to the client (`ipc.rs` ~2368–2496); `Opened` is decoded there (`label` available). **8b/8c edit it.** | Tasks 4, 5 |
| A7 | `Router.Extras` holds `ime, clip, unlock, openFailed, notifOpen, uiTree, uiType`; **8b adds its lock/clip methods.** `Router.closeWindow` is the one close path, also in `teardown`; `Router.open` sends `opened` through `wn.ready` | Task 4 |
| A8 | `Msg.TYPES` (8a's list; **8b adds `lock_query`, `lock_state`, `clip_read`, `clip_write`, `clip_result`**) | Task 4 |
| A9 | `Main.serve`'s `finally` after `router.run()` starts with `uiTree.close()` | Task 4 |
| A10 | `Settings` has 5 keys, `Key::ALL: [Key; 5]` (`settings.rs`); neither 8b nor 8c adds a key | Task 5 |
| A11 | Tray row ids in use: 1, 4–12, 14, 16, 17, per phone `100 * slot + 0..3` and `+ 50`; retired, never reused: 2, 3, 13 **and 15** (`tray/menu.rs` comment "Row 15 … is retired"). Neither 8b nor 8c adds a row. This plan takes **18, 19, 20**. | Task 5 |
| A12 | `tools/device_test.py` numbers items by their position in `ITEMS` (`chosen_items`: `enumerate(ITEMS, 1)`). 8a ends at 50; 8b appends 51–54; 8c (if built) 55–56 (8b's pre-flight scan, "Also affects 8c"). **This plan appends six items: 57–62 if 8c is built, 55–60 if not.** The controller rules the numbers after the rebase and replaces them everywhere in this plan's later task briefs. | Tasks 6, 7 |
| A13 | `TEST_SEAMS`, `manager_env`, `cleanup_block`, `final_cleanup`, `preflight`, `logcat_since`, `agent_open`, `agent_window_steps`, `AGENT_ITEMS`, `lanternd_pid`, `settings_file` exist in `device_test.py` with 8a's shapes | Task 6 |
| A14 | Golden file names: 8b adds `control_{lock_query,lock_state,locked_agent,clip_read,clip_write,clip_result,clip_result_err,agent_reply_unlock}.bin`, 8c `control_keyframe.bin`; this plan's four names collide with none | Task 4 |
| A15 | `host/lantern/tests/common/agent_fixture.rs` (`FakeHelper`, `start_daemon_parts`, `open_window`, `status`, `rig`, `agent_parts`, `FakeAgent`) is included by `#[path]`; this plan includes it and never edits it | Task 5 |
| A16 | `Parts` derives `Default` and every test literal uses `..Default::default()` (8b scan A9) | Task 5 |

Rows A1, A2, A4, A5, A6, A7, A8, A12 and A14 depend on 8b/8c.

## Evidence-gated decision (above Task 1): echo cancellation's default

The echo canceller is built and on by default (`echo_cancel = true`). Whether it removes this
PC's bleed is not measured (RESULTS "S10", last paragraph). The acceptance run measures it with
`tools/audio_leak.py measure` (Task 2) on Sahaj's PC, earphones plugged in and out of his ears:
- **PASS** (the canceller came up and every measured tone's leak is at least 15 dB lower with it):
  the default stays on; nothing else is built.
- **FAIL** (less than 15 dB at any tone) or **CANNOT_START** (the canceller's source never
  appeared): a one-line follow-up commit makes `echo_cancel` default false (settings default,
  `HEADER`, README) and the result goes to Sahaj with the design's two other ways out (the
  laptop's built-in microphone as the default input; a lower capture gain). The canceller's
  configuration is the first suspect for CANNOT_START; the tool prints which step failed.
- **NO_LEAK** (no leak above the noise floor even without the canceller, e.g. nothing plugged
  into the jack) or **not measured:** not decided. The branch merges only after a measurement or
  Sahaj's explicit word on the default; HANDOFF records it as open.

## Decisions made in this plan (Sahaj may override)

1. **Names.** Frame kind 4 `Audio`; payload `u64 pts_us`, `u8 format` (1 = s16le, 48 kHz,
   stereo), samples (whole stereo frames, 4..=9600 bytes; 10 ms = 1920 bytes in practice).
   `pts_us` is the sender's monotonic clock at the block's first sample, for counters only; no
   side schedules by it. Messages `audio_state` and `recording`, fields `open.sound`/`open.mic`,
   status `windows[].audio`. Settings keys `app_sound`, `pc_microphone`, `echo_cancel` (all
   default true). Tray rows 18 "Play window apps' sound on this PC (new windows)", 19 "Use this
   PC's microphone in window apps (on: new windows; off: at once)", 20 "Remove echo from the
   microphone".
2. **Stream 0 is reserved for the later whole-phone sound** (design): an audio frame on stream 0
   is a protocol error at the helper and is dropped (debug line) at lanternd.
3. **Only app uids get rules.** A window whose app's uid has an app id below 10000 (`uid %
   100000 < 10000`: Settings and other `android.uid.system` apps are uid 1000) gets neither rule
   and reports both halves `unavailable` "a system app's sound stays on the phone". A rule for
   uid 1000 would take every system-uid stream (system sounds, other system apps). (Design, "Phone
   side".)
4. **Shared uids.** Rules are counted per uid. When two open windows share a uid (a shared-uid
   app), the sound goes to the window with the lowest id; microphone blocks are taken from any of
   them; `recording` goes to each.
5. **The helper always feeds the microphone rule.** When no PC block has arrived for 20 ms it
   writes a 10 ms block of zeros, so the app records silence instead of stalling (the design's
   "when nothing arrives the app records silence"; the spike always wrote).
6. **The capture follows the PC's default input.** At each capture start lanternd reads
   `pactl get-default-source`; empty, unreadable or a name ending in `.monitor` refuses the capture
   (status says why). Otherwise `pw-cat --record` runs **without** `--target`, so a default input
   he changes mid-call is followed. With echo cancellation the target is the canceller's source
   by name. The playback has no `--target` either (it follows the default output).
7. **Echo canceller configuration** (started with exactly this text on Sahaj's PC on 2026-11-27,
   RESULTS "S10" last paragraph: the source appeared within 3 s, the default sink and source did
   not change, other programs kept their links, nothing was left afterwards; its *effect* on the
   bleed is unmeasured, the measuring tool finds out): a child `pipewire -c $XDG_RUNTIME_DIR/lantern/echo-cancel.conf` (a client process
   modelled on `/usr/share/pipewire/filter-chain.conf`) loading `libpipewire-module-echo-cancel`
   with `library.name = aec/libspa-aec-webrtc`, `monitor.mode = true` (the reference is the
   default output's monitor, i.e. everything the PC plays), source node
   `lantern.echo-cancel.source` with `priority.session = 0`, `node.passive = true` on its capture
   and reference streams, `aec.args = { webrtc.gain_control = false }`. Started at the first
   capture that wants it, ended with the last; it counts as up once `pactl list short sources`
   lists its source (polled every 100 ms, `EC_READY = 3 s`).
8. **Numbers.** Player: `pw-cat --latency 40ms` (the design's 40 ms jitter target), a lanternd ring
   of `PLAYER_RING = 10` blocks (100 ms) that drops the oldest. Capture: `--latency 20ms`, 1920-byte
   blocks, sent to the helper only while its queue (64) has at least `MIC_RESERVE = 16` free slots,
   else dropped and counted. Helper microphone queue `MIC_QUEUE = 10` blocks, oldest dropped. A
   child whose pending write has not finished for `STUCK = 2 s`, or a capture that produced
   nothing for `STUCK`, is killed. `RESTART_EVERY = 60 s` per window and direction.
9. **KDE naming.** Player and capture streams carry `application.name = "<label> — <phone name>"`,
   `media.name = "<label>"` (the package when no label), `application.icon-name = "smartphone"`
   (the tray's icon), and `node.name = "lantern-sound-<win>"` / `"lantern-mic-<win>"`. The phone's
   label is escaped for SPA JSON (`\` and `"` escaped, control characters replaced by spaces).
10. **No audio part, no audio.** A hub without an audio part (`Parts.audio == None`: tests,
    `run_loop`) sends `sound:false, mic:false` in every forwarded `open`, so the app keeps the
    phone's own speaker and microphone instead of going silent.
11. **Test seams** (lanternd, env, test only): `LANTERN_DEBUG_AUDIO_SINK` (the player's
    `--target`), `LANTERN_DEBUG_AUDIO_SOURCE` (replaces the default-source read; with it set the
    echo canceller is never started and the window's echo state is `off`, so no automatic item can
    reach his real microphone through the canceller), `LANTERN_AUDIO_TOOLS` (a directory that
    holds `pw-cat`, `pipewire` and `pactl`; tests point it at stubs or at a missing path). Phone
    seam: `/data/local/tmp/lantern-test-audio-cap` holding `1`..`5` caps the number of uids with
    rules (read once per helper session; absent or anything else: no cap). The cap refuses the
    same way Android's `-1` does, so the item exercises the real refusal path.
12. **The rule limit is tested with the cap, not with six real apps** (design, Anti-goals).
13. **Device items 57–62** (A12) and the run sheet "Window audio device acceptance" (Task 7).

**Known minor issues, not folded:** none in the code this plan changes is made worse. The Router's
reader may wait behind a big tree frame (HANDOFF, Plan 8a minors) and video frames share the
link with audio; a burst of video can delay audio blocks, which the player's ring absorbs.

## Global Constraints

- Phones: Xiaomi 11T Pro `20e9318` (swipe, Android 17), Motorola edge 50 pro `ZD222LMDFV` (PIN,
  Android 16, Intune work profile user 10). No root. PC: PipeWire 1.6.2, `pw-cat`, `pipewire`,
  `pactl`, `pw-link` in `/usr/bin`.
- **Protocol stays v1: additions only.** Every existing golden keeps its bytes (`git diff --stat
  host/proto/golden` shows only the four new files). New: frame kind 4; helper→lanternd
  `audio_state`, `recording` (window stream N); lanternd→helper optional `open.sound`, `open.mic`
  (absent = true); host-only `status_report.windows[].audio` (absent = no audio decision). The
  helper jar ships inside `lantern`; `build.py install` restarts lanternd, so an old helper never
  meets a new lanternd.
- **Phone facts this plan rests on (S10, cite, do not re-derive):** `registerAudioPolicy` from the
  shell uid with one `AudioMix` per policy, `RULE_MATCH_UID` (4), `ROUTE_FLAG_LOOP_BACK` (2), PCM
  16 bit, 48000 Hz, `CHANNEL_OUT_STEREO`; sound = players mix + `createAudioRecordSink(mix)`;
  microphone = `setTargetMixRole(MIX_ROLE_INJECTOR = 1)` **before** `addMixRule`, +
  `createAudioTrackSource(mix)`; returns 0, or **-1 when the phone has no room** (10 mixes fit);
  takeover within about a second; removal on `kill -9` in about 0.6 s; uid by
  `IPackageManager.getPackageUid(pkg, 0L, user)` (work profile too); recording edges by
  `registerAudioRecordingCallback` on a `HandlerThread` (0.3 s / 0.4 s), uid by the hidden
  `AudioRecordingConfiguration.getClientUid()`; no setting changed.
- **Anti-goals, each a rule with the test that catches its breach:**
  - The PC's microphone reaches an app only while that window's app records, never after its
    window closed, never for an agent-opened window, never with `pc_microphone` off. Tests: Task 2
    `capture_only_between_recording_on_and_off`, `mic_off_kills_every_capture_and_blocks_them`;
    Task 5 `agent_window_gets_no_audio_and_no_capture`, `capture_ends_when_the_window_closes`,
    `pc_microphone_off_closes_captures_at_once`; device items 58, 59, 60.
  - Never record what the PC plays: lanternd's capture never names a monitor. Tests: Task 2
    `capture_refuses_a_monitor_default`, `capture_args_never_name_a_monitor`; device item 58 reads
    `pw-link -l`.
  - The phone left changed: no setting written, nothing journaled; rules die with the helper.
    Tests: Task 1 `device_audio_never_touches_settings` (static), Task 4
    `close_window_releases_its_rules` and `teardown_releases_every_rule`; device items 57 (settings
    table before, during, after) and 61 (helper killed mid-sound).
  - Audio never stalls the picture or the keyboard: nothing on the relay, the hub, the Router's
    control thread or a helper queue waits on audio. Tests: Task 1
    `mic_in_never_blocks_the_caller`; Task 2 `stuck_player_is_killed_and_sound_never_blocks`;
    Task 5 `full_helper_queue_drops_mic_blocks_not_control`.
  - A refused rule never fails the open. Tests: Task 1 `refused_rule_reports_the_limit`; Task 4
    `open_with_a_throwing_audio_hook_still_opens`; device item 62.
  - A session never fails because of audio. Tests: Task 1 `broken_backend_reports_unavailable`
    (the backend Main falls back to when `DeviceAudio` cannot be built), Task 4
    `open_with_a_throwing_audio_hook_still_opens`.
  - Nothing of a call in a log: no sample, no per-app level, counts and states only. Tests: Task 1
    `audio_logs_counts_only`, Task 2 `audio_logs_no_samples`, Task 5 `hub_audio_logs_no_samples`.
- **Every listener has its own looper thread** (must-have 8): `DeviceAudio` builds each policy with
  `AudioPolicy.Builder.setLooper(<lantern-audio-events looper>)` and registers the recording
  callback with a `Handler` on that `HandlerThread`; the helper's main looper never runs (measured
  on the Motorola this way, S10 row 13: registration from a plain thread, with `setLooper`). Test:
  Task 1 `device_audio_uses_its_own_looper` (static).
- **Children die with lanternd:** every child is spawned from async context (never inside
  `spawn_blocking`) with `kill_on_drop(true)` and a `pre_exec` that sets
  `prctl(PR_SET_PDEATHSIG, SIGKILL)` and exits if the parent already changed. Test: Task 2
  `children_die_when_their_owner_is_killed` (a re-executed test process is `kill -9`ed).
- **Host test isolation (binding, every task).** Paste
  `~/.hermes/skills/software-development/lantern-development/references/host-test-isolation.md`
  into `implementer-common.md`, with 8a's additions. In addition: every audio test uses
  `Programs::in_dir(<scratch stub dir>)`; every spawned `lantern daemon` in any test gets
  `LANTERN_AUDIO_TOOLS=<missing scratch path>`; stubs are `#!/bin/sh` scripts written by the test,
  each records its argv and pid to files in its scratch dir; Python self-test fakes start under
  `/proc/self/exe` with a tripwire directory before `/usr/bin` (the reference's rule). Keep
  `TMPDIR` short (`~/.hermes/cache/scratch/wa`).
- **Orphan check (every implementer, every fix round):** besides the fingerprint check of Plan 8a's
  Global Constraints, `pgrep -af 'pw-cat|pipewire -c|pactl'` lists no process whose arguments or
  path name a scratch directory, before and after the full gate.
- **Log assertions** use `crate::test_log` (unit) or `tests/common::capture` (integration) on a
  `current_thread` runtime; synthetic secret `zq7-agent-secret-5813`; samples in tests are
  built from that string's bytes where a test checks that no sample reaches a log.
- **The repo is public:** no installed app's name beyond what the design names; device items use
  only the test app and the companion; a package of user 10 in the run sheet comes from a file in
  the backup directory, never argv.
- Commits: one per task (fix rounds add their own), the message given in the task, `git -c
  user.name='Sahaj Jain' -c user.email='jainsahaj@gmail.com' commit`, named paths only.

## Review Focus

1. **The app goes quiet for minutes, then plays again** (a call on hold, a muted meeting): the
   helper sends nothing while silent, the player is not killed for "stuck" (stuck counts only a
   write that is pending), and the first block after the pause is played. Pinned by Task 2
   `idle_player_is_not_stuck`.
2. **PipeWire is not running or `pw-cat` is missing** (an audio session restart, a stripped PC):
   one log line and an `unavailable` status per window per minute, no restart storm, video and
   input unaffected. Pinned by Task 2 `missing_pw_cat_is_reported_once_a_minute`.
3. **He switches the PC's default input or output mid-call** (plugs a headset, picks the laptop
   microphone): both streams follow, because neither names a target. Pinned by Task 2
   `default_source_capture_has_no_target` and `player_args_are_exact`.
4. **The window closes while its capture is still starting** (waiting for the echo canceller's
   source): nothing is left running and no late capture starts. Pinned by Task 2
   `close_during_echo_wait_leaves_nothing`.
5. **The same app is open on both phones and both play:** two players, two volume-applet
   entries, blocks never cross windows. Pinned by Task 5 `two_phones_same_app_get_two_players`.

---

## File Structure

```
Stretch 1
android/helper/src/dev/lantern/helper/{AudioBlock,WindowAudio,DeviceAudio}.java (NEW)                    T1
android/helper/test/dev/lantern/helper/{AudioBlockTest,WindowAudioTest}.java (NEW)                         T1
host/lantern/src/audio/{mod.rs,ring.rs,child.rs,player.rs,capture.rs,echo.rs} (NEW), src/lib.rs (1 line)   T2
host/lantern/tests/audio_children.rs (NEW), tools/audio_leak.py, tools/test_audio_leak.py (NEW)             T2
android/testaudio/** (NEW), android/companion/test/dev/lantern/companion/AudioPermissionTest.java (NEW),
  tools/build.py (target testaudio)                                                                        T3
Stretch 2
host/proto/src/lib.rs, host/proto/tests/golden.rs, host/proto/golden/*.bin (4 NEW),
  android/helper/src/…/{Proto,Msg,Router,Main}.java, test/…/{RouterTest,ProtoTest}.java,
  host/lantern/src/{window/mod.rs,daemon/agent_input.rs,daemon/ipc.rs} (Kind arms, Open/WindowInfo
  literals), every file of A2/A3, docs/protocol.md                                                         T4
host/lantern/src/daemon/{ipc.rs,mod.rs}, daemon/ipc_audio.rs (NEW), src/settings.rs, src/tray/{menu,mod}.rs,
  tests/audio.rs (NEW), tests/tray.rs                                                                       T5
tools/device_test.py (items 57-62), tools/test_device_test.py                                              T6
docs/protocol.md, README.md, docs/HANDOFF.md, the design doc, tools/acc.py, tools/test_acc.py               T7
```

Test commands:
- Host: `cd host && export PATH="$HOME/.cargo/bin:$PATH" && cargo test --workspace --offline --no-fail-fast`
- Lint: `cargo clippy --workspace --offline --all-targets -- -D warnings` and `cargo fmt --check`
- Helper and companion (a fresh worktree needs both before `cargo test`): `source
  ~/.local/opt/pd-toolchain/env.sh && python3 tools/build.py all`; test app: `python3
  tools/build.py testaudio`
- Goldens: `git status --porcelain host/proto/golden` lists only the four new files (Task 4),
  nothing after.
- Tool self-tests: `TMPDIR=$(mktemp -d -p ~/.hermes/cache/scratch/wa) python3 -m unittest
  tools/test_audio_leak.py tools/test_device_test.py tools/test_acc.py -v` (compare each `Ran N`
  with the ledger), also once under `env -i HOME=<scratch> PATH=/usr/bin:/bin`.
- Suite syntax: `python3 -m py_compile tools/device_test.py && python3 tools/device_test.py --help`

---

### Task 1: The helper's window audio (`WindowAudio`, `DeviceAudio`, `AudioBlock`) — Stretch 1

**Files:**
- Create: `android/helper/src/dev/lantern/helper/AudioBlock.java` (pure)
- Create: `android/helper/src/dev/lantern/helper/WindowAudio.java` (pure; with nested `Backend`,
  `SoundRule`, `MicRule`, `Out`, `Refused`, `Capped`)
- Create: `android/helper/src/dev/lantern/helper/DeviceAudio.java` (Android only, never loaded by
  host tests)
- Test: `android/helper/test/dev/lantern/helper/{AudioBlockTest,WindowAudioTest}.java` (new; each
  case listed in the class's own `main()` case table, as `UiTreeTest` does)

**Interfaces:**
- Consumes: `Msg` (`of`, `put`), `DeviceUsers.call` (reflection style), scrcpy's
  `FakeContext.get()` (the helper's `Droid.prepare()` already ran `Workarounds.apply()`).
- Produces (package `dev.lantern.helper`), used by Task 4:
  - `AudioBlock`: `static final int FORMAT = 1`, `HEADER = 9`, `BLOCK_BYTES = 1920`,
    `MAX_SAMPLES = 9600`; fields `final long ptsUs; final int format; final byte[] samples`;
    `static byte[] encode(long ptsUs, byte[] samples, int off, int len)`; `static AudioBlock
    decode(byte[] payload) throws IOException` (messages name sizes and the format number only);
    `static boolean silent(byte[] b, int off, int len)` (every byte zero).
  - `WindowAudio(Backend backend, Out out, ExecutorService exec, ThreadFactory threads,
    Consumer<String> log)`; `void open(int win, String pkg, int user, boolean sound, boolean
    mic)`; `void close(int win)`; `void micIn(int win, AudioBlock block)`; `void close()`. Every
    method returns at once: registration, release and pumping run on `exec` and on pump threads
    from `threads`. `close()` waits at most `CLOSE_MS = 2000` in total.
  - `WindowAudio.Out`: `void sound(int win, long ptsUs, byte[] samples, int len)`; `void send(int
    win, Msg m)`.
  - `WindowAudio.Backend`: `int uid(String pkg, int user) throws Exception`; `SoundRule
    sound(int uid) throws Refused, Exception`; `MicRule mic(int uid) throws Refused, Exception`;
    `AutoCloseable watch(Consumer<Set<Integer>> recordingUids) throws Exception` (null: the phone
    cannot say which uid records); `Set<Integer> recordingNow() throws Exception`.
  - `WindowAudio.SoundRule`: `int read(byte[] buf, int off, int len) throws IOException` (blocks;
    `<= 0` ends the rule); `void release()` (unblocks a waiting `read`).
    `WindowAudio.MicRule`: `void write(byte[] buf, int off, int len) throws IOException` (blocks
    at real-time pace); `void release()`.
  - `WindowAudio.Refused extends Exception` (the phone has no room).
  - `WindowAudio.Capped implements Backend`: `Capped(Backend inner, int maxUids)`; `static final
    String CAP_FILE = "/data/local/tmp/lantern-test-audio-cap"`; `static int parseCap(String
    text)` (`"1"`..`"5"`, trimmed → that number; anything else, `null` included → 0 = no cap).
  - `WindowAudio.Broken implements Backend`: `Broken(Throwable why)`; every method throws
    `IllegalStateException` named after `why`'s simple class, so each window reports
    `unavailable` "audio rule failed (<class>)" (Main's fallback, Task 4).
  - Message texts (`static final String`): `MSG_LIMIT = "the phone's limit of audio rules is
    reached"`, `MSG_NO_UID = "the app's uid could not be read"`, `MSG_SYSTEM = "a system app's
    sound stays on the phone"`, `MSG_FAILED = "audio rule failed (%s)"` (exception simple class
    name), `MSG_NO_WATCH = "the phone does not say when the app records"`, `MSG_STOPPED = "audio
    stopped (%s)"`. Constants `MIC_QUEUE = 10`, `MIC_IDLE_MS = 20`, `JOIN_MS = 1000`.
  - `DeviceAudio implements WindowAudio.Backend`: `DeviceAudio(Consumer<String> log)`; `void
    close()` (quits its `HandlerThread "lantern-audio-events"`).

**Behaviour the tests pin (the implementer writes the bodies):**
- `open`: on `exec`: `uid(pkg, user)` (throw → both halves `unavailable` `MSG_NO_UID`); app id
  `uid % 100000 < 10000` → both `unavailable` `MSG_SYSTEM` (Decision 3); for each wanted half not
  yet held for that uid: register (`Refused` → `unavailable` `MSG_LIMIT`; other throw →
  `unavailable` `MSG_FAILED` with the class only; the other half is still tried); an unwanted
  half is `off`. Then one `audio_state{sound, mic, sound_msg?, mic_msg?}` on the window's stream
  (each `*_msg` only with `unavailable`). A mic half that is `on` then starts the recording
  watch if none runs (`watch` returning null → release that mic rule, half `unavailable`
  `MSG_NO_WATCH`) and reads `recordingNow()` once: if the uid records, `recording{on:true}`.
- Sound pump (one thread per uid): reads `BLOCK_BYTES`; a silent block is not sent; a block goes to
  `Out.sound` of the lowest open window id of that uid. A `read` that throws or returns `<= 0`
  while not released: release the rule, `audio_state` with sound `unavailable` `MSG_STOPPED`.
- Mic pump (one thread per uid): takes the next queued block or, after `MIC_IDLE_MS` with none,
  a zero block of `BLOCK_BYTES`, and writes it. `micIn` drops a block for a window whose uid has
  no mic rule (counted), else enqueues it, dropping the oldest past `MIC_QUEUE` (counted).
- Recording watch: on each callback, for every open window whose mic half is `on`, a change of
  "its uid records" sends one `recording{on}` on that window's stream (edges only).
- `close(win)`: the window's halves leave the per-uid count; a rule whose count reaches 0 is
  released (pump stopped and joined at most `JOIN_MS`, then `release()`). Nothing is sent for a
  closed window afterwards. The watch stops when no mic rule is left.
- Logs: `audio: win=<n> uid_user=<u> sound=<state> mic=<state>`, `audio: released uid_user=<u>`,
  `audio: win=<n> recording=<bool>`, `audio: dropped mic=<n> no_rule=<n>` (at close); never a
  sample, level or exception message.
- `DeviceAudio`: as `AudioMix.mix`/`register`/`unregister`, plus `setLooper` on each
  `AudioPolicy.Builder` (a missing method is logged once and the build continues), registration
  result `-1` → `Refused`, any other non-zero → `IllegalStateException`; `uid` through
  `ActivityThread.getPackageManager()` `getPackageUid(pkg, 0L, user)`; `watch` checks
  `AudioRecordingConfiguration.class.getMethod("getClientUid")` first (absent → null) and
  registers the callback with `new Handler(eventsThread.getLooper())`; a config whose uid read
  throws is skipped and counted. `SoundRule.release` stops the `AudioRecord` (unblocking `read`),
  releases it and unregisters the policy; `MicRule` likewise for the `AudioTrack`.

- [ ] **Step 1: Write the failing tests** (`WindowAudioTest` with a `FakeBackend` recording every
  call, fake rules driven by queues and latches, a direct executor and a thread factory that
  records the threads it made; `AudioBlockTest` pure):
  - `AudioBlockTest`: `encode_decode_roundtrip` (pts 1000000, 8 bytes `[1,0,2,0,-1,-1,0,-128]` →
    same fields; encoded length 17); `decode_rejects_bad_format` (format 2 → IOException whose
    message contains `2` and no sample byte); `decode_rejects_partial_frames` (6 sample bytes);
    `decode_rejects_empty` (header only); `decode_rejects_oversize` (9604 bytes);
    `decode_rejects_short_header` (8 bytes); `silent_detects_all_zero` (1920 zeros true; one
    byte 1 false).
  - `open_registers_sound_and_mic_for_the_apps_uid`: `open(3, "dev.lantern.test.audio", 0,
    true, true)`, fake uid 10123 → calls `uid(pkg,0)`, `sound(10123)`, `mic(10123)` once each;
    `Out.send(3, audio_state{sound:"on", mic:"on"})` with no `*_msg`.
  - `unwanted_halves_register_nothing`: `open(3, …, false, false)` → no `sound`/`mic` call;
    `audio_state{sound:"off", mic:"off"}`.
  - `refused_rule_reports_the_limit`: `sound` throws `Refused` → sound `unavailable`,
    `sound_msg` == `MSG_LIMIT`, `mic` still called and `on`.
  - `uid_read_failure_reports_both_unavailable` (`MSG_NO_UID` twice; no register call).
  - `system_uid_gets_no_rule`: uid 1000 → no register call, both `unavailable` `MSG_SYSTEM`;
    uid 1010123 (user 10, app id 10123) → registered.
  - `throw_reports_the_class_only`: `sound` throws `IllegalStateException("zq7-agent-secret-5813")`
    → `sound_msg` == `"audio rule failed (IllegalStateException)"`; no log line and no message
    contains `zq7`.
  - `rules_are_counted_per_uid`: windows 3 and 4, same uid → one `sound` and one `mic` call;
    `close(3)` → no release; `close(4)` → each rule released once.
  - `sound_goes_to_the_lowest_window_of_the_uid`: windows 4 then 3 on one uid → blocks to 3;
    after `close(3)` → to 4.
  - `silent_blocks_are_not_sent`: the fake sink yields zero, non-zero, zero blocks of 1920 →
    exactly one `Out.sound` of 1920 bytes.
  - `read_failure_reports_stopped`: the fake `read` throws `java.io.IOException` → rule released,
    `audio_state` sound `unavailable` `"audio stopped (IOException)"`.
  - `mic_in_never_blocks_the_caller`: the fake mic `write` waits on a closed latch; 100 `micIn`
    calls return while it is closed; after the latch opens the fake receives the newest 10 blocks
    in order (plus the one in flight); the close log line says `dropped mic=89`.
  - `mic_is_fed_zeros_when_nothing_arrives`: no `micIn` for 50 ms of fake time → the fake mic
    received at least one 1920-byte all-zero block.
  - `mic_for_a_window_without_a_mic_rule_is_dropped`: `open(…, true, false)`, `micIn` → no
    write; counted as `no_rule=1`.
  - `recording_edges_per_window`: watch callback `{10123}` → one `recording{on:true}` on stream
    3; `{10123}` again → nothing; `{}` → one `recording{on:false}`; a window with mic `off` gets
    none.
  - `recording_now_is_read_after_the_mic_rule`: `recordingNow()` returns `{10123}` → the first
    `recording{on:true}` follows the `audio_state`.
  - `no_watch_makes_the_mic_unavailable`: `watch` returns null → the mic rule is released and the
    `audio_state` says mic `unavailable` `MSG_NO_WATCH`; sound stays `on`.
  - `close_window_sends_nothing_after`: blocks produced after `close(3)` never reach `Out`.
  - `close_all_releases_everything`: three uids → `close()` releases six rules even when one
    `release()` throws; returns within `CLOSE_MS` with a `read` that never returns until
    `release()`.
  - `capped_backend_refuses_past_the_cap`: `Capped(fake, 1)` → the second uid's `sound` throws
    `Refused`; the first uid's second window still shares its rules; after the first uid is
    released, a new uid gets rules.
  - `parse_cap`: `"1"`→1, `" 5\n"`→5, `"0"`, `"6"`, `"x"`, `""`, `null` → 0.
  - `broken_backend_reports_unavailable`: `new Broken(new UnsatisfiedLinkError())`, `open(3, …,
    true, true)` returns and sends `audio_state` with both halves `unavailable` and both msgs
    `"audio rule failed (IllegalStateException)"`; `close()` returns.
  - `audio_logs_counts_only`: a session of the cases above with samples built from the bytes of
    `zq7-agent-secret-5813` → no log line contains `zq7` or any sample value as text.
  - `device_audio_never_touches_settings` (static, comments stripped, repo-root-relative path as
    `UiTreeTest` reads sources): `DeviceAudio.java` and `WindowAudio.java` contain none of
    `Settings`, `settings put`, `setMode`, `setCommunicationDevice`, `setStreamVolume`,
    `setSpeakerphoneOn`.
  - `device_audio_uses_its_own_looper` (static): `DeviceAudio.java` contains `new HandlerThread(`,
    `setLooper` and `registerAudioRecordingCallback(` and does not contain `getMainLooper` or
    `Looper.loop`.
- [ ] **Step 2: Run** `source ~/.local/opt/pd-toolchain/env.sh && python3 tools/build.py helper`;
  the new tests fail (classes missing).
- [ ] **Step 3: Implement** the three classes per the Interfaces and Behaviour above. Copy the
  reflection from `AudioMix.java` (`mix`, `register`, `unregister`) and the uid read from
  `UidProbe.java` case 0.
- [ ] **Step 4: Run** `python3 tools/build.py all` (every `*Test: N passed`; helper count = the
  baseline + 31 new cases), then `cargo test --workspace --offline --no-fail-fast` (the jar is
  embedded).
- [ ] **Step 5: Commit** `feat(helper): per-window audio rules (sound and microphone per app uid,
  counted per uid, never failing an open) with the Android backend and the audio block codec
  (not wired yet)`.
- [ ] **Device check (DEFERRED to Task 7's run sheet, items 57–62).**

---

### Task 2: lanternd's audio children (`audio` module) and the leak measuring tool — Stretch 1

**Files:**
- Create: `host/lantern/src/audio/{mod.rs,ring.rs,child.rs,player.rs,capture.rs,echo.rs}`
- Modify: `host/lantern/src/lib.rs` (`pub mod audio;`, nothing else)
- Create: `host/lantern/tests/audio_children.rs` (the PDEATHSIG test)
- Create: `tools/audio_leak.py`, `tools/test_audio_leak.py`

**Interfaces:**
- Consumes: `tokio::process`, `libc`, `crate::test_log`.
- Produces (`lantern::audio::…`), used by Task 5:
  - Constants: `RATE: u32 = 48_000`, `BLOCK_BYTES: usize = 1920`, `PLAYER_RING: usize = 10`,
    `STUCK: Duration = 2 s`, `RESTART_EVERY: Duration = 60 s`, `EC_READY: Duration = 3 s`,
    `TOOL_LIMIT: Duration = 2 s` (one `pactl` call), `EC_SOURCE: &str =
    "lantern.echo-cancel.source"`, `SINK_SEAM = "LANTERN_DEBUG_AUDIO_SINK"`, `SOURCE_SEAM =
    "LANTERN_DEBUG_AUDIO_SOURCE"`, `TOOLS_ENV = "LANTERN_AUDIO_TOOLS"`.
  - Texts (`pub const &str`): `PLAYER_FAILED = "the PC player stopped; Lantern restarts it within
    a minute"`, `CAPTURE_FAILED = "the PC microphone stopped; Lantern restarts it within a
    minute"`, `NO_INPUT = "the PC's default input could not be read"`, `MONITOR_INPUT = "the PC's
    default input is a monitor of an output; Lantern does not record it"`, `MIC_SETTING_OFF = "PC
    microphone turned off in Lantern settings"`.
  - `pub struct Programs { pub pw_cat: PathBuf, pub pipewire: PathBuf, pub pactl: PathBuf }`;
    `Programs::from_env() -> Self` (`$LANTERN_AUDIO_TOOLS/<name>` when set, else the bare name);
    `Programs::in_dir(dir: &Path) -> Self`.
  - `pub struct AudioConfig { pub programs: Programs, pub runtime_dir: PathBuf, pub sink:
    Option<String>, pub source: Option<String>, pub stuck: Duration, pub restart_every: Duration,
    pub ec_ready: Duration }`; `AudioConfig::from_env(runtime_dir: PathBuf) -> Self` (seams from
    `SINK_SEAM`/`SOURCE_SEAM`, empty = unset; limits = the constants).
  - `pub trait MicOut: Send + Sync + 'static { fn offer(&self, samples: Vec<u8>) -> bool; }`
    (never blocks; false = dropped).
  - `pub struct WindowMeta { pub app: String, pub phone: String }`.
  - `#[derive(Debug, Clone, PartialEq, Eq)] pub enum PcState { Idle, Running, Failed(&'static
    str), Refused(&'static str) }`; `#[derive(Debug, Clone, Copy, PartialEq, Eq)] pub enum
    EchoUse { On, Off, Unavailable }`; `#[derive(Debug, Clone, PartialEq, Eq)] pub struct WinPc {
    pub player: PcState, pub capture: PcState, pub echo: Option<EchoUse> }`.
  - `pub enum AudioEvent` (opaque to the hub; carries the window, a child number and why).
  - `pub struct Audio`: `new(config: AudioConfig) -> Self`; `opened(&mut self, win: u32, meta:
    WindowMeta)`; `sound(&mut self, win: u32, samples: &[u8], now: Instant)` (never blocks; starts
    the player on the window's first block when allowed); `recording(&mut self, win: u32, on: bool,
    echo_cancel: bool, mic: Arc<dyn MicOut>, now: Instant)`; `mic_off(&mut self)` (kills every
    capture now; captures never start again for windows open now); `close(&mut self, win: u32)`;
    `state(&self, win: u32) -> WinPc`; `async fn next_event(&mut self) -> AudioEvent`
    (cancel-safe, pending forever when idle); `on_event(&mut self, event: AudioEvent, now:
    Instant)`.
  - Pure helpers (tested directly): `props(meta: &WindowMeta, node: &str) -> String`;
    `player_args(props: &str, sink: Option<&str>) -> Vec<String>`; `capture_args(props: &str,
    target: Option<&str>) -> Vec<String>`; `is_monitor(name: &str) -> bool`; `echo_conf() ->
    &'static str` (the text between `// BEGIN ECHO CONF` and `// END ECHO CONF` in `echo.rs`).
  - `ring::Ring` (`new(cap)`, `push(Vec<u8>)` dropping the oldest past `cap`, `pop()`,
    `dropped() -> u64`); `child::spawn(program, args, stdin, stdout) -> io::Result<Child>` (the
    only spawn path: `kill_on_drop(true)`, `pre_exec` with `PR_SET_PDEATHSIG` = `SIGKILL` and an
    exit when `getppid()` differs from the pid read before the fork; stderr to null).

Exact argument vectors (`player_args`, `capture_args`):
`["--playback","--raw","--format","s16","--rate","48000","--channels","2","--latency","40ms","-P",<props>,"-"]`
with `"--target",<sink>` inserted before `"-P"` only when a sink seam is set;
`["--record","--raw","--format","s16","--rate","48000","--channels","2","--latency","20ms","-P",<props>,"-"]`
with `"--target",<target>` only for the canceller's source or the source seam. `props` =
`{ media.name="<app>" application.name="<app> — <phone>" application.icon-name="smartphone"
node.name="<node>" }`.

The echo conf (between the markers, verbatim; Decision 7):
```
context.properties = { log.level = 2 }
context.spa-libs = { audio.convert.* = audioconvert/libspa-audioconvert support.* = support/libspa-support }
context.modules = [
  { name = libpipewire-module-rt args = { } flags = [ ifexists nofail ] }
  { name = libpipewire-module-protocol-native }
  { name = libpipewire-module-client-node }
  { name = libpipewire-module-adapter }
  { name = libpipewire-module-echo-cancel
    args = {
      library.name = aec/libspa-aec-webrtc
      monitor.mode = true
      aec.args = { webrtc.gain_control = false }
      capture.props = { node.name = "lantern.echo-cancel.capture" node.passive = true }
      source.props = { node.name = "lantern.echo-cancel.source" node.description = "Lantern echo cancel" priority.session = 0 }
      sink.props = { node.name = "lantern.echo-cancel.reference" node.passive = true }
    }
  }
]
```
It is written to `<runtime_dir>/lantern/echo-cancel.conf` (mode 0600, rewritten at each start).

Capture start (a task per capture, aborted by `close`/`recording(off)`/`mic_off`): with the
source seam set → target = the seam (a name `is_monitor` refuses as below), echo `Off`. Else `pactl get-default-source` (limit
`TOOL_LIMIT`): failure or empty → `Refused(NO_INPUT)`; `is_monitor` → `Refused(MONITOR_INPUT)`.
With `echo_cancel` → start or join the shared canceller and poll `pactl list short sources` every
100 ms for `EC_SOURCE` (the second whitespace field) up to `ec_ready`: found → target `EC_SOURCE`,
echo `On`; not found → no target, echo `Unavailable`. Without `echo_cancel` → no target, echo
`Off`. The reader sends 1920-byte blocks through `MicOut::offer`.

- [ ] **Step 1: Write the failing tests** (unit tests in each file on a `current_thread` runtime;
  stubs are `#!/bin/sh` scripts in a scratch dir that append their argv to `argv.<n>` and their pid
  to `pids`; the stub `pw-cat` copies stdin to `in.<n>` in playback mode or emits `$STUB_BYTES`
  bytes and then sleeps in record mode; stub `pactl` answers `get-default-source` from the file
  `default-source` and `list short sources` with `1\t<name>\t…` for every name in `sources`; stub
  `pipewire` writes its `-c` argument to `conf-path`, appends `lantern.echo-cancel.source` to
  `sources` unless `no-ec` exists, then sleeps):
  - `ring_drops_oldest`: cap 3, push 1..=5 → pops 3, 4, 5; `dropped()` == 2.
  - `props_escape_quotes_and_controls`: app `a"b\c` + `\n` + `d`, phone `P` → props contain
    `media.name="a\"b\\c d"` and `application.name="a\"b\\c d — P"`.
  - `player_args_are_exact` and `capture_args_are_exact` (the vectors above, without and with a
    target).
  - `capture_args_never_name_a_monitor`: a source seam `x.monitor` → `Refused(MONITOR_INPUT)` and
    no `pw-cat` start; across every capture test of this file no recorded argv contains
    `.monitor`.
  - `player_starts_on_the_first_block_and_plays_in_order`: `opened(3, …)`, three blocks of
    1920 → one stub start; `in.1` holds the 5760 bytes in order; `state(3).player == Running`.
  - `stuck_player_is_killed_and_sound_never_blocks`: stub that never reads; 500 blocks pushed (each
    `sound` call returns; total under 1 s of wall time) → within `stuck` (test: 200 ms) + 1 s the
    stub's pid is gone, `state(3).player == Failed(PLAYER_FAILED)`; one `warn` line.
  - `idle_player_is_not_stuck`: one block, then nothing for 3 × `stuck` → the stub is alive.
  - `dead_player_restarts_at_most_once_a_minute`: stub exits at once; blocks at `now`, `now+1 s`
    (no new start: 1 start), `now+61 s` (2 starts).
  - `missing_pw_cat_is_reported_once_a_minute`: programs in an empty dir; 100 blocks over 59 s of
    `now` → `Failed(PLAYER_FAILED)` and exactly one log line; at `now+61 s` a second line.
  - `capture_targets_the_seam_without_echo`: source seam `lantern-test-source` → argv has
    `--target lantern-test-source`; no `pipewire` start; `state.echo == Some(Off)`.
  - `default_source_capture_has_no_target`: `default-source` = `alsa_input.x`, `echo_cancel`
    false → argv has no `--target`; echo `Off`.
  - `capture_refuses_a_monitor_default`: `default-source` = `alsa_output.x.monitor` → no `pw-cat`
    start; `Refused(MONITOR_INPUT)`. Same with an empty file → `Refused(NO_INPUT)`.
  - `capture_blocks_reach_mic_out`: `STUB_BYTES=19200` → a recording `MicOut` got 10 blocks of
    1920; a `MicOut` returning false counts drops and never blocks the reader.
  - `capture_only_between_recording_on_and_off`: `recording(3, true, …)` → one record child;
    `recording(3, false, …)` → its pid gone within 1 s; `close(3)` while on → gone too.
  - `mic_off_kills_every_capture_and_blocks_them`: windows 3 and 4 recording → `mic_off()` → both
    pids gone within 1 s, `capture == Refused(MIC_SETTING_OFF)`; `recording(3, true, …)` again
    → no new start.
  - `echo_starts_with_the_first_capture_and_stops_with_the_last`: two captures with
    `echo_cancel` → one `pipewire` start whose `conf-path` file content equals `echo_conf()` and
    whose file mode is 0600; both argv have `--target lantern.echo-cancel.source`; after both
    stop, the `pipewire` pid is gone within 1 s.
  - `echo_not_ready_falls_back_to_the_default_source`: `no-ec` present, `ec_ready` 300 ms → the
    capture starts after it without `--target`; `echo == Some(Unavailable)`; the `pipewire` child
    is killed.
  - `close_during_echo_wait_leaves_nothing`: `no-ec` present, `close(3)` 100 ms into the wait →
    after 1 s no `pw-cat` was started and no stub pid is alive.
  - `dropping_audio_kills_every_child`: one player, two captures, the canceller → `drop(audio)`
    → every recorded pid is gone within 1 s.
  - `audio_logs_no_samples`: blocks made of the bytes of `zq7-agent-secret-5813` → no captured
    line contains `zq7`; lines carry window ids, counts and states only.
  - `tests/audio_children.rs::children_die_when_their_owner_is_killed`: the test re-executes its
    own binary (`std::env::current_exe()`, `--exact owner_holds_a_player --ignored`, env
    `LANTERN_AUDIO_OWNER_DIR=<scratch>`); the `#[ignore]`d `owner_holds_a_player` starts a player
    with the stub and sleeps; the parent waits for the stub's pid file, `kill -9`s the child and
    asserts the stub's pid is gone within 2 s.
  - `tools/test_audio_leak.py` (fakes for `pw-cat`, `pipewire`, `pactl` under `/proc/self/exe`,
    tripwire dir before `/usr/bin`): `test_tone_dbfs` (a synthetic -20 dBFS 1 kHz sine → -20.0 ±
    0.1; -60 dBFS sine plus -90 dBFS noise → -60 ± 0.5); `test_conf_matches_lanternd` (the tool's
    conf equals the text between the markers in `host/lantern/src/audio/echo.rs`);
    `test_verdicts` (with the fake recordings: reductions 20 and 18 → PASS exit 0; 20 and 12 →
    FAIL exit 1; the fake `pactl` never lists the source → CANNOT_START exit 3; leak within 6 dB
    of the floor without the canceller → NO_LEAK exit 5); `test_refuses_while_lantern_plays`
    (fake `pactl list sink-inputs` holds `node.name = "lantern-sound-3"` → REFUSED exit 4,
    nothing played); `test_refuses_a_monitor_default` (exit 4); `test_prints_the_earphone_line_first`
    (the first output line is the earphone instruction, then a 10 s wait the tests patch to 0;
    no stdin read: stdin closed); `test_kills_its_children` (after any exit path no fake pid
    survives); `test_prints_numbers_only` (no line holds a device name).
- [ ] **Step 2: Run** `cargo test --offline -p lantern audio` and `python3 -m unittest
  tools/test_audio_leak.py`; the new tests fail.
- [ ] **Step 3: Implement** the module per the Interfaces, and `tools/audio_leak.py measure
  [--settle SECS]`: prints `Take the earphones out of your ears (leave them plugged in). The test
  tone starts in 10 s.`, waits, then for each tone of `TONES = (1000, 3000)` Hz at -20 dBFS for
  `TONE_SECS = 3` (the first second skipped) records the default source while playing on the
  default output (`pw-cat`, no target), then again with its own canceller child (the same conf)
  recording `EC_SOURCE`; prints `tone=<hz> leak_without=<dB> leak_with=<dB> reduction=<dB>
  floor=<dB>` per tone and one verdict line `PASS|FAIL|CANNOT_START|NO_LEAK|REFUSED`; exit 0, 1,
  3, 5, 4 (2 stays argparse's). It refuses (4) while `pactl list sink-inputs` or `pactl list
  source-outputs` shows a `node.name` starting `lantern-` (lanternd plays or records for a
  window) or when the default source is a monitor; it reads no stdin.
- [ ] **Step 4: Run** the host gate, clippy, fmt and the tool self-tests; the orphan check is
  empty.
- [ ] **Step 5: Commit** `feat(audio): lanternd's per-window PC player and capture children, the
  echo canceller child, and tools/audio_leak.py (not wired yet)`.

---

### Task 3: The throwaway test app (`dev.lantern.test.audio`) — Stretch 1

**Files:**
- Create: `android/testaudio/AndroidManifest.xml`,
  `android/testaudio/src/dev/lantern/test/audio/{MainActivity,ToneService,ToneMath,Log}.java`,
  `android/testaudio/test/dev/lantern/test/audio/ToneMathTest.java`
- Create: `android/companion/test/dev/lantern/companion/AudioPermissionTest.java`
- Modify: `tools/build.py` (target `testaudio`; `all` unchanged)

**Interfaces:**
- Produces, used by Task 6: two APKs from one source, `build/testaudio/lantern-test-audio.apk`
  (package `dev.lantern.test.audio`) and `build/testaudio/lantern-test-audio-b.apk` (package
  `dev.lantern.test.audio.b`, the same code through `aapt2 link --rename-manifest-package`), both
  signed with `build/testaudio/signing.p12` (created on first use, never the companion's key),
  `minSdk` 35, never copied into `host/lantern/assets`.
- Manifest: fully qualified class names (so the rename cannot break them); `RECORD_AUDIO`,
  `FOREGROUND_SERVICE`, `FOREGROUND_SERVICE_MICROPHONE`, `FOREGROUND_SERVICE_MEDIA_PLAYBACK`;
  `MainActivity` exported with `MAIN`/`LAUNCHER`, label "Lantern audio test", shows one
  `TextView` "Lantern audio test" (nothing else); `ToneService` exported with
  `android:permission="android.permission.DUMP"` (shell only), `foregroundServiceType=
  "microphone|mediaPlayback"`.
- `ToneService` extras as the spike's (`play_hz`, `usage`, `rec_src`, `find_hz`, `amp`, `secs`,
  `tag`, `cmd=stop`); log tag `LanternTestAudio`, lines `event=<name> tag=<tag> k=v…` with numbers
  only: `play sec=<n> dev=<routed type>`, `rec sec=<n> rms=<n> share=<0.000> dev=<type>`,
  `fgs_started`, `done`, `error where=<step> class=<simple name>`.
- `ToneMath` (pure): `static double share(short[] mono, int n, int rate, int hz)` (Goertzel, as the
  spike's), `static short[] tone(int hz, int amp, long startSample, int n, int rate)`.

- [ ] **Step 1: Write the failing tests:** `ToneMathTest`: `share_of_a_pure_tone_is_one` (1000 Hz,
  amp 1600, 48000 samples → share ≥ 0.999); `share_of_another_tone_is_near_zero` (440 Hz tone at
  1000 Hz → ≤ 0.01); `share_of_silence_is_zero`. `AudioPermissionTest`:
  `companion_never_asks_for_audio` (reads `android/companion/AndroidManifest.xml`: no
  `RECORD_AUDIO`, `CAPTURE_AUDIO_OUTPUT`, `MODIFY_AUDIO_ROUTING`, `FOREGROUND_SERVICE_MICROPHONE`).
- [ ] **Step 2: Run** `python3 tools/build.py companion` and `python3 tools/build.py testaudio`;
  they fail.
- [ ] **Step 3: Implement** the app (copy `spikes/probe-audio`'s service; add the activity) and the
  `testaudio` target in `build.py` (host-JVM tests, then aapt2 → javac → d8 → zip → zipalign →
  apksigner as `spikes/build.py` does, twice with the rename for `-b`); print `BUILT <path>
  sha256=<hex>` for each.
- [ ] **Step 4: Run** `python3 tools/build.py testaudio` (two `BUILT` lines, `ToneMathTest: 3
  passed`), `python3 tools/build.py all` (`AudioPermissionTest: 1 passed`), and
  `git status --porcelain host/lantern/assets` (empty).
- [ ] **Step 5: Commit** `test(android): a throwaway tone app for the window audio device items
  (two package names, its own signer; never shipped) and a check that the companion never asks for
  audio permissions`.

---

### Task 4: The wire, and the helper's wiring — Stretch 2

**Files:**
- Modify: `host/proto/src/lib.rs`, `host/proto/tests/golden.rs`; Create the four goldens
- Modify: every file of rows A1–A3 (new `Kind` arms; `sound: true, mic: true` or `..` in
  `Control::Open` literals and patterns; `audio: None` in `WindowInfo` literals)
- Modify: `host/lantern/src/daemon/ipc.rs`: `client_frame_for_helper` gets `Kind::Audio => None`;
  in `on_helper`, a helper audio frame (any stream) and `audio_state`/`recording` are dropped with
  one debug line (Task 5 consumes them); every forwarded `open` carries `sound:false, mic:false`
  (Decision 10; Task 5 decides them)
- Modify: `android/helper/src/dev/lantern/helper/{Proto,Msg,Router,Main}.java`,
  `test/…/{RouterTest,ProtoTest}.java`
- Modify: `docs/protocol.md` (frame kind 4, payload layout, the two messages, the `open` fields,
  `status_report.windows[].audio`, the session and window-IPC rules below, the four goldens)

**Interfaces:**
- Consumes: Task 1's `AudioBlock`, `WindowAudio`, `DeviceAudio`, `WindowAudio.Capped`.
- Produces (Rust, `lantern_proto::…`), used by Task 5:
  - `Kind::Audio = 4` (`try_from(4)`); `pub const AUDIO_FORMAT: u8 = 1`, `AUDIO_BLOCK: usize =
    1920`, `MAX_AUDIO_SAMPLES: usize = 9600`.
  - `pub struct AudioBlock { pub pts_us: u64, pub format: u8, pub samples: Vec<u8> }` with
    `encode(&self) -> Vec<u8>` and `decode(b: &[u8]) -> io::Result<Self>` (refuses: header short,
    format ≠ 1, empty, not a multiple of 4, over `MAX_AUDIO_SAMPLES`; errors name sizes and the
    format only); hand-written `Debug` = `AudioBlock { pts_us, format, <n> bytes }`.
  - `#[serde(rename_all = "snake_case")] pub enum AudioOn { Pending, On, Off, Unavailable }`
    (`pending` is host-only: lanternd ignores it from a helper); `pub enum EchoState { On, Off,
    Unavailable }`.
  - `Control::AudioState { sound: AudioOn, mic: AudioOn, #[serde(default, skip_serializing_if =
    "Option::is_none")] sound_msg: Option<String>, #[…] mic_msg: Option<String> }` and
    `Control::Recording { on: bool }` (helper → lanternd, window stream N).
  - `Control::Open` gains `#[serde(default = "yes", skip_serializing_if = "is_true")] sound: bool`
    and the same for `mic: bool` (lanternd → helper; lanternd ignores them from a window client).
  - `WindowInfo` gains `#[serde(default, skip_serializing_if = "Option::is_none")] audio:
    Option<WindowAudio>`; `pub struct WindowAudio { pub sound: AudioHalf, pub mic: AudioHalf,
    #[serde(default, skip_serializing_if = "is_false")] pub recording: bool, #[serde(default,
    skip_serializing_if = "Option::is_none")] pub echo: Option<EchoState> }`; `pub struct AudioHalf
    { pub state: AudioOn, #[serde(default, skip_serializing_if = "Option::is_none")] pub msg:
    Option<String> }`.
- Produces (Java): `Proto.KIND_AUDIO = 4` (accepted by `checkKind`); `Msg.TYPES` +=
  `"audio_state"`, `"recording"`; `Router.Extras` gains `default void windowOpened(int win, String
  pkg, int user, boolean sound, boolean mic) {}`, `default void windowClosed(int win) {}`,
  `default void audio(int win, AudioBlock block) {}`; `public boolean Router.sendWindow(int win,
  Msg m)` and `public boolean Router.sendAudio(int win, long ptsUs, byte[] samples, int len)`
  (each false, sending nothing, unless `win` is open and not closing).

Rules (Router): `open` reads `sound`/`mic` (absent = true; non-boolean → `ProtocolError`
"open.sound: want boolean" / "open.mic: want boolean", never quoting) and calls
`extras.windowOpened` after `wn.ready(opened)` and the listeners, a throwing hook logged by class
and never failing the open; `closeWindow` calls `extras.windowClosed(win)` after
`wn.handle.close()` on every path, teardown included (also when `stopping`); the loop handles
`KIND_AUDIO`: stream 0 → `ProtocolError("audio on stream 0")`; `AudioBlock.decode` failure →
`ProtocolError("bad audio frame (<n> bytes)")`; unknown or closing window → dropped silently;
else `extras.audio`. `audio_state` and `recording` from the host are protocol errors (the
existing default branch). Main: one `WindowAudio` per session over `DeviceAudio` (wrapped in
`Capped` when `CAP_FILE` reads to a cap; the read happens once, in the session starter, and a
failed read is no cap), `Out.sound` → `router.sendAudio`, `Out.send` → `router.sendWindow`, an
executor and thread factory named `lantern-audio*`; the extras forward the three hooks;
`windowAudio.close()` and `deviceAudio.close()` run in the `finally` right after `uiTree.close()`.
Building `DeviceAudio` (or reading the cap file) may throw: then the session runs with a
`WindowAudio` over `WindowAudio.Broken(e)` (each window reports `unavailable` "audio rule failed
(IllegalStateException)") and logs the class once, never a failed session.

lanternd rules (Task 4 part): an audio frame from a window client is a protocol error for that
client only (dropped as a disconnect; it never reaches the helper); a helper audio frame on stream
0 is dropped (Decision 2).

Goldens (values in the golden.rs doc block; every existing file unchanged): `audio_block.bin`
(stream 3, `pts_us` 1000000, format 1, samples `[1,0,2,0,255,255,0,128]`);
`control_audio_state.bin` (stream 3, sound `on`, mic `unavailable`, `mic_msg` "the phone's limit
of audio rules is reached"); `control_recording.bin` (stream 3, `on: true`);
`control_open_audio_off.bin` (stream 3, `pkg` "com.android.settings", user 0, 1280×800, dpi 160,
`sound: false`, `mic: false`).

- [ ] **Step 1: Write the failing tests:**
  - Rust (`lib.rs` tests, `golden.rs`): `audio_kind_roundtrip` (a `Frame { kind: Audio }` writes
    byte 4 and reads back; kind 5 still refused); `audio_block_codec` (the golden's fields; each
    refusal case; the error text of a 9604-byte block contains `9600` and no sample);
    `audio_block_debug_prints_sizes`; `open_audio_fields_are_omitted_when_true` (`sound:true,
    mic:true` encodes byte-identical to `control_open.bin`'s payload; `{"t":"open",…}` without
    them decodes as true); `audio_state_roundtrip`; `window_audio_is_omitted_when_none` (a v1
    status report's bytes unchanged); the four golden cases; `existing_goldens_unchanged`
    (existing).
  - Rust (`tests/ipc.rs`, minimal): `audio_frame_from_a_window_drops_only_that_client` (window A
    sends a kind-4 frame on its stream → A is dropped and its window closed; window B and the
    session go on; the fake helper never sees kind 4); `helper_audio_is_not_forwarded_to_the_window`
    (the fake helper sends a kind-4 frame, `audio_state` and `recording` on window 1 → the client
    receives none of them, then receives a later `resized`); `forwarded_open_has_audio_off_without_an_audio_part`.
  - Java `ProtoTest`: `goldenAudioBlockMatchesRust`, `goldenAudioStateMatchesRust`,
    `goldenRecordingMatchesRust`, `goldenOpenAudioOffMatchesRust` (decode/encode as
    `goldenNotifMatchesRust` does); `kind_4_is_accepted`.
  - Java `RouterTest`: `open_passes_audio_wants_to_the_hook` (absent → true/true; `sound:false` →
    false); `open_audio_field_not_boolean_is_a_protocol_error`;
    `open_with_a_throwing_audio_hook_still_opens` (`opened` sent, window live);
    `close_window_releases_its_rules` (`close` → `windowClosed(3)` once);
    `app_exit_calls_window_closed` (the poll path); `teardown_releases_every_rule` (EOF with two
    windows → `windowClosed` for both); `audio_frame_reaches_the_hook` (decoded block for window
    3); `audio_on_stream_0_is_a_protocol_error`; `bad_audio_frame_is_a_protocol_error_without_samples`
    (message `bad audio frame (6 bytes)`); `audio_for_an_unknown_window_is_dropped`;
    `audio_state_from_the_host_is_a_protocol_error`; `send_window_and_send_audio_refuse_a_closed_window`.
  - Existing Rust tests that compare a forwarded `open` with a literal now expect `sound: false,
    mic: false` (Decision 10; their daemons have no audio part).
- [ ] **Step 2: Run** `cargo test --offline -p lantern-proto` and `python3 tools/build.py helper`;
  they fail.
- [ ] **Step 3: Implement** per the Interfaces and Rules; write the goldens with
  `LANTERN_WRITE_GOLDEN=1 cargo test -p lantern-proto --test golden` once; update every literal
  and pattern of rows A2/A3 and every `match` on `Kind` the compiler names.
- [ ] **Step 4: Run** the whole host gate, lints, `python3 tools/build.py all`, and
  `git status --porcelain host/proto/golden` (exactly the four new files).
- [ ] **Step 5: Commit** `feat(proto, helper): audio frames (kind 4), audio_state and recording,
  open.sound/open.mic (v1, additions only), and the helper's per-window audio wired to open, close,
  app exit and session end`.
- [ ] **Device check (DEFERRED to Task 7's run sheet, items 57–62).**

---

### Task 5: lanternd plays and records per window; settings, tray and status — Stretch 2

**Files:**
- Create: `host/lantern/src/daemon/ipc_audio.rs` (the hub's audio methods, included from `ipc.rs`
  with `#[path]` as `ipc_agents.rs` is)
- Modify: `host/lantern/src/daemon/ipc.rs` (fields, `on_open` Claim::New, `on_helper` window
  stream, `release`, `status`), `host/lantern/src/daemon/mod.rs` (`Parts.audio`, two `drive` arms,
  `run()` builds `AudioConfig::from_env`), `host/lantern/src/settings.rs`,
  `host/lantern/src/tray/{menu.rs,mod.rs}`
- Test: `host/lantern/tests/audio.rs` (new; includes `common/agent_fixture.rs` by `#[path]`, never
  edits it), `host/lantern/tests/tray.rs` (labels), unit tests in `settings.rs` and `tray/menu.rs`

**Interfaces:**
- Consumes: Task 2's `Audio`, `AudioConfig`, `MicOut`, `WindowMeta`, `WinPc`, `PcState`,
  `EchoUse`, `AudioEvent`, texts; Task 4's `Kind::Audio`, `AudioBlock`, `Control::{AudioState,
  Recording}`, `Open.sound/mic`, `WindowAudio`, `AudioHalf`, `AudioOn`, `EchoState`.
- Produces: `Parts.audio: Option<AudioConfig>`; `Hub::set_audio(&mut self, audio: Audio)`;
  `Hub::has_audio(&self) -> bool`; `Hub::next_audio_event(&mut self) -> impl Future<Output =
  AudioEvent>` (pending forever without audio); `Hub::on_audio_event(&mut self, event:
  AudioEvent)`; `Hub::audio_settings_changed(&mut self)`; `pub const MIC_RESERVE: usize = 16`;
  `pub const AGENT_AUDIO_MSG: &str = "opened by an agent"`; `pub const SOUND_OFF_MSG: &str =
  "off in Lantern settings"` (used for both halves); `Settings { app_sound, pc_microphone,
  echo_cancel }` (default true) with `Key::{AppSound, PcMicrophone, EchoCancel}` (`Key::ALL: [Key;
  8]`); `Action::{ToggleAppSound, TogglePcMicrophone, ToggleEchoCancel}`.

Rules:
- `on_open` Claim::New: `(sound, mic)` = `(app_sound, pc_microphone)` from the settings (true
  without settings), both false when `agents` (A4) or when the hub has no audio part; sent in the
  forwarded `open`; kept per window with the reason for a false half (`AGENT_AUDIO_MSG` or
  `SOUND_OFF_MSG`).
- `on_helper`, window stream of a window on `serial`: `Kind::Audio` → `AudioBlock::decode` (a bad
  one dropped and counted, one debug line per window) → `audio.sound(win, samples, now)` only
  after the window's `opened` and only if its decided sound half is true; `audio_state` → stored
  (a helper `pending` ignored); `recording{on}` → `audio.recording(win, on, echo_cancel, mic,
  now)` only if the window's decided mic half is true, it is not an agent's, `pc_microphone` reads
  true and the window is not mic-blocked; else ignored (one debug line). None of the three is
  forwarded to the client. `Opened` → `audio.opened(win, WindowMeta { app: label or pkg, phone:
  the view's name or the serial })`.
- The `MicOut` for a window is a `HelperMic { win, helper: mpsc::Sender<Frame> }` whose `offer`
  builds `Frame { kind: Audio, stream: win, payload: AudioBlock { pts_us: <monotonic µs>, format:
  1, samples }.encode() }` and calls `try_send` only while `helper.capacity() >= MIC_RESERVE`
  (never `to_helper`, never a wedge).
- `release(win)` → `audio.close(win)` (A5). `audio_settings_changed`: `pc_microphone` false →
  `audio.mic_off()` and every open window becomes mic-blocked for its lifetime (design: "none
  starts again"). `app_sound` and `echo_cancel` changes act on new windows / the next capture only.
- `drive`: one arm `event = hub.next_audio_event(), if hub.has_audio() =>
  hub.on_audio_event(event)`, one arm on a clone of the settings watch whose change calls
  `hub.audio_settings_changed()` (a closed watch turns the arm off).
- Status: each window's `audio` = phone half from its last `audio_state` (else `pending`; a half
  lanternd decided false is `off` with its reason), overridden to `unavailable` with the
  `PcState` text when the PC side is `Failed`/`Refused`; `recording` true while a capture runs;
  `echo` while a capture runs. lanternd logs `audio: win=<n> player started|ended why=<…>`,
  `capture started echo=<…>|ended why=<…>`, `dropped=<n>`; never samples or levels.
- Settings `HEADER` gains: `# app_sound: play window apps' sound on this PC (true/false; applies
  to windows opened afterwards).`, `# pc_microphone: use this PC's microphone in window apps
  (true/false; on applies to windows opened afterwards, off stops every PC microphone at once).`,
  `# echo_cancel: remove echo from the PC microphone (true/false; applies the next time a
  microphone opens).`; the module doc's default list says all three are on.
- Tray: rows 18, 19, 20 (Decision 1 labels) as `Check` rows right after row 17, toggling through
  `toggle(shared, Key::…)`.

- [ ] **Step 1: Write the failing tests** (`tests/audio.rs`: the fixture's `FakeHelper` and
  daemon with `Parts { audio: Some(AudioConfig { programs: Programs::in_dir(<stubs>), runtime_dir:
  <scratch>, sink: None, source: Some("lantern-test-source".into()), stuck: 200 ms,
  restart_every: 60 s, ec_ready: 300 ms }), settings: Some(<scratch settings handle>),
  ..Default::default() }`; stubs as in Task 2):
  - `open_carries_the_settings`: defaults → forwarded `open` has no `sound`/`mic` keys;
    `app_sound = false` in the scratch file → `sound:false` only; `pc_microphone = false` →
    `mic:false` only.
  - `agent_window_gets_no_audio_and_no_capture`: an agent's open (8a fixture `agent_parts` +
    `AgentPids::spawning_as`) → forwarded `open` has `sound:false, mic:false`; the fake helper's
    `recording{on:true}` on that window starts no `pw-cat`; status `audio.sound.msg` ==
    `"opened by an agent"`.
  - `sound_blocks_play_after_opened_and_never_reach_the_client`: three audio frames on window 1
    → one player start; `in.1` holds the samples; the client receives none of them.
  - `capture_follows_recording_and_sends_kind_4_to_the_helper`: `recording{on:true}` → one record
    child; the fake helper receives kind-4 frames on stream 1 whose payload is 1929 bytes
    (decoding to format 1 and 1920 sample bytes); `recording{on:false}`
    → child gone within 1 s.
  - `capture_ends_when_the_window_closes` (client disconnect), `…_when_the_session_ends` (helper
    dies) → record child gone within 1 s, player too.
  - `pc_microphone_off_closes_captures_at_once`: two recording windows; settings file edit →
    within 3 s both record children gone; a new `recording{on:true}` starts none; status mic msg
    == `"PC microphone turned off in Lantern settings"`.
  - `full_helper_queue_drops_mic_blocks_not_control`: the fake helper stops reading; a capture
    stub emits 1 s of blocks; then a window's `resize` still reaches the helper's queue within
    `HELPER_SEND_TIMEOUT` (no `HelperWedged`, session still ready).
  - `status_reports_each_half`: before `audio_state` → both `pending`; after `audio_state{sound:on,
    mic:unavailable, mic_msg}` → those; while recording → `recording: true`, `echo: "off"` (seam);
    after the player stub dies → sound `unavailable` with `PLAYER_FAILED`.
  - `bad_audio_block_from_the_helper_is_dropped`: a 6-byte kind-4 payload → no player start, no
    session end.
  - `audio_on_stream_0_from_the_helper_is_dropped`.
  - `two_phones_same_app_get_two_players` (two-phone daemon of the fixture): each phone's window
    of `com.example` plays → two player starts, node names `lantern-sound-1` and
    `lantern-sound-2`, each `in.<n>` holds only its own phone's bytes.
  - `hub_audio_logs_no_samples` (capture of the daemon's lines; samples from the secret's bytes).
  - `without_an_audio_part_open_has_audio_off` (`Parts::default()`).
  - `settings.rs`: `audio_keys_default_true`, `audio_keys_roundtrip` (each written and read back),
    `header_mentions_audio_keys`. `tray/menu.rs`: `audio_rows_have_ids_18_19_20` (ids, labels,
    `on` from the settings, `action()` for each); every existing menu test's `tail()` gains the
    three rows. `tests/tray.rs`: the label list gains the three labels.
- [ ] **Step 2: Run** `cargo test --offline -p lantern --test audio` and the settings/tray tests;
  they fail.
- [ ] **Step 3: Implement** per the Interfaces and Rules (follow
  `~/.hermes/skills/software-development/lantern-development/references/user-settings.md` steps
  1–2 and 7; nothing goes into `hello`).
- [ ] **Step 4: Run** the whole host gate, lints, the fingerprint and orphan checks.
- [ ] **Step 5: Commit** `feat(daemon): per-window PC sound and microphone (players, captures and
  the echo canceller owned by lanternd; never for an agent's window), three settings and tray rows,
  and each window's audio in lantern status`.
- [ ] **Device check (DEFERRED to Task 7's run sheet, items 57–62).**

---

### Task 6: Device items 57–62 — Stretch 2

**Files:**
- Modify: `tools/device_test.py` (six items appended to `ITEMS`; `AGENT_ITEMS` += item 60;
  `TEST_SEAMS` += `LANTERN_DEBUG_AUDIO_SINK`, `LANTERN_DEBUG_AUDIO_SOURCE`; an `AudioRig`;
  `final_cleanup` and `preflight` backstops; the module docstring's item list and count)
- Modify: `tools/test_device_test.py`

**Interfaces:**
- Consumes: Task 3's two APKs; Task 5's status shape and texts; `audio_leak.tone_share` (import
  from `tools/audio_leak.py`); 8a's `agent_open`, `agent_window_steps`, `McpClient`.
- Produces, used by Task 7: item names `window_sound_reaches_the_pc` (57),
  `window_microphone_only_while_recording` (58), `window_audio_settings_off` (59),
  `agent_window_gets_no_audio` (60), `helper_kill_leaves_no_audio_rule` (61),
  `audio_rule_limit_is_reported` (62); `TEST_APP = "dev.lantern.test.audio"`, `TEST_APP_B =
  "dev.lantern.test.audio.b"`, `AUDIO_KEYS` (the settings table: `global mode_ringer`, `system
  volume_music_speaker`, `system volume_voice_earpiece`, plus `dumpsys audio`'s `Actual mode`),
  `audio_mixes(serial) -> int | None` (the sum of `^(\d+) AudioMix, reg:` in `dumpsys audio`;
  None when unreadable, never 0).

`AudioRig` (a context manager; nothing started before its `try`): refuses (REFUSED, not FAIL)
unless the phone is unlocked, its audio mode is `MODE_NORMAL` and `pactl` answers; installs and
grants `RECORD_AUDIO` to the test app (never to the companion); makes a 0700 dir
`/run/user/<uid>/lantern-test-audio/` with two FIFOs; reads the default sink and source names;
loads `module-pipe-sink sink_name=lantern-test-sink file=<dir>/sink.fifo format=s16le rate=48000
channels=2` and `module-pipe-source source_name=lantern-test-source file=<dir>/source.fifo
format=s16le rate=48000 channels=2`, keeping the module ids each `load-module` printed; aborts
(restoring the defaults it read) when either default changed; sets the two seams through
`manager_env` (which restarts lanternd); runs a reader thread on `sink.fifo` and a writer thread
feeding `source.fifo` with a 440 Hz tone at amplitude 8000. Exit, in one `cleanup_block`, each step
guarded: stop the threads; unload exactly its two module ids; put back a default that names a test
node; uninstall the test apps; `rm -f` the cap file's exact path; restore `settings.toml` from its
saved bytes; remove the FIFO dir. `final_cleanup` backstop: unload every module whose arguments
name `lantern-test-sink` or `lantern-test-source`, uninstall both test apps, remove the cap file;
`preflight` removes the same leftovers and says so.

Items (each first waits for lanternd to settle after the rig's restart, then checks its guard):
- **57** opens the test app (`lantern open --phone S dev.lantern.test.audio`); status `audio` sound
  and mic `on` within 5 s; `audio_mixes` == before + 2; the app plays 1000 Hz, amp 1600, 6 s,
  usage 2 → the sink reader's last full second has `tone_share(…, 1000) >= 0.9`; every `play` line
  has `dev=25`; `pgrep -P <MainPID> -a pw-cat` lists exactly one `--playback` naming
  `lantern-sound-<win>`; `AUDIO_KEYS` read before the open, during the tone and after the close are
  equal; after the close, `audio_mixes` == before within 3 s and no `pw-cat` child within 3 s.
- **58** before recording: no `--record` child, status `recording` absent; the app records
  (`rec_src 7`, `find_hz 440`, 5 s) → within 3 s one `--record` child naming `lantern-mic-<win>`,
  status `recording: true`, `echo: "off"`; `pw-link -l` shows the mic node's inputs linked only
  from `lantern-test-source:` ports and no linked port name contains `monitor`; at least 3 `rec`
  lines with `share >= 0.9` and `dev=25`; after `rec_end`, the child is gone within 3 s.
- **59** while 58's recording runs, `pc_microphone = false` is written → the `--record` child is
  gone within 3 s and the mic msg is `MIC_SETTING_OFF`; then the window is closed and reopened with
  `app_sound = false` and `pc_microphone = false` → status sound and mic `off` ("off in Lantern
  settings"), `audio_mixes` == before, the app plays with **amp 0** (no sound on the phone) and its
  `play` lines show `dev != 25`; with both keys put back the reopened window is `on`/`on`.
  (`echo_cancel` is covered by host tests: under the source seam the canceller never starts.)
- **60** (in `AGENT_ITEMS`) opens the test app through `agent_open`; status sound and mic `off`
  with msg "opened by an agent"; `audio_mixes` == before; the app records 3 s (amp 0 playback) →
  no `--record` child appears; closed through `agent_window_steps`.
- **61** the app plays 1000 Hz for 30 s; the helper's pid is read with one quoted shell command
  (`pgrep -f '^app_process / dev[.]lantern[.]helper[.]Main'`, exactly one pid, else REFUSED) and
  killed (`kill -9`); within 2 s `audio_mixes` == before; within 3 s no `pw-cat` child of
  lanternd; `AUDIO_KEYS` equal before/after; the item then waits for the session to be `ready`
  again (lanternd restarts it) before its cleanup.
- **62** writes `1` to the cap file before the rig's lanternd restart (so the new helper reads
  it); opens `TEST_APP` (sound and mic `on`) and `TEST_APP_B` → B's window opens (`opened`) and its
  status says both halves `unavailable` with "the phone's limit of audio rules is reached";
  `audio_mixes` == before + 2.

- [ ] **Step 1: Write the failing self-tests** (fakes record argument vectors; the fake `pactl`,
  `adb`, `pgrep`, `pw-link`, `systemctl` and `lantern` run in-process where the suite allows, with a
  few through the real child runner): `test_items_57_to_62_are_numbered` (positions as A12 rules;
  `len(dt.ITEMS)` per the ledger); `test_audio_seams_are_test_seams`; `test_rig_refuses_before_changing_anything`
  (locked phone, mode not normal, `pactl` missing → REFUSED, no `load-module`);
  `test_rig_unloads_only_its_own_modules` (ids from the fake's output; another module listed by
  the fake is never unloaded); `test_rig_puts_back_a_changed_default`;
  `test_rig_cleanup_survives_each_failing_step` (each step raising in turn, every later step still
  runs; a SIGTERM mid-cleanup is held); `test_final_cleanup_unloads_leftover_test_modules`;
  `test_companion_is_never_granted_audio` (no `pm grant` argv names `dev.lantern.companion`);
  `test_audio_mixes_reads_counts_and_unknown` (`None` on adb failure, never 0); `test_item_58_link_check_fails_on_a_monitor`
  (a fake `pw-link -l` output with a `.monitor` port → Fail); `test_item_61_refuses_two_helper_pids`;
  `test_item_59_restores_settings_on_every_path`; `test_negative_checks_can_fail` (item 60's "no
  capture" check fails when the fake lists a `--record` child after the recording started).
- [ ] **Step 2: Run** `python3 -m unittest tools/test_device_test.py -v`; the new tests fail.
- [ ] **Step 3: Implement** the rig, the six items and the backstops per
  `~/.hermes/skills/software-development/lantern-development/references/device-acceptance.md` §8.
- [ ] **Step 4: Run** the suite's self-tests (compare `Ran N`), `py_compile`, `--help` (lists 57–62).
- [ ] **Step 5: Commit** `test(device): window audio items 57-62 (sound, microphone only while
  recording, settings off, an agent's window, helper killed, the rule limit) on test sinks and a
  throwaway app`.
- [ ] **Device check (DEFERRED to Task 7's run sheet).**

---

### Task 7: Docs, `acc.py` and the acceptance run sheet — Stretch 2

**Files:**
- Modify: `docs/protocol.md` (anything Task 4 did not cover: the status field's PC overrides, the
  settings), `README.md` ("What it does to your phone", a "Window audio" section: what plays where,
  the three settings, limits as he meets them (five windows per phone, a system app's sound stays
  on the phone, the app's own speaker picker does nothing, phone volume keys do nothing, an
  agent's window stays on the phone until he reopens it, one minute between restarts of a failed
  player), what is never logged), `docs/HANDOFF.md` (plan list, decisions, Known minor issues, a
  new section "Window audio device acceptance"), the design doc (only when the build changed
  something: an "Amendments from the build" section, numbered from 1), `tools/acc.py`,
  `tools/test_acc.py`

**Interfaces:**
- Consumes: every earlier task; Task 6's item numbers (as ruled after the rebase).
- Produces: `acc.py` subcommands (each prints result words, never device names, packages or raw
  dumps, and exits non-zero on an unreadable fact):
  - `audio-defaults record|check`: the default sink and source names into the backup directory;
    `check` prints `defaults same` or `defaults differ (sink|source)`.
  - `audio-watch --serial S --package-file F --user N --secs T`: every 2 s one row `t=<s>
    mode=<word> inputs=<AUDIO_DEVICE_IN_* names> outputs=<active AUDIO_DEVICE_OUT_* names>
    sound=<state> mic=<state> recording=<bool> echo=<state>` (only on change), the window found
    by `lantern status` for that package and user; ends 20 s after the audio mode went back to
    normal after a call, or at T; last lines `CALL_SEEN yes|no`, `ONLY_SUBMIX yes|no` (during the
    call every input is `AUDIO_DEVICE_IN_REMOTE_SUBMIX` and every active output
    `AUDIO_DEVICE_OUT_REMOTE_SUBMIX`), `RECORDING_SEEN yes|no`. Reads no stdin.
  - `wait-free --serial S [--busy F] -- <cmd…>`: polls every 5 s until two reads 5 s apart find
    the phone's audio mode `MODE_NORMAL` and, when `--busy F` is given, none of the conditions in
    the JSON file F (`{"lock_file": <path>, "pattern": <regex>}`: the file's pid alive, or a
    `pgrep -af` match); then `exec`s the command. F lives in the backup directory, written by the
    acceptance agent from its own notes; nothing in the repository names its contents.
  - `audio-leftovers --serial S`: counts of test modules loaded, seam variables set, test apps
    installed, cap file present, `lantern-…` PipeWire streams; `none left` or what is left and
    the command that removes it.

What planning found (system apps, the limit's test cap, stream 0, the silence feed, the capture
following the default input, a daemon without its audio part, the canceller's wiring and test
seam, shared uids, three settings) is already in the design. Task 7 writes into the design only
what the build had to change, each as a numbered amendment with its reason.

The run sheet ("Window audio device acceptance", HANDOFF), with
`references/device-acceptance.md` §9's rules pasted into the dispatch and the reviewer's risks:
- **W0 What it costs him:** every suite run restarts lanternd, which closes every Lantern window on
  both phones (his work window on the Motorola too); test tones play only into test sinks; he
  takes his earphones out once (W6); he makes one Teams test call (W5); the Motorola's PIN only if
  it is locked when a step needs it (count per path); a stop-anywhere box: `acc.py
  audio-leftovers` and the commands it prints, `systemctl --user unset-environment` of the two
  seams by name, settings restored from the backup, lanternd restarted with the phones as found.
- **W1 record:** `acc.py record` (existing), `acc.py audio-defaults record`, the settings file
  copied to the backup directory; the call app's package written to `<backup>/call-app.txt` by the
  agent (never typed into argv).
- **W2 build and install:** `python3 tools/build.py all && python3 tools/build.py testaudio &&
  python3 tools/build.py install`.
- **W3 Xiaomi:** `python3 tools/device_test.py --only 57 58 59 60 61 62` with lanternd pinned to
  `20e9318` (the suite's own pinning); then `acc.py audio-leftovers --serial 20e9318`.
- **W4 Motorola:** before the first Motorola step one card to Sahaj ("is the Motorola free for
  about 10 minutes?"); every Motorola command runs through `acc.py wait-free --serial ZD222LMDFV
  --busy <backup>/busy.json -- …`; the same items; `audio-leftovers`.
- **W5 the real call (Motorola, with Sahaj):** he disconnects Bluetooth between phone and PC (his
  physical act; Lantern touches nothing of it); the agent opens the call app's window (`lantern open
  --phone ZD222LMDFV --user 10 -- "$(cat <backup>/call-app.txt)"`) and starts `acc.py audio-watch
  --serial ZD222LMDFV --package-file <backup>/call-app.txt --user 10 --secs 1200` in the
  background; Sahaj makes a Teams test call (Settings > Devices > Make a test call); the sheet
  records the watch's three verdict lines and, by hand, his answers: heard the prompt on the PC
  (yes/no), heard his own recording played back (yes/no), any echo of the prompt in his recording
  (yes/no). No stdin, one step per prompt.
- **W6 the leak (with Sahaj):** earphones plugged in, out of his ears; `python3 tools/audio_leak.py
  measure`; the verdict decides the evidence-gated default above; `acc.py audio-defaults check`
  after it.
- **W7 restore:** settings file back from the backup (or kept, his choice for the three new
  keys), `audio-defaults check` says same, `audio-leftovers` says none, each phone's per-phone
  choice as W1 found it (§9).
- **W8, last, with his word only, as its own step:** `bt-call-mode off` (the workaround's own off
  switch). The sheet says Lantern's code never touches it.
- **W9, a separate offer with its own word:** removing `~/.config/systemd/user/bt-call-route.service`,
  `~/.local/bin/bt-call-mode`, `~/.local/share/bt-call-route/` and `/data/local/tmp/scopin.dex` on
  the Motorola (and unpairing, as the design offers). `rec` (his OBS recorder, default output and
  default input) needs no change either way.
- **Still unverified (the sheet lists where each is found out):** everything on Android 17 (W3,
  `setLooper` included); the recording notice for a work-profile app (W5, `RECORDING_SEEN`; if it
  says no, the PC microphone never opened for that app: stop, do not accept, and take it to Sahaj
  with the design's B3 and "open the PC microphone while the window is open" as the ways out);
  pipe-sink/pipe-source on his PipeWire and that loading them leaves the defaults alone (W3, the
  rig aborts otherwise); the echo canceller's effect (W6; that it starts is verified); latency,
  drift over an hour-long call, the phone's ringtone and an ordinary phone call while rules are
  held (W5 notes; not measured).

- [ ] **Step 1: Write the failing `acc.py` self-tests** (fakes for `adb`, `lantern`, `pactl`,
  `pgrep`, `systemctl`, `journalctl` on a scratch PATH, passed per command with `env`):
  `test_audio_defaults_same_and_differ`; `test_audio_watch_verdicts` (a fake call: mode goes to
  `MODE_IN_COMMUNICATION` with only `REMOTE_SUBMIX` → `CALL_SEEN yes`, `ONLY_SUBMIX yes`; with a
  speaker output → `ONLY_SUBMIX no`; no call before `--secs` → `CALL_SEEN no`);
  `test_audio_watch_reads_the_package_from_the_file_only` (no argv of any fake names the package);
  `test_wait_free_waits_for_two_free_reads` (busy, free, busy, free, free → exec after the last
  two); `test_wait_free_waits_for_normal_mode`; `test_wait_free_unreadable_is_busy`;
  `test_audio_leftovers_counts`; `test_audio_commands_print_no_names`.
- [ ] **Step 2: Run** `python3 -m unittest tools/test_acc.py -v`; the new tests fail.
- [ ] **Step 3: Implement** `acc.py` and write the docs and the sheet. Every snippet in the sheet
  is run end to end against the fakes for two start scenarios (Xiaomi live and Motorola waiting;
  both live), ending as found.
- [ ] **Step 4: Run** the whole gate (host, lints, builds, every tool self-test with `Ran N`
  compared, goldens unchanged since Task 4).
- [ ] **Step 5: Commit** `docs: window audio (protocol, README, HANDOFF and its run sheet) and
  acc.py audio-defaults, audio-watch, wait-free and audio-leftovers`.
