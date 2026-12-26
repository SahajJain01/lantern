# Lantern MCP Server, Part A: Phones, Apps, Element Tree, Screenshot and Input (Plan 8a) Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

> **Standing instruction for execution:** device steps are DEFERRED to one acceptance run with
> Sahaj at the end (Task 7's run sheet). Implementers write and run every host test, the helper
> and companion builds (needed before `cargo test` in a fresh worktree) and the suite's
> self-tests, and write each task's `device_test.py` items. They run no `build.py install`, no
> `device_test.py`, no `adb` (the one exception is the fingerprint check's read-only `adb
> devices`) and nothing against a phone, the real lanternd, the real session bus or KDE Wallet.
> They report each device step as DEFERRED, never as done.

**Goal:** An AI agent on Sahaj's PC runs `lantern mcp` (a local MCP server over stdio) and,
through lanternd, lists his phones, apps and Lantern windows, connects or disconnects a phone,
opens an app in its normal KDE window (reusing an open one, never taking his keyboard focus),
closes a window, reads the window's element tree (helper UiAutomation), takes its screenshot (the
window's last decoded frame, PNG), and taps, long-presses, swipes, scrolls, presses keys and types
text in that window only. His own input in any window of a phone pauses agent actions on that
phone for 3 s; reads keep working.

**Architecture:**
- **`lantern mcp` (new, `host/lantern/src/mcp/`):** a JSON-RPC 2.0 server on stdin/stdout (MCP
  2025-06-18, tools only), hand-written on `serde_json`. It holds one long-lived *agent
  connection* to lanternd's socket (first frame `{"t":"agent"}`), numbers every request it sends
  there and matches replies by that number. It keeps the latest tree snapshot per window, so
  element ids resolve to points (and go stale) without lanternd keeping per-agent state.
- **lanternd (`daemon/ipc.rs` + `daemon/ipc_agents.rs` + `daemon/agent_input.rs`):** a third
  host-only client kind beside windows and `status`/`daemon`. Every request it forwards to a
  helper (`ui_tree`) or a window (`shot`) gets lanternd's own request number; a pending table with
  deadlines answers each agent request exactly once (result, error, time limit, or the end of the
  session, window or agent it waits on). Input is injected as Input frames on the window's own
  stream, as if the window sent them. lanternd derives "Sahaj is using this phone" from the input
  frames his windows already send through it.
- **Helper (`UiTree`, `DeviceUiSource`):** attaches a UiAutomation (flag
  `FLAG_DONT_SUPPRESS_ACCESSIBILITY_SERVICES` only, its own `HandlerThread`) on the first
  `ui_tree`, reads the windows of that window's display only, and detaches 2 s after the last
  request, at session end and (by the system) on helper death.
- **Window (`window/shot.rs`):** keeps the last decoded frame on its reader thread and answers a
  host-only `shot{id}` with a PNG made by libavcodec's PNG encoder (already linked).

**Tech Stack:** Rust (tokio, serde_json, ffmpeg-sys-next's avcodec for PNG; no new crate), Java
(helper, `app_process`, hidden `UiAutomation` API by reflection as in spike S9), Python 3
(`tools/device_test.py`, `tools/acc.py`, `unittest`). Protocol stays v1: new message types only.

**Spec:** `docs/superpowers/specs/2026-11-22-lantern-mcp-design.md`. Binding, with this
precedence inside it: "Spike S9 result", "Settled after the builder check" and "Locked PC" win
over the sections above them. This plan is the first of three (outline:
`docs/superpowers/plans/2026-11-23-lantern-mcp-outline.md`). Also read `docs/protocol.md`
("Window IPC", "Lock rules", "Text, clipboard, catalogue rules"), `docs/spikes/RESULTS.md` "S9",
and `~/.hermes/skills/software-development/lantern-development/references/phone-platform.md`
"Reading an app's element tree".

**Out of scope (Plans 8b/8c, see the outline):** the unlock tool and `locked.reason "agent"`,
clipboard read/write, notification list/open, lanternd knowing the PC's screen lock,
agent-held windows and lanternd-side decoding. Also every Non-goal of the design.

**Known minor issues folded in** (HANDOFF "Known minor issues", in code this plan rewrites):
- Window: "the `LANTERN_DEBUG_INPUT` step log prints the typed test text" (`window/mod.rs`
  `run_debug_step` logs `?step`): Task 3 logs the step's kind and text length only.

Not folded: decoding on the reader thread (kept: the screenshot relies on it), the helper's
per-event mouse/touch classification and `Input.states` (agent gestures use one touch pointer id
throughout), Plan 5 Task 5's stray-UP minor (`Input.java`, unchanged), "any open error while
locked is rewritten" (`ipc.rs`, unchanged behaviour; an agent open sees the same `phone locked`).

## Decisions made in this plan (Sahaj may override)

1. **Three plans.** 8a (this) is everything an agent needs with the PC unlocked; 8b adds the
   unlock tool, clipboard and notifications on top of 8a's request/pending machinery; 8c (locked
   PC) is written only if 8a's acceptance step R7 shows an agent-opened window does not come up or
   decode on a locked PC (see Decision 12 and the outline).
2. **Tool names** (snake_case): `list_phones`, `connect_phone`, `disconnect_phone`, `list_apps`,
   `open_app`, `close_window`, `list_windows`, `read_tree`, `screenshot`, `tap`, `long_press`,
   `swipe`, `scroll`, `press_key`, `type_text`. Phones are named by serial, windows by lanternd's
   window id (unique for lanternd's run, never reused).
3. **Coordinates** are whole window pixels (`i32`): the phone display's pixels, the same space
   as the tree's bounds (`getBoundsInScreen`, S9 #5) and the screenshot. lanternd converts a point
   to the input path's normalized form by the captured video size (`align16` down of the display
   size, protocol.md "Details"); a point outside the captured part is refused (`outside`).
   Integers also keep `Control` `Eq` (it derives `PartialEq, Eq`; an `f32` field would break that).
4. **Element ids** are `"<snapshot>:<node>"`. `lantern mcp` numbers every tree it returns
   (one counter per process) and keeps only the latest snapshot per window. An id from an older
   snapshot fails `stale_tree` in `lantern mcp`; an id from the latest snapshot is sent as its
   bounds' centre (clipped to the captured video rect `video_size(w, h)`, not the display: a node
   in the uncaptured bottom or right strip would otherwise always fail `outside`) with the
   snapshot's size, and lanternd fails
   `stale_tree` when the window's current size differs ("resized since the tree was read").
   Plain points carry no snapshot and get no stale check; every action's result carries the
   window's current size. Snapshots are numbered from 1 in each `lantern mcp` process.
   **Window ids after a lanternd restart (verifier):** lanternd's window ids restart from 1 with
   each run (`Hub::new` makes a fresh `Registry`), so an id an agent learnt before a restart can
   name another app or phone afterwards. `lantern mcp` keeps the set of window ids lanternd
   returned on the current connection (`list_windows`, `list_phones`, `open_app`); after a
   reconnect the set and every snapshot are cleared, and a call naming an id not in the set fails
   `no_window` "lanternd restarted or this window was not listed; list windows again".
   Residual race (accepted): a resize applied by the helper after lanternd's size check but
   before the tap is injected scales the tap to the new size; it still lands in the same window.
5. **Tree cap:** at most `MAX_UI_NODES = 2000` nodes, each `text`/`desc` cut to `MAX_UI_TEXT =
   1024` UTF-8 bytes on a character boundary, the node list's JSON at most `MAX_UI_TREE = 3 MiB`;
   past any cap the walk stops and the result says `truncated`. A password field's text is never
   read (`isPassword()`: flag `p`, no `text`). *(Verifier: 3 MiB, not 4 MiB. The node list travels
   as a JSON string inside `ui_tree_result`, so every `"`, `\` and (Android's org.json) `/` in it
   is escaped again: the frame can be twice the list's size. 2 × 4 MiB plus the envelope passes
   `MAX_PAYLOAD` (8 MiB): Java's `Proto.write` then refuses the frame and the agent waits for its
   time limit. At 3 MiB the frame stays ≤ 6 MiB plus the envelope; lanternd's `agent_reply`
   re-encodes the nodes with one escape level, so it stays near the list's own size.)*
   **Walk budget (verifier):** the helper stops walking after `WALK_LIMIT_MS = 3000` (checked
   before each node is fetched) and says `truncated`. Each node fetch is a binder call into the
   app, which Android lets wait up to 5 s for a busy app's UI thread, so without a budget one read
   of a janky app holds the helper's UI thread and the UiAutomation connection for minutes.
6. **Idle detach 2 s** (spike S9 ruling), counted from the end of the last tree read.
7. **Sahaj's input is derived, not reported.** The design has the window send `user_input`;
   lanternd already forwards every input frame a window sends (`ipc.rs` `on_client`), so it marks
   the phone "in use" from those frames itself: pointer down, up, move and cancel, scroll, key,
   and `ime`; a hover move (pointer action 3) does not count. No new window message, and no race
   between the input and its report.
8. **What the pause covers.** Actions (`open_app`, `close_window`, `disconnect_phone`, `tap`,
   `long_press`, `swipe`, `scroll`, `press_key`, `type_text`) on a phone are refused with
   `user_active` until `USER_PAUSE = 3 s` after his last input in any window of that phone, with
   `retry_ms`. Reads (`list_*`, `read_tree`, `screenshot`) and `connect_phone` always run. A
   gesture already running when his input arrives is ended with a pointer cancel and the same
   error. *(Verifier: the hub itself stops the gesture and queues its cancel to the helper before
   it forwards his frame, in the same `on_client` call; see Task 5. A cancel left to the action
   task arrives after his first event, and the helper's per-display `Input.states` then mixes his
   pointer with the agent's half-finished one.)*
9. **Keys that act on the whole phone are refused** (`refused_key`): the design's "any keycode"
   meets its own anti-goal (nothing on display 0, no system UI, no setting changed). Refused:
   HOME 3, CALL 5, ENDCALL 6, VOLUME_UP 24, VOLUME_DOWN 25, POWER 26, CAMERA 27, HEADSETHOOK 79,
   FOCUS 80, NOTIFICATION 83, SEARCH 84, MEDIA_* 85–90 and 126–130, MUTE 91, SYSRQ 120,
   VOLUME_MUTE 164, SETTINGS 176, APP_SWITCH 187, ASSIST 219, BRIGHTNESS_DOWN 220,
   BRIGHTNESS_UP 221, MEDIA_AUDIO_TRACK 222, SLEEP 223, WAKEUP 224, VOICE_ASSIST 231, SOFT_SLEEP
   276, SYSTEM_NAVIGATION_* 280–283, ALL_APPS 284, and anything outside 1..=316; *(verifier, from
   the SDK's `KeyEvent` table, keys of the same kinds the list missed:)* EXPLORER 64, ENVELOPE 65,
   MANNER_MODE 205 (ringer mode, a setting), CONTACTS 207, CALENDAR 208, MUSIC 209, CALCULATOR
   210 (each starts another app), MEDIA_SKIP/STEP_* 272–275 (the phone's media session, whatever
   app owns it), RECENT_APPS 312 (like APP_SWITCH). HOME is refused
   because a Lantern display has no home (`AppDisplay.java:34` never sets
   `SHOULD_SHOW_SYSTEM_DECORATIONS`) and where Android sends it is unverified; Sahaj can ask for
   it back after acceptance (run sheet R9 records the question).
10. **Typing.** `type_text` sends one `ime commit` (≤ `MAX_IME_TEXT`) on the window's stream. If
    the phone's last focused Lantern window is not this one, lanternd first sends `focus` for it
    and waits `IME_SETTLE = 300 ms` (the Lantern IME is recreated per display and drops text
    typed for another display). *(Verifier: "last focused" is the window of the last event
    lanternd forwarded or injected on that phone that moves the phone's focus, with its time:
    every `focus` (his window's, the agent's, the restore of Decision 11) and every pointer down
    (his or the agent's; a touch moves Android's top-focused display). When that window is this
    one but less than `IME_SETTLE` ago, the commit waits out the rest. Tracking `focus` alone
    misses an agent tap: after a tap in A with no PC-focused window on that phone, a `type_text`
    in an earlier-focused window C would be committed at once while the keyboard is on A, and
    dropped.)* Refused with
    `keyboard_unavailable` when the session's companion state is not `ready` or says "keyboard off
    in Lantern settings", and with `locked` while that phone's lock stretch is open (its keyboard
    may be on the keyguard).
11. **His window keeps the phone's focus.** After every agent action on window A of a phone whose
    PC-focused Lantern window (`Hub.focused`) is another window B of the same phone, lanternd
    sends `focus` for B to the helper, so his next typing in B is not dropped by the IME.
    *(Verifier: after a `type_text` the restore waits `IME_SETTLE` after the commit first: the
    commit travels helper → companion → keyboard asynchronously, and a `focus` right behind it can
    recreate the keyboard for B before A's text lands. The helper's `focus` is
    `setFocusedTask(B's task)` plus a keyframe request, `Input.focus`/`Router.focus`.)*
12. **Locked PC is deferred, with evidence.** HANDOFF "Plan 2 acceptance" (lines 1690–1698)
    records that on a locked desktop `lantern open` still got `opened` and a display (items 2–3
    passed; only the frames were missing), and the window's reader thread decodes independently
    of drawing (`window/mod.rs` `reader`). So an agent-opened window on a locked PC probably
    exists, decodes and answers `shot` already. 8a opens apps the same way whatever the screen
    lock; run sheet R7 checks it and decides whether 8c is needed. *(Verifier: the passage itself
    says only that items 1–3, 7 and 9–11 passed on the locked desktop and that 4, 6, 12, 13 failed
    for lack of frames, "no configure acks, debug steps never start". What items 2–3 passed is
    read from their code (`tools/device_test.py` `open_settings_creates_one_display`: `opened`,
    exactly one Lantern display with that id, the process alive and KWin listing one window;
    `second_open_focuses`). So the design's "a new window never finishes coming up" overstates
    HANDOFF: the window came up and was listed; what was missing is frames and configure acks.
    Until R7 has run, an agent's `open_app` on a locked PC gets either `Opened` (the likely case)
    or `timeout` after 20 s with no reason given: never a hang.)*
13. **PNG through libavcodec.** The window links libavcodec for decoding; this PC's libavcodec
    (`libavcodec.so.62`, the one `/usr/bin/ffmpeg` uses) lists the `png` encoder, so the
    screenshot uses `AV_CODEC_ID_PNG` on an RGB24 frame converted with the shader's own matrix
    (`render::colour_params`). No new crate. Fallback if a build machine's libavcodec lacks it:
    `png = "0.18"`, proven offline on 2026-11-23 (`cargo check --offline -p lantern` in scratch,
    56 s; it adds adler2 2.0.1, crc32fast 1.5.3, fdeflate 0.3.7, flate2 1.1.10, miniz_oxide 0.8.9
    and 0.9.1, png 0.18.1, simd-adler32 0.3.10, zlib-rs 0.6.8; no existing lock entry changed).
    *(Verifier, 2026-11-23, offline scratch crate with this workspace's `Cargo.lock` and the same
    `ffmpeg-sys-next = { version = "9", default-features = false, features = ["avcodec"] }`
    (9.0.1): `avcodec_find_encoder(AV_CODEC_ID_PNG)`, `avcodec_alloc_context3`, `time_base`,
    `avcodec_open2`, `av_frame_alloc`, `av_frame_get_buffer`, `avcodec_send_frame` (frame, then
    null), `avcodec_receive_packet` until `AVERROR(EAGAIN)`/`AVERROR_EOF`, `av_packet_unref`/
    `_free`, `av_frame_free`, `avcodec_free_context` all exist and link; a 64×48 RGB24 gradient
    encodes to a PNG (signature, IHDR 64×48, depth 8, colour type 2) and decodes back with
    `AV_CODEC_ID_PNG` to `AV_PIX_FMT_RGB24` byte-identical. Release build, this PC: 1920×1072
    noise 203 ms / 6.2 MB (over 5 MiB, so it is halved), gradient 44 ms / 8.6 KB.)*
14. **Screenshot cap:** PNG at most `MAX_SHOT_PNG = 5 MiB` (base64 stays under `MAX_PAYLOAD`).
    Over it, the window halves the picture (2×2 average) and tries again, at most twice; the
    result carries `scale` (1, 2 or 4); still over → `too_large`.
15. **Apps come from the session's catalogue in memory.** The hub keeps each live link's
    `app` messages (pkg, user, label, work), replaced by a matching full sync like the menu
    catalogue; `list_apps` reports `synced` (a matching `apps_end` arrived). No disk read on the
    run loop.
16. **`open_app`** spawns `lantern open --phone S [--user N] -- pkg` through the run loop's
    `Opener` with no activation token (the connect-and-open path, `daemon/mod.rs` `opener`), and
    answers when that window's `opened` arrives (`OPEN_LIMIT = 20 s`). An app already open on that
    phone (registry key `serial|pkg:user`) is reused with nothing sent to its window. `user`
    defaults to 0; when the synced catalogue has the package only for other users, the error
    names them. *(Verifier: a package the catalogue does not list at all is opened anyway and the
    helper's own error answers, as a window's `open --phone` is today (`on_open`: "the window
    chose a live phone: it goes there whatever the catalogue says"). The catalogue lists launcher
    apps only, so refusing absent packages would refuse the companion's test screen (item 46) and
    any app without a launcher entry. One spawn per key: a second `OpenApp` for a key with a
    spawn already pending joins it (no second `lantern open`, which would meet `Claim::Existing`
    and send `focus` to the first window, making it ask for attention), and the window's
    `Claim::New` binds every pending `Open { win: None }` of that key, not only the oldest.
    Residual (accepted): if Sahaj opens the same app by hand while the agent's spawn is on its
    way, the spawn meets his window and sends it a token-less `focus`, which only asks for
    attention.)*
17. **Limits** (each a `pub const`, tests pass smaller ones through `AgentLimits`):
    `TREE_LIMIT = 10 s` (lanternd waits for `ui_tree_result`), `SHOT_LIMIT = 5 s`, `OPEN_LIMIT =
    20 s`, `CLOSE_LIMIT = 5 s`, `MAX_AGENTS = 16` connections, `MAX_INFLIGHT = 8` pending
    requests per connection, helper `UI_QUEUE = 4` waiting tree reads; gestures: long press
    default 2000 ms *(verifier: not 600 ms: Android's "touch & hold delay" can be set to 1000 or
    1500 ms (`secure long_press_timeout`), and a 600 ms press there is a tap on the element the
    agent meant to long-press)*, swipe default 300 ms, both `10..=5000 ms`, one move every 16 ms;
    *(verifier: one read is connect ≤ 29 ms + first read ≈ 250 ms (S9, 138 nodes) + the walk,
    capped by `WALK_LIMIT_MS` 3 s, + at most one binder call still waiting (≤ 5 s): ≤ ≈ 8.3 s,
    inside `TREE_LIMIT`. A read queued behind others can legitimately take longer; lanternd then
    answers `timeout` and drops the late reply by id. The helper drops a waiting read that has
    waited longer than `TREE_LIMIT` without reading it, answering `code:"busy"`, so a queue
    lanternd gave up on does not keep the connection attached;)* `lantern mcp`
    waits for lanternd at most the call's lanternd limit plus `MCP_MARGIN = 5 s`; its stdin line
    is at most `MAX_MCP_LINE = 1 MiB`.
18. **Agent pointer = one touch.** Taps, presses and swipes are pointer events with id 1 and no
    buttons (`SOURCE_TOUCHSCREEN` in the helper's `Input.Policy`), pressure 1.0; scroll is the
    existing scroll event at the point.
19. **The design's "in Cleanup"** is met by the system: Cleanup is a separate `setsid` process
    (`Cleanup.java:18–27`) and cannot hold or drop the helper's UiAutomation; the registration
    dies with the helper process (S9: `accessibility_enabled` back to 0 about 155 ms after
    `kill -9`). The helper detaches itself at session end.

## Global Constraints

- Phones: Xiaomi 11T Pro `20e9318` (swipe, Android 17), Motorola edge 50 pro `ZD222LMDFV` (PIN,
  Android 16, Intune work profile user 10). No root.
- **Protocol stays v1: new message types only.** Every existing golden keeps its bytes (`git
  diff --stat host/proto/golden` shows only new files). New types: host-only `agent`,
  `agent_call`, `agent_reply` (lantern mcp ↔ lanternd, stream 0), `shot`, `shot_result` (lanternd
  ↔ window, the window's stream); helper `ui_tree` (lanternd → helper) and `ui_tree_result`
  (helper → lanternd), stream 0 only. Host-only frames never reach a helper; test
  `host_only_agent_frames_never_reach_a_helper` (Task 5). The helper jar and `lantern open` ship
  inside the same `lantern`, and `build.py install` restarts lanternd, which ends every helper
  and window: an old helper would end its session on the unknown `ui_tree` (`Router.control`
  throws), an old window would log and ignore `shot` (lanternd answers `timeout`), an old
  lanternd answers `agent` with "first frame must be open on stream 0", which `lantern mcp`
  reports as "lanternd is older than this lantern; restart it".
- **Anti-goals, each a rule with the test that catches its breach:**
  - The PIN never reaches an agent: no tool reads display 0, a PIN, the unlock dialog or the
    wallet; trees are read only for a Lantern window's display. Tests: helper
    `tree_reads_only_the_windows_display` (the fake source records every display asked; 0
    never), Task 5 `ui_tree_names_a_window_never_a_display`.
  - An action lands only in the window, display and phone the agent named, never display 0:
    lanternd sends agent input only as Input/`ime`/`focus` frames on that window's stream to that
    window's phone's helper, only after its `opened`. Tests: Task 5
    `agent_input_goes_only_to_the_named_window`, `two_phones_agent_input_stays_on_its_phone`,
    `input_before_opened_is_refused`.
  - An agent-opened window takes no keyboard focus: spawned with no `XDG_ACTIVATION_TOKEN`
    (removed from its environment), and a reused window gets nothing. Tests: Task 4
    `open_spawns_without_a_token`, `reuse_sends_nothing_to_the_window`; device item 48.
  - No agent action while he is using any window of that phone (3 s after his last input); reads
    work. Tests: Task 5 `his_input_pauses_actions_on_every_window_of_that_phone`,
    `reads_work_while_paused`, `other_phone_is_not_paused`, `his_input_cancels_a_running_gesture`.
  - The UiAutomation connection is never left attached and never taken from another tool:
    detach 2 s after the last read, at session end, by the system on helper death; a failed
    connect is reported, never retried by itself. Tests: helper `detaches_two_seconds_after_the_last_read`,
    `close_detaches_at_once`, `in_use_by_another_tool_is_reported_and_not_retried`; device items
    44 and 49.
  - Connect with `FLAG_DONT_SUPPRESS_ACCESSIBILITY_SERVICES` (1) only; Lantern never writes,
    journals or restores `accessibility_enabled`; no phone setting changes. Tests: helper
    `connects_with_flag_1_only`, `source_never_touches_settings` (static: neither `UiTree.java`
    nor `DeviceUiSource.java` contains `Settings`, `ShellSettings`, `settings put` or
    `accessibility_enabled` outside comments); Task 5 `phone_wide_keys_are_refused` (volume keys
    would change a setting).
- **Privacy:** no text from a tree (text, desc, resource id, class), no screenshot bytes, no typed
  text in any log line, error string, `Debug` output, panic or assert message, of lanternd, the
  helper, the window or `lantern mcp`: ids, sizes and counts only. Rust: tree text is
  `lantern_proto::UiText`, the node list `UiTreeJson`, typed text `UiText`, PNG `ShotPng`; each
  `Debug` prints only its byte count. A decode error of any new message is reported by size only
  (`Control::decode` already does). Java: `Msg.toString()` already prints names and sizes only;
  `UiTree` logs counts. `lantern mcp` writes nothing but JSON-RPC to stdout; its logs go to
  stderr (`main.rs` already sends tracing to stderr). Tests: Task 4/5
  `agent_paths_log_no_text`, Task 6 `stdout_is_only_protocol`, Task 3 `shot_logs_no_pixels`,
  helper `tree_logs_counts_only`. *(Verifier: every path the text takes, named for the reviewers:
  helper walk → `UiTree.Writer` → `Msg` field `nodes` → `Control.encode` (no log; `Msg.toString`
  prints sizes; a throw during connect, `windows()` or the walk is reported and logged by
  exception class only, never `getMessage()`, and leaves the source disconnected); lanternd
  `on_helper` stream 0 (`Control::decode` errors carry no content; the `UiTreeResult` arm logs
  id, serial and sizes) → `UiTreeJson::parse` (`UiTreeError` quotes nothing) → `AgentReply` →
  agent socket (never logged); typed text: MCP stdin → `rpc::parse` (static messages, never
  serde_json's) → `AgentCall::Type(UiText)` → lanternd builds `Control::Ime` (whose derived
  `Debug` prints the text: never formatted, never logged) → helper `Router.ime` (no log) →
  companion (sizes only, existing); PNG: window `ShotServer` → `ShotPng` → lanternd → agent;
  `lantern mcp` `ToolError` messages name the argument and the expected type, never its value.
  The device items compare tree texts in memory only and use no bus monitor and no new test
  seam.)*
- **Every request that crosses a task or a process carries its own id; a reply is taken only by
  the request with that id:**
  - MCP client ↔ `lantern mcp`: the JSON-RPC `id`.
  - `lantern mcp` → lanternd: `agent_call.id`, `lantern mcp`'s own counter (from 1, never reused
    in its process); `agent_reply.id` echoes it.
  - lanternd → helper and lanternd → window: `ui_tree.id` / `shot.id` = the hub's `rid` (one
    counter for lanternd's run, from 1, never reused, shared by helpers and windows); the reply
    echoes it, and lanternd also checks the reply's phone (helper) or stream (window) against the
    pending entry.
  - lanternd → run loop (spawned opens) and → gesture tasks: the pending entry's `rid`.
  - A reply after its time limit finds no pending entry and is dropped (logged at debug with its
    id); it can never be credited to a later request. A session, window or agent connection that
    ends answers every request still waiting on it with an error at once (`session_ended`,
    `window_closed`; an ended agent's entries are dropped).
  - *(Verifier, binding:)* `lantern mcp` removes a call's entry from its id map when the call's
    limit passes, so the map cannot grow and the late reply finds nothing. `session_down(serial)`
    answers that phone's pending entries **before** it releases the phone's windows: `Close` →
    `Closed { win }`, everything else → `session_ended` (the existing `session_down` calls
    `release` for each window first, which would answer them `window_closed`, and the plan's own
    test `session_end_answers_waiting_reads` expects `session_ended`). A gesture stopped for any
    reason other than its window or session ending (his input, the agent gone, its deadline)
    after its pointer down went out and before its up gets a pointer `Cancel` (id 1) on its
    window's stream from the hub, so no touch stays pressed on the phone.
  - *(Verifier)* The row for each hop (who numbers, where stored, what echoes, what matches, late
    reply, gone peer, end of session/window/agent, lanternd stop) is in
    `.superpowers/plan8-verify-evidence.md` check C; a reviewer of Tasks 4–6 walks it.
- **Bounded waits:** no agent request stalls lanternd's run loop or the hub (handlers do no
  await except the existing `to_helper` ≤ 1 s and `try_send`), blocks a window (the window
  encodes on its own worker thread), or holds a phone's session (the helper reads trees on its
  own thread with a queue of 4). Each request has a limit (Decision 17) and a stated answer when
  it passes (`timeout`). Named cases with tests: many `lantern mcp` processes at once (Task 5
  `three_agents_get_their_own_trees`), one that hangs (stops reading: dropped like a slow window,
  Task 4 `agent_that_stops_reading_is_dropped`), one that dies mid-request (Task 4
  `agent_gone_mid_request_drops_its_late_reply`), one that floods (Task 4
  `flooding_agent_gets_too_many_and_windows_keep_flowing`).
- **Plan 7's rules are untouched:** no change to `unlock.rs`, `secrets.rs` or the lock events;
  an agent `open_app` on a locked phone takes the existing path (`locked{open}` → the prompt →
  reopen after the unlock) and answers `locked`.
- **Host test isolation (binding, every task).** Paste
  `~/.hermes/skills/software-development/lantern-development/references/host-test-isolation.md`
  into `implementer-common.md`. Additionally: every test that spawns `lantern mcp` gives it a
  scratch `XDG_RUNTIME_DIR` (0700) so it can only reach the test's own daemon socket, plus the
  scratch XDG dirs, a dead `DBUS_SESSION_BUS_ADDRESS` and `LANTERN_ADB` pointing at a missing
  scratch path. In-process daemons use `ipc::bind(<scratch runtime dir>)`. Keep `TMPDIR` short
  (`~/.hermes/cache/scratch/p8`). Tests that pass by timing are a defect: wait on an observed
  frame or state with a deadline; pause and limit tests pass small limits through `AgentLimits`.
- **Log assertions** use `tests/common::capture` (integration) or `crate::test_log` (unit) on a
  `current_thread` runtime; prove any new capture test with 200 filtered runs; the synthetic
  secret is `zq7-agent-secret-5813` (no timestamp or counter can contain it).
- **Fingerprint check (every implementer, every fix round),** real environment, before and after
  a full `cargo test --workspace --offline`: as in Plan 7's Global Constraints (the `find …
  -printf` + `ksycoca6` listing must be identical; `ps -eo pid,args | grep target/debug/lantern`,
  `systemctl --user show-environment | grep LANTERN` and `ps -eo args | grep '[d]bus-daemon
  --nofork'` empty; `adb devices` identical). Also `ls /run/user/$(id -u)/lantern/` unchanged.
- **The repo is public:** no installed app's name, no screen text except Settings' top page, no
  serial other than the two already in the repo, in any committed file or fixture. Tree fixtures
  use synthetic texts (`Lantern test …`, the secret above).
- Commits: one per task (fix rounds add their own), the message given in the task, `git -c
  user.name='Sahaj Jain' -c user.email='jainsahaj@gmail.com' commit`, named paths only.

## Review Focus

1. **He keeps typing in window B after an agent tapped or typed in window A of the same phone**
   (the IME follows the phone's focus): his next text in B must land. Pinned by Task 5
   `agent_action_restores_his_window_focus` (Decision 11) and run sheet R6.
2. **A huge or deep tree** (a long list, a web view, an app with thousands of nodes or a node
   with a page of text): the reply arrives within `TREE_LIMIT`, capped and marked `truncated`,
   never a frame over `MAX_PAYLOAD`, never a stack overflow. Pinned by helper
   `walk_caps_nodes_text_and_size` and `deep_tree_is_walked_without_recursion`, Task 5
   `oversize_tree_from_the_helper_is_refused`.
3. **A big window's screenshot** (a 4K-sized window, a photo or game): the PNG is halved until it
   fits, the agent learns the scale, and the window keeps drawing meanwhile. Pinned by Task 3
   `oversize_png_is_halved_and_scaled`, `encode_runs_off_the_reader_thread`.
4. **lanternd restarts while an agent is connected** (`build.py install`, a crash): every waiting
   call gets an error at once, the next call reconnects, and stdout stays protocol only. Pinned
   by Task 6 `daemon_restart_fails_pending_and_reconnects`.
5. **Two agents act on one window at once** (a swipe running when another tap arrives): the
   second gets `busy`, no two pointer streams interleave on one display, and (verifier) no two
   actions run on one phone at once. Pinned by Task 5 `second_gesture_on_a_phone_is_busy`.
6. *(Verifier)* **His input arrives mid-gesture:** the helper sees the agent's `Cancel` before his
   first event and no agent frame after it. Pinned by Task 5 `his_input_cancels_a_running_gesture`
   (ordering, 50 runs) and `gone_agent_and_deadline_cancel_a_pressed_pointer`.

---

## File Structure

```
host/proto/src/agent.rs (NEW), host/proto/src/lib.rs, host/proto/tests/golden.rs, host/proto/golden/*.bin (7 NEW)   T1
android/helper/src/dev/lantern/helper/{Msg,Router,Main}.java, UiTree.java (NEW), DeviceUiSource.java (NEW)         T2
android/helper/test/dev/lantern/helper/{UiTreeTest (NEW),RouterTest,ProtoTest}.java                                 T2
host/lantern/src/window/{mod.rs,render.rs,decode.rs}, host/lantern/src/window/shot.rs (NEW)                         T3
host/lantern/src/daemon/{ipc.rs,mod.rs}, daemon/ipc_agents.rs (NEW), host/lantern/tests/agent.rs (NEW)              T4
host/lantern/src/daemon/agent_input.rs (NEW), daemon/{ipc.rs,ipc_agents.rs,mod.rs}, tests/agent.rs                   T5
host/lantern/src/mcp/{mod.rs,rpc.rs,tools.rs,link.rs} (NEW), src/lib.rs, src/main.rs, tests/mcp.rs (NEW)            T6
tools/device_test.py (items 44-49), tools/test_device_test.py                                                       T6
docs/protocol.md, README.md, docs/HANDOFF.md, tools/acc.py, tools/test_acc.py, device_test docstring                 T7
```

`tests/ipc.rs`'s helpers (`FakeHelper`, `start_daemon_parts`, `open_window`) are copied into
`tests/agent.rs` (a new test binary, so `tests/ipc.rs` stays untouched); shared pieces that both
need go to `tests/common/mod.rs` only if both use them. *(Verifier: `tests/ipc.rs`
`open_window` (line 319) always answers `opened` 1280×800 and sends `open` without `phone`; the
copy takes the opened size as a parameter, because Tasks 5 and 6 use 720×1440 windows and Task 4
uses 1280×800. `start_daemon_parts` (line 230) serves the one phone `"dev"`; the two-phone tests
copy `open_window_on` (line 4436) and the two-phone daemon of `tests/ipc.rs`.)*

Test commands:
- Host: `cd host && export PATH="$HOME/.cargo/bin:$PATH" && cargo test --workspace --offline`
- Lint: `cargo clippy --workspace --offline --all-targets -- -D warnings` and `cargo fmt --check`
- Helper and companion (a fresh worktree needs both before `cargo test`): `source
  ~/.local/opt/pd-toolchain/env.sh && python3 tools/build.py all`
- Goldens: `git status --porcelain host/proto/golden` lists only the seven new files (Task 1),
  nothing after.
- Suite self-tests: `TMPDIR=$(mktemp -d -p ~/.hermes/cache/scratch/p8) python3 -m unittest
  tools/test_device_test.py -v` (compare `Ran N`; 188 before this plan) and `python3 -m unittest
  tools/test_acc.py -v` (95 before).
- Suite syntax: `python3 -m py_compile tools/device_test.py && python3 tools/device_test.py --help`
- Baseline at the plan's base (`b48bc8d`): cargo 793 passed, 0 failed, 1 ignored; helper 289 and
  companion 65 host-JVM tests.

---

### Task 1: Wire types and goldens (`host/proto`)

**Files:**
- Create: `host/proto/src/agent.rs` (`pub mod agent;` and re-exports in `lib.rs`)
- Modify: `host/proto/src/lib.rs` (`Control` variants, caps constants)
- Modify: `host/proto/tests/golden.rs` (doc block and seven cases); Create the seven goldens

**Interfaces:**
- Consumes: `Control`, `PhoneState`, `NotifText`'s pattern (redacting `Debug`).
- Produces (all `pub`, `lantern_proto::…`):
  - Caps: `MAX_UI_NODES: usize = 2000`, `MAX_UI_TEXT: usize = 1 << 10`, `MAX_UI_TREE: usize =
    3 << 20` *(verifier: was 4 << 20; Decision 5)*, `MAX_SHOT_PNG: usize = 5 << 20`, `MAX_KEYCODE:
    u32 = 316`.
  - *(Verifier)* Derives: `UiNode`, `AgentCall`, `AgentResult`, `AgentPhone`, `AgentApp`,
    `AgentWindow`, `AgentError` all derive `Clone, PartialEq, Eq, Serialize, Deserialize` (and
    `Debug`, except `UiNode`'s hand-written one), because `Control` derives `PartialEq, Eq` and
    holds them.
  - `UiText(String)`: `#[serde(transparent)]`, `new`, `expose`, `len`, `is_empty`; `Debug` =
    `UiText(<n> bytes)`.
  - `UiTreeJson(String)`: same shape, `Debug` = `UiTreeJson(<n> bytes)`; `fn parse(&self) ->
    Result<Vec<UiNode>, UiTreeError>` (serde_json; `Err` when the JSON is not a node array, when
    there are more than `MAX_UI_NODES` nodes, when any `t`/`d` is over `MAX_UI_TEXT` bytes, or when
    `self.len() > MAX_UI_TREE`; `UiTreeError` is a unit-like enum `{ Malformed, TooMany,
    TextTooLong, TooBig }` with `Display`, never quoting input).
  - `ShotPng(String)` (base64 of the PNG): same shape, `Debug` = `ShotPng(<n> bytes)`.
  - `UiNode { pub i: u32, pub p: i32, pub c: String, pub t: Option<UiText>, pub d:
    Option<UiText>, pub r: Option<String>, pub b: [i32; 4], pub f: String }`, serde field names as
    written, `t`/`d`/`r` omitted when `None`; a hand-written `Debug` printing `i`, `p`, `b`, `f`
    and the byte counts of `c`, `t`, `d`, `r`. `f` letters: `c` clickable, `l` long-clickable,
    `f` focusable, `F` focused, `e` editable, `k` checked, `n` enabled, `s` scrollable, `S`
    selected, `p` password.
  - `AgentCall` (`#[serde(tag = "op", rename_all = "snake_case")]`): `ListPhones`, `Connect {
    serial: String }`, `Disconnect { serial: String }`, `ListApps { serial: String }`, `OpenApp {
    serial: String, pkg: String, #[serde(default, skip_serializing_if = "Option::is_none")] user:
    Option<u32> }`, `CloseWindow { win: u32 }`, `ListWindows { #[serde(default,
    skip_serializing_if = "Option::is_none")] serial: Option<String> }`, `ReadTree { win: u32 }`,
    `Screenshot { win: u32 }`, `Tap { win: u32, x: i32, y: i32, size: Option<[u32; 2]> }`,
    `LongPress { win, x, y, ms: u32, size }`, `Swipe { win, x1: i32, y1: i32, x2: i32, y2: i32, ms:
    u32, size }`, `Scroll { win, x, y, dx: i32, dy: i32, size }` (`dx`/`dy` in wheel notches), `Key
    { win: u32, keycode: u32 }`, `Type { win: u32, text: UiText }` (`size` omitted when `None`
    everywhere). `Debug, Clone, PartialEq, Eq` derived (`UiText` redacts).
  - `AgentResult` (`#[serde(tag = "op", rename_all = "snake_case")]`): `Phones { phones:
    Vec<AgentPhone> }`, `Queued`, `Apps { serial: String, synced: bool, apps: Vec<AgentApp> }`,
    `Opened { win: u32, reused: bool }`, `Closed { win: u32 }`, `Windows { windows:
    Vec<AgentWindow> }`, `Tree { win: u32, w: u32, h: u32, nodes: Vec<UiNode>, truncated: bool }`,
    `Shot { win: u32, w: u32, h: u32, scale: u32, png: ShotPng }`, `Done { win: u32, w: u32, h:
    u32 }`.
  - `AgentPhone { serial, name: Option<String>, state: PhoneState, locked: bool, windows: Vec<u32>
    }`, `AgentApp { pkg, user: u32, label: String, work: bool }`, `AgentWindow { win: u32, serial,
    pkg, user: u32, label: Option<String>, w: u32, h: u32, opened: bool }`.
  - `AgentError { code: String, msg: String, #[serde(default, skip_serializing_if =
    "Option::is_none")] retry_ms: Option<u64> }`, with `AgentError::new(code, msg)`; the code
    constants as `pub const` in `agent::code`: `NOT_CONNECTED = "not_connected"`, `NO_PHONE =
    "no_phone"`, `NO_WINDOW = "no_window"`, `NOT_OPENED = "not_opened"`, `USER_ACTIVE =
    "user_active"`, `BUSY = "busy"`, `TOO_MANY = "too_many"`, `TIMEOUT = "timeout"`, `STALE_TREE =
    "stale_tree"`, `OUTSIDE = "outside"`, `UI_IN_USE = "ui_in_use"`, `UI_UNAVAILABLE =
    "ui_unavailable"`, `NO_CONTENT = "no_content"`, `LOCKED = "locked"`, `REFUSED_KEY =
    "refused_key"`, `KEYBOARD_UNAVAILABLE = "keyboard_unavailable"`, `SESSION_ENDED =
    "session_ended"`, `WINDOW_CLOSED = "window_closed"`, `OPEN_FAILED = "open_failed"`,
    `NOT_ON_PHONE = "not_on_phone"`, `TOO_LARGE = "too_large"`, `BAD_REQUEST = "bad_request"`,
    *(verifier: Task 3's window codes, which Task 5 passes through:)* `NO_PICTURE =
    "no_picture"`, `ENCODE_FAILED = "encode_failed"`.
  - New `Control` variants (each documented as host-only or helper, with direction and stream):
    `Agent`; `AgentCall { id: u64, call: AgentCall }`; `AgentReply { id: u64, #[serde(default,
    skip_serializing_if = "Option::is_none")] ok: Option<AgentResult>, #[serde(default,
    skip_serializing_if = "Option::is_none")] err: Option<AgentError> }`; `UiTree { id: u64, win:
    u32 }`; `UiTreeResult { id: u64, win: u32, w: u32, h: u32, #[serde(default,
    skip_serializing_if = "Option::is_none")] nodes: Option<UiTreeJson>, #[serde(default,
    skip_serializing_if = "is_false")] truncated: bool, #[serde(default, skip_serializing_if =
    "Option::is_none")] error: Option<String>, #[serde(default, skip_serializing_if =
    "Option::is_none")] code: Option<String> }`; `Shot { id: u64 }`; `ShotResult { id: u64, w:
    u32, h: u32, #[serde(default = "one")] scale: u32, png: Option<ShotPng> (omitted when None),
    error: Option<String>, code: Option<String> (both omitted when None) }`.

Goldens (exact values in the golden.rs doc block; every existing file unchanged):
`control_agent.bin` (stream 0, `{"t":"agent"}`); `control_agent_call.bin` (stream 0, id 7,
`Tap { win: 3, x: 360, y: 512, size: Some([720, 1440]) }`);
`control_agent_reply_err.bin` (stream 0, id 7, `err: AgentError { code: "user_active", msg:
"user is using this phone", retry_ms: Some(1800) }`); `control_ui_tree.bin` (stream 0, id 41,
win 3); `control_ui_tree_result.bin` (stream 0, id 41, win 3, w 720, h 1440, nodes =
`[{"i":0,"p":-1,"c":"android.widget.FrameLayout","b":[0,0,720,1440],"f":"n"},{"i":1,"p":0,"c":"android.widget.TextView","t":"Lantern test ✓ \"q\"","b":[24,96,696,160],"f":"cn"}]`
as the string value, `truncated: true`); `control_shot.bin` (stream 3, id 42);
`control_shot_result_err.bin` (stream 3, id 42, w 720, h 1440, scale 1, `error: "no picture
yet"`, `code: "no_picture"`). (No golden holds a PNG.)

