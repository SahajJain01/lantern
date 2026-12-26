# Lantern MCP Server, Part C: The Locked PC (Plan 8c) Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

> **Standing instruction for execution:** device steps are DEFERRED to one acceptance run with
> Sahaj at the end (Task 6's run sheet). Implementers write and run every host test, the helper
> and companion builds (needed before `cargo test` in a fresh worktree) and the suite's
> self-tests, and write each task's `device_test.py` items. They run no `build.py install`, no
> `device_test.py`, no `adb` (the one exception is the fingerprint check's read-only `adb
> devices`) and nothing against a phone, the real lanternd, the real session bus or KDE Wallet.
> They report each device step as DEFERRED, never as done.

## Gate: read Plan 8a's acceptance step R7 before building anything

Plan 8a opens an agent's app the same way whatever the PC's screen lock, and its run-sheet step
R7 records what happens on a locked PC. This plan was written before R7 ran. The controller
reads R7's record in `docs/HANDOFF.md` and takes one row:

| R7's record | What is built |
|---|---|
| Not run yet | Nothing. Run R7 first. |
| Every part passed: on the locked PC `open_app`, `read_tree`, `screenshot` and `tap` answered `ok`, and after he unlocked the window was on his desktop and answered a click | **Task 6 only, cut down:** the README and HANDOFF say that agents work on a locked PC through ordinary windows, the design gets the amendment "agent-held windows were not needed and are not built", and the outline's 8c section is closed. Tasks 1–5 are not built. |
| Reproduced locked-PC failure (a timed-out open, failed screenshot, or a window that never showed or responded after unlock) | Write R7’s exact failure into the ledger. **Tasks 1–6** are the held-window path; build only what the evidence calls for. Before testing `held` or other 8c-only features, repeat the original R7 operations to show the same failure on 8a and a pass on 8c. An inconclusive run or unrelated failure requires a fresh R7, not a decision to build. |

**Goal:** While Sahaj's PC is locked, an agent can open an app, read its tree, take a screenshot
and act in it. He sees nothing new on his lock screen. When he unlocks, every app the agent
opened is a normal Lantern window on his desktop, the same app instance, not taking his keyboard
focus.

**Architecture:**
- **lanternd knows the PC's screen lock** (`pclock`): `org.freedesktop.ScreenSaver` `GetActive`
  and `ActiveChanged` on its own session-bus connection, published as a `watch` value. An
  unknown state counts as unlocked, which is today's behaviour.
- **Agent-held windows.** While the PC is locked, an agent's open does not spawn `lantern open`.
  The hub starts a *holder*: a task inside lanternd that is a window client in every respect
  the hub cares about (its own client id and frame queue, the same `open` first frame) but has
  no window. Everything 8a and 8b built (ids, pending table, tree, input, clipboard, close,
  session end) works on it unchanged.
- **Screenshots of a held window** are made on demand: the holder asks the helper for a sync
  frame (new window-stream message `keyframe`), decodes that one frame in software with the
  stream's latest codec config, and answers 8a's `shot` in 8a's shape.
- **Takeover.** An `open` from a real `lantern open` for an app whose window is held takes the
  running stream over (same window id, same phone display, same app task). lanternd spawns those
  windows itself when the PC is unlocked.

**Tech Stack:** Rust (tokio, zbus 5 as already used, the window's libavcodec decoder and PNG
encoder; no new crate), Java (helper: one message), Python 3 (`tools/device_test.py`,
`tools/acc.py`). Protocol stays v1: one new message type and one optional host-only field.

**Spec:** `docs/superpowers/specs/2026-11-22-lantern-mcp-design.md`, section "Locked PC" with
amendment 7 ("Amendments from planning" wins over the text above it) and "Spike S9 result"
("Late-joining decoder"). Also `docs/superpowers/plans/2026-11-23-lantern-mcp-outline.md` ("Plan
8c"), Plans 8a and 8b (`2026-11-23-lantern-mcp-a.md`, `2026-11-25-lantern-mcp-b.md`: this plan
builds on their Interfaces blocks), `docs/protocol.md` ("Window IPC", 8a's "Agents (MCP)") and
`docs/spikes/RESULTS.md` "S9" row 7.

**Out of scope:** converting a window that was already open when the PC locked (it keeps its
process; see Decision 8); pausing a held window's encoder; anything on the lock screen itself;
every Non-goal of the design.

## What this plan assumes about Plans 8a and 8b (check before Task 1)

Neither was finished when this plan was written. **Before Task 1 the controller checks each line
against the final code and records every difference in the ledger as a ruling.**

| # | Assumed | Used by |
|---|---|---|
| A1 | 8a: `Client { out, kind: ClientKind { Pending, Window(u32), Agent }, reader, writer }`; client ids start at 1; `ClientEvent::{Frame(cid, Frame), Gone(cid)}` on the hub's own `events_tx` | Tasks 3, 4 |
| A2 | 8a: an agent's open is one spawn request per `serial|pkg:user` pushed to `AgentState.opens`, taken by the run loop with `Hub::take_agent_opens` and run through `Parts.opener` with no token; pending `Wait::Open` entries are bound at `Claim::New` and answered at the window's first `opened` | Tasks 3, 4 |
| A3 | 8a: `Screenshot { win }` sends `shot{id: rid}` to the window's client with `send_to_client` and takes `shot_result` only from that window's own client on its own stream; codes `no_picture`, `busy`, `too_large`, `encode_failed` | Task 3 |
| A4 | 8a: `window::shot::shot_png(&Nv12Frame, cap) -> Result<(Vec<u8>, u32), ShotError>`, `ShotError::{TooLarge, Encode(String)}`, `MAX_SHOT_PNG`, `ShotPng` | Task 3 |
| A5 | 8a: `AgentState.sizes: HashMap<u32, (u32, u32)>` kept from `opened`/`resized`; `AgentWindow { win, serial, pkg, user, label, w, h, opened }`; `agent_input::video_size` | Tasks 3–5 |
| A6 | 8a: every agent action goes through one lookup of its window and phone before the pause check | Task 4 |
| A7 | 8b: `open_notification` asks for a window through the same spawn request as `open_app` (`Wait::Open { …, notif }`) | Task 3 |
| A8 | 8a: `tests/agent.rs` (or `tests/common/agent_fixture.rs`) has `FakeAgent`, `FakeHelper`, `start_daemon_parts`, `open_window`, the recording fake `Opener`; `tools/device_test.py` has `McpClient`, item 45's "Battery, else Storage" rule and item 48's active-window script; `tools/acc.py mcp` | Tasks 3–6 |

## Decisions made in this plan (Sahaj may override)

1. **A held window is an in-process window client.** The design says "lanternd holds stream N".
   Making the holder a client like any other means the hub's routing, single-instance rule,
   release, session end and 8a's screenshot relay need no second code path.
2. **Screenshots decode one frame, in software, on demand** (design: "decodes that stream on
   demand"). The holder keeps the stream's latest config packet and throws every other video
   packet away; for a screenshot it asks for a sync frame and decodes config + that frame with
   the software decoder (no VA-API in the daemon: nothing depends on a GPU context while the
   session is locked). Cost: about 0.1 s per screenshot (S9: the sync frame comes in under 100
   ms), and a held window still streams video over USB like an open one.
3. **A new helper message `keyframe`** (window stream) asks for a sync frame. Today only `focus`
   does that, and `focus` also moves the phone's focus and keyboard.
4. **No attach mode in `lantern open`.** The design has lanternd start the window "in a new
   attach mode". Instead any ordinary `open` that meets a held window takes it over. So his own
   click on the app's launcher entry after unlocking gets the window (today's rule would answer
   "already open" and show nothing), and lanternd's own spawn at the unlock is the same command
   as every other open.
5. **Takeover happens only while the PC is unlocked.** An `open` that meets a held window while
   the PC reads locked is refused (`error`, the window exits 1) and the window stays held.
6. **Held windows are shown at the unlock, without focus:** on `ActiveChanged(false)` lanternd
   spawns `lantern open --phone S [--user N] -- pkg` for each, with no activation token. A held
   window the hub meets later while the PC is unlocked (a spawn that failed) is asked for again,
   at most every `SHOW_RETRY = 20 s`: on an agent's `open_app` that reuses it, on any agent
   action in it, and on a notification click for it.
7. **A held window is the remembered size of that app** (`windows.json`, else 1280×800) at scale
   1; the real window resizes the phone display to its own size and scale when it takes over.
8. **Windows already open when the PC locks stay as they are.** Their screenshot is their own
   reader thread's last decoded frame (8a). The design says to check in acceptance whether such
   a window keeps decoding; item 55 does. If it does not, that is a fix in the window, planned
   then.
9. **An open that the phone's own lock blocks is not queued for a reopen when it was held.**
   Plan 4a reopens a blocked app after the unlock by spawning `lantern open`; for a held window
   that would start a window process on the locked PC. The agent gets `locked` as in 8a and
   opens the app again.
10. **`list_windows` says `held: true`** for a held window, so an agent or harness can tell that
    the app has no window yet. Omitted when false.
11. **A test seam for the PC's lock:** with `LANTERN_TEST_PC_LOCK=<file>` in lanternd's
    environment (logged once as a warning) the lock state is read from that file every 200 ms
    (`1` = locked) and the session bus is not asked. The automatic device item uses it; the
    manual item uses his real lock screen. The suite never leaves it set.
12. **Device items 54–55** (Task 5) and the run sheet "Plan 8c device acceptance" (Task 6).

## Global Constraints

- Phones: Xiaomi 11T Pro `20e9318` (swipe, Android 17), Motorola edge 50 pro `ZD222LMDFV` (PIN,
  Android 16, Intune work profile user 10). No root.
- **Protocol stays v1.** One new type, `keyframe` (window stream N, lanternd → helper, also
  forwarded from a window client), and one optional host-only field, `AgentWindow.held`, omitted
  when false. Every existing golden keeps its bytes; the one new golden is
  `control_keyframe.bin`. Test: Task 1's golden cases, Task 3 `list_windows_without_held_keeps_
  its_bytes`.
- **Host facts** (2026-11-25, this PC): `org.freedesktop.ScreenSaver` is owned by `kwin_wayland`
  and answers at `/org/freedesktop/ScreenSaver` (and `/ScreenSaver`) with `GetActive() -> b` and
  the signal `ActiveChanged(b)`; `GetActive` read `true` while logind's `LockedHint` was `yes`.
  zbus 5.19 is in the lock file. `host/lantern/tests/fixtures/settings.h265` (config, then an
  IDR first) is the decode fixture.
- **Anti-goals, each a rule with the test that catches its breach:**
  - Nothing new on the lock screen: while the PC reads locked, an agent's open starts no
    process and shows no notification. Tests: Task 3 `hold_spawns_nothing` (the fake opener saw
    nothing; no `Notify` on the private bus).
  - No app stays hidden once the PC is unlocked: every held window is asked for at the unlock
    edge and again whenever the hub meets it unlocked. Tests: Task 4
    `unlock_edge_spawns_every_held_window`, `held_window_met_while_unlocked_is_shown`,
    `show_is_retried_after_20_s_not_before`.
  - An agent-opened window takes no keyboard focus: the takeover spawn carries no activation
    token. Test: Task 4 `unlock_spawn_has_no_token`; device item 54.
  - An action lands only in the window, display and phone the agent named: a held window's
    input, tree and close go to its own stream on its own phone's helper, as for any window.
    Test: Task 3 `held_window_serves_tree_input_and_close`.
  - The takeover never relaunches or moves the app: no `open` and no `close` reach the helper
    for it. Test: Task 4 `takeover_sends_no_open_and_no_close`.
  - No phone setting is changed: `keyframe` only asks the encoder for a sync frame. Test: helper
    `keyframe_requests_a_sync_frame_without_focusing`.
  - Unknown lock state is unlocked: no bus, no service, a slow or failing `GetActive`, a service
    that went away. Tests: Task 2 `unknown_counts_as_unlocked` (each case).
- **Privacy:** no pixel, PNG byte or base64 of a screenshot in any log line, error string or
  `Debug` output: sizes only. A decode or encode failure is reported by step and libavcodec
  error code only. The holder logs `held: shot win=… w=… h=… scale=… bytes=… ms=…`. Test: Task 3
  `held_shot_logs_no_pixels`.
- **Bounded waits:** the holder never falls behind its queue (it drops video it does not need
  and decodes on `spawn_blocking`, one screenshot at a time per window); a sync frame that does
  not come within `KEY_WAIT = 2 s` answers `no_picture`; every `pclock` bus call has a 5 s
  limit and never auto-starts a service. No hub handler awaits anything new. Tests: Task 3
  `holder_keeps_draining_while_it_decodes`, `no_sync_frame_is_no_picture`; Task 2
  `get_active_never_auto_starts`, `slow_get_active_is_unknown`.
- **Request ids:** unchanged from 8a. A held window's `shot_result` echoes the `shot`'s `rid`
  and comes from the holder's client id on the window's own stream, so 8a's check holds.
- **Host test isolation (binding, every task).** Paste
  `~/.hermes/skills/software-development/lantern-development/references/host-test-isolation.md`
  into `implementer-common.md`, with 8a's additions. `pclock` tests use `tests/common`'s private
  `dbus-daemon` and a fake `org.freedesktop.ScreenSaver` on it, never the session bus. In-process
  daemons never resolve the real state directory: the held geometry is injected (Task 3). Tests
  that pass by timing are a defect: wait on an observed frame or state with a deadline.
- **Test seams never outlive a run:** `LANTERN_TEST_PC_LOCK` joins the device suite's seam set
  (a value found set is a leftover, removed in the preflight and said so; SIGTERM and SIGHUP
  unwind like Ctrl-C).
- **Fingerprint check (every implementer, every fix round)** as in Plan 8a's Global Constraints.
- **The repo is public:** no installed app's name, no screen text except Settings' top page.
- Commits: one per task (fix rounds add their own), the message given in the task, `git -c
  user.name='Sahaj Jain' -c user.email='jainsahaj@gmail.com' commit`, named paths only.

## Review Focus

1. **He unlocks while an agent's open is half-way** (the holder sent `open`, the phone has not
   answered `opened`): his window takes over, gets the `opened` when it comes, and the agent's
   call is still answered `Opened`. Pinned by Task 4 `takeover_before_opened`.
2. **He locks again before a spawned window connects:** the takeover is refused, the app stays
   held and working, and the next unlock asks again at once. Pinned by Task 4
   `takeover_while_locked_is_refused_and_retried`.
3. **A screenshot right after the app rotated or was resized** (a new codec config): the holder
   decodes with the latest config, never the first one. Pinned by Task 3
   `shot_uses_the_latest_config`.
4. **He clicks the app's launcher entry after unlocking, before or instead of lanternd's own
   spawn:** his window takes the held app over (with his click's focus); he never gets "already
   open" with nothing on screen, and no second window appears. Pinned by Task 4
   `launcher_open_takes_over_a_held_window`, `second_open_after_takeover_focuses_as_today`.
5. **Ten held windows at the unlock:** ten spawns, each once, none with a token. Pinned by Task
   4 `unlock_edge_spawns_every_held_window`.
6. **The screen-saver service restarts or is not there** (a KWin restart, another desktop): the
   state falls back to unlocked and follows the new owner; a signal from any other bus name is
   ignored. Pinned by Task 2 `owner_change_is_followed`, `signal_from_another_sender_is_ignored`.

---

## File Structure

```
host/proto/src/lib.rs, host/proto/tests/golden.rs, host/proto/golden/control_keyframe.bin (NEW),
  android/helper/src/dev/lantern/helper/{Msg,Router}.java, test/…/{RouterTest,ProtoTest}.java,
  host/lantern/src/daemon/ipc.rs (forwarding)                                                        T1
host/lantern/src/pclock.rs (NEW), src/lib.rs, src/daemon/mod.rs, tests/pclock.rs (NEW),
  tests/common/mod.rs (fake ScreenSaver)                                                             T2
host/lantern/src/daemon/held.rs (NEW), daemon/{ipc.rs,ipc_agents.rs,mod.rs},
  src/window/{mod.rs,shot.rs,decode.rs}, host/proto/src/agent.rs (`held`), tests/agent.rs            T3
host/lantern/src/daemon/{ipc.rs,ipc_agents.rs,mod.rs}, tests/agent.rs                                T4
host/lantern/src/mcp/tools.rs, tools/device_test.py (items 54-55), tools/test_device_test.py         T5
docs/protocol.md, README.md, docs/HANDOFF.md, the design doc, the outline, tools/acc.py,
  tools/test_acc.py                                                                                  T6
```

Test commands: as Plan 8b's. **Baseline:** before Task 1 the controller runs all of them at
8b's final head and writes the counts into the ledger.

---

### Task 1: The `keyframe` message

**Files:**
- Modify: `host/proto/src/lib.rs` (`Control::Keyframe`), `host/proto/tests/golden.rs`; Create
  `host/proto/golden/control_keyframe.bin`
- Modify: `android/helper/src/dev/lantern/helper/Msg.java` (`TYPES` += `keyframe`),
  `Router.java`; `host/lantern/src/daemon/ipc.rs` (`client_frame_for_helper`)
- Test: `RouterTest.java`, `ProtoTest.java`, unit tests in `ipc.rs`

**Interfaces:**
- Consumes: `DisplayHandle.requestKeyframe()`, `Router.live(win, what)`.
- Produces:
  - `Control::Keyframe` (unit variant, wire `{"t":"keyframe"}`), documented: window stream N
    only; lanternd → helper; a window client may send it on its own stream and lanternd forwards
    it; the helper answers with nothing but the stream's next video packet being a sync frame.
  - Helper: `keyframe` on a live window's stream calls `handle.requestKeyframe()` and nothing
    else (no `injector.focus`); an unknown or closing window is logged and ignored; a throwing
    handle is logged; `keyframe` on stream 0 is a protocol error by the existing default arm.
  - `client_frame_for_helper`: `Control::Keyframe => Some(frame)`.

Golden: `control_keyframe.bin` (stream 3, `{"t":"keyframe"}`).

- [ ] **Step 1: Failing tests.**
  - proto: the golden case; `keyframe_roundtrip`.
  - `RouterTest`: `keyframe_requests_a_sync_frame_without_focusing` (the fake handle's
    `requestKeyframe` count is 1, the fake injector's `focus` count 0);
    `keyframe_for_an_unknown_window_is_ignored`; `keyframe_on_stream_0_is_a_protocol_error`.
  - `ProtoTest`: `goldenKeyframeMatchesRust`.
  - `ipc.rs` unit: `keyframe_from_a_window_is_forwarded` (`client_frame_for_helper` returns the
    frame unchanged).
- [ ] **Step 2: Run** `cargo test --offline -p lantern-proto` and `python3 tools/build.py
  helper`; the new tests fail.
- [ ] **Step 3: Implement**; write the golden once with `LANTERN_WRITE_GOLDEN=1`, then check `git
  status --porcelain host/proto/golden` shows exactly the one new file.
- [ ] **Step 4: Run** `python3 tools/build.py all`, the workspace and the lints; all pass.
- [ ] **Step 5: Commit** `feat(proto, helper): keyframe asks a window's encoder for a sync frame
  without moving the phone's focus (v1, new type only)`.

---

### Task 2: lanternd knows the PC's screen lock (`pclock`)

**Files:**
- Create: `host/lantern/src/pclock.rs` (`pub mod pclock;` in `lib.rs`),
  `host/lantern/tests/pclock.rs`
- Modify: `host/lantern/tests/common/mod.rs` (a fake `org.freedesktop.ScreenSaver`),
  `host/lantern/src/daemon/mod.rs` (`Parts.pc_locked`, `run()` wiring)

**Interfaces:**
- Consumes: `zbus::{Connection, MatchRule, MessageStream}` as `notices.rs` uses them;
  `zbus::message::Flags::NoAutoStart` as `secrets.rs` does; `tests/common::Bus`.
- Produces (`crate::pclock`):
  - `pub const SERVICE: &str = "org.freedesktop.ScreenSaver"`, `PATH: &str =
    "/org/freedesktop/ScreenSaver"`, `CALL_LIMIT: Duration = 5 s`, `SEAM: &str =
    "LANTERN_TEST_PC_LOCK"`, `SEAM_POLL: Duration = 200 ms`.
  - `pub enum Source { Bus(Connection), File(PathBuf) }`.
  - `pub async fn run(source: Source, out: watch::Sender<bool>, limit: Duration)` (runs until
    `out` has no receiver; `true` = locked).
  - `pub async fn spawn() -> Option<(JoinHandle<()>, watch::Receiver<bool>)>`: with `SEAM` set
    to a path, `Source::File` (one warning: "test seam LANTERN_TEST_PC_LOCK: the PC's lock is
    read from a file"); else its own `Connection::session()` (5 s to connect; without a bus
    `None`, one info line).
  - `fn get_active(conn: &Connection) -> zbus::Result<zbus::Message>` (the `GetActive` call
    message, built with `NoAutoStart`), so a unit test can read its flags.
  - `Parts.pc_locked: Option<watch::Receiver<bool>>` (`None`: always unlocked).
  - `tests/common`: `Bus::serve_screensaver(&self, active: Arc<AtomicBool>) -> Connection` (owns
    `SERVICE`, serves `GetActive` at `PATH` and at `/ScreenSaver`, counts calls) and `pub async
    fn emit_active(conn: &Connection, active: bool)`.

Bus rules:
1. Subscribe first (signal `ActiveChanged` of interface `SERVICE`, sender `SERVICE`; and
   `NameOwnerChanged` for `SERVICE`), then call `GetActive` (limit, `NoAutoStart`).
2. The value published is the last one learnt from the service's current owner: the reply to
   `GetActive`, or an `ActiveChanged(b)` whose sender is that owner's unique name (taken from
   a bounded `GetNameOwner` call and updated by `NameOwnerChanged`). Accept the reply
   only for that owner. If ownership changes while a query is pending, discard the stale
   reply and query the new owner. Signals from any other sender are ignored.
3. `GetActive` failing, timing out or finding no owner publishes `false` and logs one line per
   change of reason: `pc lock: unknown (<reason>); counted as unlocked`.
4. `NameOwnerChanged`: owner gone → `false`; a new owner → `GetActive` again.
5. Each change of the published value logs `pc lock: locked` or `pc lock: unlocked`.

File rules: every `SEAM_POLL`, the file's first byte `b'1'` → `true`; anything else, an empty or
missing file → `false`.

- [ ] **Step 1: Failing tests** (`tests/pclock.rs`, private bus; unit test in `pclock.rs`):
  - `starts_with_the_services_answer` (fake says active → `true`; inactive → `false`).
  - `follows_active_changed` (false → emit true → `true` → emit false → `false`).
  - `unknown_counts_as_unlocked`: no service on the bus; a service whose `GetActive` returns an
    error; the service dropped from the bus while it said active (→ `false`).
  - `slow_get_active_is_unknown`: a fake that never replies, limit 200 ms → `false`, and a later
    `ActiveChanged(true)` from it is still followed once its owner is known (the next
    `GetActive` after `NameOwnerChanged`, or this signal's sender matching the name's owner).
  - `owner_change_is_followed`: the fake is dropped and served again from a new connection
    saying active → `true`.
  - `signal_from_another_sender_is_ignored`: a second connection emits `ActiveChanged(true)`
    with the same path and interface → the value stays `false`.
  - `both_paths_emitting_is_harmless` (the fake emits on `PATH` and `/ScreenSaver`).
  - `get_active_never_auto_starts` (unit): `get_active`'s message flags contain `NoAutoStart`.
  - `file_seam_is_read` : `Source::File` on a scratch file: absent → `false`; `1` → `true`
    within 1 s; `0` → `false`.
  - `run_ends_when_the_receiver_is_dropped`.
- [ ] **Step 2: Run** `cargo test --offline -p lantern --test pclock`; they fail.
- [ ] **Step 3: Implement.** `run()` in `daemon/mod.rs` calls `pclock::spawn().await` beside the
  other prompts and passes the receiver as `Parts.pc_locked`. Wait for the initial bounded
  read (or explicit unknown fallback) before accepting agent opens, rather than publishing
  a provisional unlocked value while a known lock is being read. The task ends when its
  receiver is dropped.
- [ ] **Step 4: Run** the new tests 3 times, the workspace and the lints; fingerprint clean
  (`ps -eo args | grep '[d]bus-daemon --nofork'` empty afterwards).
- [ ] **Step 5: Commit** `feat(daemon): lanternd reads the PC's screen lock (ScreenSaver
  GetActive and ActiveChanged, own connection, unknown = unlocked, a file seam for tests)`.

---

### Task 3: Agent-held windows: open without a window, and their screenshots

**Files:**
- Create: `host/lantern/src/daemon/held.rs` (`mod held;` in `daemon/mod.rs`)
- Modify: `daemon/ipc.rs`, `daemon/ipc_agents.rs` (hold instead of spawn, the held table, the
  blocked-open rule), `daemon/mod.rs` (`Hub::set_pc_lock`, `Hub::set_held_geometry` wiring),
  `window/mod.rs` (`held_geometry`), `window/decode.rs` (`Decoder::finish`), `window/shot.rs`
  (`held_png`), `host/proto/src/agent.rs` (`AgentWindow.held`)
- Test: `host/lantern/tests/agent.rs`, unit tests in `held.rs`, `shot.rs`, `decode.rs`

**Interfaces:**
- Consumes: Tasks 1–2; A1–A5, A7, A8; `window::decode::{Decoder, Backend}`,
  `lantern_proto::VideoPacket`, `window::geometry::display_request`.
- Produces:
  - `AgentWindow.held: bool` (`#[serde(default, skip_serializing_if = "is_false")]`).
  - `window::decode::Decoder::finish(&mut self) -> Result<Vec<Nv12Frame>>`: drains the decoder
    (a null packet, then every frame it still holds).
  - `window::shot::held_png(codec: &str, config: &[u8], key: &VideoPacket, cap: usize) ->
    Result<(Vec<u8>, u32, u32, u32), ShotError>`: a fresh `Decoder::with_backend(codec,
    Backend::Software)`, `push` the config as a config packet, `push` the key packet, `finish`;
    the last frame goes through `shot_png`; returns `(png, w, h, scale)` with `w, h` the frame's
    size. No frame → `ShotError::Encode("no picture decoded")`.
  - `window::held_geometry(pkg: &str, user: u32, serial: &str) -> (u32, u32, u32)`: the
    `windows.json` size for that app's size key (as `window::run` computes it for `--phone`),
    else `DEFAULT_LOGICAL`, through `display_request(logical, 1.0)`. Reads a file: called only
    off the run loop.
  - `Hub::set_pc_lock(&mut self, rx: watch::Receiver<bool>)`, `fn pc_locked(&self) -> bool`
    (`false` without one); `Hub::set_held_geometry(&mut self, f: HeldGeometry)` with `pub type
    HeldGeometry = Arc<dyn Fn(&str, u32, &str) -> (u32, u32, u32) + Send + Sync>` (default: a
    constant `(1280, 800, 160)`; `run()` sets `window::held_geometry`).
  - In `ipc_agents.rs`: `held: HashMap<u32, Held>` with `struct Held { cid: u64, opened:
    Option<Control>, config: Option<Frame>, shown_at: Option<Instant> }`; `holders: HashSet<u64>`
    (holder clients whose `open` is not claimed yet); `fn want_window(&mut self, serial, pkg,
    user)` (the one place an agent's window is asked for: `hold` while `pc_locked()`, else the
    A2 spawn request); `fn hold(&mut self, serial, pkg, user)`.
  - `daemon::held`: `pub const KEY_WAIT: Duration = 2 s`; `pub struct HeldOpen { pub serial:
    String, pub pkg: String, pub user: u32 }`; `pub async fn run(cid: u64, open: HeldOpen,
    frames: mpsc::Receiver<Frame>, events: mpsc::Sender<ClientEvent>, geometry: HeldGeometry,
    key_wait: Duration, cap: usize)`.

The hub:
- **`want_window`** replaces the direct push to `opens` in `open_app` (A2) and `open_notification`
  (A7), under the same one-request-per-key rule.
- **`hold`:** a new client id; a `mpsc::channel(CLIENT_QUEUE)`; `tokio::spawn(held::run(…))`;
  the `Client` entry gets the queue's sender, kind `Pending`, and the task's abort handle as
  both `reader` and `writer`; the id joins `holders`. Log (info) `agent window held (PC locked)
  serial=… pkg=… user=… cid=…`.
- **`on_open`, `Claim::New(win)` by a client in `holders`:** it moves to `held[win]`. A holder
  whose open meets `Claim::Existing` gets the usual `focus` and is finished (it ends).
- **`on_helper`, a frame for a held window, before it is queued to the holder:** an `opened`
  is kept in `Held.opened`; a video packet with the config flag is kept in `Held.config` (the
  latest wins).
- **The phone's lock blocks a held open** (`on_helper`'s error-while-locked arm): the error is
  still rewritten to `PHONE_LOCKED`, but `blocked_open` is not called for a held window
  (Decision 9).
