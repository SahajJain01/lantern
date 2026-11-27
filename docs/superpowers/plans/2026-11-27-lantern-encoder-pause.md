# Lantern Encoder Pause (Hidden Windows) Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

> **Standing instruction for execution:** device steps are DEFERRED to one acceptance run with
> Sahaj at the end (Task 8's run sheet), except Task 2, which is the phone spike and runs as soon
> as the phones are free. Implementers of every other task write and run every host test, the
> helper and companion builds (needed before `cargo test` in a fresh worktree) and the suite's
> self-tests, and write each task's `device_test.py` items. They run no `build.py install`, no
> `device_test.py`, no `adb` (the one exception is the fingerprint check's read-only `adb
> devices`) and nothing against a phone, the real lanternd, the real session bus or KDE Wallet.
> They report each device step as DEFERRED, never as done.

> **Private bus rule for implementers (binding, every task):** nobody starts a `dbus-daemon
> --session` bus, a nested KWin or `tools/device_test.py --nested` before Task 1 is merged. A
> private session bus started that way activates `xdg-desktop-portal-kde`, which aborts without
> a display and puts a crash dialog on Sahaj's desktop for every abort (design, "Facts").

**Goal:** A Lantern window that KWin is not drawing (minimised, on another virtual desktop,
behind the PC's lock screen) stops its video on the phone and on the wire while its app keeps
running, shows the current screen again when it is drawn, and still gives an AI agent a current
screenshot.

**Architecture:**
- **Window:** a pure state machine (`Pauser`) decides "hidden" from what the window already
  sees: a decoded frame that has waited 500 ms for its redraw. It sends `pause`, and `resume` at
  the next redraw, through one shared switch (`VideoSwitch`). The screenshot server uses the
  same switch: a `shot` of a paused window resumes the video and answers from the first frame
  after it.
- **lanternd:** forwards `pause`/`resume` unchanged to the window's helper and reports
  `video_paused` per window in `lantern status`.
- **Helper:** `Router.Win` gates the window's video (nothing after `pause`; from the first key
  frame after `resume`), asks for a key frame, and re-attaches the display's surface when a
  still app gives none. Under the gate the encoder's input is suspended
  (`MediaCodec.PARAMETER_KEY_SUSPEND`), if spike S11 allows it.
- **Wire:** protocol v1, additions only: `pause`, `resume` (window stream N, no fields) and the
  host-only `status_report.windows[].video_paused`.

**Tech Stack:** Rust (winit 0.30.13, std `mpsc`, serde; no new crate), Java (helper,
`app_process`, `MediaCodec`), Python 3 (`tools/device_test.py`, `tools/acc.py`, `unittest`, the
standard library only), KWin scripts.

**Spec:** `docs/superpowers/specs/2026-11-27-lantern-encoder-pause-design.md` (binding: its
"Sahaj's decisions" are his, its "Planner's calls" are his to overturn; Task 8 adds "Amendments
from the build", which then win over the text above them). Also read the roadmap draft's section
E and its "Planning notes, 2026-11-27" (`docs/superpowers/specs/2026-11-18-lantern-roadmap-draft.md`;
the notes and his decisions 14–15 are on the latency harness branch until it merges),
`docs/protocol.md` ("Session rules", "Window IPC", "Status", "Agents (MCP)"),
`docs/superpowers/specs/2026-11-22-lantern-mcp-design.md` (what agents may rely on) and
`~/.hermes/skills/software-development/lantern-development/references/{host-test-isolation,device-acceptance,mcp-agent-lessons}.md`.

**Spike:** S11, **not run yet** (both phones were in other acceptance runs on 2026-11-27). It is
Task 2. The host half is measured (design, "Facts": KWin 6.6.7 frame callbacks per window state).

**Out of scope:** freeing the encoder; putting the app to sleep; a setting or tray row; windows
that are only covered; Plan 8c's agent-held windows (design, "Later"); the window's sound.

## Base, order and numbers

- **Merge order:** Plan 8b (`plan8b-mcp`, `681a3b0`) → Plan 8c only if its gate (Plan 8a's R7)
  calls for it → window audio (`docs/superpowers/plans/2026-11-27-lantern-window-audio.md`, being
  built) → **this plan**. The plan branch starts from `main` once window audio is merged there.
  Plan 9 (latency harness) touches none of this plan's files except the docs and may merge
  before or after. If Plan 9's result starts the "direct stream" plan (roadmap decision 17)
  first, every row of "What this plan assumes" is checked again after it.
- **May start earlier, if the coordinator wants:** Task 2 (the spike; it needs the phones, no
  product code) and Task 1 (it edits `tools/device_test.py`, so only between other builders'
  edits of that file).
- **Device items: 61, 62, 63.** Plan 8b ends at 54, window audio takes 55–60 (8c is not built;
  its plan still claims 55–56). Items are numbered by their position in `ITEMS`, so whichever of
  Plan 8c and this plan is built later appends after what is on `main` and renumbers its own:
  the controller rules the numbers after the rebase and replaces them in the task briefs.
- **Goldens:** `control_pause.bin`, `control_resume.bin` (no other plan uses these names).
- **MCP design amendment 33** (`2026-11-22-lantern-mcp-design.md` holds 1–22, 8b adds 23–27, 8c
  is reserved 28–32). This plan's own design numbers its amendments from 1.
- **Spike number S11** (S10 is window audio's). **No tray row, no settings key.**
- **Baseline:** before Task 1 the controller runs the whole gate at the plan's base and writes
  the counts into the ledger (cargo passed/failed/ignored, helper and companion host-JVM tests,
  `test_device_test.py`, `test_acc.py`, `test_kwin_script.py` `Ran N`); every later count is
  compared with those. (At `681a3b0`: cargo 1060 passed, 1 ignored; JVM 449; suite 291; acc 166.)

## What this plan assumes (check before Task 1, after the rebase)

Read at Plan 8b's head `681a3b0` and in window audio's plan; rows marked **A** depend on window
audio's Tasks 4–7 (unbuilt on 2026-11-27), rows marked **C** change if Plan 8c is built. The
controller checks each row against the code at the base and writes every difference into the
ledger as a ruling; an implementer who finds a name changed follows the code and says so.

| # | Assumed | Used by |
|---|---|---|
| P1 | `Control` (`host/proto/src/lib.rs`) has the unit variants `Close` and `Blur` and no `Pause`, `Resume`; **C** adds `Keyframe` | T3 |
| P2 | `WindowInfo { id, pkg, user, phone }`, **A** plus `audio: Option<WindowAudio>`; its literals are in `proto/src/lib.rs`, `daemon/ipc.rs`, `daemon/ipc_phones_tests.rs`, `tests/ipc.rs` (`grep -rn 'WindowInfo {' host`); `is_false` exists in `proto/src/lib.rs` | T3 |
| P3 | `client_frame_for_helper` (`daemon/ipc.rs`) forwards `Focus`, `Resize`, `Close`, `Ime` and refuses the rest (`_ => None`); **A** adds `Kind::Audio => None`; **C** adds `Control::Keyframe` | T3 |
| P4 | `Hub::on_client` decodes a window's control before it forwards it (the `ShotResult`, `Blur`, `Focus` arms); `Hub.info: HashMap<u32, WindowInfo>`; `Hub::release(win)` removes the entry; `Hub::status()` clones `info` | T3 |
| P5 | `Hub::on_helper` has two drop lists: host-only types on stream 0 ("host-only frame from a helper; dropped") and on a window stream ("stream-0 or host-only frame on a window stream; dropped") | T3 |
| P6 | `daemon/agent_input.rs` `counts_as_his_input`: of controls only `Ime` counts | T3 |
| P7 | `Msg.TYPES` (8b's list; **A** adds `audio_state`, `recording`; **C** adds `keyframe`) | T4 |
| P8 | `Router.Win implements VideoSink` with `packet(win, ptsUs, config, key, data)`, `ready`, `closing`, `handle`; `Router.control`'s window-stream `switch`; `live(win, what)`; `worker` is one scheduled thread; `poll()` runs every `POLL_MS = 250`; `closeWindow` is the one close path; **A** adds `sendAudio`/`sendWindow`, which do not pass through `Win.packet` | T4 |
| P9 | `DisplayHandle` is implemented only by `AppDisplay` and `RouterTest.FakeHandle`; it has `requestKeyframe()` and `resize(w, h, dpi)` | T4, T6 |
| P10 | `window/mod.rs`: `UserEvent { Control, FrameReady, Disconnected, Fatal }`; `read_from` sends `FrameReady` only when the slot was empty and calls `shots.frame(last.clone())` for every decoded frame; `App::about_to_wait` builds its wake time from a list of deadlines; `DebugStep` and `parse_debug_steps`; `run()` builds `ShotServer::new(tx.clone())`; **C** adds `held_geometry` | T5 |
| P11 | `window/render.rs` `draw()` calls `self.window.pre_present_notify()`, and winit 0.30.13 holds `RedrawRequested` back while a frame callback is outstanding (`platform_impl/linux/wayland/event_loop/mod.rs`, `FrameCallbackState::Requested`) | T5 |
| P12 | `window/shot.rs`: `ShotServer { out, latest, busy, cap, encode, wrap, worker }`, `new(out)`, `frame(Arc<Nv12Frame>)`, `request(win, id)`, one worker thread fed by `sync_channel::<Job>(1)`, `send_result`; `lantern_proto::code::NO_PICTURE`; lanternd waits `SHOT_LIMIT = 5 s`; **C** adds `held_png` | T5 |
| P13 | `Encoder`: fair `lock`, `requestSyncFrame()`, `configureAndStart(codec, w, h)` (the one place a codec is started), `reconfigure`, nested pure `Policy`; `AppDisplay.resize` is `synchronized` and does `display.setSurface(null)` … `display.setSurface(s)`; `Droid.log` writes logcat tag `lantern` | T6 |
| P14 | `tools/device_test.py`: items are methods of `Suite` named in `ITEMS`; `Window(pkg, tag, debug_input=None, phone=None)` with `find(event)`; `kwin_on(pkg, js, name, **subst)`, `FIND`, `MINIMIZE`; `status()`; `logcat_since(since, tags)`; `McpClient`, `tool_ok`, `agent_open`, `agent_window_steps`, `element_with_text`, `TARGETS`, `SETTINGS`, `AGENT_ITEMS`; `desktop_locked()`; `Nested`; the two `len(dt.ITEMS)` checks in `test_device_test.py`; **A**: `AudioRig`, `TEST_APP`, `audio_leak.tone_share`, items 55–60 | T1, T7 |
| P15 | `tools/acc.py` has `run`, `locked`, `mcp`, `journal`, `record`, `record-pc`, `restore-flags` | T8 |

## Evidence-gated decision (above Task 1): what the helper does to the encoder

Tasks 1, 3, 4, 5, 7 and 8 do not depend on the spike: the gate in `Router.Win` alone gives a
correct pause (no video on the wire, a key frame first after `resume`). Only Task 6 depends on
it. The controller writes the row that applies into the ledger as a ruling, with S11's numbers.

| S11 shows | Task 6 builds | `SUSPEND_EXPECTED` (Task 7) |
|---|---|---|
| **A (expected).** Suspend stops the output on both phones (or on one, and is ignored without any error on the other); 20 suspend/resume cycles without a codec error; a still app that changed while suspended gives a current key frame within 500 ms after the surface re-attach; the probe app logs no `onPause`/`onStop` across the re-attach | as written | `True` |
| **B.** As A, but a still app's resume already gives a current key frame without the re-attach, on both phones | as written without `AppDisplay.refresh()` (the interface's default stays) | `True` |
| **C.** Suspend causes a codec error or a failed stream on either phone, or no method gives a current frame after a resume | nothing: `AppDisplay` keeps `DisplayHandle`'s defaults (gate only). README and HANDOFF say the phone keeps encoding hidden windows, and Sahaj is told in the report | `False` |
| **D.** As A, but the probe app sees `onPause` or `onStop` across the re-attach | as C for now; the question goes to Sahaj as a card (keep the suspend and accept that a still app is paused and resumed once when its window is restored, or gate only), and his answer is built before the merge | per his answer |
| Not run, or inconclusive | Task 6 waits for S11. The other tasks are built with `SUSPEND_EXPECTED = False`; the branch merges only after S11 has run or Sahaj says to merge gate-only | `False` |

A p95 from resume to the first key frame above 1000 ms on either phone, in any row, is put to
Sahaj with the numbers before the device items' bound (`RESUME_KEY_MS`) is changed.

## Decisions for the owner

Sahaj's (2026-11-27): the app keeps running and only the video stops (14a); hidden is whatever
KWin stops drawing (15a); built after 8b/8c and window audio.

The planner's calls, each his to overturn (reasons and costs in the design, "Planner's calls"):

| # | Call | If he says otherwise |
|---|---|---|
| 1 | The spike is the build's first phone step; the plan fixes what is built per outcome | hold the build until S11 has run |
| 2 | An agent's screenshot wakes a paused window's video and waits for a current frame (up to 2 s), then the window pauses again | agents' windows never pause: Task 5 skips the pauser when `AGENT_WINDOW_ENV` was set |
| 3 | After a resume the display's surface is re-attached only when no frame came for 150 ms | always, or never (row B) |
| 4 | Hidden after 500 ms without a redraw | another `HIDE_AFTER` |
| 5 | Status field `video_paused` (the roadmap said `paused`, which already means a switched-off phone) | rename in Task 3 |
| 6 | No setting, tray row or switch; one test seam (`LANTERN_DEBUG_INPUT` step `pause`) | a settings key and tray row 21 as a follow-up |
| 7 | A hidden window of a still app is not paused (and not reported as paused) until the app draws | the window asks for a redraw every second while idle |
| 8 | A window covered by another window keeps its video (KWin still draws it) | not possible without KWin's help |
| 9 | A screenshot whose video does not come back in 2 s fails with `no_picture`, never the old picture | answer with the old picture |
| 10 | Plan 8c's agent-held windows are not paused by this plan | one more task after 8c |

## Global Constraints

- **Protocol stays v1.** New: `pause`, `resume`, optional host-only `video_paused` (omitted when
  false). Every existing golden keeps its bytes: `git status --porcelain host/proto/golden`
  lists exactly `control_pause.bin` and `control_resume.bin` after Task 3 and nothing after
  later tasks. Test: the existing `golden_vectors` and `golden_files_decode` (they compare every
  file), Task 3 `video_paused_is_omitted_when_false`.
- **No phone setting is changed and nothing is journaled.** Suspending is a parameter of
  Lantern's own encoder; the re-attach is what `resize` already does. No `settings put`, no
  grant, no new file on the phone.
- **Pausing never fails a session or an open.** A throwing `setPaused`/`refresh` is logged and
  the gate still holds. Test: Task 4 `throwingSetPausedNeverEndsTheSession`.
- **Bound to its window.** `pause`/`resume` act only on the stream they arrive on. Test: Task 4
  `pauseGatesOnlyItsWindow`, Task 3 `pause_on_another_stream_drops_only_that_client`.
- **His input wins, and this is not his input.** Test: Task 3
  `pause_and_resume_are_not_his_input`.
- **Logs carry window ids, counts and milliseconds only.** The fixed lines (tools and device
  items key on them; do not reword):
  - window (tracing, info): `video paused`, `video resumed` (field `win`); `shot: resuming the
    video` (fields `win`, `id`); warn `shot: no frame after resuming the video` (`win`, `id`,
    `ms`).
  - lanternd (info): `window video paused`, `window video resumed` (fields `cid`, `win`).
  - helper (logcat tag `lantern`): `router: paused win=<N>`; `router: resumed win=<N>
    dropped=<K> first_key_ms=<M>`; `router: refresh win=<N>`; `pause: win=<N>
    suspended=<true|false>`; `refresh: win=<N> ms=<M>`.
- **Host test isolation** as in every Lantern plan (`references/host-test-isolation.md`): scratch
  XDG dirs including cache, stub tools, a dead or private bus, no real `lanternd`, no real
  compositor. This plan adds: no private session bus that can activate services (Task 1).
- **The repository is public.** No name of other automation on this PC, no app list, no
  notification text in any committed file.
- **Build and test commands:** helper `source ~/.local/opt/pd-toolchain/env.sh && python3
  tools/build.py helper` (its host-JVM tests run first); host `cd host && export
  PATH="$HOME/.cargo/bin:$PATH" && cargo test --workspace --offline --no-fail-fast`, then
  `cargo clippy --workspace --offline --all-targets -- -D warnings` and `cargo fmt --check`;
  suite `python3 -m unittest tools/test_device_test.py`, `tools/test_acc.py`,
  `tools/test_kwin_script.py`. Commit style: `feat(scope): …`, `fix(scope): …`, `test(device):
  …`, `docs: …`, as the log shows.

## Review Focus

Five cases the design implies that are most likely to bite, each pinned by a test in the task
that owns the code:

1. **The app changed while hidden, then stood still.** Restoring the window, or a screenshot,
   must show the new screen. Task 4 `silentResumeRefreshesTheDisplay`; Task 5
   `shot_of_a_paused_window_resumes_and_waits_for_the_next_frame`; device item 62.
2. **A resize or rotation while paused.** The reconfigured encoder must stay suspended, the
   gate closed, the new codec configuration must still reach the window, and the resume must
   give a key frame at the new size. Task 4 `configPacketsPassWhilePaused`,
   `pausedWindowStillGetsResizedAndClosed`; Task 6 `suspendIsReappliedAfterAReconfigure`.
3. **An agent polling screenshots of a hidden window.** No `pause` may go out between a
   screenshot's `resume` and its frame; a second screenshot meanwhile is `busy`; afterwards the
   window pauses again by itself. Task 5 `screenshot_holds_the_pause_off_until_released`,
   `second_shot_while_waiting_is_busy`, `wire_order_follows_state_under_races`.
4. **A visible window that stalls for more than 500 ms** (a busy compositor). One `pause`, one
   `resume` at the next redraw, never a window that stays paused while drawn. Task 5
   `a_stall_then_a_redraw_pauses_and_resumes_once`, `redraw_resumes`.
5. **A window closed, or a session ended, while paused.** Nothing is left paused: the next
   window of that app starts with video, status forgets the flag, a late `resume` for a closed
   window is ignored. Task 3 `closed_window_forgets_video_paused`; Task 4
   `closeWhilePausedClosesNormally`, `pauseForUnknownWindowIsIgnored`.

## File Structure

```
tools/device_test.py, tools/test_device_test.py                    T1 (Nested's bus), T7 (items 61-63)
spikes/s11_pause.py (NEW), spikes/probe-shell, spikes/probe-app,
  docs/spikes/RESULTS.md                                            T2
host/proto/src/lib.rs, host/proto/tests/golden.rs,
  host/proto/golden/control_{pause,resume}.bin (NEW)                T3
host/lantern/src/daemon/{ipc.rs,agent_input.rs}, tests/ipc.rs       T3
android/helper/src/dev/lantern/helper/{Msg,Router,DisplayHandle}.java,
  test/…/{RouterTest,ProtoTest}.java                                T4
host/lantern/src/window/pause.rs (NEW), window/{mod.rs,shot.rs}     T5
android/helper/src/dev/lantern/helper/{Encoder,AppDisplay}.java,
  test/…/EncoderTest.java                                           T6
tools/acc.py, tools/test_acc.py, docs/protocol.md, README.md,
  docs/HANDOFF.md, the two design docs, the roadmap draft           T8 (protocol.md also T3, T4)
```

Layers and pipelining: T1, T2 and T3 share no file. T4 and T5 both need T3 and share no file
with each other. T6 needs T2's ruling and T4. T7 needs T1 (same file), T5 and T6's ruling. T8 is
last.

---

### Task 1: The suite's private bus activates nothing

**Files:**
- Modify: `tools/device_test.py` (`Nested.__init__`, a `--nested-check` argument and its
  function, the module docstring's `--nested` paragraph)
- Test: `tools/test_device_test.py`

**Interfaces:**
- Consumes: `Nested` (P14), `sh`, `kwin`, `ACTIVE`.
- Produces:
  - `BUS_CONFIG` (module constant, the text below with `RUNTIME` as the placeholder) and
    `Nested.bus_config` (the path written under the scratch home).
  - `Nested.extra_processes() -> list[int]`: the pids that carry the scratch path in their
    environment, other than the bus, the KWin process and KWin's descendants (followed by
    parent pid).
  - `tools/device_test.py --nested-check`: starts `Nested`, runs the `ACTIVE` script on it,
    waits 3 s, prints `nested-check: PASS (bus started nothing)` and exits 0, or prints
    `nested-check: FAIL <what>` and exits 1 when the script did not answer or
    `extra_processes()` is not empty; it stops `Nested` on every path. It needs no phone and
    never reads lanternd.

The bus is started as `dbus-daemon --config-file=<bus_config> --fork --print-address=1
--print-pid=1` (no `--session`), with this configuration (no `<servicedir>`, no
`<standard_session_servicedirs/>`, no `<include>`):

```xml
<!DOCTYPE busconfig PUBLIC "-//freedesktop//DTD D-Bus Bus Configuration 1.0//EN"
 "http://www.freedesktop.org/standards/dbus/1.0/busconfig.dtd">
<busconfig>
  <type>session</type>
  <keep_umask/>
  <listen>unix:dir=RUNTIME</listen>
  <auth>EXTERNAL</auth>
  <policy context="default">
    <allow send_destination="*" eavesdrop="true"/>
    <allow eavesdrop="true"/>
    <allow own="*"/>
  </policy>
</busconfig>
```

- [ ] **Step 1: Write the failing self-tests** (a fake `dbus-daemon`, `kwin_wayland` and
  `qdbus6` in a scratch `PATH`, each recording its argument vector, as the suite's other
  fake-tool tests do):
  - `test_nested_bus_is_started_from_a_config_without_service_dirs`: the fake `dbus-daemon`'s
    argv has `--config-file=<path under the scratch home>` and no `--session`; the file at that
    path contains neither `servicedir` nor `include`, and its `<listen>` names the scratch
    runtime directory.
  - `test_bus_config_has_no_service_dirs`: `"servicedir" not in dt.BUS_CONFIG` and `"<include"
    not in dt.BUS_CONFIG` (so a later edit cannot bring them back).
  - `test_nested_check_fails_when_the_bus_started_a_service`: with `extra_processes` patched to
    return `[4242]`, `--nested-check` exits 1, prints `nested-check: FAIL`, and `Nested.stop`
    ran.
  - `test_nested_check_passes_and_stops`: script answered, no extra process → exit 0, the PASS
    line, `stop` ran.
  - `test_nested_check_stops_when_the_start_raises`.
- [ ] **Step 2: Run** `python3 -m unittest tools/test_device_test.py -k nested -v`. Expected:
  the five new tests fail (`BUS_CONFIG` missing, `--session` in the argv).
- [ ] **Step 3: Implement** the configuration file, the changed start, `extra_processes()` and
  `--nested-check`. Nothing else in `Nested` changes (scratch XDG dirs, the reaping).
- [ ] **Step 4: Run** the whole suite self-test (`Ran N` = baseline + 5, `OK`), `python3 -m
  py_compile tools/device_test.py`, `python3 tools/device_test.py --help` (lists
  `--nested-check`). **Do not run `--nested-check` or `--nested` yourself**: its first real run
  is the run sheet's step E2, with Sahaj told.
- [ ] **Step 5: Commit** `fix(device_test): the nested compositor's private bus starts from a
  config without service directories, so it can activate nothing (no portal abort, no crash
  dialog on the real desktop); --nested-check proves it without a phone`.
- [ ] **Device check (DEFERRED to Task 8's run sheet, E2).**

---

### Task 2: Spike S11 — suspending the encoder on both phones

Throwaway code under `spikes/`; no product file is touched. It needs both phones, unlocked, and
runs when no other run is using them (the operator's shared-phone gate, kept outside the
repository, before every command on the shared phone). Xiaomi `20e9318` first, then the
Motorola.

**Files:**
- Create: `spikes/s11_pause.py`
- Modify: `spikes/probe-shell/src/dev/lantern/probeshell/{Main,VdBench}.java` (a `vd pause-bench`
  mode beside `resize-bench`), `spikes/probe-app` (a still view whose colour a `CmdReceiver`
  command sets, and lifecycle lines in `ProbeLog`), `spikes/README.md`, `docs/spikes/RESULTS.md`
  (section "S11 Suspending the encoder")

**Interfaces:**
- Consumes: `spikes/{build.py,common.py,session.py}` (`shell_probe`, `settings`, `save_private`),
  the probe app's `AnimActivity` (redraws every vsync), host `ffmpeg` and `adb exec-out
  screencap -d <display>`.
- Produces: the RESULTS section with one row per question and phone, and a findings file in the
  SDD workspace ending in "which row of the plan's evidence table applies, and the numbers".

The bench runs Lantern's own display flags and encoder format (`AppDisplay.Policy.FLAGS`,
`Encoder.format`: HEVC on the Qualcomm encoder, repeat-previous-frame 100 ms, low latency where
supported) at 1280×800/160. Questions; "unverified, because …" is an allowed answer:

1. **Is suspend honoured?** `AnimActivity` drawing: packets per second for 3 s before, 5 s
   during `PARAMETER_KEY_SUSPEND = 1`, 3 s after `= 0`. 20 cycles: any `CodecException`, any
   stream that stops for good?
2. **Resume with a drawing app:** milliseconds from `SUSPEND = 0` plus
   `PARAMETER_KEY_REQUEST_SYNC_FRAME` to the first packet; is it a key frame? Min, median, p95
   over the 20 cycles.
3. **Resume with a still app that changed while suspended:** the still view shows colour A;
   suspend; set colour B; wait 1 s; resume with a sync request. Does any packet arrive within
   2 s? Decode the first one (`ffmpeg`) and compare its mean colour with A, with B, and with a
   `screencap` of the display taken then.
4. **The re-attach:** in case 3, 150 ms after the resume, `display.setSurface(null)` then
   `display.setSurface(<the same encoder surface>)` and a sync request. Milliseconds to the
   first packet; key frame? colour B? Which lifecycle lines does the probe app log across it
   (`onPause`, `onStop`, `onWindowFocusChanged`)? With `AnimActivity`: does drawing go on after
   it? 20 cycles without a codec error?
5. **A sync request made while suspended:** is the first frame after the resume a key frame
   without a second request?
6. **After `stop(); configure(); start()`** (the resize path) is the codec unsuspended, and does
   `SUSPEND = 1` right after `start()` hold?

Phone rules (binding): print a before/after table of the settings the probes can touch (as S8
and S10 did); uninstall the probe packages; leave no file in `/data/local/tmp` and no virtual
display; no reboot, no sleep key, no `adb kill-server`, no replug; leave `lanternd` and `lantern
status` as found; raw captures stay in the gitignored `spikes/raw/`.

- [ ] **Step 1:** Write `vd pause-bench`, the still view and `s11_pause.py` (it refuses a locked
  phone and prints which phone it targets).
- [ ] **Step 2:** `python3 spikes/build.py`, then `python3 spikes/s11_pause.py` on the Xiaomi;
  read the table; then `python3 spikes/s11_pause.py moto` (the gate before every command).
- [ ] **Step 3:** Check each phone as found (`adb devices`, `lantern status`, the settings table,
  `pm list packages | grep lantern.probe` empty).
- [ ] **Step 4:** Write RESULTS "S11" and the findings file; the controller rules the row.
- [ ] **Step 5: Commit** `spike(s11): suspending the encoder's input on both phones (honoured or
  not, resume to key frame, a still app after a resume, the surface re-attach)` (named paths
  under `spikes/` and `docs/spikes/RESULTS.md` only).

---

### Task 3: The wire, and lanternd's pass-through and status

**Files:**
- Modify: `host/proto/src/lib.rs`, `host/proto/tests/golden.rs`; Create
  `host/proto/golden/control_pause.bin`, `control_resume.bin`
- Modify: `host/lantern/src/daemon/ipc.rs`, `host/lantern/src/daemon/agent_input.rs` (a test
  only), every file of row P2 (`video_paused: false` in `WindowInfo` literals)
- Modify: `docs/protocol.md` ("Control messages" rows, "Window IPC", "Status", "Golden vectors")
- Test: `host/proto/src/lib.rs` tests, `host/proto/tests/golden.rs`, `host/lantern/tests/ipc.rs`,
  unit tests in `ipc.rs` and `agent_input.rs`

**Interfaces:**
- Consumes: P1–P6.
- Produces (`lantern_proto`), used by Tasks 4 and 5:
  - `Control::Pause` and `Control::Resume`, unit variants, wire `{"t":"pause"}` and
    `{"t":"resume"}`. Documented: window stream N, window client → lanternd → helper; a helper
    never sends them.
  - `WindowInfo.video_paused: bool` with `#[serde(default, skip_serializing_if = "is_false")]`
    (host-only).
- Produces (lanternd):
  - `client_frame_for_helper`: `Control::Pause | Control::Resume => Some(frame)` (the frame as
    it came).
  - `Hub::on_client`, in the control `match` before forwarding: `Ok(Control::Pause) if stream ==
    win` and `Ok(Control::Resume) if stream == win` call `fn set_video_paused(&mut self, cid:
    u64, win: u32, paused: bool)`, which sets `info[win].video_paused` and, only when the value
    changed, logs (info) `window video paused` or `window video resumed` with `cid` and `win`;
    the frame then takes the normal forwarding path (`flush_owed` first, like every frame).
  - `Hub::on_helper`: `Pause` and `Resume` join both drop lists (P5).
  - `release(win)` already drops the flag with the entry.

Goldens (values in the `golden.rs` doc block; every existing file unchanged):
`control_pause.bin` (stream 3, `Control::Pause`), `control_resume.bin` (stream 3,
`Control::Resume`).

- [ ] **Step 1: Write the failing tests:**
  - proto: `pause_and_resume_roundtrip` (`Control::Pause.encode() == br#"{"t":"pause"}"#`, the
    same for `resume`, both decode back, `{"t":"pause","x":1}` decodes as `Pause`);
    `video_paused_is_omitted_when_false` (a status report with one unpaused window encodes to
    the same bytes as before this plan; `video_paused: true` round-trips; a report without the
    key decodes as `false`); the two new entries in `golden.rs`'s vector list and decode
    `match` (the existing `golden_vectors` and `golden_files_decode` then cover them and every
    older file).
  - `agent_input.rs`: `pause_and_resume_are_not_his_input` (`counts_as_his_input` is false for
    both, on the window's own stream).
  - `ipc.rs` unit: `pause_and_resume_from_a_window_are_forwarded` (`client_frame_for_helper`
    returns the same frame for each).
  - `tests/ipc.rs` (its own `FakeHelper`, `open_window`, `status`):
    - `pause_and_resume_reach_the_helper_unchanged`: the window sends `pause`, then `resume`,
      on its stream → `helper.next()` equals each frame, in that order.
    - `status_reports_video_paused`: after `pause`, `status().windows[0].video_paused`; after
      `resume`, false; a second `pause`, then a second, changes nothing.
    - `pause_on_another_stream_drops_only_that_client`: window A sends `pause` on stream
      `win + 1` → A reads EOF and the helper gets `close` for A, never `pause`; window B still
      routes frames.
    - `helper_pause_is_not_forwarded_to_the_window`: the helper sends `pause` on the window's
      stream, then a `resized` → the client's next frame is the `resized`; the same on stream 0.
    - `closed_window_forgets_video_paused`: `pause`, the helper sends `closed`, the same app is
      opened again → its new window id reports `video_paused` false.
    - `paused_window_still_routes_everything_else`: after `pause`, the window's `resize`, input
      and `focus` reach the helper and the helper's `resized` reaches the window.
- [ ] **Step 2: Run** `cargo test -p lantern-proto --offline` and `cargo test -p lantern
  --offline --test ipc pause`. Expected: compile errors (`Control::Pause` missing).
- [ ] **Step 3: Implement** the two variants, the field, the goldens (`LANTERN_WRITE_GOLDEN=1
  cargo test -p lantern-proto --offline --test golden golden_vectors` writes them; check that
  `git status --porcelain host/proto/golden` then lists only the two new files, and commit
  them), the forward arm, `set_video_paused`, the two drop-list entries, and the `video_paused:
  false` literals.
- [ ] **Step 4: Run** the whole host gate (`cargo test --workspace --offline --no-fail-fast`,
  clippy, fmt): 10 new tests pass, the baseline count is otherwise unchanged; `git status
  --porcelain host/proto/golden` lists exactly the two new files.
- [ ] **Step 5: Write `docs/protocol.md`:** the two rows in "Control messages"; "Window IPC":
  after `opened` the client may also send `pause` and `resume` on stream N, forwarded
  unchanged; "Status": `windows[].video_paused?: bool`, omitted when false, true between a
  window's `pause` and its `resume`; "Golden vectors": the two names.
- [ ] **Step 6: Commit** `feat(proto, daemon): pause and resume on a window's stream (window to
  helper, forwarded unchanged), video_paused per window in lantern status`.

---

### Task 4: The helper's video gate

**Files:**
- Modify: `android/helper/src/dev/lantern/helper/Msg.java`, `Router.java`, `DisplayHandle.java`
- Modify: `docs/protocol.md` ("Session rules": the four rules below)
- Test: `android/helper/test/dev/lantern/helper/RouterTest.java`, `ProtoTest.java`

**Interfaces:**
- Consumes: Task 3's goldens; P7–P9.
- Produces, used by Task 6:
  - `Msg.TYPES` += `"pause"`, `"resume"`.
  - `DisplayHandle`:
    `default void setPaused(boolean paused) { }` — the encoder may stop taking input while
    paused; idempotent; a closed display ignores it.
    `default void refresh() { requestKeyframe(); }` — make the display produce a current frame
    now, as a key frame.
  - `Router`: `static final long REFRESH_WAIT_MS = 150;` and a package-private field `long
    refreshWaitMs = REFRESH_WAIT_MS` (tests shorten it).

Rules (these four sentences also go into `docs/protocol.md`, "Session rules"):
1. `pause` on a live window's stream: from then on none of that window's video packets is
   sent, except codec configuration packets, which always are. `resume`: video is sent again
   from the first key frame; delta frames before it are dropped. Controls, `resized`, `closed`
   and (window audio) audio frames are never gated.
2. `resume` always asks the window's encoder for a key frame, also when the window was not
   paused (then nothing else happens and no frame is dropped). A second `pause` while paused
   does nothing.
3. `pause` or `resume` on stream 0 is a protocol error (the existing default arm: `pause is not
   valid on stream 0`); for an unknown or closing window it is logged and ignored.
4. A window opens unpaused; closing a paused window is an ordinary close.

Mechanics. `Win` gets, under its own monitor like `ready`: `paused`, `awaitKey`, `epoch` (an
int bumped by every `resume` that lifts a pause), `resumedAtNs`, `dropped`, `seenSinceResume`.
`Win.packet`: a config packet takes today's path. Otherwise: paused → `dropped++`, return;
`awaitKey` and not `key` → `dropped++`, `seenSinceResume = true`, return; `awaitKey` and `key` →
clear it and, after leaving the monitor, log `router: resumed win=<N> dropped=<K>
first_key_ms=<M>`. `Router.pause(win)`: `live(win, "pause")`; if the gate changed, call
`handle.setPaused(true)` (a `RuntimeException` is logged as `router: pause win=<N> failed: <e>`
and nothing else happens) and log `router: paused win=<N>`. `Router.resume(win)`: `live(win,
"resume")`; if it was paused: `handle.setPaused(false)` (same catch), then
`handle.requestKeyframe()`, then schedule on `worker` after `refreshWaitMs`: when the window is
still waiting for its key frame in the same epoch and is not closing — no packet seen since the
resume → `handle.refresh()` and log `router: refresh win=<N>`; packets seen but no key →
`handle.requestKeyframe()`. If it was not paused: `handle.requestKeyframe()` only. `poll()` asks
again for a key frame for every window that has waited longer than `refreshWaitMs + POLL_MS`.
Scheduling after teardown is swallowed like `submit` does.

- [ ] **Step 1: Write the failing tests** (`RouterTest`; `FakeHandle` gets `volatile Boolean
  paused`, `int pauseCalls`, `int refreshes`, `boolean failPause`; video is fed through
  `handle.sink.packet(win, pts, config, key, data)` and read back from the client socket by its
  `pts`; register each in `main`'s table):
  - `pausedWindowSendsNoVideo`: three delta packets after `pause` never arrive; the next frame
    the client reads is the key packet sent after `resume`.
  - `configPacketsPassWhilePaused`: a config packet sent while paused arrives.
  - `resumeDropsUntilAKeyFrame`: after `resume`, packets delta(1), delta(2), key(3), delta(4) →
    the client reads 3 and 4 only; `handle.keyframes >= 1`; `handle.paused == FALSE`.
  - `resumeLogsDroppedAndFirstKeyMs`: one delta packet while paused, then `resume`, one delta
    packet, one key packet → the log has exactly one line matching `router: resumed win=3
    dropped=2 first_key_ms=\d+`.
  - `silentResumeRefreshesTheDisplay` (`refreshWaitMs = 30`): `pause`, `resume`, no packet →
    within 1 s `handle.refreshes == 1`; a key packet then flows; 200 ms later still 1.
  - `resumeWithAFrameNeverRefreshes`: a key packet right after `resume` → after 200 ms
    `refreshes == 0`.
  - `resumeWithOnlyDeltaFramesAsksAgainAndNeverRefreshes`: delta packets only → `refreshes ==
    0`, `keyframes >= 2`, none of them arrives.
  - `secondPauseAndResumeOfAnUnpausedWindowChangeNothing`: `pause`, `pause` → `pauseCalls == 1`;
    on an unpaused window `resume` → `keyframes` grows by 1, `pauseCalls` unchanged, a delta
    packet sent right after still arrives.
  - `pauseGatesOnlyItsWindow`: two windows; `pause` on 3; a packet on 4 arrives, one on 3 does
    not.
  - `pauseForUnknownWindowIsIgnored`; `pauseOnStream0IsAProtocolError` (the session ends with
    `error` whose `msg` is `pause is not valid on stream 0`; the same for `resume`).
  - `throwingSetPausedNeverEndsTheSession` (`failPause`): the log has `router: pause win=3
    failed`, a later `focus` is still served, and video is still gated.
  - `closeWhilePausedClosesNormally`: `pause`, `close` → `closed{reason:"closed"}`, `close 3`
    in the events; a late `resume` on 3 is ignored.
  - `pausedWindowStillGetsResizedAndClosed`: `resize` while paused → `resized` arrives and the
    handle saw the resize.
  - `pauseAfterResumeBeforeTheKeyFrameStaysPaused`: `pause`, `resume`, `pause` again, then a key
    packet → it does not arrive, and the first `resume`'s refresh check does nothing
    (`refreshes == 0` after 200 ms).
  - `ProtoTest`: `goldenPauseMatchesRust`, `goldenResumeMatchesRust`.
  - **A** (only when window audio's `Router.sendAudio` exists at the base):
    `audioFlowsWhilePaused` (`router.sendAudio(3, …)` is true and the client reads the kind-4
    frame while window 3 is paused).
- [ ] **Step 2: Run** `source ~/.local/opt/pd-toolchain/env.sh && python3 tools/build.py helper`.
  Expected: `RouterTest` fails to compile (`paused` on `FakeHandle`, the missing cases).
- [ ] **Step 3: Implement** per "Rules" and "Mechanics".
- [ ] **Step 4: Run** the helper build: `RouterTest` and `ProtoTest` pass with 17 new cases (18
  with **A**); every earlier case still passes.
- [ ] **Step 5: Commit** `feat(helper): a paused window's video is not sent (config packets
  are), a resume starts at a key frame and re-draws a silent display after 150 ms`.
- [ ] **Device check (DEFERRED to Task 8's run sheet, items 61–63).**

---

### Task 5: The window pauses when it is not drawn, and screenshots wake it

**Files:**
- Create: `host/lantern/src/window/pause.rs` (`pub mod pause;` in `window/mod.rs`)
- Modify: `host/lantern/src/window/mod.rs`, `host/lantern/src/window/shot.rs`
- Test: unit tests in `pause.rs`, `shot.rs`, `mod.rs`

**Interfaces:**
- Consumes: Task 3's `Control::{Pause, Resume}`; P10–P12.
- Produces (`window::pause`):
  - `pub const HIDE_AFTER: Duration = Duration::from_millis(500);`
  - `pub struct VideoSwitch` — the only sender of `pause`/`resume`; the flag and the frame
    change under one mutex, so the order in `out` is the order of the state.
    `pub fn new(out: mpsc::Sender<Frame>) -> Arc<Self>`;
    `pub fn pause(&self, win: u32) -> bool` (true: it was running and `pause` was sent on
    stream `win`); `pub fn resume(&self, win: u32) -> bool` (true: it was paused and `resume`
    was sent); `pub fn paused(&self) -> bool`.
  - `#[derive(Debug, Clone, Copy, PartialEq, Eq)] pub enum Cmd { Pause, Resume }`
  - `pub struct Pauser` (pure; `Default` is idle), states idle / a frame has waited since `t` /
    paused / held by a screenshot:
    `pub fn frame_ready(&mut self, now: Instant)` (idle → waiting since `now`; otherwise
    nothing); `pub fn redraw(&mut self) -> Option<Cmd>` (any state → idle; `Some(Resume)` only
    from paused); `pub fn tick(&mut self, now: Instant) -> Option<Cmd>` (waiting for at least
    `HIDE_AFTER` → paused, `Some(Pause)`); `pub fn force(&mut self) -> Option<Cmd>` (the debug
    step: any state but paused → paused, `Some(Pause)`); `pub fn woken(&mut self)` (paused →
    held); `pub fn released(&mut self, now: Instant)` (held → waiting since `now`);
    `pub fn deadline(&self) -> Option<Instant>` (waiting since `t` → `t + HIDE_AFTER`).
- Produces (`window::shot`):
  - `pub const FRESH_WAIT: Duration = Duration::from_secs(2);`
  - `pub enum Wake { Started, Done }`; `pub type WakeFn = Arc<dyn Fn(Wake) + Send + Sync>`.
  - `ShotServer::with_video(self, video: Arc<VideoSwitch>, wake: WakeFn) -> Self`; test-only
    `set_fresh_wait(Duration)`. A server without a video switch behaves exactly as today.

**The screenshot of a paused window** (`ShotServer::request`, on the reader thread, never
blocking): `no_picture` (no frame ever) and `busy` are answered as today. Then it arms a
one-slot waiter for the next frame, and calls `video.resume(win)`. False (not paused): disarm
and encode the latest frame, as today. True: log `shot: resuming the video`, call
`wake(Started)`, and hand the worker a job that waits for the armed frame up to the fresh wait.
`ShotServer::frame` gives every decoded frame to an armed waiter first. The worker: a frame in
time → encode and answer as today; none → warn `shot: no frame after resuming the video`
(`win`, `id`, `ms`) and answer `error` "the video did not resume in time" with
`code::NO_PICTURE`, never the old frame. In both cases it clears `busy`, disarms the waiter and
calls `wake(Done)` before it replies. A shot waiting for its frame counts as busy.

**Wiring in `mod.rs`:**
- `UserEvent` gains `ShotWake` and `ShotDone`; `run()` builds one `VideoSwitch` over the
  writer's sender, gives it to `App` and to the `ShotServer` (`with_video`, the hook sending
  those two events through a second event-loop proxy).
- `App` gains `pauser: Pauser` and `video: Arc<VideoSwitch>`.
  `FrameReady` → `pauser.frame_ready(now)` (besides today's `request_redraw`).
  `RedrawRequested`, first thing once the renderer exists → `pauser.redraw()`; on `Resume`,
  `video.resume(win)` and, if true, info `video resumed`.
  `about_to_wait` → `pauser.tick(now)`; on `Pause`, `video.pause(win)` and info `video paused`;
  `pauser.deadline()` joins the wake list.
  `ShotWake` → `pauser.woken()`; `ShotDone` → `pauser.released(now)`.
  Nothing is sent before `opened`, while `closing` or after `disconnected`.
  No extra `request_redraw()` is added anywhere: a pause decided by `tick` always has the
  waiting frame's redraw request outstanding (that is what made it wait), and it fires when
  KWin draws the window again. An extra request on a window with no callback outstanding would
  be delivered at once and undo the pause.
- `DebugStep::Pause` (`LANTERN_DEBUG_INPUT` step `pause`, no argument; `Debug` prints `Pause`):
  `pauser.force()`, then as a tick's `Pause`. It is the device items' seam for a window whose
  app shows a still screen. A forced pause ends like any other, at the window's next redraw (in
  a visible window: its next resize or exposure) or for a screenshot.

- [ ] **Step 1: Write the failing tests:**
  - `pause.rs`, `Pauser` (times are `t0 + n ms`):
    `visible_window_never_pauses` (frame at 0, redraw at 16 → `tick(600)` is `None`, no
    deadline); `undrawn_frame_pauses_after_hide_after` (`tick(499)` `None`, `deadline() == t0 +
    500 ms`, `tick(500)` `Some(Pause)`, `tick(501)` `None`);
    `later_frames_do_not_restart_the_wait` (frames at 0 and 400 → pauses at 500);
    `no_frame_no_pause`; `redraw_resumes` (paused → `Some(Resume)`, then `None`);
    `a_stall_then_a_redraw_pauses_and_resumes_once` (frame 0, `tick(700)` `Pause`, redraw
    `Resume`, frame 720, redraw 736 `None`, `tick(1500)` `None`);
    `screenshot_holds_the_pause_off_until_released` (paused, `woken()` → `tick(any)` `None`, no
    deadline; `released(t1)` → `tick(t1 + 499)` `None`, `tick(t1 + 500)` `Some(Pause)`);
    `redraw_during_a_held_screenshot_sends_nothing` (held → `redraw()` `None`; a later
    `released` leaves it idle); `woken_when_not_paused_is_ignored`;
    `force_pauses_at_once_and_only_once`.
  - `pause.rs`, `VideoSwitch`:
    `pause_then_resume_send_one_frame_each` (the channel holds exactly `Control::Pause` then
    `Control::Resume`, both `Kind::Control` on stream 7);
    `repeated_calls_send_nothing_more`; `resume_without_pause_sends_nothing`;
    `wire_order_follows_state_under_races` (two threads, 2000 calls each of `pause`/`resume` at
    random: the frames in the channel alternate, starting with `pause`, and `paused()` equals
    "the last frame is `pause`").
  - `shot.rs` (frames built with the module's `frame_with`; A is 64×64, B is 32×32):
    `shot_of_a_paused_window_resumes_and_waits_for_the_next_frame` (frame A, `video.pause(3)`,
    `request(3, 9)` → `out` holds `resume` on stream 3 and no `shot_result` after 200 ms; frame
    B → `shot_result{id: 9}` with `w, h == 32, 32`; the hook saw `[Started, Done]`);
    `shot_of_an_unpaused_window_answers_from_the_latest_frame` (no `resume` in `out`, no hook
    call, the result is A's size);
    `paused_shot_times_out_as_no_picture` (fresh wait 50 ms, no frame → `error` "the video did
    not resume in time", `code` `no_picture`, no `png`; the hook saw `Done`; a later frame and
    request are answered);
    `second_shot_while_waiting_is_busy`;
    `resume_is_sent_before_the_hook_and_the_reply`;
    `paused_shot_logs_ids_and_times_only` (the log lines have `win`, `id`, `ms` and none of the
    frame's bytes, as `shot_logs_no_pixels` checks today).
  - `mod.rs`: `debug_step_pause_parses` (`parse_debug_steps("pause;close")` formats as
    `["Pause", "Close"]`); the existing `reader_routes_shot_to_the_shot_server` and
    `shot_is_answered_only_on_our_stream_after_opened` pass unchanged.
- [ ] **Step 2: Run** `cargo test -p lantern --offline --lib window::`. Expected: compile errors
  (`pause` module missing).
- [ ] **Step 3: Implement** `pause.rs`, the `ShotServer` path and the wiring.
- [ ] **Step 4: Run** the whole host gate: 21 new tests pass; clippy and fmt clean.
- [ ] **Step 5: Commit** `feat(window): a window KWin does not draw for 500 ms pauses its video
  and resumes at the next redraw; a screenshot of a paused window resumes it and answers from
  the first frame after (no_picture after 2 s, never the old picture)`.
- [ ] **Device check (DEFERRED to Task 8's run sheet, items 61–63 and step E5).**

---

### Task 6: The encoder is suspended while paused (built as the evidence table rules)

**Files:**
- Modify: `android/helper/src/dev/lantern/helper/Encoder.java`, `AppDisplay.java`
- Test: `android/helper/test/dev/lantern/helper/EncoderTest.java`

**Interfaces:**
- Consumes: Task 4's `DisplayHandle.setPaused`/`refresh`; the ledger's ruling from Task 2; P13.
- Produces:
  - `Encoder.Suspend` (nested, pure, no Android class, like `Policy`): `boolean set(boolean
    suspend)` (true when the value changed, so the codec must be told) and `boolean
    afterStart()` (true when a codec that was just started must be suspended again).
  - `void Encoder.setSuspended(boolean suspend)`: under the encoder's lock; when
    `Suspend.set` says so and a codec exists and is not closed,
    `setParameters(PARAMETER_KEY_SUSPEND, suspend ? 1 : 0)`; an `IllegalStateException` is
    logged (`encoder: suspend failed: <e>`) and swallowed. `configureAndStart` applies
    `SUSPEND = 1` right after `start()` when `Suspend.afterStart()`.
  - `AppDisplay.setPaused(boolean)`: `synchronized`; a closed display returns;
    `encoder.setSuspended(paused)`; log `pause: win=<N> suspended=<paused>`.
  - `AppDisplay.refresh()` (rows A and D-kept only): `synchronized`; a closed display returns;
    `display.setSurface(null)`, `display.setSurface(encoder.surface())`,
    `encoder.requestSyncFrame()`; log `refresh: win=<N> ms=<M>`.

Under row C (or D before his answer) this task changes no file, and its Step 5 is a ledger
line.

- [ ] **Step 1: Write the failing tests** (`EncoderTest`, registered in its `main`):
  `suspendIsToldOncePerChange` (`set(true)` true, `set(true)` false, `set(false)` true,
  `set(false)` false); `suspendIsReappliedAfterAReconfigure` (`set(true)` → `afterStart()`
  true, twice; `set(false)` → `afterStart()` false); `aNewEncoderIsNotSuspended`
  (`new Suspend().afterStart()` false).
- [ ] **Step 2: Run** the helper build. Expected: `EncoderTest` does not compile
  (`Encoder.Suspend` missing).
- [ ] **Step 3: Implement** per the row the ledger names.
- [ ] **Step 4: Run** the helper build (3 new cases pass) and `cargo test --workspace
  --offline --no-fail-fast` (the embedded helper jar changed; counts unchanged).
- [ ] **Step 5: Commit** `feat(helper): a paused window's encoder input is suspended and stays
  so across a reconfigure; a silent display is re-attached to its surface to draw the current
  screen (spike S11, row <A|B>)`.
- [ ] **Device check (DEFERRED to Task 8's run sheet: item 61 reads `pause: win=… suspended=true`
  and the dropped count).**

---

### Task 7: Device items 61–63

**Files:**
- Modify: `tools/device_test.py` (three methods on `Suite`, appended to `ITEMS`;
  `AGENT_ITEMS` += item 62; the KWin scripts below; `png_rgb`, `changed_share`; the constants;
  the module docstring's item list and count)
- Modify: `tools/test_device_test.py`

**Interfaces:**
- Consumes: Tasks 3–6's status field and fixed log lines; the ledger's `SUSPEND_EXPECTED`; P14.
- Produces, used by Task 8: item names `hidden_window_pauses_video` (61),
  `paused_window_screenshot_is_fresh` (62), `hidden_window_keeps_its_sound` (63); constants
  `PAUSE_SEEN = 5` (s), `RESUME_SEEN = 3` (s), `RESUME_KEY_MS = 1000`, `SUSPEND_DROP_MAX = 30`,
  `SUSPEND_EXPECTED`, `CHANGED_MIN = 0.05`, `SAME_MAX = 0.02`; KWin scripts `RESTORE`
  (`minimized = false`), `TO_OTHER_DESKTOP` (moves the windows to a desktop that is not the
  current one; prints `desktops=1` and does nothing when there is only one), `TO_THIS_DESKTOP`,
  `ADD_DESKTOP` (nested only: `workspace.createDesktop(1, "lantern-test")`); each script
  prints what it did and the windows' state read back afterwards (measured in a private KWin
  6.6.7 on 2026-11-27: `minimized`, `createDesktop` and `currentDesktop`; setting a window's
  `desktops` is not measured, so a move whose read-back shows it did not take is a note, not a
  Fail);
  `video_paused(win) -> bool` (from `status()`); `png_rgb(b64) -> (w, h, bytes)` (standard
  library `zlib`; 8-bit RGB, not interlaced, all five row filters; anything else is a `Fail`);
  `changed_share(a, b, tol=32) -> float` (the share of pixels on an 8-pixel grid whose largest
  channel difference exceeds `tol`; different sizes are a `Fail`).

Every item refuses a locked desktop without `--nested` before touching anything (like item 47),
waits for lanternd to settle before its guard, runs under `--nested` and on the real desktop,
reads the phone's settings baseline as every item does, and puts back whatever it changed on
every path, each cleanup step guarded on its own.

- **61 `hidden_window_pauses_video`** (automatic). His window: `Window(SETTINGS, tag,
  debug_input=<twelve "scroll:0.5,0.6,-3" and "scroll:0.5,0.6,3" steps alternating>)`.
  1. After the first `debug input` line: `kwin_on(SETTINGS, MINIMIZE, …)`. Within `PAUSE_SEEN`:
     `video_paused(win)`; the window log has `video paused`; logcat has `router: paused
     win=<win>`; with `SUSPEND_EXPECTED`, also `pause: win=<win> suspended=true`.
  2. Two more `debug input` lines later (the app drew while hidden): still paused, no `video
     resumed` in the window log.
  3. `RESTORE`. Within `RESUME_SEEN`: not `video_paused(win)`; the window log has `video
     resumed`; logcat has `router: resumed win=<win> dropped=<K> first_key_ms=<M>` with `M <=
     RESUME_KEY_MS`; with `SUSPEND_EXPECTED`, `K <= SUSPEND_DROP_MAX` (else K is a note). Both
     numbers and the seconds of step 1 are printed.
  4. Another desktop: under `--nested`, `ADD_DESKTOP` first. `TO_OTHER_DESKTOP`; `desktops=1` →
     the note "one virtual desktop: not run", else steps 1–3 again with `TO_THIS_DESKTOP` as the
     restore.
  5. The window is closed; within 3 s `lantern status` lists no window of it.
- **62 `paused_window_screenshot_is_fresh`** (automatic; in `AGENT_ITEMS`). `agent_open`
  Settings → `win`; screenshot S0 of the top page. `kwin_on(SETTINGS, MINIMIZE, …)`; one agent
  `scroll` down and one back up (frames while hidden); within `PAUSE_SEEN` `video_paused(win)`.
  Then, as item 45 does, tap the visible `TARGETS` entry and wait for a tree whose texts
  differ. Screenshot S1: answered `ok`; `changed_share(S0, S1) >= CHANGED_MIN`, else Fail "the
  screenshot of the paused window shows the old screen". Within `PAUSE_SEEN` `video_paused(win)`
  again. `press_key back`, wait for the top page's tree; screenshot S2: `changed_share(S0, S2)
  <= SAME_MAX`. `RESTORE`; within `RESUME_SEEN` not paused. Closed through
  `agent_window_steps`.
- **63 `hidden_window_keeps_its_sound`** (automatic; **A**: needs window audio's `AudioRig`,
  `TEST_APP` and `tone_share`). Inside the rig: `Window(TEST_APP, tag, debug_input="pause")`;
  the app plays 1000 Hz for 14 s; within `PAUSE_SEEN` `video_paused(win)` and logcat `router:
  paused win=<win>`; then each of the sink reader's next three full seconds has
  `tone_share(…, 1000) >= 0.9`, and `lantern status` shows that window with `video_paused` true
  and its `audio.sound.state` `on` in the same report. Closed; the rig's own exit checks stand.

- [ ] **Step 1: Write the failing self-tests** (fake-world knobs and in-process fakes as items
  51–54's tests; each negative check gets a knob that makes it fail on its own message):
  `test_items_61_to_63_are_numbered` (positions as the ledger rules; both `len(dt.ITEMS)`
  checks updated); `test_item_62_is_an_agent_item`;
  `test_png_rgb_decodes_every_row_filter` (five hand-built 4×3 PNGs, one per filter type, give
  the same pixels) and `test_png_rgb_refuses_what_it_cannot_read` (palette, 16-bit,
  interlaced); `test_changed_share` (identical → 0.0, inverted → 1.0, different sizes → Fail);
  `test_item_61_fails_when_status_never_says_paused`; `test_item_61_fails_on_a_slow_key_frame`
  (`first_key_ms=1500`); `test_item_61_fails_when_a_suspended_encoder_kept_sending`
  (`dropped=500` with `SUSPEND_EXPECTED`) and `test_item_61_notes_the_drop_count_without_suspend`;
  `test_item_61_skips_the_other_desktop_with_one_desktop` (a note, not a Fail);
  `test_item_62_fails_on_the_old_picture` (S1 equal to S0);
  `test_item_62_fails_when_it_never_pauses_again`;
  `test_item_63_fails_when_the_tone_stops` (a second with share 0.2);
  `test_new_items_refuse_a_locked_desktop_before_touching_anything`;
  `test_cleanup_runs_every_step_when_one_raises` (for each of the three);
  `test_desktop_scripts_filter_by_class_and_guard_one_desktop` (the three scripts are built on
  `FIND`, `TO_OTHER_DESKTOP` holds the one-desktop guard, and no script of this plan sets
  `workspace.currentDesktop`: his view is never switched).
- [ ] **Step 2: Run** `python3 -m unittest tools/test_device_test.py`. Expected: the new tests
  fail (items missing).
- [ ] **Step 3: Implement** the helpers, scripts and items per
  `~/.hermes/skills/software-development/lantern-development/references/device-acceptance.md` §8.
- [ ] **Step 4: Run** the suite's self-tests (compare `Ran N`: 16 new), `py_compile`,
  `--help` (lists 61–63).
- [ ] **Step 5: Commit** `test(device): items 61-63 (a minimised window pauses and resumes with
  a key frame, a paused window's screenshot is current, a paused window keeps its sound)`.
- [ ] **Device check (DEFERRED to Task 8's run sheet).**

---

### Task 8: Docs, `acc.py` and the acceptance run sheet

**Files:**
- Modify: `tools/acc.py`, `tools/test_acc.py` (one subcommand)
- Modify: `docs/protocol.md` (what Tasks 3 and 4 left: the screenshot rule under "Agents
  (MCP)", "Old peers"), `README.md`, `docs/HANDOFF.md`,
  `docs/superpowers/specs/2026-11-27-lantern-encoder-pause-design.md` (status line; "Amendments
  from the build", numbered from 1, with S11's results and the row built),
  `docs/superpowers/specs/2026-11-22-lantern-mcp-design.md` (amendment 33),
  `docs/superpowers/specs/2026-11-18-lantern-roadmap-draft.md` (E: a status line)

**Interfaces:**
- Consumes: everything above; P15.
- Produces: `acc.py video [--wait-paused SECS | --wait-running SECS] [--pkg PKG]`: prints one
  line per open window of `lantern status` (`window <id> <pkg> video=paused|running`), all
  windows or the named package's; with a wait it polls until every listed window is in that
  state (exit 0) or the time is up (exit 1); no window listed is exit 2 with `NO WINDOW`.
  Read-only.

**MCP design amendment 33** (text to add): "A window whose video is paused (KWin is not drawing
it: minimised, on another virtual desktop, the PC locked) answers a screenshot by resuming its
video and encoding the first frame decoded after that; it waits at most 2 s and then answers
`no_picture` ('the video did not resume in time'). It never answers from the frame it held when
it paused. This replaces 'their screenshot is the window's last decoded frame' for paused
windows. Tree reads, taps, typing and keys never needed video and are unchanged."

**README** says in plain words: what pausing does and when; that the app, its sound and agents
keep working; that a restored window shows its last picture for up to about half a second;
that a covered window is not paused; that the encoder slot stays taken; and, under row C, that
the phone keeps encoding.

**HANDOFF:** "Where things stand", "Encoder pause decisions (Sahaj may override)" (the owner
table above with the built outcome), the test counts from the merged gate, "Next", and the run
sheet below as "Encoder pause device acceptance (pending)". The sheet follows the Plan 8b
sheet's rules (its own backup directory `~/lantern-acceptance-pause`, every command through
`python3 tools/acc.py --dir ~/lantern-acceptance-pause …`, the operator's shared-phone gate
before every command on the shared phone, each phone ends as found, phone-shell quoting,
self-contained snippets, nothing of his apps printed).

**The device-acceptance checklist (Xiaomi first, then the Motorola):**

- **E0. Tell Sahaj first, one message:** both test phones on USB and the Motorola unlocked
  (through Lantern's own unlock); every suite run restarts lanternd and closes every Lantern
  window on every phone; nothing is played aloud (item 63 uses a test sink); one step (E5)
  needs him to lock the PC and unlock it about a minute later; no wrong PIN is entered.
- **E1. Gate and records.** The whole gate once on the branch head; who else is on the phones;
  `record-pc`, `record` for each phone.
- **E2. The nested compositor's bus (no phone).** `python3 tools/device_test.py --nested-check`
  → `nested-check: PASS`; `coredumpctl list --since <start>` shows no new
  `xdg-desktop-portal-kde` entry. A FAIL stops every `--nested` use until fixed.
- **E3. Install** (`acc.py run --log install.log -- python3 tools/build.py install`; it restarts
  lanternd).
- **E4. Xiaomi `20e9318`** (lanternd pinned to it as the 8b sheet does): `device_test.py --only
  61 62`, then `--only 63`. Record for item 61: seconds to the pause, `dropped`,
  `first_key_ms`, whether the other-desktop stretch ran.
- **E5. Xiaomi, the locked PC (with him).** `LANTERN_DEBUG_INPUT` with forty alternating scroll
  steps on `lantern open --phone 20e9318 com.android.settings`; `acc.py locked --wait 120`
  while he locks the PC; then `acc.py video --wait-paused 10 --pkg com.android.settings` → exit
  0; `acc.py mcp screenshot` of that window answers `ok` while still locked and `acc.py video
  --wait-paused 10` holds again afterwards; he unlocks; `acc.py video --wait-running 10` →
  exit 0; `acc.py journal` shows `window video paused` and `window video resumed` once each per
  stretch. This step is not Plan 8a's R7 and does not stand in for it.
- **E6. Motorola `ZD222LMDFV`** (the gate; lanternd pinned to it; a logcat recorder started
  first): `--only 61 62`, then `--only 63`. Same records.
- **E7. His eyes, one minute (optional observation, not a gate):** a window playing a video,
  minimised for ten seconds and restored: the picture is current at once and the sound never
  stopped.
- **E8. Restore:** unpin, `restore-flags`, compare the records; each phone as E1 found it; no
  test app left, no probe package, `lantern status` as before.
- **E9.** Results into HANDOFF in a separate docs commit; then the merge.

- [ ] **Step 1: Write the failing tests** (`test_acc.py`, fake `lantern`):
  `test_video_lists_each_window` (two windows, one with `video_paused` → the two lines);
  `test_video_wait_paused_times_out` (exit 1 after the wait); `test_video_wait_running_passes`;
  `test_video_without_a_window_is_exit_2`; `test_video_pkg_filters`;
  `test_journal_keeps_the_video_lines` (`acc.py journal`'s reduction keeps lanternd's `window
  video paused` and `window video resumed` lines with their `win`);
  `test_every_command_of_the_pause_sheet_parses_and_uses_its_own_directory` (modelled on the 8b
  sheet's test of the same name).
- [ ] **Step 2: Run** `python3 -m unittest tools/test_acc.py -k video`. Expected: fail.
- [ ] **Step 3: Implement** `acc.py video` and the journal lines; write the docs. Every statement about behaviour is
  checked against the merged code (the fixed log lines by `grep` in `host/lantern/src` and
  `android/helper/src`).
- [ ] **Step 4: Run** the whole gate (`full-gate.sh`), fill the counts in HANDOFF from it.
- [ ] **Step 5: Commit** `docs: encoder pause (protocol, README, HANDOFF with its decisions and
  run sheet E0-E9, design amendments from the build, MCP design amendment 33); acc.py video`.
- [ ] **Device acceptance** with Sahaj per E0–E9; results in a separate docs commit; then the
  merge.