- [ ] **Step 1: Failing tests.** In `lib.rs`/`agent.rs` unit tests and `golden.rs`:
  - `agent_types_roundtrip`: every `AgentCall` and `AgentResult` variant encodes and decodes to
    itself through `Control::AgentCall`/`AgentReply`; `AgentCall::Tap { size: None }` encodes
    without a `size` key; `OpenApp { user: None }` without `user`.
  - `redacting_debug`: `format!("{:?}", …)` of a `Control::AgentCall` holding `Type { text:
    "zq7-agent-secret-5813" }`, a `UiTreeResult` whose nodes hold it, an `AgentReply` with a
    `Tree` holding it in `t`/`d`/`r`/`c`, and a `ShotResult`/`Shot` result holding it as `png`,
    each contains neither `zq7-agent-secret-5813` nor `5813`.
  - `decode_error_quotes_nothing`: a truncated `agent_call` carrying the secret →
    `Control::decode` error text without it.
  - `ui_tree_json_parse_caps`: a valid two-node string → 2 nodes; 2001 nodes → `TooMany`; a
    `t` of 1025 bytes → `TextTooLong`; `"{}"` → `Malformed`; a string over `MAX_UI_TREE` →
    `TooBig` (checked before parsing).
  - *(Verifier)* `ui_tree_result_fits_max_payload`: a `UiTreeResult` whose `nodes` string is
    `MAX_UI_TREE` bytes of `"`, `\` and `/` encodes to a payload ≤ `MAX_PAYLOAD` (Rust doubles
    `"` and `\`; Android's org.json also doubles `/`, so the Java side's bound is the same 2×).
  - `existing_goldens_unchanged` is the existing byte comparison (no edit); the seven new cases
    compare bytes with the new files.