- **`release(win)`** also removes `held[win]`; **`drop_client(cid)`** also removes the id from
  `holders`.
- **`list_windows`** sets `held` for every window in `held`.

The holder (`held::run`), on its own task:
1. `geometry` runs on `spawn_blocking`; then it sends `ClientEvent::Frame(cid, open)` with
   `Control::Open { pkg, user, w, h, dpi, activation_token: None, phone: Some(serial) }` on
   stream 0.
2. It reads its queue until it closes (the hub finished or replaced it), then ends without
   sending anything. For each frame:
   - `opened` on stream N: remembers N and the codec.
   - A video packet: with the config flag, kept as the latest config; a key packet while a
     screenshot waits for one is taken for it; every other packet is dropped.
   - `shot{id}`: before `opened` → `shot_result{id, w: 0, h: 0, code: "no_picture", error: "no
     picture yet"}`; while another screenshot is in flight → `code: "busy"`; else it sends
     `keyframe` on stream N (`ClientEvent::Frame`) and waits for a key packet.
   - Everything else is ignored.
3. A waiting screenshot: no key packet within `key_wait` → `no_picture` "the phone sent no
   picture in time". With one: `spawn_blocking(held_png(codec, config, key, cap))`, while the
   loop goes on draining; then `shot_result{id, w, h, scale, png}` (base64 as 8a's window does),
   or `code: "too_large"` / `code: "encode_failed"` with the error's text. One info line per
   screenshot (sizes and time only).

- [ ] **Step 1: Failing tests.**
  - Unit (`decode.rs`, `shot.rs`): `finish_returns_what_the_decoder_held` and
    `one_key_packet_decodes_to_a_picture`: from `tests/fixtures/settings.h265`, the config
    packet and the first key packet only (split as `tests/decode.rs` `packets` does; move that
    function to `tests/common` or copy it into the unit test module) → `held_png` gives a PNG
    whose IHDR says 1280×800, scale 1; with `cap` 100 → `TooLarge`; a key packet of garbage →
    `Encode` naming the step, not the bytes.
  - Unit (`held.rs`, the holder alone with channels, a fixed geometry and the fixture):
    `first_frame_is_open_with_the_phone` (pkg, user, the geometry, `phone`, no token);
    `shot_before_opened_is_no_picture`; `shot_asks_for_a_keyframe_then_answers` (after `opened`
    and the config packet: `shot{5}` → the holder emits `keyframe` on its stream; the test feeds
    the key packet → one `shot_result{5}` with a decodable PNG); `no_sync_frame_is_no_picture`
    (key wait 200 ms); `second_shot_while_one_runs_is_busy`; `shot_uses_the_latest_config`
    (a stale config first, then the fixture's: the screenshot decodes);
    `holder_keeps_draining_while_it_decodes` (300 non-key packets sent while a screenshot is in
    flight are all taken from the queue; the queue never fills); `holder_ends_when_its_queue_
    closes` (and sends nothing after); `held_shot_logs_no_pixels`.
  - `tests/agent.rs` (a daemon with `Parts.pc_locked` from a test-held `watch::Sender<bool>`):
    - `hold_spawns_nothing`: locked, `OpenApp` → the fake opener saw nothing; the helper gets
      `open` (no `activation_token`, no `phone`) on a new stream; on its `opened` the agent gets
      `Opened { reused: false }`; `ListWindows` shows it `held: true`, `opened: true`.
    - `unlocked_open_spawns_as_in_8a`: the same with the PC unlocked → the fake opener is called
      and no holder exists; with `Parts.pc_locked` `None` → the same.
    - `held_window_serves_tree_input_and_close`: `ReadTree`, `Tap`, `Type` and `CloseWindow` on
      the held window reach the helper on its stream exactly as for a window; `closed` from the
      helper releases it (`ListWindows` is empty) and answers `Closed`.
    - `held_window_screenshot`: `Screenshot` → the helper gets `keyframe` on that stream; the
      fake sends the fixture's config (earlier) and key packet → `Shot` with a PNG of the video
      size.
    - `second_open_reuses_a_held_window`: `OpenApp` again → `Opened { reused: true }` at once,
      no second holder, no spawn (the PC is still locked).
    - `open_notification_holds_too` (8b): locked, `OpenNotif` for an app with no window → a
      holder, then `notif_open` on its `opened`.
    - `held_open_blocked_by_the_phones_lock_is_not_reopened`: the helper answers the held
      `open` with `locked{open}`, `error`, `closed` → the agent gets `locked`; a later
      `unlocked` from the helper sends no `LockEvent::Reopen` for that app.
    - `session_end_ends_held_windows`: the helper dies → `ListWindows` is empty, the pending
      calls are answered `session_ended`.
    - `list_windows_without_held_keeps_its_bytes`: an `agent_reply` listing an ordinary window
      has no `held` key.
- [ ] **Step 2: Run** them; they fail.
- [ ] **Step 3: Implement** per the interfaces.
- [ ] **Step 4: Run** the lib and agent tests 3 times, the workspace (8a's and 8b's tests
  unchanged and passing) and the lints; fingerprint clean.
- [ ] **Step 5: Commit** `feat(daemon): while the PC is locked an agent's app is held without a
  window (an in-process client), with screenshots decoded on demand from a requested sync
  frame`.

---

### Task 4: The takeover, and showing held windows when the PC is unlocked

**Files:**
- Modify: `host/lantern/src/daemon/ipc.rs`, `daemon/ipc_agents.rs`, `daemon/mod.rs` (the
  `pc_locked` arm in `drive`)
- Test: `host/lantern/tests/agent.rs`

**Interfaces:**
- Consumes: Task 3's `held`, `Held`, `pc_locked`; A2, A5, A6; `Hub::notif_click`.
- Produces:
  - `pub const SHOW_RETRY: Duration = 20 s` (a field of `AgentLimits`, so tests pass less).
  - `pub const HELD_LOCKED: &str = "the PC is locked; Lantern keeps this app without a window
    until it is unlocked"`.
  - `Hub::pc_unlocked(&mut self)` (the run loop calls it on the unlock edge): `show_held` for
    every held window.
  - `fn show_held(&mut self, win: u32)`: nothing while `pc_locked()`, or when `shown_at` is less
    than `show_retry` ago; else pushes that window's `(serial, pkg, user)` to `opens` and sets
    `shown_at`.
  - `wait_key: HashSet<u32>` in `AgentState`: windows just taken over whose client gets no
    video until the next key packet.

**Takeover** (`on_open`, `Claim::Existing(win)` with `held[win]` present, checked before today's
"already open; focusing"):
- `pc_locked()` → the new client gets `error{HELD_LOCKED}` on stream 0 and is finished; the
  window stays held; `shown_at` is cleared (the next unlock asks again at once).
- Else, in this order: `held[win]` is removed; the holder's `Client` entry is removed and killed
  (its task is aborted; no `close` goes to the helper); the new client becomes the window's
  owner (`ClientKind::Window(win)`, `windows[win]`); if `Held.opened` was kept, the client gets
  `opened` on stream `win` built from it with `w, h` = `sizes[win]` and `moved: false`, then the
  kept config packet, `win` joins `wait_key`, and the helper gets `keyframe` on stream `win` and
  then, when the open's `(w, h)` differ from `sizes[win]`, `resize{w, h, dpi}` from the open. If
  `opened` was not kept yet, nothing is sent now: the helper's `opened` reaches the new owner
  when it comes. Log (info) `held window taken over win=… cid=…`.
- `on_helper`, a video packet for a window in `wait_key`: dropped unless it has the config or
  the key flag; a key packet removes the window from `wait_key` and is forwarded.
- Pending screenshots sent to the old holder are answered once with `no_picture` ("window
  is attaching; retry screenshot"); late replies from that client are ignored. Tree and
  input remain bound to the same window id and helper stream.
- `release(win)` also clears `wait_key`.

**Showing:**
- `drive` gets one arm: `pc_locked.changed()` (only while `Parts.pc_locked` is `Some`); when the
  new value is `false`, `hub.pc_unlocked()`; the A2 drain of `take_agent_opens` through the
  opener (no token) runs after this arm as it does after `next_event`. A closed channel sets
  the receiver to `None`.
- `show_held(win)` is also called: where `open_app` and `open_notification` reuse a held window
  (they still answer at once), in A6's lookup for every agent action in a held window, and in
  `notif_click` when the notification's app window is held (the click's `focus` goes to the
  holder, which ignores it; `notif_open` is sent as today).
- A spawn request for a held window has no pending entry; with no `Parts.opener` it is dropped.

- [ ] **Step 1: Failing tests** (`tests/agent.rs`; each held window is made as in Task 3, then
  the test flips the `watch` to unlocked unless it says otherwise):
  - `unlock_edge_spawns_every_held_window`: ten held apps → the fake opener saw each `(serial,
    pkg, user, None)` exactly once; flipping to locked and unlocked again within `show_retry`
    adds nothing.
  - `unlock_spawn_has_no_token`: every recorded token is `None`.
  - `takeover_hands_the_stream_to_the_window`: the test plays the spawned window (`open` with
    `phone`, 1280×800, the held size) → it receives `opened` on the held window's stream with
    the held display, task, codec, label and size, then the config packet; the helper gets
    `keyframe` on that stream; `ListWindows` shows the same id, `held` false.
  - `takeover_sends_no_open_and_no_close`: across that test the helper received no second
    `open` and no `close`.
  - `takeover_resizes_to_the_windows_size`: the window's open says 1000×700 dpi 240 → the
    helper gets `keyframe`, then `resize{1000, 700, 240}`.
  - `no_video_before_the_key_packet`: after the takeover the helper sends three non-key packets,
    then a key packet, then one more → the window client receives the config (from the hub),
    the key packet and the one after it, not the first three.
  - `shot_in_flight_when_holder_is_replaced`: the holder is waiting for a sync frame when
    takeover happens; the pending request returns `no_picture` once, and a fresh screenshot
    reaches the real window.
  - `after_takeover_the_window_answers_shots`: `Screenshot` now sends `shot` to the new client;
    the old holder answers nothing (its task is gone: the test's helper sees no `keyframe` for
    it).
  - `takeover_before_opened`: unlocked before the helper answered the held `open` → the window
    takes over and gets nothing yet; the helper's `opened` then reaches the window, and the
    agent's pending `OpenApp` is answered `Opened { reused: false }`.
  - `takeover_while_locked_is_refused_and_retried`: unlock (a spawn is recorded), lock, then the
    window's `open` arrives → `error` `HELD_LOCKED` and EOF, `ListWindows` still `held: true`,
    a `Tap` still reaches the helper; unlocking again records a second spawn at once (not after
    `show_retry`).
  - `launcher_open_takes_over_a_held_window`: with the PC unlocked and no spawn played, a
    window `open` carrying an activation token for the held app takes it over (it is not
    answered `focus` and closed).
  - `second_open_after_takeover_focuses_as_today`: another `open` for that app now gets `focus`
    on the window's stream and is closed; the owner gets `focus{token}`.
  - `held_window_met_while_unlocked_is_shown`: unlocked, the spawn never connects; after
    `show_retry` (a test value) an `OpenApp` reusing it, a `Tap` in it, and a `NotifClick` for
    its app each record one more spawn request, none before `show_retry` has passed
    (`show_is_retried_after_20_s_not_before`).
  - `no_opener_drops_show_requests`: a daemon without `Parts.opener` → unlocking changes
    nothing and answers nothing.
  - `agent_gone_keeps_the_held_window`: the agent that opened it disconnects → the window stays
    held and is shown at the unlock (it is an app on his phone, like any window an agent left
    open).
- [ ] **Step 2: Run** them; they fail.
- [ ] **Step 3: Implement** per the interfaces.
- [ ] **Step 4: Run** the agent tests 3 times, the workspace (`tests/ipc.rs` unchanged and
  passing: an ordinary second open still focuses) and the lints; fingerprint clean.
- [ ] **Step 5: Commit** `feat(daemon): a window's open takes a held app over (same id, display
  and task, no relaunch), and lanternd shows held apps when the PC is unlocked, without focus`.

---

### Task 5: `held` in `lantern mcp`, and device items 54–55

**Files:**
- Modify: `host/lantern/src/mcp/tools.rs` (rendering and the `list_windows`/`open_app`
  descriptions), `tools/device_test.py` (items 54–55, the seam), `tools/test_device_test.py`

**Interfaces:**
- Consumes: Tasks 2–4; A8.
- Produces: `list_windows` renders `"held": true` for a held window (key absent otherwise); its
  description and `open_app`'s gain: "While the user's PC is locked an app opens without a
  window (`held`); it works the same and its window appears when the PC is unlocked."
  `tools/device_test.py`: `PC_LOCK_SEAM = "LANTERN_TEST_PC_LOCK"` in the suite's seam set, and a
  context manager `pc_lock_seam()` (over `manager_env`) yielding a `set(locked: bool)` function
  that writes the scratch file.

- [ ] **Step 1: Failing tests.**
  - Unit (`mcp::tools`): `render_windows_marks_held`, `render_windows_omits_held_when_false`.
  - `tools/test_device_test.py`: `test_items_54_55_registered` (55 in `MANUAL` with `STEPS`;
    both refuse `--nested`; 54 refuses a locked desktop; 55 is not in the locked-desktop
    warning's "will fail" list, since it locks the desktop itself); `test_pc_lock_seam_never_
    outlives_a_run` (a leftover value is removed in the preflight and said so; the seam is unset
    on an exception, SIGTERM and SIGHUP; the file is deleted); `test_item_54_refusals` and
    `test_item_55_refusals` (each guard below fails its test when removed);
    `test_item_55_early_unlock_fails_fast` (an unlock seen before the locked phase ended raises
    the suite's `Abort`, not a wait to the deadline); `test_agent_items_8c_leave_nothing`
    (windows closed, test screen disabled, seam removed, each step guarded, inside
    `cleanup_block`).
- [ ] **Step 2: Run** them; they fail.
- [ ] **Step 3: Implement** the rendering, then the items (through `McpClient`, on `SERIAL`):
  - **54 `agent_held_window` (automatic; the real desktop, unlocked: refuses `--nested` and a
    locked desktop; refuses when Settings already has a Lantern window).** Inside
    `pc_lock_seam()` (lanternd restarted with the seam, `wait_ready`):
    1. `set(True)`; `open_app` Settings → a window id W; `list_windows` shows W `held: true`;
       KWin lists no Lantern Settings window, and no `lantern open` process for Settings exists
       (argument vectors read from `/proc`, compared, never printed).
    2. `read_tree` → at least 50 elements; `screenshot` → a PNG whose header size is the
       window's video size; `tap` the element `Battery` (else `Storage`; fail, touching nothing,
       when neither is there); wait (10 s) for a tree whose texts differ; `screenshot` again →
       its bytes differ from the first; `press_key back`.
    3. The active window's class is read; `set(False)`; within 15 s KWin lists one Lantern
       Settings window; `list_windows` shows W (the same id) without `held`; the phone's Lantern
       display ids are the set step 1 saw (no relaunch); the active window's class is unchanged;
       `screenshot` and a `tap` still answer `ok`.
    Cleanup: `close_window` W (or the KWin close script if the MCP call fails), then the seam's
    exit (lanternd restarted without it, `wait_ready`).
  - **55 `agent_on_locked_pc` (manual; the real desktop: refuses `--nested`, without
    `--manual`, a desktop already locked, a phone that reads locked).** Test screen enabled
    (once the companion is ready on the current link). Steps:
    1. `open_app` Settings → W1, an ordinary window (KWin lists it); `screenshot` → S0.
    2. `>>> Lock the PC now (Meta+L) and leave it locked for at least 90 s.` Wait
       (`MANUAL_WAIT`) for `desktop_locked()`.
    3. Locked phase (it ends within 60 s of the lock; an unlock seen before it ends aborts the
       item with "unlocked too early"): `tap` Battery/Storage in W1, wait for a changed tree,
       `screenshot` of W1 → its bytes differ from S0 (a window open before the lock keeps
       decoding, Decision 8); `open_app` the companion → W2, `list_windows` shows it `held:
       true`; `read_tree` of W2 has an editable element; `tap` it; `type_text` `lantern agent
       55`; logcat `LanternTest` `text=lantern agent 55` within 10 s; `screenshot` of W2 → a PNG
       of its video size.
    4. Wait (`MANUAL_WAIT`) for the desktop to be unlocked (he does it by himself after the 90
       s; nothing can be printed to him while it is locked). Within 15 s KWin lists a Lantern
       window of the companion; `list_windows` shows W2 without `held`; `screenshot` of W2 still
       answers.
    `STEPS`: when item 55 prints `>>> Lock the PC now`, press Meta+L; keep it locked for at
    least 90 s, then unlock as usual; the phone's screen and two Lantern windows change
    meanwhile; nothing is typed into his apps. Cleanup: `close_window` W1 and W2, disable the
    test screen.
- [ ] **Step 4: Run** the unit tests, the workspace, the lints, the suite self-tests and
  syntax; fingerprint clean.
- [ ] **Step 5: Commit** `feat(mcp, device): list_windows marks held windows; device items 54-55
  (a held window through the lock seam, and his real lock screen)`.
- [ ] **Device check (DEFERRED to Task 6's run sheet).**

---

### Task 6: Docs, `acc.py` and the acceptance run sheet

**Files:**
- Modify: `docs/protocol.md`, `README.md`, `docs/HANDOFF.md`,
  `docs/superpowers/specs/2026-11-22-lantern-mcp-design.md`,
  `docs/superpowers/plans/2026-11-23-lantern-mcp-outline.md`, `tools/device_test.py` (module
  docstring only: 55 items), `tools/acc.py`, `tools/test_acc.py`

- [ ] **Step 1: Docs.**
  - `protocol.md`: the control-message table (`keyframe`); "Window IPC" (held windows: who
    owns the stream, the takeover and what the new owner is sent, takeover refused while the PC
    is locked, no video before a key packet); "Agents (MCP)" (`held`, the open rule while the PC
    is locked, screenshots of a held window and their `no_picture` cases); a short "PC screen
    lock" paragraph (`GetActive`, `ActiveChanged`, unknown = unlocked, the test seam); "Golden
    vectors".
  - The design doc, appended to "Amendments from planning": 17 a held window is an in-process
    client, and an ordinary `open` takes it over (no attach mode); 18 screenshots decode one
    requested sync frame in software (`keyframe`); 19 a takeover only while the PC is unlocked;
    held windows are asked for at the unlock and whenever met unlocked, at most every 20 s; 20
    a held open blocked by the phone's lock is not reopened; 21 windows open before the lock
    are left as they are.
  - `README.md` ("AI agents (MCP)"), in plain words: with the PC locked an agent can still open
    and use apps; nothing shows on the lock screen; when he unlocks, each app the agent opened
    appears as a window without taking his keyboard; a locked PC does not stop an agent from
    asking for the phone to be unlocked with the saved PIN (the Plan 7 rule about a locked PC
    applies); costs: a screenshot of such an app takes about 0.1 s longer, and the phone keeps
    streaming it over USB.
  - `HANDOFF.md`: "Where things stand", "Plan 8c decisions" (1–12), "Still unverified" (below),
    Known minor issues, "Next". The outline's 8c section gets one line: built, or closed by R7
    (the gate's second row).
- [ ] **Step 2: `tools/acc.py mcp list_windows`** also prints `held=<n>`; self-test with the
  fake `lantern` (a held and an ordinary window → `windows=2 held=1`).
- [ ] **Step 3: Write the run sheet** into HANDOFF as "Plan 8c device acceptance (pending)",
  following `references/device-acceptance.md` §9 (paste its rules into this task's dispatch and
  its reviewer's named risks). When: after Plan 8b's sheet and its restore. Every step starts
  with `acc.py attached <serial>`. Steps:
  - C0: what it costs. No PIN is asked. He locks the PC once for 90 s (item 55). Two Lantern
    windows open and close; one appears by itself when he unlocks. Item 54 restarts lanternd
    twice (the seam on, then off), which reconnects his phones as any restart does.
  - C1: install, record step 1 as the earlier sheets do; `acc.py env` shows no `LANTERN_TEST_`
    variable.
  - C2 (Xiaomi, desktop unlocked): `device_test.py --only 54`.
  - C3 (Xiaomi, with him): `device_test.py --manual --only 55`. On a failure in its locked
    phase, compare with R7's recorded failure (the gate's third row) before anything else.
  - C4: `acc.py env` shows no `LANTERN_TEST_` variable; `acc.py mcp list_windows` prints
    `windows=<as step 1> held=0`.
  - C5: restore: each phone's per-phone choice as step 1 recorded it, the test screen off, no
    Lantern window he didn't have.
- [ ] **Step 4:** run the host tests, `python3 tools/build.py all`, both suite self-tests and
  syntax; all pass, fingerprint clean.
- [ ] **Step 5: Commit** `docs: Plan 8c (protocol, README, design amendments 17-21, HANDOFF
  decisions and the Plan 8c acceptance run sheet); acc.py mcp counts held windows`.
- [ ] **Steps 6+ (acceptance, with Sahaj, after the final review):** run the sheet; record the
  results in HANDOFF in a separate docs commit.

**Still unverified until the run** (Task 6 writes these into HANDOFF): what R7 found (this plan
was written before it); that the helper's sync frame arrives within `KEY_WAIT` on the Motorola
(S9 measured the Xiaomi only); that a window spawned right at the unlock comes up while Plasma
is still leaving the lock screen (item 55 step 4; if it does not, `show_held` runs again on the
next agent action, 20 s later at the earliest); that KWin gives a token-less window no focus
right after an unlock (8a item 48 checks the same rule on an unlocked desktop).
