# Lantern MCP Server: outline of Plans 8a, 8b and 8c

Design: `docs/superpowers/specs/2026-11-22-lantern-mcp-design.md`. Each plan ends with software
Sahaj can use, then a device acceptance run with him at the desk.

## Why this split

- **8a is the whole loop an agent needs:** find a phone, open an app, read its tree or screenshot,
  act in it, and stay out of his way. With fewer pieces than that, an agent can't do anything
  useful. It also builds every mechanism the other parts reuse: the agent connection, request ids
  with a pending table and deadlines, the helper message pattern, and the pause rule.
- **8b adds only capabilities that ride on 8a's machinery:** unlock, clipboard and
  notifications. Each builds on a feature lanternd already has (Plan 7 unlock, the clipboard
  bridge, notification forwarding). 8b adds agent entry points to those features, two new helper
  request/reply pairs (a fresh lock read, a fresh clipboard read) and an in-memory list of the
  session's notifications *(verifier: the writer's "the notification list" does not exist yet)*.
  It adds no new transport.
- **8c may not be needed.** HANDOFF lines 1690–1698 (Plan 2 acceptance on a locked desktop)
  show that `lantern open` already got `opened` and a display while the PC was locked. The
  window's reader thread decodes without drawing (`window/mod.rs` `reader`), and Task 3 makes
  that thread answer `shot`. So an agent may already work on a locked PC through 8a's windows.
  Acceptance step R7 of 8a decides this. Writing agent-held windows and lanternd-side decoding
  before that evidence exists would build the design's biggest piece on an assumption.

## Plan 8a (written in full: `2026-11-23-lantern-mcp-a.md`)

`lantern mcp` (stdio, MCP 2025-06-18 tools). It covers:
- phones: list, connect, disconnect
- apps from the session catalogue; open with reuse and no focus taken; close; list windows
- the element tree (helper UiAutomation; flag 1 only; this window's display only; detach 2 s
  after the last read)
- screenshot (the window's last frame as PNG)
- tap, long press, swipe, scroll, key and text in the named window only
- his input pauses agent actions on that phone for 3 s

7 tasks.

## Plan 8b: unlock, clipboard, notifications (about 5 tasks)

**Goal:** an agent can ask for a locked phone to be unlocked, read and write the phone's
clipboard, and list and open notifications.

**Adds:** *(verifier: corrected against the design's "Settled after the builder check", which
wins over the text above it)*
- **`unlock_phone {serial}`.**
  - It first asks the helper for a fresh lock read: a **new stream-0 request/reply pair** (with
    8a's `rid`), not an existing message. Unlocked → "already unlocked".
  - Locked and no stretch open: lanternd opens one with a new `locked.reason` `"agent"`, which
    runs Plan 7's one automatic attempt with the saved PIN; a stretch whose automatic attempt was
    already used returns "saved PIN already tried; waiting for Sahaj" and shows Plan 4a's notice.
    Never a second attempt.
  - Results, as the design lists them: unlocked / already unlocked / waiting for Sahaj / the
    helper's failure reason. Never the PIN or the prompt's contents.
  - `"agent"` is a new `LockReason` value that only lanternd creates (the helper never sends it),
    so the protocol stays v1; `unlock.rs` and protocol.md's "Lock rules" learn it.
- **`read_clipboard {serial}` / `write_clipboard {serial, text}`.**
  - Read is a **fresh helper read** of the phone clipboard: a new stream-0 request/reply pair
    with a `rid` (today's `clip` is pushed by the helper only on a change, so it cannot answer a
    read). While the phone is locked it returns "phone locked" plus Plan 7's unlock outcome. A
    clip marked sensitive comes back with `sensitive: true`.
  - Write sets the phone clipboard only: not the PC clipboard, not other phones. Its echo is
    suppressed like a PC `clip`. Both work with `clipboard_sync = false`, so they cannot simply
    reuse the sync path, which is off then.
  - Clipboard text is redacted in every `Debug` and log, using a `UiText`-style type.
  - Writing is an action, so the pause applies. Reading is not.
- **`list_notifications {serial}` / `open_notification {serial, key}`.**
  - "Current" = forwarded during this session and not yet removed, whether or not a popup was
    shown. Today the hub keeps no such list: it hands each `notif` to the notifications task and
    drops the one of the focused window's app before that (`ipc.rs` `on_notif`). 8b adds an
    in-memory list per session in the hub, fed before that filter, cleared at session end, never
    on disk or in logs. With `notifications` off the tools say "notifications are off in Lantern
    settings".
  - Opening sends the existing `notif_open` request (as a click without a token) and answers
    with the window that opens. This reuses 8a's `Wait::Open` binding.
  - Notification text is redacted the same way as clipboard text.
- Device items for each, and a run sheet.

**Builds on 8a:**
- `AgentCall`/`AgentResult`/`AgentError` and new variants
- `ipc_agents.rs`'s `AgentState` (`rid`, `Pending`, `answer`, `expire_agents`)
- `UserActivity` for the pause
- `Wait::Open` and the spawned-window binding
- `mcp::tools` (`list`, `call`, `render`) and `mcp::link::Link`
- the agent paths' privacy tests

## Plan 8c: the locked PC (written only if 8a's R7 fails)

*(Verifier: consistent with his decision "agents keep working on a locked PC" in outcome, not in
mechanism. HANDOFF's Plan 2 acceptance shows a window opened on the locked desktop got `opened`,
a display and a KWin entry; only frames and configure acks were missing. If 8a ships and R7 has
not run, an agent's `open_app` on a locked PC most likely gets a working window; at worst it gets
`timeout` after 20 s with no reason given. It never hangs. Skipping the design's agent-held
windows is his call: it is in the open questions.)*

**Goal:** while Sahaj's PC is locked, an agent can open an app, read its tree, take a
screenshot and act. He sees nothing new on his lock screen. When he unlocks, the agent's windows
show up and keep working.

**Adds, as the design says, cut to what R7 shows is missing:**
- lanternd learns the PC is locked: `org.freedesktop.ScreenSaver` `GetActive` and
  `ActiveChanged` on the session bus. This needs a private-bus fake in tests, per the
  host-test-isolation reference.
- **Agent-held windows:** lanternd keeps the phone's display and stream for an agent with no
  window process. It decodes on demand with the stream's kept codec config, for `screenshot`.
  It hands the stream to a real window when he unlocks.
- The element tree on a locked PC needs nothing new. The helper's UiAutomation reads the
  phone's display whatever the PC does.

**Builds on 8a:**
- `Wait::{Open, Shot}`
- `shot_result`'s fields, so lanternd's decoder answers in the same shape the window does
- `window/shot.rs`'s `to_rgb`/`shot_png`. These are already pure, so lanternd can link them
- the open path's `Opener` (replaced by "open agent-held" while the PC is locked)

**If R7 passes, what remains for 8c is small:**
- A note in the README.
- One fix if a window opened on a locked PC shows up off-screen or unfocusable after unlock.
  Plan 2 saw a window that "never showed", so R7 records whether it appears.