- [ ] **Step 2: Run, see them fail:** `cargo test --offline -p lantern-proto`.
- [ ] **Step 3: Implement** the types; write the goldens with `LANTERN_WRITE_GOLDEN=1 cargo test
  -p lantern-proto --test golden` once, then check `git status --porcelain host/proto/golden`
  shows exactly the seven new files.
- [ ] **Step 4: Run** the proto tests, the whole workspace and the lints; all pass.
- [ ] **Step 5: Commit** `feat(proto): agent, element-tree and screenshot messages (host-only
  agent/shot, helper ui_tree; v1, new types only) with redacting text types and goldens`.

---

### Task 2: The helper reads a window's element tree (`UiTree`)

**Files:**
- Create: `android/helper/src/dev/lantern/helper/UiTree.java` (pure: queue, idle detach, walk,
  caps, JSON text), `android/helper/src/dev/lantern/helper/DeviceUiSource.java` (Android: the
  UiAutomation)
- Modify: `Msg.java` (`TYPES` += `ui_tree`, `ui_tree_result`), `Router.java` (`ui_tree` on stream
  0; `Extras.uiTree`), `Main.java` (wiring, close in the `finally`)
- Test: `android/helper/test/dev/lantern/helper/UiTreeTest.java` (new; `tools/build.py` runs
  every `*Test.java` from the repo root, and each case must be listed in the class's own `main()`
  case table, as in the existing classes), `RouterTest.java`, `ProtoTest.java` (two goldens)

**Interfaces:**
- Consumes: Task 1's golden files `control_ui_tree.bin`, `control_ui_tree_result.bin`; the
  existing `Router.sendSession`, `Router.Extras`, `DisplayHandle.displayId()/width()/height()`.
- Produces (Java, package `dev.lantern.helper`):
  - `Router.Extras.uiTree(long id, int win, int display, int w, int h)` (default: replies
    nothing; Main overrides). Router answers by itself, without calling it, for an unknown or
    closing window: `ui_tree_result{id, win, w:0, h:0, code:"no_window", error:"window not
    open"}`. `ui_tree` on a window stream, or with `id < 0`, or `win` outside 1..MAX_INT, is a
    protocol error (`"bad ui_tree"`, never quoting).
  - `UiTree` (final class): `UiTree(Source source, Consumer<Msg> send, Clock clock,
    ScheduledExecutorService exec, Consumer<String> log)`; `static final long IDLE_DETACH_MS =
    2000`; `static final int QUEUE = 4`; `void request(long id, int win, int display, int w, int
    h)` (never blocks: past `QUEUE` waiting reads it sends `code:"busy"` at once); `void close()`
    (cancels the queue, answers each waiting request `code:"session_ended"`, detaches now).
  - `UiTree.Source` (interface): `void connect(int flags) throws InUseException, Exception`;
    `List<UiTree.Win> windows(int display) throws Exception`; `void disconnect()`;
    `UiTree.InUseException extends Exception`.
  - `UiTree.Win` (interface): `UiTree.Node root()` (null when unreadable). `UiTree.Node`
    (interface): `String cls()`, `CharSequence text()`, `CharSequence desc()`, `String res()`,
    `int[] bounds()` (left, top, right, bottom in display pixels), `String flags()` (letters as in
    Task 1, `p` for `isPassword()`), `int childCount()`, `UiTree.Node child(int i)` (null
    allowed), `void recycle()`.
  - `UiTree.CONNECT_FLAGS = 1` (`UiAutomation.FLAG_DONT_SUPPRESS_ACCESSIBILITY_SERVICES`).
  - `UiTree.Writer` (pure, no org.json, so host-JVM tests run it): `static void quote(StringBuilder
    out, CharSequence s)` escapes `"`, `\`, control characters as `\u00XX`, keeps other characters
    raw, and writes U+FFFD for an unpaired surrogate. The node list is built with it, because a
    helper `Msg` field holds only a string, long or boolean (`Msg.put`): the list travels as the
    string field `nodes`.
  - `DeviceUiSource implements UiTree.Source`: as `spikes/probe-shell/.../UiProbe.java` connects
    (`UiAutomationConnection`, `UiAutomation(Looper, IUiAutomationConnection)` by reflection,
    `connect(int)` by `Hidden`-style reflection, then `setServiceInfo` adding
    `FLAG_RETRIEVE_INTERACTIVE_WINDOWS | FLAG_INCLUDE_NOT_IMPORTANT_VIEWS |
    FLAG_REPORT_VIEW_IDS`), on its own `HandlerThread("lantern-uiautomation")`; an
    `IllegalStateException` whose message contains `already registered` (directly or as the
    cause) is `InUseException`; `windows(display)` = `getWindowsOnAllDisplays().get(display)`
    (empty list when absent), never another display; `disconnect()` calls `disconnect` and quits
    nothing else (the thread is reused).

Request flow on `UiTree`'s single thread (`lantern-ui`, the `exec` given): cancel any scheduled
detach; connect if not connected (`connect(CONNECT_FLAGS)`): `InUseException` → reply
`code:"ui_in_use"`, `error:"UI automation is in use by another tool"`; any other throw →
`code:"ui_unavailable"`, `error:"UI automation unavailable (<exception class name>)"`; no retry
in either case. Then `windows(display)`: none → `code:"no_content"`, `error:"no window on this
display yet"`; windows but every `root()` null → `code:"no_content"`, `error:"the window's
content cannot be read (a secure window)"`. Otherwise walk every root, in window order, with an
explicit stack (no recursion), node ids from 0 in visit order, `p` = parent id or -1, stopping
at `MAX_UI_NODES` (2000) nodes, when the next node would push the JSON past `MAX_UI_TREE` (3
MiB), or once `WALK_LIMIT_MS` (3000, `UiTree` constant, checked on the given `Clock` before each
`child(i)` fetch) has passed since the walk began, each of which sets `truncated`; `text`/`desc` cut to 1024 UTF-8 bytes on a code point boundary; a
node with `p` in its flags gets no `t`. Every node is `recycle()`d. Reply
`ui_tree_result{id, win, w, h, nodes:"<json>", truncated?}` through `send`. Then schedule the
detach `IDLE_DETACH_MS` later (only if no request is waiting). Log one line per read: `ui: tree
win=<win> nodes=<n> bytes=<b> truncated=<bool> ms=<t>`, plus `ui: attached` / `ui: detached` /
`ui: in use by another tool`; never a text.
*(Verifier, binding:)* a throw from `windows(display)` or during the walk (a `DeadObjectException`,
an `IllegalStateException` from a connection the system dropped) answers `code:"ui_unavailable"`,
`error:"UI automation unavailable (<exception class name>)"`, calls `disconnect()` and marks the
source detached, so the next request connects afresh; never `getMessage()`, never a retry. A
waiting request that has waited longer than `STALE_MS = 10000` (lanternd's `TREE_LIMIT`) when
its turn comes is answered `code:"busy"`, `error:"waited too long behind other reads"` without
reading: lanternd has already answered it `timeout`.

Main: one `UiTree` per session (`DeviceUiSource`, `send = router::sendSession`, a
single-thread scheduled executor named `lantern-ui`), `Extras.uiTree` → `uiTree.request`, and
`uiTree.close()` first in the existing `finally` after `router.run()`.

- [ ] **Step 1: Failing tests** (`UiTreeTest`, with a fake `Source`, a manual clock and a
  deterministic executor that runs scheduled tasks when the test advances it):
  - `first_request_attaches_and_replies`: one window with root FrameLayout → TextView text
    `Lantern test` → `ui_tree_result` with `id`, `win`, `w`, `h` echoed and nodes JSON equal to
    `[{"i":0,"p":-1,"c":"android.widget.FrameLayout","b":[0,0,720,1440],"f":"n"},{"i":1,"p":0,"c":"android.widget.TextView","t":"Lantern test","b":[24,96,696,160],"f":"cn"}]`;
    the fake saw `connect(1)` once.
  - `connects_with_flag_1_only`: every `connect` call the fake records has flags 1.
  - `tree_reads_only_the_windows_display`: requests for displays 7 and 9 → the fake's recorded
    `windows(d)` calls are exactly `[7, 9]`; a fake with display 0 holding text
    `zq7-agent-secret-5813` never appears in any reply.
  - `detaches_two_seconds_after_the_last_read`: read at t=0, read at t=1.5 s → no detach at
    t=3.4 s, one detach at t=3.5 s; the next request connects again.
  - `close_detaches_at_once` and `close_answers_waiting_requests`: two requests queued behind a
    blocked read, `close()` → both answered `session_ended`, one `disconnect`.
  - `in_use_by_another_tool_is_reported_and_not_retried`: the fake throws `InUseException` →
    reply `ui_in_use` with the exact error text, exactly one `connect` call, no scheduled retry;
    the next request calls `connect` once more.
  - `busy_past_the_queue`: a blocked read plus 4 waiting → the 6th gets `busy` at once.
  - `walk_caps_nodes_text_and_size`: 2500 nodes → 2000 nodes and `truncated`; a 3000-byte text
    of `é` → cut to ≤ 1024 bytes at a code point boundary; 2000 nodes each with a 1 KiB text and
    a 1 KiB desc of `"` characters (each written as `\"`, about 4 KiB of JSON per node) → stops
    before 3 MiB and `truncated` *(verifier: the writer's "2 KiB desc" is cut to 1 KiB first, so
    2000 such nodes stay near 2.2 MiB and never reach the cap)*.
  - `deep_tree_is_walked_without_recursion`: a chain of 100000 nodes (capped at 2000) completes
    on a thread with a 64 KiB stack.
  - *(Verifier)* `walk_stops_at_its_time_budget`: a fake whose `child(i)` advances the manual
    clock 10 ms → the reply has about 300 nodes and `truncated`; `throw_during_the_walk_detaches`:
    a fake whose `child(5)` throws `IllegalStateException("zq7-agent-secret-5813")` →
    `ui_unavailable` naming the class only, one `disconnect`, the next request connects;
    `stale_waiting_read_is_not_read`: a read blocked 11 s with one waiting behind it → the waiting
    one gets `busy` and the fake's `windows()` is called once.
  - `password_text_is_never_read`: a node with flags `ep` and text `zq7-agent-secret-5813` →
    no `t`, flags kept.
  - `empty_and_secure_windows_say_why`: no windows → `no_content` "no window on this display
    yet"; windows with null roots → `no_content` "the window's content cannot be read (a secure
    window)".
  - `json_writer_escapes`: `"`, `\`, `\n`, U+0001, a lone surrogate (→ U+FFFD), `✓` raw.
  - `tree_logs_counts_only`: the captured log lines contain the node count and none of the
    texts.
  - `source_never_touches_settings`: reads `android/helper/src/dev/lantern/helper/UiTree.java`
    and `DeviceUiSource.java` (repo-root-relative, as `ProtoTest` reads goldens) with comments
    stripped; neither contains `Settings`, `ShellSettings`, `settings put` or
    `accessibility_enabled`.
  - `RouterTest`: `ui_tree_for_a_live_window_calls_extras` (display, w, h passed);
    `ui_tree_for_unknown_window_answers_no_window`; `ui_tree_on_a_window_stream_is_a_protocol_error`;
    `ui_tree_bad_id_is_a_protocol_error_without_the_value`; `ui_tree_result_from_the_host_is_a_protocol_error`.
  - `ProtoTest`: `goldenUiTreeMatchesRust` (decode `control_ui_tree.bin`: id 41, win 3) and
    `goldenUiTreeResultMatchesRust` (the Java encoding of the same fields equals the file's
    payload bytes, as `goldenNotifMatchesRust` does).
- [ ] **Step 2: Run** `source ~/.local/opt/pd-toolchain/env.sh && python3 tools/build.py helper`;
  the new tests fail (classes missing).
- [ ] **Step 3: Implement** `UiTree`, `DeviceUiSource`, the Router and Main changes per the
  interfaces above.
- [ ] **Step 4: Run** `python3 tools/build.py all` (helper and companion tests all pass; helper
  count 289 + the new ones), then `cargo test --workspace --offline` (the jar is embedded).
- [ ] **Step 5: Commit** `feat(helper): read a Lantern window's element tree through UiAutomation
  (flag 1 only, its display only, detach 2 s after the last read, never retried, counts-only
  logs)`.
- [ ] **Device check (DEFERRED to Task 7's run sheet, items 44 and 49).**

---

### Task 3: The window answers a screenshot request (`window/shot.rs`)

**Files:**
- Create: `host/lantern/src/window/shot.rs`
- Modify: `host/lantern/src/window/mod.rs` (`Slot` of `Arc<Nv12Frame>`, the reader hands frames
  and `shot` requests to a `ShotServer`, the writer sender reaches the reader; the folded debug
  log), `window/render.rs` (`yuv_to_rgb` no longer `#[cfg(test)]`; `upload` takes `&Nv12Frame`
  as today, callers pass `&*arc`). The PNG round-trip test decodes with libavcodec's PNG decoder
  inside `shot.rs`'s own tests.

**Interfaces:**
- Consumes: Task 1's `Control::Shot`, `Control::ShotResult`, `ShotPng`, `MAX_SHOT_PNG`;
  `decode::{Nv12Frame, Colour}`, `render::{colour_params, yuv_to_rgb}`.
- Produces (`crate::window::shot`):
  - `pub fn to_rgb(f: &Nv12Frame) -> Vec<u8>` (RGB24, `w*h*3`, the shader's conversion per
    pixel, rounding `x*255 + 0.5`).
  - `pub fn halve(rgb: &[u8], w: u32, h: u32) -> (Vec<u8>, u32, u32)` (2×2 average, odd edge
    pixels averaged with what exists; sizes `(w+1)/2`, `(h+1)/2`).
  - `pub fn encode_png(rgb: &[u8], w: u32, h: u32) -> anyhow::Result<Vec<u8>>` (libavcodec
    `AV_CODEC_ID_PNG`, `AV_PIX_FMT_RGB24`, one frame, flush; errors name the step and the
    libavcodec error code only).
  - `pub fn shot_png(f: &Nv12Frame, cap: usize) -> Result<(Vec<u8>, u32), ShotError>` (scale 1,
    then halved twice at most; `ShotError::TooLarge` past that, `ShotError::Encode(String)`).
  - `pub struct ShotServer` with `pub fn new(out: std::sync::mpsc::Sender<Frame>) -> Self`, `pub
    fn frame(&self, f: Arc<Nv12Frame>)` (keeps the latest), `pub fn request(&self, win: u32, id:
    u64)` (never blocks: hands the latest frame to its one worker thread `lantern-shot`; a request
    while one is encoding gets `code:"busy"` at once; no frame yet → `code:"no_picture"`,
    `error:"no picture yet"`), `pub fn set_cap(&mut self, cap: usize)` (tests).
  - Reply on the window's stream: `shot_result{id, w, h, scale, png}` with `w, h` = the frame's
    size (the captured video size) and the PNG's own size `w/scale`, `h/scale` (rounded up); or
    `shot_result{id, w, h, error, code}` (`no_picture`, `busy`, `too_large`, `encode_failed`).
- The reader thread: on `Control::Shot { id }` for its own window stream (after `opened`) it
  calls `ShotServer::request` and does not forward the message to the event loop; a `shot` on
  another stream or before `opened` is ignored with a debug line. Every decoded frame goes into
  both the slot (as today, now an `Arc`) and `ShotServer::frame`.
- Folded minor: `run_debug_step` logs `step = <kind>` and `len` for `Ime` steps, never the text.

- [ ] **Step 1: Failing tests** (unit, in `shot.rs` and `window/mod.rs` tests):
  - `rgb_matches_the_shader`: a 2×2 NV12 frame with known Y/U/V in BT.601 limited and BT.709
    full → each RGB triple equals `yuv_to_rgb`'s ×255 rounded.
  - `png_roundtrip`: a 64×48 synthetic gradient → `encode_png` → bytes start with the PNG
    signature, IHDR says 64×48, colour type 2, depth 8; decoding it with libavcodec's PNG decoder
    gives back the same RGB bytes.
  - `oversize_png_is_halved_and_scaled`: a 512×512 noise frame with cap 64 KiB → scale 2 or 4 and
    the PNG under the cap; cap 100 bytes → `TooLarge`.
  - `halve_odd_sizes`: 3×3 → 2×2 with the right averages.
  - `server_replies_by_id_and_stream`: `ShotServer` with a channel; no frame → `no_picture` for
    id 5 on stream 3; after `frame(..)`, request id 6 → one `shot_result` with id 6 on stream 3,
    `png` decodable.
  - `encode_runs_off_the_reader_thread`: `request` returns before the worker finishes (the test
    blocks the worker with a barrier-held frame source and checks `request` returned and a second
    request got `busy`).
  - `shot_logs_no_pixels`: a frame whose Y plane spells the secret's bytes → captured logs and
    every `Debug` of the reply hold no base64 or byte of it (sizes only).
  - `debug_step_log_has_no_text` (the folded minor): `DebugStep::Ime(Commit, secret)` is logged
    with its kind and `len` only.
- [ ] **Step 2: Run** `cargo test --offline -p lantern --lib window::`; they fail.
- [ ] **Step 3: Implement** per the interfaces (the PNG encoder: `avcodec_find_encoder`,
  `avcodec_alloc_context3`, width/height/`pix_fmt`/`time_base` 1/1, `avcodec_open2`, one
  `AVFrame` with `av_frame_get_buffer`, rows copied respecting `linesize`, `avcodec_send_frame`,
  `avcodec_send_frame(null)`, `avcodec_receive_packet` until EAGAIN/EOF; every allocation freed on
  every path, as `decode.rs` does with its RAII wrappers).
- [ ] **Step 4: Run** the lib tests, the workspace and the lints; all pass, fingerprint clean.
- [ ] **Step 5: Commit** `feat(window): answer shot with the last decoded frame as PNG
  (libavcodec, off the reader thread, halved past 5 MiB); the debug input log keeps no typed text`.

---

### Task 4: The agent connection in lanternd: phones, apps, windows, open and close

**Files:**
- Create: `host/lantern/src/daemon/ipc_agents.rs` (`#[path = "ipc_agents.rs"] mod agents;` in
  `ipc.rs`: an `impl Hub` block plus `AgentState`, a child module so it reaches the hub's private
  fields)
- Modify: `host/lantern/src/daemon/ipc.rs` (client kind, `agent` first frame, size tracking,
  apps memory, hooks in `on_open`, `on_client`, `on_helper`, `session_down`, `release`,
  `drop_client`), `host/lantern/src/daemon/mod.rs` (the deadline arm, spawned opens,
  `Parts.agent_limits`)
- Test: `host/lantern/tests/agent.rs` (new), unit tests in `ipc_agents.rs`

**Interfaces:**
- Consumes: Task 1 (`Control::{Agent, AgentCall, AgentReply}`, `AgentCall`, `AgentResult`,
  `AgentError`, `agent::code::*`); `Hub::daemon_command` (connect/disconnect validation);
  `Registry`; `control::Opener`.
- Produces:
  - `pub struct AgentLimits { pub tree: Duration, pub shot: Duration, pub open: Duration, pub
    close: Duration, pub user_pause: Duration, pub ime_settle: Duration, pub max_agents: usize,
    pub max_inflight: usize }` in `daemon::ipc` with `Default` = Decision 17's values
    (`TREE_LIMIT`, … as `pub const` beside it); `Parts.agent_limits: AgentLimits` (Default).
    `Hub::set_agent_limits(AgentLimits)`.
  - `Client` gains `kind: ClientKind` (`enum ClientKind { Pending, Window(u32), Agent }`,
    replacing `win: Option<u32>`; every existing `client.win` use maps to `Window(w)`).
  - `Control::Agent` as a first frame: accepted while fewer than `max_agents` agent connections
    are open (else `error{"too many agent connections"}` and close); after it the connection is
    long-lived (no `OPEN_TIMEOUT` after the first frame, as for windows) and every later frame
    must be `agent_call` on stream 0 (anything else: the agent is dropped as a protocol error).
  - `AgentState` (in `ipc_agents.rs`): `rid: u64` counter; `pending: BTreeMap<u64 /*rid*/,
    Pending>` with `struct Pending { cid: u64, id: u64 /*agent's*/, deadline: Instant, wait: Wait
    }` and `enum Wait { Open { serial: String, pkg: String, user: u32, win: Option<u32> }, Close {
    win: u32 }, Tree { serial: String, win: u32 }, Shot { win: u32 }, Act { serial: String, win:
    u32, task: Option<AbortHandle> } }` (Task 5 fills the last three); `ClientEvent` gains
    `AgentDone { rid: u64, outcome: Result<AgentResult, AgentError> }`, sent by Task 5's action
    tasks on the hub's own `events_tx`, and `on_client` answers it with `answer(rid, outcome)` (an
    `rid` no longer pending is dropped); `opens: Vec<(String, String, u32)>` (spawn requests for
    the run loop); `apps:
    HashMap<String /*serial*/, Apps>` with `struct Apps { entries: BTreeMap<(String, u32),
    (String, bool)>, seen: BTreeSet<(String, u32)>, synced: bool }`; `sizes: HashMap<u32, (u32,
    u32)>` (each window's display size from `opened`/`resized`).
  - `Hub::agent_deadline(&self) -> Option<Instant>` (earliest pending deadline);
    `Hub::expire_agents(&mut self)` (answers every pending entry past its deadline with
    `timeout`, removes it); `Hub::take_agent_opens(&mut self) -> Vec<(String, String, u32)>`.
  - Reply rule (one function, `fn answer(&mut self, rid: u64, reply: Result<AgentResult,
    AgentError>)`): removes the pending entry and `try_send`s `agent_reply{id, ok|err}` on stream
    0 to its client; an agent whose queue is full is dropped (`drop_client`), one that is gone is
    skipped. Every path that answers an agent goes through `answer` or, for requests answered at
    once, `fn reply_now(&mut self, cid, id, reply)`.
  - Run loop (`daemon/mod.rs` `drive`): a `select!` arm `_ = sleep_until(deadline), if
    hub.agent_deadline().is_some() => hub.expire_agents()`; after the `hub.next_event()` arm,
    `for (serial, pkg, user) in hub.take_agent_opens()` → `opener(&serial, &pkg, user, None)`
    when an opener exists, else answer those pendings `open_failed` "Lantern can't open windows
    here".

Request handling in this task (Task 5 adds the rest):
- In-flight cap: an `agent_call` while that connection has `max_inflight` pending entries →
  `too_many` at once (cheap: no lookup beyond the count).
- `ListPhones` → `Phones` from the hub's `View` (serial, name, state, `locked` = the hub's
  `locked(serial)`, windows = that phone's window ids sorted). The tool text says `locked` is true
  only while Lantern knows the lock is in the way.
- `Connect`/`Disconnect` → `daemon_command(DaemonCmd::Connect|Disconnect, Some(serial))`; `Ok` →
  push the `Command` (as `daemon{cmd}` does) and answer `Queued`; `Err(msg)` → `no_phone` with that
  msg. `Disconnect` is an action (Decision 8; Task 5 adds the pause check before it).
- `ListApps` → `not_connected` unless `serial` has a live link; else `Apps` from `apps[serial]`
  sorted by label then pkg.
- `ListWindows` → every window in `info` (or only `serial`'s), with `sizes` and `opened`.
- `OpenApp`: the phone must have a live link (`not_connected`, or `no_phone` for an unknown
  serial); `pkg` must pass `valid_pkg` and `user` (default 0) `limits::USER` (`bad_request`); if
  `apps[serial].synced` and `(pkg, user)` is absent: present for other users → `not_on_phone`
  "<pkg> is on this phone only for Android user(s) 10; pass user" (the user list joined by `, `);
  absent for every user → opened anyway, and the helper's error answers (`open_failed`)
  *(verifier: Decision 16; the catalogue holds launcher apps only)*. Registry key `serial|pkg:user`
  already claimed by window W: `opened(W)` → `Opened { win: W, reused: true }` at once, nothing
  sent to W's client; not yet opened → a pending `Open { win: Some(W) }`. Else a pending `Open {
  win: None }` (deadline `open`), pushed to `opens` only when no other `Open { win: None }` of
  that serial, pkg and user is pending *(verifier: one spawn per key)*.
- Binding a spawned window: in `on_open`'s `Claim::New(win)` for key `serial|pkg:user`, every
  pending `Open { win: None }` with that serial, pkg and user gets `win: Some(win)` *(verifier: was
  "the oldest"; a second agent's open of the same app would otherwise time out although the window
  opened)*.
- Resolution: the window's first `opened` → every pending `Open { win: Some(win) }` answered
  `Opened { win, reused: false }`; an `error` before `opened` → `open_failed` with the helper's msg,
  or `locked` "phone locked; Lantern asked for the unlock and reopens the app after it" when the
  hub rewrote it to `PHONE_LOCKED`; the window released before `opened` → `window_closed`;
  `session_down(serial)` → `session_ended` for every pending entry of that serial; deadline →
  `timeout` "the window did not open within 20 s".
- `CloseWindow { win }`: unknown → `no_window`; an action (Task 5's pause check); send
  `Control::Close` to its phone's helper on stream `win` (as `drop_client` does) and wait
  (`close` limit) for its release → `Closed { win }`.
- His windows: `on_helper` records `sizes[win]` from `Opened` and `Resized`; `release(win)`
  removes it and answers that window's pending `Close` (`Closed`) and `Open`/`Shot`
  (`window_closed`).
- An agent connection gone (`drop_client` of an `Agent` client): its pending entries are removed
  without an answer; their late replies find no entry.
- Apps memory: `session_up` creates `apps[serial]` (empty, not synced); `on_catalogue`'s
  `App` inserts and adds to `seen`, `AppRemoved` removes, `AppsEnd { count }` with `seen.len() ==
  count` keeps only `seen` and sets `synced`, any `AppsEnd` clears `seen`; `session_down` removes
  it. Labels and package names are logged nowhere new. *(Verifier, binding: (a) the memory is
  updated in `on_helper`'s catalogue arm before `on_catalogue` is called, because `on_catalogue`
  returns at once when the hub has no `Catalog` (every test daemon without one); (b) prune as
  `Catalog::end_sync` does (`catalog.rs` 1052–1086): count the `app` messages of the sync window
  (not the set's size), and when the count matches, drop only entries of users that sent at
  least one `app` in this sync. A paused or locked work profile is absent from a full sync, and a
  global prune would make its apps vanish from `list_apps` until the next sync. Test: a sync with
  apps of users 0 and 10, then a full sync of user 0 only → user 10's apps are still listed.)*
- Logs (info): `agent connected cid=… agents=…`, `agent gone cid=…`, `agent call cid=… id=…
  op=<op> win=… serial=…`, `agent reply cid=… id=… ok=<bool> code=…` (debug); never a text.

- [ ] **Step 1: Failing tests** (`tests/agent.rs`, with `FakeHelper`, `start_daemon_parts` and a
  `FakeAgent { stream: UnixStream, next_id: u64 }` helper whose `call(op) -> u64` sends
  `agent_call` and `reply(id)` waits (`STEP` deadline) for the `agent_reply` with that id; a
  recording fake `Opener` in `Parts.opener` that records `(serial, pkg, user, token)`):
  - `agent_first_frame_opens_a_long_lived_connection`: `agent`, then two calls 6 s apart (past
    `OPEN_TIMEOUT`) both answered.
  - `list_phones_and_windows`: one phone with Settings open (via `open_window`) → `Phones` lists
    it with `windows: [w]`; `Windows` has pkg, user 0, `w: 1280, h: 800`, `opened: true`.
  - `connect_and_disconnect_go_through_daemon_command`: unknown serial → `no_phone` with the
    `daemon{cmd}` msg; known → `Queued` and the run loop's command takes effect (status shows
    `off` after `Disconnect`).
  - `list_apps_from_the_session_catalogue`: helper sends `app` ×3 and `apps_end{3}` → `Apps {
    synced: true }` with the three; a later full sync of 2 drops the third; an `apps_end` with a
    wrong count prunes nothing and keeps `synced`.
  - `open_spawns_without_a_token`: `OpenApp` → the fake opener saw `(dev, com.android.settings,
    0, None)`; the test then plays the spawned window (`open_window`) → `Opened { reused: false }`
    with that window's id.
  - `reuse_sends_nothing_to_the_window`: Settings already open → `Opened { reused: true }` at once;
    its client receives no frame within 300 ms; the opener saw nothing.
  - `open_names_the_users_that_have_the_app`: catalogue has `com.example.work` only for user 10
    → `not_on_phone` with `user(s) 10`.
  - `open_error_and_lock_are_reported`: the helper answers the spawned window's `open` with
    `error` → `open_failed` with that msg; with `locked{open}` first → `locked` (this half needs
    `Parts.lock_events` set: the hub rewrites the error to `PHONE_LOCKED` only then, `ipc.rs`
    `on_helper`).
  - *(Verifier)* `two_opens_of_one_app_spawn_once`: two agents `OpenApp` the same app before its
    window connects → the fake opener saw one spawn; the window's `opened` answers both
    `Opened { reused: false }` with the same id. `open_of_an_app_not_in_the_catalogue_is_tried`:
    synced catalogue without `com.example.none` → the opener is called and the helper's `error`
    answers `open_failed`.
  - `open_times_out_and_a_late_window_is_not_credited`: `open` limit 300 ms, no window comes →
    `timeout`; the window that opens afterwards answers nothing to the agent (its next call's
    reply is the next id).
  - `session_end_answers_waiting_opens`: pending open, helper dies → `session_ended` at once.
  - `close_window_waits_for_its_release`: `CloseWindow` → helper receives `close` on that
    stream; on `closed` → `Closed`; an unknown window → `no_window`.
  - `agent_gone_mid_request_drops_its_late_reply`: agent A asks `OpenApp`, disconnects; the window
    opens; agent B's own call is answered with its id (no stray reply), and the log has `agent
    gone`.
  - `agent_that_stops_reading_is_dropped`: an agent that never reads sends 300 `ListWindows`
    (answered at once) → it is dropped (EOF on its socket) and a window client's frames still
    arrive.
  - `flooding_agent_gets_too_many_and_windows_keep_flowing`: an agent holding 8 pending opens
    (open limit 60 s) sends 20 more → 20 `too_many` replies; meanwhile a window's input frame
    reaches the helper.
  - `too_many_agents`: `max_agents` 2 → the third connection gets `error` and EOF.
  - `agent_frames_on_other_streams_drop_the_agent` and `agent_call_as_first_frame_is_refused`.
  - `agent_paths_log_no_text` (capture): an `OpenApp` for pkg `com.example.zq7secret` is fine to
    log (a package), but a `list_apps` whose labels hold `zq7-agent-secret-5813` → the label
    appears in no captured line except the existing `helper app` debug line of `log_catalogue`
    (`ipc.rs` 394–408 logs each catalogue label by design; the test skips exactly that message).
    Labels are not `UiText` and `AgentResult`'s derived `Debug` prints them, so the check is that
    no log line formats a reply or an app list *(verifier: the writer's "`Debug` of every reply has
    no label text" contradicted its own parenthesis, and the capture would fail on the existing
    line)*.
  - Unit (`ipc_agents.rs`): `rid_is_never_reused`, `answer_takes_only_its_rid`,
    `expire_answers_timeout_once`.
- [ ] **Step 2: Run** `cargo test --offline -p lantern --test agent`; they fail.
- [ ] **Step 3: Implement** per the interfaces. Keep every handler synchronous except the
  existing `to_helper` sends.
- [ ] **Step 4: Run** the agent tests 3 times (no flake), the workspace (`tests/ipc.rs` unchanged
  and passing) and the lints; fingerprint clean.
- [ ] **Step 5: Commit** `feat(daemon): agent connections (ids, limits, pending table): phones,
  apps from the session catalogue, windows, open with reuse and no token, close`.

---

### Task 5: Tree and screenshot relay, input, and Sahaj's input pausing the phone

**Files:**
- Create: `host/lantern/src/daemon/agent_input.rs` (pure: points, gestures, keys, pause)
- Modify: `daemon/ipc_agents.rs`, `daemon/ipc.rs` (`on_client`: his input marks the phone, the
  window's `shot_result` is taken before `client_frame_for_helper`, forwarded `focus` updates the
  phone's focused window; `on_helper`: `UiTreeResult` on stream 0; host-only types from a helper
  dropped), `daemon/mod.rs` (nothing beyond Task 4 unless the gesture `JoinSet` needs polling)
- Test: `tests/agent.rs`, unit tests in `agent_input.rs`

**Interfaces:**
- Consumes: Task 1; Task 4's `AgentState`, `Pending`, `Wait::{Tree, Shot}`, `answer`,
  `reply_now`, `sizes`, `AgentLimits`; Task 2's helper behaviour (`ui_tree_result` codes); Task 3's
  window behaviour (`shot_result` codes).
- Produces (`daemon::agent_input`, all `pub` and pure):
  - `fn video_size(w: u32, h: u32) -> (u32, u32)` (`min(w, max(16, w & !15))`, the same for `h`:
    exactly `DisplayHandle.videoWidth/videoHeight` with `Encoder.Policy.align`, which the helper
    scales by; *(verifier: the writer's `w & !15` gives 0 below 16)*).
  - `fn to_norm(x: i32, y: i32, w: u32, h: u32) -> Option<(f32, f32)>` (with `(vw, vh) =
    video_size(w, h)`: `None` when outside `0 ≤ x < vw`, `0 ≤ y < vh`; else `(x / vw, y / vh)` as
    `f32`).
  - `enum Gesture { Tap, LongPress { ms: u32 }, Swipe { to: (i32, i32), ms: u32 }, Scroll { dx:
    i32, dy: i32 } }`; `fn plan(g: &Gesture, at: (i32, i32), size: (u32, u32)) ->
    Result<Vec<Step>, &'static str>` with `struct Step { after: Duration, event: InputEvent }`
    (`after` counted from the gesture's start): Tap = down, up 50 ms later; LongPress = down, up
    `ms` later; Swipe = down, a move every 16 ms along the line, up at `ms`; Scroll = one
    `InputEvent::Scroll { x, y, h: dx, v: dy }`; pointers id 1, buttons 0, pressure 1.0 (up 0.0);
    `ms` outside `10..=5000` → `Err("ms must be 10..5000")`; an end point outside → `Err`.
  - `fn key_refused(keycode: u32) -> bool` (Decision 9's set and anything outside 1..=316).
  - `struct UserActivity` (`Arc<std::sync::Mutex<HashMap<String, Instant>>>` inside, `Clone`):
    `fn mark(&self, serial: &str, at: Instant)`, `fn busy(&self, serial: &str, now: Instant, pause:
    Duration) -> Option<Duration>` (`Some(remaining)` while within the pause).
  - `fn counts_as_his_input(frame: &Frame) -> bool` (Input pointer actions 0, 1, 2, 4; scroll;
    key; Control `ime`; not hover-move, not `focus`/`blur`/`resize`/`close`).
- Hub additions: `focused_on_phone: HashMap<String, (u32, Instant)>` (the window and time of the
  last frame lanternd forwarded or injected on that phone that moves its focus: every `focus`,
  from a window, the agent or a restore, and every pointer down, his or the agent's; Decision 10
  as corrected); `user: UserActivity`; a `JoinSet<()>`
  the action tasks run in (dropped, so aborted, with the hub). Every input action is a pending
  `Wait::Act` (deadline: its gesture's length + 2 s, or 2 s), so the in-flight cap, `timeout`,
  session and window ends and a gone agent treat it like any other request.

Behaviour:
- **His input:** in `on_client`, a window client's frame on its own stream for which
  `counts_as_his_input` holds marks `UserActivity` for that window's phone (before forwarding).
  *(Verifier, binding:)* in the same call and before his frame is forwarded, the hub stops every
  running `Act` of that phone: each task shares a `std::sync::Mutex<ActGate { stopped: bool,
  down: Option<(f32, f32)> }>` with the hub; the task takes the lock, checks `stopped`, `try_send`s
  its next frame and records whether a pointer is down, then releases; the hub takes the lock,
  sets `stopped`, and if a pointer is down `try_send`s the `Cancel` (id 1, at that point) on that
  task's window stream to the same helper sender, then aborts the task and answers its entry
  `user_active`. Then his frame is forwarded. So the helper always sees the agent's cancel before
  his first event, and no agent frame after it, on the multi-threaded daemon runtime (`main.rs`:
  `Runtime::new`). The task's own per-frame `busy` check stays as a second line.
- **Pause check** (every action, Decision 8, after the window/phone lookup and before anything is
  sent): `busy(serial, now, user_pause)` → `user_active` "user is using this phone; agent
  actions wait until <pause> s after the last input" with `retry_ms`.
- **`ReadTree { win }`:** window must exist and be `opened` (`no_window` / `not_opened`); its
  phone's link must be up; `rid` → send `ui_tree{id: rid, win}` on stream 0 to that phone's helper
  (`to_helper`), pending `Tree { serial, win }` with the `tree` limit. `UiTreeResult` from phone P
  on stream 0: the pending entry with that `id` must be a `Tree` of phone P and window `win`, else
  dropped (debug: id and serial); `error` → `AgentError { code: <its code or ui_unavailable>, msg:
  error }`; else `nodes.parse()` → `Tree { win, w, h, nodes, truncated }`, a parse error →
  `ui_unavailable` "the phone sent a tree Lantern can't use (<UiTreeError>)". `UiTree` on a
  window stream or from a window client, and `Agent*`/`Shot*` from a helper, are dropped with a
  debug line (type and size).
- **`Screenshot { win }`:** window exists and `opened`; `rid` → `shot{id: rid}` on stream `win`
  to its client (`send_to_client`), pending `Shot { win }` with the `shot` limit.
  `ShotResult` from that window's own client on its own stream with a matching pending `Shot {
  win }` → `Shot { win, w, h, scale, png }` or the error with its code; any other `shot_result`
  is dropped (debug), never forwarded to a helper and never a protocol error for the window.
- **Input actions** (`Tap`, `LongPress`, `Swipe`, `Scroll`, `Key`, `Type`): window exists,
  `opened` and its phone live; pause check; `size` given and ≠ `sizes[win]` → `stale_tree`
  "the window was resized since the tree was read; read it again"; a second action on a phone
  with a pending `Act` on any of its windows → `busy` *(verifier: per phone, not per window: the
  design's own reason for pausing the whole phone holds here too, one focused display and one
  Lantern keyboard per phone, so a tap in B during a `type_text` in A moves the keyboard and A's
  text is dropped)*; `to_norm` `None` → `outside` (message gives the video size); `plan` errors:
  `ms` → `bad_request`, an end point → `outside`;
  `Key` with `key_refused` → `refused_key` "<keycode> acts on the whole phone, not the window";
  `Type`: the phone's lock stretch open → `locked`; companion not `Ready` or its msg "keyboard off
  in Lantern settings" → `keyboard_unavailable`; text over `MAX_IME_TEXT` → `bad_request`.
  - Every action runs as one spawned task (`fn act(...)` in `ipc_agents.rs`) holding: that
    session's helper `Sender<Frame>` (so a new session never gets its frames), its frames with
    their delays, `UserActivity`, the serial, the pause, the `rid`, a clone of the hub's
    `events_tx`, and `restore: Option<u32>` (below). Before each frame after the first it checks
    `busy`; when busy it sends a pointer `Cancel` at the last point and reports `user_active`; a
    closed helper queue → `session_ended`; the end → `Done { win, w, h }`. It reports through
    `ClientEvent::AgentDone { rid, outcome }` only; the hub answers. `release(win)`,
    `session_down(serial)` and the agent's drop abort the matching `Act` tasks and answer them
    `window_closed` / `session_ended` (a dropped agent: no answer). *(Verifier: the agent's drop
    and the entry's deadline stop the task through the same `ActGate` as his input, cancel
    included, so no touch stays pressed; a window or session end needs no cancel.)*
  - Gestures: `plan(..)`'s steps. `Key`: key down then up (meta 0, repeat 0). `Type`: when
    `focused_on_phone[serial]` names another window, first `focus` (no token) on stream `win`,
    then `ime{commit, text}` after `ime_settle`; when it names this window but less than
    `ime_settle` ago, the commit waits out the rest; otherwise the commit at once. The hub
    updates `focused_on_phone` when it starts the task (`focus` or the gesture's down) and, for a
    restore, when it handles that task's `AgentDone`.
- **His window keeps the phone's focus (Decision 11):** when an action starts, if `Hub.focused`
  is window B ≠ `win` on the same phone, the task gets `restore: Some(B)` and sends `focus` on
  stream B to the same helper after its last frame (after `ime_settle` more when the last frame
  was a `Type`'s commit; the hub sets `focused_on_phone[serial] = (B, now)` when it receives that
  task's `AgentDone`). A window's own forwarded `focus`, and his forwarded pointer down, set
  `focused_on_phone`. The `Act` deadline adds `ime_settle` twice for a `Type`.

- [ ] **Step 1: Failing tests.**
  - Unit (`agent_input.rs`): `video_size_aligns_down` (721×1447 → 720×1440);
    `to_norm_maps_and_refuses_outside` ((360, 720) in 720×1440 → (0.5, 0.5); x = 720 in a
    721-wide display → `None` and x = 719 → `Some` *(verifier: the writer's x = 715 is inside the
    720-wide video and maps)*; -1 → `None`; a 10-wide display keeps width 10); `tap_plan` (down at 0 ms, up at 50 ms, id 1);
    `swipe_plan_moves_every_16_ms` (300 ms → down, 18 moves, up; last move at `to`);
    `long_press_plan`; `ms_out_of_range`; `phone_wide_keys_are_refused` (every listed code, 0,
    317 refused; 4, 66, 61, 67, 111, 122 allowed); `pause_window` (mark at t, busy at t+2.9 s with
    0.1 s left, free at t+3 s); `counts_as_his_input_table` (each frame kind).
  - `tests/agent.rs`:
    - `read_tree_relays_by_id`: `ReadTree` → helper gets `ui_tree{id: R, win}` on stream 0; the
      fake replies with the Task 1 golden's nodes → `Tree` with 2 nodes, `truncated: true`.
    - `ui_tree_names_a_window_never_a_display`: every `ui_tree` the helper received has `win` =
      an open window's id; the frame's JSON has no `display` key.
    - `tree_reply_for_another_id_or_phone_is_dropped`: replies with id R+1, and with id R from a
      second phone → nothing answered; the right reply answers once; a duplicate answers nothing.
    - `tree_timeout_then_late_reply_is_dropped` (tree limit 300 ms): `timeout`; the late reply is
      dropped and the next `ReadTree` gets its own reply.
    - `tree_error_codes_pass_through` (`ui_in_use` text "UI automation is in use by another
      tool", `no_content`, `busy`).
    - `oversize_tree_from_the_helper_is_refused`: 2001 nodes → `ui_unavailable`, no frame to the
      agent over `MAX_PAYLOAD`.
    - `session_end_answers_waiting_reads`: helper dies with a `ReadTree` and a gesture pending →
      both answered `session_ended` at once.
    - `screenshot_relays_by_id_and_stream`: the window client gets `shot{id: R}` on its stream,
      answers `shot_result` with a 1×1 PNG → `Shot` with that `png`; a `shot_result` on another
      stream or with another id → dropped and the window client is not dropped.
    - `window_gone_answers_waiting_shots`: client disconnects → `window_closed`.
    - `agent_input_goes_only_to_the_named_window`: two windows on one phone; `Tap` on w2 at
      (360, 720) of 720×1440 (the fake helper's `opened` says 720×1440) → the helper gets exactly
      pointer down and up on stream w2 with x = y = 0.5, id 1; nothing on stream w1 or 0.
    - `two_phones_agent_input_stays_on_its_phone`: phone A and B each with a window → a `Tap` on
      A's window reaches only helper A; helper B stays quiet (`assert_quiet`).
    - `input_before_opened_is_refused`: `not_opened`, the helper gets nothing.
    - `stale_size_is_refused`: `Tap { size: [1280, 800] }` after the helper sent `resized` 1000×1000
      → `stale_tree`; nothing sent.
    - `his_input_pauses_actions_on_every_window_of_that_phone`: user pause 60 s; his window w1
      sends a pointer down → an agent `Tap` on w2 (same phone) → `user_active` with `retry_ms` >
      0; a hover-move instead of the down → the tap goes through.
    - `reads_work_while_paused`: in the same state `ReadTree`, `Screenshot`, `ListWindows` are
      answered normally.
    - `other_phone_is_not_paused`: his input on phone A; a tap on phone B's window goes through.
    - `pause_ends`: user pause 1 ms; after his input and a 20 ms sleep the tap goes through.
    - `his_input_cancels_a_running_gesture`: `Swipe` 2000 ms on w2; after the first move his
      down on w1 → the helper gets a pointer `Cancel` on w2 **before** his down on w1, and no
      agent frame after it; the agent gets `user_active`. *(Verifier, the ordering half, and
      binding: run 50 times.)*
    - *(Verifier)* `gone_agent_and_deadline_cancel_a_pressed_pointer`: a `LongPress` 2000 ms whose
      agent disconnects after the down → the helper gets `Cancel` on that stream and nothing
      after; the same with the entry's deadline passing first (a test limit).
    - `second_gesture_on_a_phone_is_busy` *(verifier: renamed and widened)*: a 2000 ms `LongPress`
      running on w1 → a `Tap` on w1 or on w2 of the same phone → `busy`; on another phone's window
      it goes through.
    - *(Verifier)* `type_after_a_tap_waits_for_the_keyboard`: no PC-focused window; `Tap` on w2,
      then at once `Type` on w2 → the commit reaches the helper no sooner than `ime_settle` after
      the tap's down; `Type` on w1 after a `Tap` on w2 → `focus` on w1 first.
    - `phone_wide_keys_are_refused`: `Key { keycode: 26 }` and 3 → `refused_key`, the helper gets
      nothing; 4 → key down and up on the window's stream.
    - `type_focuses_then_commits_and_restores_his_focus`: his w1 has the PC focus (`focus` from
      w1's client); `Type` on w2 → the helper gets `focus` on w2, then `ime commit` on w2 (after the
      settle), then `focus` on w1 no sooner than `ime_settle` after the commit; the agent gets
      `Done`.
    - `agent_action_restores_his_window_focus`: same state, `Tap` on w2 → after the up, `focus`
      on w1 reaches the helper; with no PC-focused window, nothing extra.
    - `type_is_refused_while_locked_or_without_the_keyboard`: helper `locked{clipboard}` →
      `locked`; companion `ready` with msg "keyboard off in Lantern settings" → `keyboard_unavailable`.
    - `three_agents_get_their_own_trees`: three agents ask `ReadTree` on one window; the fake
      answers in reverse order → each agent gets the reply for its own call id.
    - `host_only_agent_frames_never_reach_a_helper`: across the whole test (open, tree, shot,
      inputs, type), every frame the fake helper received is `open`, `focus`, `close`, `ime`,
      `ui_tree` or Input; none is `agent*`, `shot*`.
    - `agent_paths_log_no_text` (capture, extending Task 4's): a tree with
      `zq7-agent-secret-5813` in `t`, `d`, `r` and `c`, a `Type` with it, a screenshot PNG
      containing it → no captured line contains it.
- [ ] **Step 2: Run** them; they fail.
- [ ] **Step 3: Implement** per the interfaces above.
- [ ] **Step 4: Run** the agent tests 3 times, the capture test 200 times filtered (`cargo test
  --offline -p lantern --test agent agent_paths_log_no_text -- --test-threads=1` in a loop), the
  workspace and the lints; all pass, fingerprint clean.
- [ ] **Step 5: Commit** `feat(daemon): agents read trees and screenshots by request id, act only
  in the window they name (touch pointer, keys, text), pause while Sahaj uses that phone, and
  hand his window the phone's focus back`.

---

### Task 6: `lantern mcp` and the device items

**Files:**
- Create: `host/lantern/src/mcp/mod.rs` (`pub fn run() -> anyhow::Result<u8>`), `mcp/rpc.rs`
  (pure JSON-RPC framing), `mcp/tools.rs` (pure: tool list, argument parsing, result rendering,
  snapshots), `mcp/link.rs` (the agent connection)
- Modify: `host/lantern/src/lib.rs` (`pub mod mcp;`), `host/lantern/src/main.rs` (`["mcp"]` →
  `runtime(lantern::mcp::run(), |_| 1)`; `USAGE` gains `| lantern mcp`; `["mcp", ..]` joins the
  usage-error arm, as `status` does)
- Test: unit tests in the `mcp` modules; `host/lantern/tests/mcp.rs` (new)
- Modify: `tools/device_test.py` (items 44–49, an `McpClient`), `tools/test_device_test.py`

**Interfaces:**
- Consumes: Task 1's types; Tasks 4–5's lanternd behaviour; `ipc::{runtime_dir,
  socket_path_in}`.
- Produces:
  - `mcp::rpc`: `pub enum Incoming { Request { id: serde_json::Value, method: String, params:
    serde_json::Value }, Notification { method: String }, Invalid { id: serde_json::Value, code:
    i64, msg: &'static str } }`; `pub fn parse(line: &[u8]) -> Incoming` (`-32700` parse error with
    id null, `-32600` for an array (batches are not part of 2025-06-18) or a non-object, `jsonrpc`
    must be `"2.0"`); `pub fn result(id, value) -> String`, `pub fn error(id, code, msg) ->
    String` (one line each, no newline inside).
  - Methods: `initialize` → `{"protocolVersion":"2025-06-18","capabilities":{"tools":{"listChanged":false}},"serverInfo":{"name":"lantern","version":<crate version>},"instructions":<one paragraph: read the tree first, screenshot as fallback, coordinates are window pixels, Sahaj's input pauses actions>}`
    whatever version the client asked; `notifications/initialized` and other notifications →
    nothing; `ping` → `{}`; `tools/list` → every tool with `name`, `description`, `inputSchema`
    (JSON Schema objects with `required`); `tools/call` → a `CallToolResult`; any other method →
    `-32601`.
  - `mcp::tools`: `pub fn list() -> serde_json::Value`; `pub fn call(name: &str, args:
    &serde_json::Value, snaps: &mut Snapshots) -> Result<AgentCall, ToolError>` (unknown tool →
    `-32602` as a protocol error; bad arguments → a tool result with `isError: true`); `pub fn
    render(name: &str, result: Result<AgentResult, AgentError>, snaps: &mut Snapshots) ->
    serde_json::Value` (`{"content":[…],"isError":bool}`); `pub struct Snapshots` (`next: u64`,
    `latest: HashMap<u32, Snapshot { n: u64, w: u32, h: u32, nodes: Vec<UiNode> }>`); `pub fn
    element(snaps, win, id: &str) -> Result<(i32, i32, [u32; 2]), ToolError>` (Decision 4: `n` must
    be the window's latest snapshot, the node must exist and have a non-empty bounds ∩ display,
    the point is that intersection's centre).
  - Tool arguments: `list_phones {}`; `connect_phone {serial}`; `disconnect_phone {serial}`;
    `list_apps {serial}`; `open_app {serial, package, user?}`; `close_window {window}`;
    `list_windows {serial?}`; `read_tree {window}`; `screenshot {window}`; `tap {window, element?
    | x, y}`; `long_press {window, element? | x, y, ms?}`; `swipe {window, from: element | [x, y],
    to: element | [x, y], ms?}`; `scroll {window, element? | x, y, dx?, dy}` (notches; `dy` < 0
    scrolls content up); `press_key {window, key: "back" | "enter" | "tab" | "escape" |
    "backspace" | "delete" | "up" | "down" | "left" | "right" | "space" | "page_up" | "page_down" |
    "move_home" | "move_end" | "menu" | <keycode integer>}` (names map to 4, 66, 61, 111, 67, 112,
    19, 20, 21, 22, 62, 92, 93, 122, 123, 82); `type_text {window, text}`.
  - Rendering: `read_tree` → one text item: JSON `{"window", "snapshot", "width", "height",
    "truncated", "note"?, "elements": [{"id":"<n>:<i>", "parent":"<n>:<p>"|null, "class", "text"?,
    "desc"?, "res"?, "bounds":[l,t,r,b], "flags":["clickable",…]}]}`, with `note` "the tree has no
    text; the app may draw its own content: use screenshot" when no node has `text` or `desc`;
    `screenshot` → an `image` item (`mimeType` `image/png`, `data` = the base64) plus a text item
    `{"window","width","height","scale"}`; errors → `isError: true` with one text item `{"error":
    code, "message": msg, "retry_ms"?}`; everything else → one text item with the result's JSON.
  - `mcp::link`: `pub struct Link` with `pub async fn call(&mut self, call: AgentCall, limit:
    Duration) -> Result<AgentResult, AgentError>`: connects lazily (`agent` first frame) to
    `socket_path_in(runtime_dir()?)`; one reader task matches `agent_reply.id` to a
    `HashMap<u64, oneshot::Sender>`; ids from 1, never reused in the process; on EOF or a read
    error every waiting call gets `not_connected` "lanternd closed the connection" at once and the
    next call reconnects; connect failure → `not_connected` "lanternd is not running"; a first
    reply `error{msg}` → `not_connected` "lanternd is older than this lantern; restart it (or
    install the same build)"; no reply within `limit` → `timeout`, and the id's map entry is
    removed then, so the late reply is dropped by id. Limits per call: lanternd's limit for that op
    (`TREE_LIMIT`, `SHOT_LIMIT`, `OPEN_LIMIT`, `CLOSE_LIMIT`, the gesture's `ms` + 1 s, a `Type`'s
    2 s + 2 × `IME_SETTLE`, else 2 s) plus `MCP_MARGIN = 5 s`. *(Verifier:)* `Link` also exposes
    a connection generation; `mcp::tools` keeps the window ids lanternd returned in the current
    generation and clears them, with every snapshot, when it changes (Decision 4).
  - `mcp::run`: a current-thread tokio runtime; stdin read with a `MAX_MCP_LINE` (1 MiB) cap per
    line (a longer line is discarded to its newline and answered `-32600` "message too large");
    each `tools/call` runs as its own task (calls are concurrent; replies may come out of order,
    matched by JSON-RPC id); all stdout writes go through one writer task, one line per message;
    EOF on stdin → wait at most 2 s for running calls, then exit 0. Logs: `mcp: call <tool>
    id=<rpc id> ok=<bool> ms=<t>` on stderr; never arguments or results.

- [ ] **Step 1: Failing tests.**
  - Unit: `parse_table` (valid request, notification, `jsonrpc` missing, array → `-32600`, bad
    JSON → `-32700`); `initialize_answers_2025_06_18`; `tools_list_shapes` (15 tools, each schema
    an object with `type: object` and its `required`); `element_resolves_to_clipped_centre`
    (bounds `[-20, 100, 740, 200]` in 720×1440 → (360, 150)); `old_snapshot_is_stale` (snapshots 3
    then 4 of window 7 → `"3:1"` fails `stale_tree` naming 4); `element_of_another_window_is_stale`;
    `empty_bounds_refused`; `press_key_names` (every name → its code; `"home"` → `bad_request`
    naming the allowed names); `render_tree_note`; `render_error`.
  - `tests/mcp.rs` (spawns `env!("CARGO_BIN_EXE_lantern") mcp` with the scratch environment of
    the Global Constraints; the test's in-process daemon from `start_daemon_parts` bound in that
    scratch runtime dir, `FakeHelper` as in `tests/agent.rs`):
    - `stdout_is_only_protocol`: `LANTERN_LOG=debug`; initialize, tools/list, a call with no
      lanternd running, a ping, an unknown method → every stdout line parses as a JSON-RPC 2.0
      response with the request's id; stderr holds the logs.
    - `no_lanternd_is_a_tool_error_not_a_crash`: `list_phones` → `isError: true`,
      `not_connected`.
    - `end_to_end_tree_tap_by_element`: daemon + fake helper with Settings open as window w (720×1440
      `opened`) → `read_tree` (the fake answers two nodes) → `tap {window: w, element: "1:1"}` →
      the helper gets down/up on stream w at the node's centre normalized; then the fake sends
      `resized` 1000×1000 and `tap {element: "1:1"}` → `stale_tree`.
    - `concurrent_calls_get_their_own_answers`: two `read_tree` calls sent before either reply;
      the fake answers them in reverse order → each JSON-RPC id gets its own window's tree.
    - `daemon_restart_fails_pending_and_reconnects`: a `read_tree` pending when the daemon is
      shut down → answered `not_connected` at once (within `STEP`, not after its limit); a new
      daemon on the same runtime dir → the next `list_phones` succeeds; *(verifier)* a `tap` on the
      window id listed before the restart → `no_window` "… list windows again" and the new
      daemon's helper gets nothing, although the new daemon has a window with that id.
    - `oversize_line_is_refused_and_the_server_goes_on`: a 2 MiB line → `-32600`; the next ping
      is answered.
    - `stdin_eof_exits_0`.
  - `tools/test_device_test.py`: `test_mcp_client_speaks_json_rpc` (the suite's `McpClient`
    against a fake `lantern` script on a scratch `PATH` that echoes canned responses: argument
    vector `["lantern", "mcp"]`, one JSON line per request, ids matched); `test_items_44_49_registered`
    (in `ITEMS` with these numbers and names, automatic or manual as listed, `STEPS` present for
    the manual one, each refuses `--nested` where it says so); `test_item_44_reads_a11y_setting_without_writing`
    (static: item 44's source issues `settings get secure accessibility_enabled` and never
    `settings put`); `test_uiautomator_holder_is_found_by_pidof` (static: item 49 finds and kills
    the holder with `pidof uiautomator`, never `pgrep -f`); `test_agent_items_leave_nothing`
    (each item's cleanup closes the windows it opened, disables the test screen, kills a holder,
    each in its own guarded step, inside `cleanup_block`).
- [ ] **Step 2: Run** them; they fail.
- [ ] **Step 3: Implement** `lantern mcp` per the interfaces, then the items (all on `SERIAL`,
  automatic unless marked, each opening its windows only through `McpClient` and closing them in
  cleanup; following `references/device-acceptance.md` §8):
  - **44 `agent_reads_settings_tree`:** `open_app` Settings → window id; `read_tree` → at least 50
    elements, at least one with text, `truncated` false; within 1 s after the read returns (the
    connection is held 2 s after the last read; "during" a 250 ms read cannot be timed from the
    PC) `settings get secure accessibility_enabled` reads `1`; 3 s after the read it reads the
    value read before the item
    (the item never writes it); then `adb shell uiautomator dump /data/local/tmp/lantern-ui-44.xml`
    exits 0 (the connection was released), the file is deleted without being read; the helper's
    logcat since the item start has `ui: attached` and `ui: detached` and no element text (checked
    against the texts the tree returned, compared in memory, never printed).
  - **45 `agent_taps_and_goes_back`:** `read_tree`, `tap` the element whose text is `Battery`
    (else `Storage`; the item fails, touching nothing, when neither is on the page) *(verifier:
    the writer's "first clickable entry with text in the top half" can be a suggestion card's
    dismiss button or a toggle, which changes a phone setting; these two are S9's `TARGETS`,
    sub-pages that change nothing, and Settings' top-page text may be in the public repo)*; wait
    (10 s) for a tree whose texts differ; `press_key back` → the top page's texts again;
    `screenshot` → a PNG of the window's video size (header read only); display 0's focused app
    (`dumpsys window displays`, the `mFocusedApp` line of display 0 only, compared, never
    printed) is the same before and after.
  - **46 `agent_types_into_test_screen`:** test screen enabled (once the companion is ready on
    the current link); `open_app` the companion; `tap` its EditText (from the tree:
    `editable` flag); `type_text` `lantern agent 46 ✓`; logcat `LanternTest` `text=lantern agent
    46 ✓` within 10 s; no line of the helper's or companion's logcat holds the text; cleanup
    disables the test screen. *(Verifier: this needs Decision 16's correction: the catalogue
    lists launcher apps, so the writer's `not_on_phone` for packages absent from it could refuse
    the companion.)*
  - **47 `his_input_pauses_the_agent`:** opens Settings with `lantern open --phone SERIAL`
    (`LANTERN_DEBUG_INPUT="scroll:0.5,0.5,-1;scroll:0.5,0.5,1;scroll:0.5,0.5,-1;scroll:0.5,0.5,1"`,
    steps 2 s apart; with `focus;` first under `--nested`, as the existing items do; refuses a
    locked desktop without `--nested`, where debug steps never start) as "his" window, and the
    companion's test screen (enabled once the companion is ready on the current link, disabled
    in cleanup) through `open_app` as the second window; while his steps run, an agent `tap` on the
    second window → `user_active`; 4 s after his last step → it goes through; a `read_tree` during
    the pause succeeds. *(Verifier: the writer's taps at 0.5,0.9 hit whatever Settings shows there;
    scrolls count as his input and change nothing; "a second app window" was unnamed, and a public
    item may only open Settings or the companion.)*
  - **48 `agent_open_takes_no_focus` (real desktop, unlocked; refuses `--nested` and a locked
    desktop):** refuses when Settings already has a Lantern window (a reuse would prove nothing);
    a KWin script reads the active window's class; the item opens Settings through
    `open_app`; once `opened`, the active window's class is unchanged (the `ACTIVE` script);
    `close_window`.
  - **49 `ui_automation_in_use_by_another_tool`:** first waits until `accessibility_enabled` reads
    the value it had before the suite's first agent read and at least 3 s have passed since the
    last `read_tree` *(verifier: a holder started while Lantern's connection is still attached
    crashes at start, exactly as S9 found, so `pidof` would never answer and the item would fail
    on a correct build)*; starts `adb shell uiautomator events` in the background (a holder),
    waits until `pidof uiautomator` answers, `read_tree` → `ui_in_use` with
    "in use by another tool"; the holder is still running afterwards; kill it by its pid; within
    5 s `read_tree` succeeds; cleanup kills any `uiautomator` pid it started (by pid, re-read with
    `pidof`).
- [ ] **Step 4: Run** the unit and `tests/mcp.rs` tests (3 times), the workspace, the lints, the
  suite self-tests (`Ran` 188 + the new ones) and syntax; fingerprint clean.
- [ ] **Step 5: Commit** `feat(mcp): lantern mcp, a stdio MCP server (2025-06-18 tools) over the
  agent connection, with element ids per snapshot; device items 44-49`.
- [ ] **Device check (DEFERRED to Task 7's run sheet).**

---

### Task 7: Docs, `acc.py a11y` and the acceptance run sheet

**Files:**
- Modify: `docs/protocol.md` (a section "Agents (MCP)": the agent connection, the seven new
  types, request ids, limits, pause rule, refused keys, the old-peer behaviour; the helper's
  `ui_tree` rules; the "Golden vectors" list), `README.md` ("AI agents (MCP)": what it can and
  can't do, how to register it, costs), `docs/HANDOFF.md`, `tools/device_test.py` docstring (49
  items), `tools/acc.py`, `tools/test_acc.py`

- [ ] **Step 1: Docs.**
  - `README.md`: registration snippets — Claude Code: `claude mcp add lantern -- lantern mcp`;
    Hermes: an `mcp_servers` entry with `command: lantern`, `args: [mcp]` (check the current key
    name with the `hermes-agent` skill before writing it); any MCP client: run `lantern mcp`
    over stdio. Costs in plain words: while an agent reads a tree, the phone's
    `accessibility_enabled` reads 1 and apps can see accessibility as on (Android does that, and
    puts it back about 2 s after the last read); another project's UI test or `uiautomator` on that
    phone crashes if it starts during those seconds, and Lantern reports "in use by another tool"
    when it is the other way round; an agent polling the tree all the time holds it all the time;
    his own input pauses agent actions on that phone for 3 s; agents can't press Home, power or
    volume keys (as Sahaj rules on Decision 9); the PIN is never readable by a tool; while the PC
    is locked an agent's new window shows up when he unlocks (as far as acceptance R7 confirms
    it; until R7 has run, say that it is untested and that the worst case is a `timeout` after
    20 s). *(Verifier: also say that `disconnect_phone` sets his per-phone "off" choice, which
    stays until he or an agent connects the phone again, and that an agent can operate any app
    in a Lantern window, Settings included, so a phone setting can be changed through Settings:
    that is the harness's call, not Lantern's.)*
  - `HANDOFF.md`: "Where things stand" gets Plan 8a on `plan8-mcp` (on top of the unmerged
    `plan7-saved-pin`; merge order Plan 5, 6, 7, 8a), "Plan 8a decisions" (1–19 above), Layout
    (`mcp/`, `UiTree`), "Still unverified" (Step 3's facts), Known minor issues (the ledger's
    deferred minors), "Next" (the 8a acceptance run, then 8b).
- [ ] **Step 2: `tools/acc.py a11y <serial>`** (read-only, in `READ_ONLY`): prints
  `accessibility_enabled: 0|1|UNKNOWN` and `bound services: N|UNKNOWN` (the count of bound
  services in `dumpsys accessibility` for user 0, never their names), exit 0 only when both read;
  self-tests with a fake `adb` on a scratch PATH (argument vectors, both outcomes, garbage, an
  `adb` error, and no service name in what it prints).
  *(Verifier, binding: also `tools/acc.py mcp <tool> [<json-args>]`, in `READ_ONLY` only for the
  `list_*`, `read_tree` and `screenshot` tools: one MCP session through `lantern mcp` (initialize,
  one `tools/call`, EOF) that prints the result's code (`ok` or the error code) and fixed counts
  only: windows, nodes, nodes with text, `truncated`, the PNG's IHDR size; never a text, a label,
  a package of user 10, or the PNG. A window id and an element id are printed (they are numbers).
  It refuses (`ABSENT`) when the named serial is not `ready` in `lantern status`. Self-tests with
  a fake `lantern` on a scratch PATH (argument vector `["lantern", "mcp"]`, each result word, a
  tree whose texts hold the run's marker that must not appear in the output, a hung `lantern mcp`
  answered by the tool's own limit). Without it no R step below is runnable by an agent
  controller: the controller's shell has no MCP client, and §9 forbids helper scripts embedded in
  HANDOFF.)*
- [ ] **Step 3: Write the run sheet** into HANDOFF as "Plan 8a device acceptance (pending)",
  following `references/device-acceptance.md` §9 (paste its rules into this task's dispatch and
  its reviewer's named risks). It runs after the Plan 7 sheet, in the same desk session if he
  likes, with its own marks in `~/lantern-acceptance`. No step asks for a PIN except where the
  Motorola is locked (none is planned: R2 starts with the Motorola unlocked). *(Verifier: step 0
  also counts the PIN attempts per path: none planned; if the Motorola locks during R2, an
  `open_app` meets Plan 7's path and its saved PIN (if he keeps one) is tried once automatically,
  which costs nothing when that PIN is right; he types it himself only if he chooses to. Every
  step starts with `acc.py attached <serial>` and is skipped, not failed, when the phone is
  absent; every step that opens a window closes it with `acc.py mcp close_window`; nothing in
  8a touches the PC or phone clipboard.)* Steps:
  - R0: tell him what it costs: windows open and close on his desktop; another project's UI
    test on the same phone must not run during R1–R5; `accessibility_enabled` flips while trees
    are read; nothing is typed into his apps (only the test screen).
  - R1: install (`build.py install`), Pass A on the Xiaomi (`--only 44 45 46 47 49`), then 48 on
    the real desktop.
  - R2 (Motorola, unlocked, with him): a work-profile app of his choice opened through `open_app`
    with `user: 10`; `read_tree` → record only the node count and whether any text came through
    (counts in the transcript, no text); the Intune profile's reaction (any notice on the phone;
    he says, nothing recorded beyond yes/no). *(Verifier: he types the package name into a file
    in the backup directory himself, or says which launcher entry; the controller passes it from
    the file and never echoes it, since a user-10 package is one of his installed apps.)*
  - R3: `acc.py a11y` before, within 1 s after a read and 3 s after, on both phones (counts
    only): his enabled accessibility services stay bound.
  - R4: *(verifier: rewritten.)* A dozing phone cannot occur while a Lantern session runs: the
    session journals stay-awake (`stay_on_while_plugged_in`), so a plugged phone with a session
    never sleeps by its own timeout. The step records that as "not reachable" and, if he has
    `screen_off = true`, reads `read_tree` and `screenshot` with the panel off (result codes only;
    S9 already read a tree with the panel off). The writer's "asleep by its own timeout" cannot be
    set up without ending the session.
  - R5: a resized window: read the tree, resize the window by hand, `tap` an element of the old
    tree → `stale_tree`; read again and tap → it lands (the item 45 way of judging).
  - R6: his typing after an agent action *(verifier: made concrete)*: B = the companion's test
    screen (enabled for the step, disabled after), A = Settings, both on the Xiaomi; he clicks
    into B's field and types `r6 one`; after 4 s of his quiet the controller runs `acc.py mcp tap`
    on a Settings element; he types ` two` in B without clicking again; the test screen's
    `LanternTest` line reads `r6 one two` (Decision 11). He says when he has typed each part.
  - R7: the locked PC (decides Plan 8c) *(verifier: made concrete)*: the controller starts one
    background command before he locks, `sleep 90; acc.py mcp open_app …Settings…; acc.py mcp
    read_tree …; acc.py mcp screenshot …; acc.py mcp tap …` with its output in a file of the
    backup directory; he locks the PC (Meta+L) within the 90 s and unlocks after 3 minutes; the
    controller reads the file (result codes only), then he says whether the Settings window is
    on his desktop and responds to a click. Every pass → 8c is not needed (the outline says what
    remains); any failure → write Plan 8c.
  - R8: a dialog not at 0,0: open a Settings dialog (e.g. a list choice), `read_tree`, tap the
    dialog's **Cancel** button by element: the dialog closes and the setting is unchanged
    *(verifier: tapping a choice changes a phone setting, an anti-goal; Cancel exercises the same
    bounds)*.
  - R9: his answer on Home (Decision 9): keep it refused (recommended), or try it once with a
    throwaway build to see where it lands.
  - R10: restore: each phone's per-phone choice (live, waiting, off, unplugged) exactly as this
    sheet's step 1 recorded it *(verifier: §9; the Plan 5 + 6 sheet's record is that sheet's
    own)*, test screen off, no Lantern window he didn't have, no `uiautomator` pid left on either
    phone.
- [ ] **Step 4:** run the host tests, `python3 tools/build.py all`, both suite self-tests and
  syntax; all pass, fingerprint clean.
- [ ] **Step 5: Commit** `docs: Plan 8a MCP server (protocol, README, HANDOFF decisions and the
  Plan 8a acceptance run sheet); acc.py a11y and acc.py mcp`.
- [ ] **Steps 6+ (acceptance, with Sahaj, after the final review):** run the sheet; record the
  results in HANDOFF in a separate docs commit.
