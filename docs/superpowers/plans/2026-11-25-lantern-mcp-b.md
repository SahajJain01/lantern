# Lantern MCP Server, Part B: Unlock, Clipboard and Notifications (Plan 8b) Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

> **Standing instruction for execution:** device steps are DEFERRED to one acceptance run with
> Sahaj at the end (Task 6's run sheet). Implementers write and run every host test, the helper
> and companion builds (needed before `cargo test` in a fresh worktree) and the suite's
> self-tests, and write each task's `device_test.py` items. They run no `build.py install`, no
> `device_test.py`, no `adb` (the one exception is the fingerprint check's read-only `adb
> devices`) and nothing against a phone, the real lanternd, the real session bus or KDE Wallet.
> They report each device step as DEFERRED, never as done.

**Goal:** An AI agent using `lantern mcp` can ask Lantern to unlock a locked phone and learn the
outcome, read and write the phone's clipboard, and list a phone's current notifications and open
one into its app's window. The PIN never reaches a tool, an agent write never touches the PC
clipboard, and an open notification takes no keyboard focus.

**Architecture:**
- **Five more tools on 8a's agent connection.** Each is one `agent_call` that lanternd answers
  exactly once through 8a's pending table (`rid`, deadline, `answer`). No new transport.
- **Helper:** two new stream-0 request/reply pairs with lanternd's `rid`: `lock_query` →
  `lock_state` (a fresh `dumpsys trust` read that also opens the helper's lock stretch when the
  phone is surely locked) and `clip_read` / `clip_write` → `clip_result` (a fresh read or a write
  of the phone clipboard on the existing `lantern-clip` thread).
- **Unlock:** lanternd never makes an unlock attempt for an agent. It makes the phone's lock
  known (the helper's `locked{reason:"agent"}` starts Plan 7's stretch, with its one automatic
  saved-PIN attempt) and then asks the unlock prompt how that stretch ends
  (`LockEvent::AgentAsk` → `AgentUnlock`, numbered by the `rid`).
- **Notifications:** the hub keeps each live session's forwarded notifications in memory (fed
  before the focused-window filter) and opens one through 8a's open path plus the existing
  `notif_open`.

**Tech Stack:** Rust (tokio, serde_json; no new crate), Java (helper, `app_process`), Python 3
(`tools/device_test.py`, `tools/acc.py`, `unittest`). Protocol stays v1: new message types and one
new `locked.reason` value only.

**Spec:** `docs/superpowers/specs/2026-11-22-lantern-mcp-design.md`. Binding, with this
precedence inside it: "Amendments from planning", then "Settled after the builder check", then
the sections above them. The split is in `docs/superpowers/plans/2026-11-23-lantern-mcp-outline.md`
("Plan 8b"); where this plan differs from the outline, "Decisions made in this plan" says so and
Task 6 writes the difference into the design as an amendment. Also read
`docs/superpowers/plans/2026-11-23-lantern-mcp-a.md` (8a: this plan builds on its Interfaces
blocks), `docs/protocol.md` ("Lock rules", "Text, clipboard, catalogue rules", "Notifications",
and 8a's "Agents (MCP)") and Plan 7's rules in `docs/HANDOFF.md` ("Plan 7 decisions").

**Out of scope:** the locked PC (Plan 8c, `2026-11-25-lantern-mcp-c.md`); the phone's shade from
before the session (needs a companion change; design, "Notifications"); the PC clipboard as a
tool; dismissing a notification; every Non-goal of the design.

## What this plan assumes about Plan 8a (check before Task 1)

Plan 8a was being built while this plan was written (branch `plan8-mcp`; only its Task 1 was
committed, `5c227e1`). This plan uses 8a's names as 8a's plan defines them. **Before Task 1 the
controller checks each line against 8a's final code and records every difference in the ledger
as a ruling**; an implementer who finds a name changed follows 8a's code and says so in its
report.

| # | Assumed (8a plan, Task) | Used by |
|---|---|---|
| A1 | `host/proto/src/agent.rs` has the private macro `redacting_string!`, `UiText`, `AgentCall`, `AgentResult`, `AgentError { code, msg, retry_ms }`, `agent::code::*` (verified at `5c227e1`) | Task 1 |
| A2 | `daemon/ipc_agents.rs`: `AgentState { rid, pending: BTreeMap<u64, Pending>, opens, apps, sizes }`, `Pending { cid, id, deadline, wait }`, `enum Wait { Open { serial, pkg, user, win: Option<u32> }, Close, Tree, Shot, Act }` *(verifier 8b: at HEAD `Wait` and `AgentState` are in `ipc_agents.rs`, not `ipc.rs`; `Wait` is `Open { serial, pkg, user, win }`, `Close { win }`, `Tree { serial, win }`, `Shot { win }`, `Type { serial, win, cancelled }`, `Act { serial, win, task, gate, helper }`; `AgentState` also has `reopens`, `pids`, `handback`, `spawned`, `owed`, `late_types`)*, `fn answer(&mut self, rid, Result<AgentResult, AgentError>)`, `fn reply_now(&mut self, cid, id, reply)`, `Hub::expire_agents`, `Hub::take_agent_opens` | Tasks 3, 4 |
| A3 | `AgentLimits` (a struct with `Default`, `Parts.agent_limits`, `Hub::set_agent_limits`) | Tasks 3, 4 |
| A4 | `session_down(serial)` answers every pending entry whose wait names that serial `session_ended` before it releases windows; a dropped agent's entries are removed unanswered *(verifier 8b: true, through `Hub::agents_session_down`, but that function lists the variants it answers (`Open`, `Tree`, `Type`, `Act` by serial; `Close`, `Shot` by window) and ends in `_ => {}`, so the compiler does not ask for new ones: Task 3 adds `Wait::Lock` and `Wait::Unlock` to that list and Task 4 adds `Wait::Clip`; `expire_agents`' match is exhaustive and `agents_release` needs none of them)* | Tasks 3, 4 |
| A5 | The pause check is one function over `UserActivity::busy(serial, now, user_pause)` answering `user_active` with `retry_ms` | Task 4 |
| A6 | An open spawns once per `serial|pkg:user` (`opens`), binds every pending `Open { win: None }` of that key at `Claim::New`, and answers every pending `Open { win: Some(w) }` at w's first `opened` (`Opened { win, reused: false }`), on its `error` (`open_failed` / `locked`), release (`window_closed`) or deadline (`timeout`) | Task 4 |
| A7 | `apps: HashMap<String, Apps>` with `entries: BTreeMap<(String, u32), (String /*label*/, bool)>` | Task 4 |
| A8 | `mcp::tools` (`list`, `call`, `render`, `Snapshots`, the known-window-id set cleared per connection generation), `mcp::link::Link::call(call, limit)`, `MCP_MARGIN` *(verifier 8b: all exist. The per-call limits are `mcp::tools::limit(&AgentCall)` (an op it does not name gets `OTHER_LIMIT`, 2 s); `mcp::mod` sends with `Link::call_on(call, limit, tools::names_window(&call).then_some(generation))`; `tools::KNOWN: [&str; 15]` lists the names; `render` ignores the tool name (every result but `Tree`/`Shot` is the `AgentResult` serialized, `op` included); `Snapshots::learn` makes every `Opened` window id known)* | Task 5 |
| A9 | `tests/agent.rs` has `FakeAgent` (`call`, `reply`), `FakeHelper`, `start_daemon_parts`, `open_window`, a recording fake `Opener`; `tests/common/agent_fixture.rs` holds the copies `tests/mcp.rs` uses *(verifier 8b: they all live only in `tests/common/agent_fixture.rs`, which `tests/agent.rs` and `tests/mcp.rs` both include with `#[path = "common/agent_fixture.rs"] mod agent_fixture;` (also `recording_opener`, `rig`, `limits_with`, `FakeHelper::assert_quiet`, `FakeAgent::ask`); `tests/agent.rs` holds no copies. `ClipHandle::test_pair()` exists (`clipboard/mod.rs`); `Parts` derives `Default` and every test literal uses `..Default::default()`)* | Tasks 3–5 |
| A10 | `tools/device_test.py` has `McpClient` and items 44–49 *(verifier 8b: 44–50: 8a's suite has 50 items and item 50 is `agent_types_while_his_window_is_focused` (the KWin focus item), so this plan's items are **51–54** throughout; 8a's agent items open windows through `agent_open(mcp, pkg, owed, item)`, close them with `agent_window_steps(lambda: mcp, wins)` and are listed in `AGENT_ITEMS`, which drives the run-end backstop `stop_agent_windows()`)*; `tools/acc.py` has `mcp <tool> [<json-args>]` and `a11y` | Tasks 5, 6 |
| A11 | 8a's refused keys do not include `KEYCODE_PASTE` (279) *(verifier 8b: confirmed: `agent_input::key_refused` refuses 272–276 and 280–284, not 279)* | Task 5 (item 51) |
| A12 | The helper's `Router` reads a request `id` for `ui_tree` as a non-negative long and treats a bad one as a protocol error that never quotes the value *(verifier 8b: confirmed: `Router.uiTree` takes `id instanceof Long && id >= 0`, else `"bad ui_tree"`)* | Task 2 |

## Decisions made in this plan (Sahaj may override)

1. **Tool names:** `unlock_phone {serial}`, `read_clipboard {serial}`, `write_clipboard {serial,
   text}`, `list_notifications {serial}`, `open_notification {serial, key}`. With 8a's 15 that
   makes 20.
2. **The helper sends `locked{reason:"agent"}`, not lanternd.** The outline has lanternd create
   the stretch. But a stretch ends only when the helper's own poll (`LockWatch`, every 2 s) reads
   the phone unlocked; a stretch the helper does not know about would never end after he unlocks
   the phone by hand, and `list_phones` would say `locked` and `type_text` would be refused until
   the session ends. So `lock_query` makes the helper read the lock and, on a sure read of
   locked with no stretch open, open its stretch with the new reason. The protocol stays v1 the
   way Plan 4c added `"session"`: one new value, one new golden.
3. **`unlock_phone` never makes an attempt and is bounded.** It answers `already_unlocked` (the
   fresh read says so), `unlocked` (the stretch ended in an unlock while it waited: Plan 7's
   saved PIN, or he typed the PIN or unlocked the phone by hand), or `waiting` with a `detail`
   from a fixed list: `no saved PIN` (the stretch had no automatic attempt), `saved PIN already
   tried` (its one automatic attempt was used before this call), or the reason the attempt it
   waited for ended with (`wrong PIN`, `unlock not confirmed`, `lock screen not reached`, `lock
   state unknown`, `busy`, `unlock failed`). With `waiting`, Lantern's "Unlock your {name}"
   notice is on his desktop. It waits only while an attempt is in flight: at most `UNLOCK_LIMIT
   = 80 s` (wallet `OP_LIMIT` 10 s + `HANDOFF_WAIT` 2 s + `ATTEMPT_LIMIT` 60 s + margin).
4. **`unlock_phone` is not paused by his input.** It injects nothing into a Lantern window: the
   attempt is Plan 7's own (display 0, the keyguard), the same one a PC copy triggers today.
5. **Clipboard on a locked phone waits for the unlock outcome** (design: "returns 'phone locked'
   plus Plan 7's unlock outcome"). Both tools answer the error `locked` with the message `phone
   locked; unlock attempted: unlocked` or `… waiting (<detail>)`, after the same wait as
   `unlock_phone`. Nothing is written and nothing is held for later: the agent retries.
6. **A sensitive phone clip is returned, marked `sensitive: true`** (design, "Clipboard": "no
   policy in Lantern, and the harness decides"). So an agent can read a password he copied on
   the phone. Clipboard sync still never sends such a clip to the PC. The switch for this is one
   helper constant, `AgentClip.RETURN_SENSITIVE`.
7. **The agent's write is suppressed once, not remembered.** `ClipSync` skips exactly the one
   phone change that echoes the agent's text. Using the PC echo memory (`lastFromHost`) instead
   would also swallow his own later copy of the same text on the phone, which the PC never had.
8. **Notification list:** per live session, at most `MAX_LISTED = 256` (the companion's own cap),
   oldest dropped first, an update replaces its entry in place. It is emptied when the session
   ends, when that phone's `notif_state` goes from ready to unavailable (the companion's key
   table is gone, so nothing listed could be opened), and when the `notifications` setting reads
   off. Never on disk, never in a log.
9. **`open_notification` sends nothing to an open window.** Plan 6's click path gives the window
   `focus` with the click's activation token; an agent has none, and a token-less `focus` makes
   the window ask for attention. The agent path sends only the helper's `notif_open`. It answers
   `Opened { win, reused }` when `notif_open` is queued (the phone gives no result for it).
10. **Limits** (each a `pub const`, tests pass smaller ones through `AgentLimits`): `LOCK_LIMIT =
    8 s` and `CLIP_LIMIT = 8 s` (the helper's `dumpsys trust` read is capped at 3 s and can queue
    behind one other read on `lantern-clip`), `UNLOCK_LIMIT = 80 s`; a notification open uses
    8a's `OPEN_LIMIT`.
11. **Device items 51–54** *(verifier 8b: 8a already has an item 50)* (Task 5) and the run sheet "Plan 8b device acceptance" (Task 6).

**Known minor issues, not folded** (HANDOFF, in code this plan extends; none is made worse):
`LockWatch.checkNow`'s read and `onLocked` are not atomic (a notice can show for up to 2 s after
an unlock that races the read; `LockWatch.query` has the same window); the session-up `dumpsys`
read delays `lantern-clip` by up to 3 s (a `lock_query` or `clip_read` then waits behind it,
inside the limits above); "any open error while locked is rewritten" (unchanged; an agent's
notification open sees the same `locked`).

## Global Constraints

- Phones: Xiaomi 11T Pro `20e9318` (swipe, Android 17), Motorola edge 50 pro `ZD222LMDFV` (PIN,
  Android 16, Intune work profile user 10). No root.
- **Protocol stays v1: new message types and one new enum value only.** Every existing golden
  keeps its bytes (`git diff --stat host/proto/golden` shows only new files). New helper types,
  stream 0 only: `lock_query`, `clip_read`, `clip_write` (lanternd → helper), `lock_state`,
  `clip_result` (helper → lanternd). New value: `locked.reason` `"agent"` (helper → lanternd).
  New `agent_call` ops and `agent_reply` results are host-only. The helper jar ships inside the
  same `lantern`, and `build.py install` restarts lanternd, which ends every helper: an old
  helper never meets a new lanternd.
- **Anti-goals, each a rule with the test that catches its breach:**
  - The PIN never reaches an agent. No tool result, error, log line or `Debug` carries a PIN, a
    dialog text or a wallet value: `AgentUnlock` holds an outcome and a `&'static str` from
    `agent::unlock_detail`; a helper reason outside the fixed list becomes `unlock failed`.
    Tests: Task 1 `unlock_detail_maps_unknown_reasons` (reason `"1234"` → `unlock failed`), Task
    3 `agent_ask_never_starts_a_lookup`, `repeated_asks_send_no_unlock`,
    `agent_unlock_paths_log_no_pin`.
  - No second automatic attempt. `AgentAsk` never starts a wallet lookup and never hands a PIN
    on. Tests: Task 3 `agent_ask_never_starts_a_lookup` (the fake Secret Service's call count
    does not change), `saved_pin_already_tried`.
  - An agent's clipboard write changes the phone clipboard only: no `ClipHandle::set`, no `clip`
    to any helper, no `ClipFan` change. Tests: Task 4 `agent_write_touches_only_its_phone`,
    `agent_clip_works_with_sync_off`.
  - An open notification takes no keyboard focus and raises nothing: no frame goes to an open
    window's client, and a spawned window gets no activation token. Tests: Task 4
    `open_notification_sends_nothing_to_the_window`, `open_notification_spawns_without_a_token`;
    device item 52 *(verifier 8b: renumbered)*.
  - No agent action while he is using that phone: `write_clipboard` and `open_notification` are
    actions (8a Decision 8); reads and `unlock_phone` are not. Tests: Task 4
    `his_input_pauses_write_and_open_notification`, `reads_and_unlock_work_while_paused`.
  - No phone setting is changed. Tests: helper `agent_clip_never_touches_settings` (static: the
    new and changed helper files hold no `Settings`, `ShellSettings` or `settings put` outside
    comments) *(verifier 8b: the four files Task 2's test names, `AgentClip.java`, `ClipSync.java`, `LockWatch.java`, `PhoneClipboard.java`: `Main.java`, which Task 2 also changes, already holds `new ShellSettings()` for `Cleanup.forget`)*.
- **Privacy:** no clipboard text, notification title or text in any log line, error string,
  `Debug` output, panic or assert message of lanternd, the helper or `lantern mcp`: sizes and
  counts only (with `key`, `pkg`, `user` for notifications, as Plan 6 logs them). Rust: agent
  clipboard text is `lantern_proto::ClipText` (`Debug` = `ClipText(<n> bytes)`); notification
  texts stay `NotifText`. The paths, named for the reviewers:
  - Write: MCP stdin → `mcp::tools::call` (`ToolError` names the argument, never its value) →
    `AgentCall::WriteClip` → `Control::ClipWrite` → helper `Router.clipWrite` (logs the byte
    count) → `AgentClip.write` → `Board.set`.
  - Read: `Board.read` → `Msg` field `text` (`Msg.toString` prints sizes) → `Control::ClipResult`
    (a decode error is reported by size only) → `AgentResult::Clip` → the agent socket (never
    logged) → MCP stdout.
  - Notifications: `Control::Notif` → the hub's list → `AgentNotif` → the agent socket.
  - A throw on the helper is logged and reported by exception class only, never `getMessage()`.
  Tests: Task 1 `redacting_debug_8b`, Task 2 `agent_clip_logs_sizes_only`, Task 4
  `agent_clip_and_notif_paths_log_no_text`, Task 5 `stdout_is_only_protocol` (8a's, extended).
- **Request ids (8a's rule, binding here):** `lock_query.id`, `clip_read.id`, `clip_write.id` are
  the hub's `rid`; the reply echoes it and the hub also checks the reply's phone against the
  pending entry. `LockEvent::AgentAsk.ask` is the same `rid`; `AgentUnlock.ask` echoes it and is
  taken only by a pending `Wait::Unlock` with that `rid`. A reply or answer after its entry is
  gone (deadline, session end, agent gone) is dropped and credited to nothing.
- **Bounded waits:** no handler awaits anything but 8a's `to_helper` (≤ 1 s). The lock-event
  channel is unbounded and carries no secret; `AgentAsk` adds at most one event per pending
  agent request (8a caps those at 16 agents × 8). The `AgentUnlock` channel is unbounded, one
  answer per ask, no secret. A prompt that is gone is answered `unlock_unavailable`, never waited
  for.
- **Plan 7’s locked-PC and reboot rules still apply:** an already authorized saved PIN may
  be tried once per stretch even while the PC is locked, but the wallet is never prompted
  and the PIN is never fetched by the MCP tool. A phone reboot starts a fresh session and
  uses Plan 7’s existing reconnect/reboot path; old asks are `session_ended`, never replayed.
- **Plan 7's rules are untouched except where this plan says:** `LockEvent` gains one variant,
  `unlock::run` and `unlock::spawn` gain one parameter, `Run` gains the ask bookkeeping. No
  change to the attempt state machine, `secrets.rs`, the hand-off numbers, `send_unlock` or any
  notice text. Every existing test in `tests/unlock.rs` passes unedited except for the new
  argument at `Rig::spawn_run`'s one call of `unlock::run`. *(verifier 8b: carrying the new receiver also edits the Rig's plumbing, not only adds to it: `spawn_run`'s return tuple, its two callers (`start_full`, `restart`) and the `Rig { .. }` literal; no `#[tokio::test]` body changes. `tests/tray.rs` calls `unlock::run` twice (about lines 581 and 638): both get `None` for the new argument)*
- **Host test isolation (binding, every task).** Paste
  `~/.hermes/skills/software-development/lantern-development/references/host-test-isolation.md`
  into `implementer-common.md`, with 8a's additions (a scratch `XDG_RUNTIME_DIR` (0700) for every
  spawned `lantern mcp`, the scratch XDG dirs, a dead `DBUS_SESSION_BUS_ADDRESS`, `LANTERN_ADB`
  at a missing scratch path, short `TMPDIR` such as `~/.hermes/cache/scratch/p8`). Unlock tests
  use `tests/unlock.rs`'s private bus and fake Secret Service only. Tests that pass by timing are
  a defect: wait on an observed frame or state with a deadline; limit tests pass small limits
  through `AgentLimits`.
- **Log assertions** use `tests/common::capture` (integration) or `crate::test_log` (unit) on a
  `current_thread` runtime; prove a new capture test with 200 filtered runs. The synthetic secret
  is `zq7-agent-secret-5813`; the synthetic PIN in unlock tests is the existing `2468`.
- **Fingerprint check (every implementer, every fix round),** real environment, before and after
  a full `cargo test --workspace --offline`: as in Plan 8a's Global Constraints.
- **The repo is public:** no installed app's name, no screen or notification text except the
  suite's synthetic ones (`Lantern test …`), no serial other than the two already in the repo.
- Commits: one per task (fix rounds add their own), the message given in the task, `git -c
  user.name='Sahaj Jain' -c user.email='jainsahaj@gmail.com' commit`, named paths only.

## Review Focus

1. **He unlocks the phone himself while `unlock_phone` waits** (types the PIN in the dialog, or
   unlocks on the phone): the call answers `unlocked` within the helper's poll, not at 80 s.
   Pinned by Task 3 `waiting_ask_is_answered_when_he_unlocks`.
2. **The phone's clipboard holds no text** (empty, an image, a file link) **or more than 1 MiB:**
   the read says which, never a crash, never a truncated text. Pinned by Task 2
   `read_empty_non_text_and_oversize`.
3. **He copies on the phone the same text an agent just wrote:** his copy still reaches the PC.
   Pinned by Task 2 `recopy_after_agent_write_is_sent`.
4. **A notification is gone between `list_notifications` and `open_notification`** (dismissed on
   the phone, the companion link dropped, the session restarted): `no_notification`, and no
   window is opened for it. Pinned by Task 4 `open_of_a_removed_notification_opens_nothing`.
5. **The phone reconnects, or lanternd's prompt has no session bus, while an unlock is asked:**
   `session_ended` at once in the first case, `unlock_unavailable` at once in the second, never
   a wait for the limit. Pinned by Task 3 `session_end_answers_waiting_unlocks`,
   `no_prompt_is_unlock_unavailable`.
6. **An agent calls `unlock_phone` in a loop on a locked phone with no saved PIN:** no `unlock`
   frame is ever sent, one notice is replaced (never stacked), every call is answered. Pinned by
   Task 3 `repeated_asks_send_no_unlock`.

---

## File Structure

```
host/proto/src/{agent.rs,lib.rs}, host/proto/tests/golden.rs, host/proto/golden/*.bin (8 NEW)                T1
android/helper/src/dev/lantern/helper/{Msg,Router,Main,LockWatch,ClipSync,PhoneClipboard}.java,
  AgentClip.java (NEW); test/…/{AgentClipTest (NEW),LockWatchTest,ClipSyncTest,RouterTest,ProtoTest}.java    T2
host/lantern/src/unlock.rs, src/daemon/{ipc.rs,ipc_agents.rs,mod.rs}, tests/{unlock.rs,agent.rs,tray.rs}     T3
host/lantern/src/daemon/{ipc.rs,ipc_agents.rs}, tests/agent.rs                                               T4
host/lantern/src/mcp/tools.rs, tests/mcp.rs, tools/device_test.py, tools/test_device_test.py                  T5
docs/protocol.md, README.md, docs/HANDOFF.md, the design doc, tools/acc.py, tools/test_acc.py                T6
```

Test commands (8a's): host `cd host && export PATH="$HOME/.cargo/bin:$PATH" && cargo test
--workspace --offline`; lint `cargo clippy --workspace --offline --all-targets -- -D warnings` and
`cargo fmt --check`; helper and companion `source ~/.local/opt/pd-toolchain/env.sh && python3
tools/build.py all`; goldens `git status --porcelain host/proto/golden` (the eight new files in
Task 1, nothing after); suite self-tests `TMPDIR=$(mktemp -d -p ~/.hermes/cache/scratch/p8)
python3 -m unittest tools/test_device_test.py -v` and `python3 -m unittest tools/test_acc.py -v`;
syntax `python3 -m py_compile tools/device_test.py && python3 tools/device_test.py --help`.
**Baseline:** before Task 1 the controller runs all of them at 8a's final head and writes the
counts (cargo passed/failed/ignored, helper and companion host-JVM tests, both `Ran N`) into the
ledger; every later count is compared with those.

---

### Task 1: Wire types and goldens (`host/proto`)

**Files:**
- Modify: `host/proto/src/agent.rs`, `host/proto/src/lib.rs` (`LockReason`, `Control` variants)
- Modify: `host/proto/tests/golden.rs` (doc block and eight cases); Create the eight goldens

**Interfaces:**
- Consumes: 8a's `redacting_string!`, `AgentCall`, `AgentResult`, `agent::code`; `NotifText`,
  `LockReason`, `MAX_CLIP`.
- Produces (all `pub`, `lantern_proto::…`):
  - `LockReason::Agent` (wire `"agent"`).
  - `ClipText` by `redacting_string!` (`new`, `expose`, `len`, `is_empty`; `Debug` =
    `ClipText(<n> bytes)`).
  - `enum LockRead { Locked, Unlocked, Unknown }` (`#[serde(rename_all = "snake_case")]`, `Debug,
    Clone, Copy, PartialEq, Eq`).
  - `enum UnlockOutcome { Unlocked, AlreadyUnlocked, Waiting }` (same derives and renaming).
  - `Control` variants, each documented with direction and "stream 0 only": `LockQuery { id: u64
    }` (`lock_query`), `LockState { id: u64, state: LockRead }`, `ClipRead { id: u64 }`,
    `ClipWrite { id: u64, text: ClipText }`, `ClipResult { id: u64, text: Option<ClipText>,
    sensitive: bool, code: Option<String>, error: Option<String> }` (`text`, `code`, `error`
    omitted when `None`, `sensitive` omitted when false, each with `#[serde(default)]`).
  - `AgentCall` variants: `Unlock { serial: String }`, `ReadClip { serial: String }`, `WriteClip
    { serial: String, text: ClipText }`, `ListNotifs { serial: String }`, `OpenNotif { serial:
    String, key: String }` (ops `unlock`, `read_clip`, `write_clip`, `list_notifs`,
    `open_notif`).
  - `AgentResult` variants: `Unlock { serial: String, outcome: UnlockOutcome, detail:
    Option<String> }` (`detail` omitted when `None`), `Clip { serial: String, text:
    Option<ClipText>, sensitive: bool }` (`text` omitted when `None`), `ClipWritten { serial:
    String }`, `Notifs { serial: String, notifs: Vec<AgentNotif> }`.
  - `AgentNotif { key: String, pkg: String, user: u32, label: Option<String>, title: NotifText,
    text: NotifText, when: u64 }` (`label` omitted when `None`; derives as `AgentApp`).
  - `agent::code`: `LOCK_UNKNOWN = "lock_unknown"`, `UNLOCK_UNAVAILABLE = "unlock_unavailable"`,
    `CLIP_UNAVAILABLE = "clip_unavailable"`, `NOTIFS_OFF = "notifs_off"`, `NOTIFS_UNAVAILABLE =
    "notifs_unavailable"`, `NO_NOTIFICATION = "no_notification"`.
  - `agent::unlock_detail`: `NO_SAVED_PIN = "no saved PIN"`, `SAVED_PIN_TRIED = "saved PIN
    already tried"`, and `pub fn of(reason: Option<&str>) -> &'static str` returning the reason
    itself for exactly `wrong PIN`, `unlock not confirmed`, `lock screen not reached`, `lock
    state unknown`, `busy`, and `unlock failed` for everything else (also `None`).

Goldens (exact values in the golden.rs doc block; every existing file unchanged):
`control_locked_agent.bin` (stream 0, reason `agent`); `control_lock_query.bin` (stream 0, id
51); `control_lock_state.bin` (stream 0, id 51, state `locked`); `control_clip_read.bin` (stream
0, id 52); `control_clip_write.bin` (stream 0, id 53, text `Lantern test ✓ "q"`);
`control_clip_result.bin` (stream 0, id 52, text `Lantern test ✓ "q"`, `sensitive: true`);
`control_clip_result_err.bin` (stream 0, id 53, `code: "locked"`, `error: "phone locked"`);
`control_agent_reply_unlock.bin` (stream 0, id 9, `ok: Unlock { serial: "20e9318", outcome:
Waiting, detail: Some("no saved PIN") }`).

- [ ] **Step 1: Failing tests** (unit tests in `agent.rs`/`lib.rs`, cases in `golden.rs`):
  - `agent_types_roundtrip_8b`: every new `AgentCall` and `AgentResult` variant encodes and
    decodes to itself through `Control::AgentCall`/`AgentReply`; `Unlock { detail: None }` has
    no `detail` key; `Clip { text: None }` no `text` key; `ClipResult` with only `id` encodes as
    `{"t":"clip_result","id":…}` and nothing else.
  - `lock_reason_agent_roundtrip`: `"agent"` ↔ `LockReason::Agent`; the three old values keep
    their strings.
  - `redacting_debug_8b`: `format!("{:?}", …)` of `Control::ClipWrite`, `Control::ClipResult`,
    `AgentCall::WriteClip`, an `AgentReply` holding `Clip` and one holding `Notifs` (title and
    text), each built with `zq7-agent-secret-5813`, contains neither that string nor `5813`.
  - `decode_error_quotes_nothing_8b`: a truncated `clip_write` and a truncated `agent_reply`
    with `Notifs`, each carrying the secret → `Control::decode`'s error text without it.
  - `unlock_detail_maps_unknown_reasons`: each of the six listed reasons maps to itself; `None`,
    `"1234"`, `"no saved PIN"` and `"zq7-agent-secret-5813"` map to `unlock failed`.
  - The eight golden cases compare bytes; the existing byte comparison is not edited.
- [ ] **Step 2: Run, see them fail:** `cargo test --offline -p lantern-proto`.
- [ ] **Step 3: Implement**; write the goldens once with `LANTERN_WRITE_GOLDEN=1 cargo test -p
  lantern-proto --test golden`, then check `git status --porcelain host/proto/golden` shows
  exactly the eight new files. Every `match` on `Control`, `AgentCall`, `AgentResult` or
  `LockReason` elsewhere in the workspace that the compiler now rejects gets the arm that keeps
  today's behaviour (`LockReason::Agent` is treated like the other reasons; new `Control` types
  fall into the existing "ignored" arms), nothing more.
- [ ] **Step 4: Run** the proto tests, the whole workspace and the lints; all pass.
- [ ] **Step 5: Commit** `feat(proto): lock_query/lock_state, clip_read/clip_write/clip_result,
  locked reason agent, and the agent unlock, clipboard and notification calls (v1, new types
  only) with goldens`.

---

### Task 2: The helper answers a fresh lock read and reads and writes the clipboard for an agent

**Files:**
- Create: `android/helper/src/dev/lantern/helper/AgentClip.java` (pure)
- Modify: `Msg.java` (`TYPES` += `lock_query`, `lock_state`, `clip_read`, `clip_write`,
  `clip_result`), `Router.java` (three stream-0 cases, three `Extras` methods), `LockWatch.java`
  (`query`), `ClipSync.java` (the one-shot agent echo), `PhoneClipboard.java` (implements
  `AgentClip.Board`), `Main.java` (wiring)
- Test: `AgentClipTest.java` (new; every case listed in its own `main()` case table, as the
  existing classes do), `LockWatchTest.java`, `ClipSyncTest.java`, `RouterTest.java`,
  `ProtoTest.java`

**Interfaces:**
- Consumes: Task 1's goldens; `LockState.read()` (`Boolean`, null = unknown), `LockWatch.onLocked`,
  `ClipSync`, `PhoneClipboard.post`, `Router.sendSession`, `Router.utf8Length`, `Proto.MAX_CLIP`.
- Produces (Java, package `dev.lantern.helper`):
  - `Router.Extras`: `default void lockQuery(long id) {}`, `default void clipRead(long id) {}`,
    `default void clipWrite(long id, String text) {}` (defaults reply nothing). Router calls
    them for `lock_query`, `clip_read`, `clip_write` on stream 0 only. Protocol errors, none
    quoting a value: a missing or negative `id` (`"bad lock_query"`, `"bad clip_read"`, `"bad
    clip_write"`, read as 8a's `ui_tree` reads its id); `clip_write.text` not a string or empty
    (`"bad clip_write"`); over `Proto.MAX_CLIP` UTF-8 bytes (`"clip_write.text of <n> bytes
    exceeds MAX_CLIP"`). `lock_state` and `clip_result` from the host, and any of the five on a
    window stream, are protocol errors by the existing default arms. A throwing handler is
    logged by class only.
  - `LockWatch`: `Boolean query(String reason)`: one `lock.read()`; on `TRUE` it calls
    `onLocked(reason)` (which does nothing inside a stretch or after `close`); returns the read
    (null = unknown). Blocks on `dumpsys`: never called on the control thread.
  - `ClipSync`: `void agentWrites(String text)` (sets the one-shot `agentEcho = text` and
    `lastFromHost = null`), `void agentWriteFailed()` (clears `agentEcho`). In `phoneChanged`,
    right after the stamp dedupe: when `agentEcho != null`, it is cleared, and if it equals
    `text` the change is skipped (nothing sent, nothing else changed); any other change goes on
    as today.
  - `AgentClip` (final class): `AgentClip(Board board, LockState lock, Consumer<String> onLocked,
    ClipSync sync, Consumer<Msg> send, Consumer<String> log)`; `static final boolean
    RETURN_SENSITIVE = true`; `void read(long id)`; `void write(long id, String text)`. Both run
    on the caller's thread (Main posts them to `lantern-clip`) and send exactly one
    `clip_result{id, …}`.
  - `AgentClip.Board` (interface): `Snapshot read() throws Exception` (null = the clipboard is
    empty or the system returned no clip); `void set(String text) throws Exception`.
    `AgentClip.Snapshot { final String text; final boolean sensitive; }` (`text` null = a clip
    without text).
  - `PhoneClipboard implements AgentClip.Board`: `read()` = `manager.getPrimaryClip()` with the
    text and `EXTRA_IS_SENSITIVE` taken as `changed()` takes them; `set(text)` =
    `manager.setPrimaryClip(ClipData.newPlainText("lantern", text))`; both throw
    `IllegalStateException` when the manager is absent; neither posts (the caller is already on
    `lantern-clip`).

`AgentClip.read(id)`:
1. `locked = lock.read()`. `TRUE` → `onLocked.accept("clipboard")`, reply `code:"locked"`,
   `error:"phone locked"`.
2. `board.read()` throws → `code:"clip_unavailable"`, `error:"the phone's clipboard could not be
   read (<exception class name>)"`.
3. No snapshot, or its text is null or empty: with `locked == null` → `code:"clip_unavailable"`,
   `error:"the phone's clipboard could not be read (lock state unknown)"` (a locked phone
   returns null for every read); else reply with no `text` (empty).
4. Text over `Proto.MAX_CLIP` UTF-8 bytes → `code:"too_large"`, `error:"the phone's clipboard
   holds more than 1 MiB of text"`.
5. Sensitive and `!RETURN_SENSITIVE` → reply with no `text` and `sensitive:true`. Otherwise
   `text`, plus `sensitive:true` when it is.
Log one line: `clip: agent read: <n> chars` (with `, sensitive` when it is), or `clip: agent
read: locked|empty|no text|too large|failed (<class>)`.

`AgentClip.write(id, text)`:
1. `lock.read()` is `TRUE` → `onLocked.accept("clipboard")`, reply `code:"locked"`,
   `error:"phone locked"`; nothing is written or held.
2. `sync.agentWrites(text)`, then `board.set(text)`; a throw → `sync.agentWriteFailed()`, reply
   `code:"clip_unavailable"`, `error:"the phone's clipboard could not be set (<exception class
   name>)"`.
3. Reply `clip_result{id}`. Log `clip: agent write (<n> chars) set on the phone`.

Main: one `AgentClip(phoneClip, lockState, lockWatch::onLocked, clipSync, router::sendSession,
Droid::log)`; `Extras.clipRead(id)` → `phoneClip.post(() -> agentClip.read(id))`;
`Extras.clipWrite(id, text)` → `phoneClip.post(() -> agentClip.write(id, text))`;
`Extras.lockQuery(id)` → `phoneClip.post(() -> { Boolean r = lockWatch.query("agent");
router.sendSession(Msg.of("lock_state").put("id", id).put("state", r == null ? "unknown" : r ?
"locked" : "unlocked")); })`, logging `lock: agent query: <state>`. Because `locked` is sent
inside `onLocked` before `query` returns, lanternd always reads `locked{agent}` before the
`lock_state` that reports it.

- [ ] **Step 1: Failing tests.**
  - `LockWatchTest`: `query_opens_a_stretch_only_on_a_sure_locked_read` (fake reads `TRUE` → one
    `locked` with reason `agent`, a poller running, returns `TRUE`; `FALSE` and null → nothing
    sent, returned as read); `query_inside_a_stretch_sends_nothing_more` (a stretch opened with
    `clipboard`, then `query("agent")` reading `TRUE` → no second `locked`); `query_after_close_
    sends_nothing`; `agent_stretch_ends_on_the_poll` (reads `TRUE`, then `FALSE` → `unlocked`
    once).
  - `ClipSyncTest`: `agent_echo_is_skipped_once` (`agentWrites("x")`, `phoneChanged("x", false,
    7)` → nothing sent; the listener's second fire with stamp 7 → nothing sent);
    `recopy_after_agent_write_is_sent` (after that, `phoneChanged("x", false, 8)` → sent once);
    `other_change_clears_the_agent_echo` (`agentWrites("x")`, `phoneChanged("y", …)` → `y` sent;
    then `phoneChanged("x", …, new stamp)` → sent); `failed_agent_write_clears_the_echo`;
    `agent_write_forgets_the_pc_echo` (`fromHost("p")`, `agentWrites("x")`, its echo, then
    `phoneChanged("p", …)` → `p` is sent).
  - `AgentClipTest` (fake `Board`, a `LockState` over a scripted `dumpsys` text as
    `ClipSyncTest` builds one, recording `onLocked`, `send` and `log`):
    `read_returns_text_and_id` (`clip_result` with the id, the text, no `sensitive` key);
    `read_marks_sensitive` (`sensitive: true` and the text); `read_empty_non_text_and_oversize`
    (no snapshot → no `text`, no `code`; a snapshot with null text → the same; `MAX_CLIP + 1`
    bytes of `é` → `too_large`, no `text`); `read_while_locked_reports_the_lock` (`onLocked` got
    `clipboard` once, `code` `locked`, the board was never read); `read_null_with_unknown_lock_is_
    unavailable`; `read_throw_names_the_class_only` (the board throws
    `IllegalStateException("zq7-agent-secret-5813")` → the error names the class and not the
    secret); `write_arms_the_echo_then_sets` (order: `agentWrites` before `set`; reply has only
    the id); `write_while_locked_writes_and_holds_nothing` (no `set`, `ClipSync.unlocked()`
    afterwards writes nothing); `write_throw_clears_the_echo`; `agent_clip_logs_sizes_only`
    (every captured log line of a read and a write of the secret holds its length and not the
    secret); `agent_clip_never_touches_settings` (static: `AgentClip.java`, `ClipSync.java`,
    `LockWatch.java` and `PhoneClipboard.java` with comments stripped hold no `Settings`,
    `ShellSettings` or `settings put`).
  - `RouterTest`: `lock_query_calls_extras_with_the_id`; `clip_read_calls_extras_with_the_id`;
    `clip_write_calls_extras_with_id_and_text`; `clip_write_over_max_clip_is_a_protocol_error_
    by_size`; `empty_clip_write_is_a_protocol_error`; `bad_ids_are_protocol_errors_without_the_
    value`; `agent_requests_on_a_window_stream_are_protocol_errors`;
    `lock_state_and_clip_result_from_the_host_are_protocol_errors`;
    `a_throwing_clip_write_handler_is_logged_by_class`.
  - `ProtoTest`: `goldenLockedAgentMatchesRust`, `goldenLockQueryMatchesRust` (decode: id 51),
    `goldenLockStateMatchesRust` and `goldenClipResultMatchesRust` (the Java encoding of the same
    fields equals the file's payload bytes, as `goldenNotifMatchesRust` does),
    `goldenClipWriteMatchesRust` (decode: id 53 and the text).
- [ ] **Step 2: Run** `source ~/.local/opt/pd-toolchain/env.sh && python3 tools/build.py helper`;
  the new tests fail.
- [ ] **Step 3: Implement** per the interfaces.
- [ ] **Step 4: Run** `python3 tools/build.py all` (helper count = the baseline + the new ones,
  companion unchanged), then `cargo test --workspace --offline` (the jar is embedded).
- [ ] **Step 5: Commit** `feat(helper): a fresh lock read that opens the stretch (reason agent),
  and a fresh clipboard read and a write for agents (one-shot echo, nothing held while locked,
  sizes-only logs)`.
- [ ] **Device check (DEFERRED to Task 6's run sheet, items 51, 53 and 54).**

---

### Task 3: `unlock_phone` in lanternd: the fresh read, the stretch and the prompt's answer

**Files:**
- Modify: `host/lantern/src/unlock.rs` (`LockEvent::AgentAsk`, `AgentUnlock`, the asks in `Run`),
  `host/lantern/src/daemon/ipc_agents.rs` and `ipc.rs` (`Unlock` call, `LockState` arm,
  `Wait::{Lock, Unlock}`, `Hub::agent_unlock`), `host/lantern/src/daemon/mod.rs`
  (`Parts.agent_unlocks`, the select arm, `run()` wiring)
- Test: `host/lantern/tests/unlock.rs`, `host/lantern/tests/agent.rs`, `host/lantern/tests/tray.rs` (its two `unlock::run` calls only) *(verifier 8b: it does not compile otherwise)*

**Interfaces:**
- Consumes: Task 1; A2–A4, A9; `Hub::lock_event`, `Hub.lock_events`, `Hub.prompt_gone`,
  `Link.locked`; in `unlock.rs`: `Run`, `PhoneLock`, `Auto::busy`, `show_locked`,
  `attempt_over`, `end_stretch`.
- Produces:
  - `unlock.rs`: `pub struct AgentUnlock { pub ask: u64, pub outcome: UnlockOutcome, pub detail:
    Option<&'static str> }` (`Debug, Clone, PartialEq, Eq`); `LockEvent::AgentAsk { serial:
    String, ask: u64 }`; `run(…, saved, agent: Option<mpsc::UnboundedSender<AgentUnlock>>)` (new
    last parameter); `spawn(events, view, pins, agent: mpsc::UnboundedSender<AgentUnlock>)`.
  - `PhoneLock` gains `asks: Vec<u64>` (asks waiting for the attempt in flight) and `auto_used:
    bool` (a saved PIN was handed on in this stretch; set where `Auto::Sent` is set, cleared in
    `on_locked` when a stretch starts).
  - `Run::attempt_over(&mut self, serial: &str, why: &'static str)` (new parameter: how the
    attempt ended, a value of `agent::unlock_detail`); every existing call site passes one, by
    this table:

    | Call site (today's code) | `why` |
    |---|---|
    | `on_lookup`, the PIN not handed on (any "not used" reason, `busy` included) | `NO_SAVED_PIN` |
    | `lookup_died` | `NO_SAVED_PIN` |
    | `on_result`, an automatic attempt's result | `unlock_detail::of(reason)` |
    | `on_result`, a typed PIN's result | `unlock_detail::of(reason)` |
    | `on_result`'s orphan branch (a result for no attempt) that dropped a typed PIN | `"unlock not confirmed"` *(verifier 8b: that result belongs to an attempt that expired, and Plan 7 logs the dropped PIN's own result as unknown; `of(reason)` would credit the old attempt's reason, e.g. `wrong PIN`, to asks waiting on the new one)* |
    | `on_not_sent` (saved or typed) | `"unlock failed"` |
    | `expire` (saved or typed) | `"unlock not confirmed"` |
    | `on_connected` | `"unlock not confirmed"` |
  - `daemon/ipc.rs`: `AgentLimits` gains `lock: Duration`, `unlock: Duration`, `clip: Duration`
    (`Default` = `LOCK_LIMIT`, `UNLOCK_LIMIT`, `CLIP_LIMIT`, `pub const` beside 8a's); `Wait`
    gains `Lock { serial: String }` and `Unlock { serial: String, clip: bool }` *(verifier 8b: `Wait` is in `daemon/ipc_agents.rs`; `AgentLimits` has a hand-written `Default` impl, which gets the three fields)*.
  - `Hub::agent_unlock(&mut self, answer: AgentUnlock)` (the run loop calls it).
  - `fn await_unlock(&mut self, rid: u64, serial: &str, clip: bool)` in `ipc_agents.rs` (Task 4
    calls it for a locked clipboard).
  - `Parts.agent_unlocks: Option<mpsc::UnboundedReceiver<AgentUnlock>>`.

The prompt (`unlock.rs`), on `AgentAsk { serial, ask }`:

| State of that phone | What the prompt does |
|---|---|
| No stretch open | answers `Unlocked` (the helper's `locked` reached the prompt before this ask, so the stretch has ended since) |
| Stretch open, an attempt in flight (`auto.busy()` or `typed.is_some()`) | pushes `ask` to `asks`; nothing else |
| Stretch open, nothing in flight | `show_locked(serial)`, answers `Waiting` with `SAVED_PIN_TRIED` when `auto_used`, else `NO_SAVED_PIN` |

Waiting asks are answered in exactly two places: `end_stretch(serial)` drains `asks` with
`Unlocked` (detail `None`); `attempt_over(serial, why)` drains them with `Waiting` and `why`
(after an `end_stretch` in the same handler the list is already empty). An answer is one
`send` on `agent`; with `agent` `None` or its receiver gone, the ask is dropped (logged once at
debug). `AgentAsk` never calls `lookup`, `hand_on`, `begin_asking` or `want_dialog`. The asks of
a phone are dropped unanswered at `on_connected` only after `attempt_over` has drained them
(the hub has already answered them `session_ended`).

The hub:
- **`Unlock { serial }`:** no live link → `not_connected` (`no_phone` for a serial the view does
  not list); `lock_events` is `None` or `prompt_gone` is set → `unlock_unavailable` "Lantern's
  unlock prompt is not running"; else `rid`, `lock_query{id: rid}` to that phone's helper
  (`to_helper`), pending `Wait::Lock { serial }` with the `lock` limit. No pause check (Decision
  4).
- **`LockState { id, state }` from phone P on stream 0:** the pending entry `id` must be a
  `Wait::Lock` of P, else dropped (debug: id and serial). `Unlocked` → `Unlock { serial,
  outcome: AlreadyUnlocked, detail: None }`. `Unknown` → `lock_unknown` "the phone's lock state
  could not be read; try again". `Locked` → `await_unlock(rid, P, false)`.
- **`await_unlock(rid, serial, clip)`:** with no prompt (as above) it answers at once: the tool
  `unlock_unavailable`, a clipboard call `locked` "phone locked; Lantern's unlock prompt is not
  running". Else the entry's wait becomes `Wait::Unlock { serial, clip }`, its deadline now +
  the `unlock` limit, and `LockEvent::AgentAsk { serial, ask: rid }` is sent. *(verifier 8b: `Hub::lock_event` swallows a failed send and only sets `prompt_gone`, so right after this send a set `prompt_gone` answers the entry at once exactly as "no prompt" above; otherwise an ask the prompt never received waits out the 80 s, against Bounded waits)*
- **`agent_unlock(AgentUnlock { ask, outcome, detail })`:** the pending entry `ask` must be a
  `Wait::Unlock`, else dropped (debug). `clip: false` → `Unlock { serial, outcome, detail }`.
  `clip: true` → `AgentError { code: locked, msg }` with `msg` `phone locked; unlock attempted:
  unlocked` for `Unlocked`, else `phone locked; unlock attempted: waiting (<detail>)`.
- Deadlines: `Wait::Lock` → `timeout` "the phone did not answer the lock read"; `Wait::Unlock` →
  `timeout` "the unlock did not finish within <limit>" *(verifier 8b: `expire_agents` words each limit with `span(l.…)`, so this is `span(l.unlock)`: "80 s" by default, "300 ms" under a test's limit)*. Session end → `session_ended` (A4). A late
  `lock_state` or `AgentUnlock` finds no entry.
- `LockState`, `ClipResult` on a window stream, and `LockQuery`/`ClipRead`/`ClipWrite` from a
  helper or a window client, are dropped with a debug line (type and size) like 8a's host-only
  types. *(verifier 8b: `on_helper`'s window-stream drop list is a `matches!` the compiler does not check: the five new types are added to it by hand, else a helper's `lock_state`/`clip_result` on a window stream reaches the window client; its stream-0 host-only arm gets `LockQuery`, `ClipRead`, `ClipWrite`. A window client's frames already pass only `client_frame_for_helper`'s whitelist (`focus`, `resize`, `close`, `ime`, input), so its new types are dropped there (with that path's existing warn) with no change)*
- Logs (info): `agent unlock asked serial=… rid=…`, `agent unlock answered rid=… outcome=…
  detail=…`; nothing else new.

Run loop (`daemon/mod.rs`): `run()` creates `mpsc::unbounded_channel::<AgentUnlock>()`, passes
the sender to `unlock::spawn` and the receiver as `Parts.agent_unlocks` (only when the prompt
started). `drive` gets one arm: `answer = agent_unlocks.recv(), if agent_unlocks.is_some()` →
`hub.agent_unlock(answer)`; a closed channel sets it to `None`.

- [ ] **Step 1: Failing tests.**
  - `tests/unlock.rs` (the `Rig` gains `answers: mpsc::UnboundedReceiver<AgentUnlock>` and an
    `ask(serial, n)` helper sending `LockEvent::AgentAsk`; `next_answer()` waits with a
    deadline):
    - `ask_without_a_stretch_is_unlocked`.
    - `ask_with_no_saved_pin_shows_the_notice_and_waits_for_him`: `Locked`, the notice, `ask` →
      `Waiting`/`no saved PIN`; the fake server saw the "Unlock your Test Phone" notice
      replaced (same id), not a second one.
    - `ask_during_the_saved_attempt_gets_its_result`: `remember_view`, a saved item, `Locked`
      with reason `Agent`, the PIN is handed on, `ask`, then `result(true, None)` → `Unlocked`;
      the same with `result(false, Some("wrong PIN"))` → `Waiting`/`wrong PIN`; with
      `result(false, Some("zq7-agent-secret-5813"))` → `Waiting`/`unlock failed`.
    - `saved_pin_already_tried`: after that failed attempt, a second `ask` → `Waiting`/`saved
      PIN already tried`, answered at once, and no second PIN is handed on
      (`assert_no_pin_within`).
    - `agent_ask_never_starts_a_lookup`: `remember_view` with a saved item, a stretch whose
      lookup already ended "not used" (wallet locked) → three asks → the fake Secret Service's
      call list is unchanged and no PIN is handed on.
    - `waiting_ask_is_answered_when_he_unlocks`: an ask waiting on a typed PIN (he clicked and
      typed; the PIN was handed on) → `Unlocked { .. }` event (the helper's poll) → `Unlocked`;
      and an ask waiting on a saved attempt → `LockEvent::Unlocked` → `Unlocked`.
    - `asks_are_answered_on_every_attempt_end`: one case per row of the `why` table (not sent,
      expiry with a small `attempt_limit`, a new session, the lookup "not used"), each answering
      the waiting ask with that row's detail.
    - `two_asks_get_their_own_numbers`: asks 7 and 9 waiting on one attempt → two answers
      carrying 7 and 9.
    - `ask_for_another_phone_is_independent` (`two_view`: A in an attempt, B unlocked → B's ask
      is `Unlocked` at once, A's still waits).
    - `repeated_asks_send_no_unlock`: 20 asks on a locked phone with no saved PIN → 20
      `Waiting` answers, no PIN handed on, the notice count on the fake server stays 1
      (replaces only).
    - `agent_unlock_paths_log_no_pin` (capture): a saved-PIN attempt with asks → no captured
      line and no `Debug` of `AgentUnlock` or `LockEvent::AgentAsk` holds `2468`.
  - `tests/agent.rs` (a daemon with `Parts.lock_events` set and a test-held `agent_unlocks`
    sender, so the test plays the prompt):
    - `unlock_of_an_unlocked_phone`: `Unlock` → the helper gets `lock_query{id: R}`; it answers
      `lock_state{R, unlocked}` → `Unlock { outcome: AlreadyUnlocked }`; no `LockEvent` was sent.
    - `unlock_of_a_locked_phone_asks_the_prompt`: the helper answers `locked{agent}` then
      `lock_state{R, locked}` → the test's lock-event receiver gets `Locked { reason: Agent }`
      then `AgentAsk { ask: R }`; the test sends `AgentUnlock { ask: R, Unlocked }` → `Unlock {
      outcome: Unlocked }`; with `Waiting`/`no saved PIN` → that outcome and detail.
    - `lock_unknown_is_reported`; `lock_reply_for_another_id_or_phone_is_dropped`;
      `lock_read_times_out_and_the_late_reply_is_dropped` (lock limit 300 ms).
    - `unlock_answer_for_another_ask_is_dropped`: `AgentUnlock { ask: R + 1 }` answers nothing;
      a duplicate of the right one answers nothing more.
    - `unlock_times_out` (unlock limit 300 ms) → `timeout`; the late `AgentUnlock` is dropped
      and the agent's next call gets its own reply.
    - `session_end_answers_waiting_unlocks`: the helper dies with one entry waiting on
      `lock_state` and one on the prompt → both `session_ended` at once.
    - `no_prompt_is_unlock_unavailable`: a daemon without `lock_events` → `unlock_unavailable`
      and the helper gets no `lock_query`; with `lock_events` set but its receiver dropped,
      after one event has been refused → the same.
    - `unlock_is_not_paused` (his input 1 ms ago, user pause 60 s) → the `lock_query` goes out.
    - `unlock_never_sends_an_unlock_frame`: across the tests above, the fake helper received no
      `unlock`.
- [ ] **Step 2: Run** `cargo test --offline -p lantern --test unlock --test agent`; the new
  tests fail (and `Rig::spawn_run` does not compile until `run` takes the new argument).
- [ ] **Step 3: Implement** per the interfaces and the two tables.
- [ ] **Step 4: Run** both test binaries 3 times, the capture test 200 times filtered, the
  workspace and the lints; all pass, fingerprint clean. `git diff` of `tests/unlock.rs` shows
  additions, the one changed `unlock::run` call and the Rig plumbing named in Global Constraints only *(verifier 8b: and `tests/tray.rs` its two calls only)*.
- [ ] **Step 5: Commit** `feat(unlock, daemon): unlock_phone asks for a fresh lock read, lets
  the helper open the stretch (reason agent) and reports how Plan 7's attempt ended; never an
  attempt of its own`.

---

### Task 4: Clipboard and notification tools in lanternd

**Files:**
- Modify: `host/lantern/src/daemon/ipc_agents.rs`, `host/lantern/src/daemon/ipc.rs` (`ClipResult`
  arm; the list fed in `on_notif`, pruned at `NotifRemoved`, `NotifState`, `session_down`; `Wait::
  {Clip, Open.notif}`)
- Test: `host/lantern/tests/agent.rs`, unit tests in `ipc_agents.rs`

**Interfaces:**
- Consumes: Task 1; Task 3's `await_unlock`, `AgentLimits.clip`; A2, A4–A7; `valid_notif_key`,
  `Link.notif`, `Hub.settings`, `Hub.access_note`, `ipc::NOTIFS_OFF`.
- Produces:
  - `Wait::Clip { serial: String, write: bool }`; `Wait::Open` gains `notif: Option<String>`
    (the key to open once the window is up; `None` at every 8a construction site).
  - `AgentState.notifs: HashMap<String /*serial*/, Vec<Listed>>` with `struct Listed { key, pkg,
    user, title: NotifText, text: NotifText, when: u64 }` and `pub const MAX_LISTED: usize =
    256`.
  - `Hub::on_notif` takes `when: u64` (the `Notif` arm passes it instead of dropping it).
  - `fn notifs_on(&mut self) -> bool`: the `notifications` setting (no settings: on); reading
    off empties every list.

Clipboard:
- **`ReadClip { serial }`:** live link (`not_connected` / `no_phone`); `rid`, `clip_read{id:
  rid}` to the helper; pending `Wait::Clip { serial, write: false }`, the `clip` limit. No pause
  check.
- **`WriteClip { serial, text }`:** live link; pause check (`user_active`); empty text →
  `bad_request` "text is empty"; over `MAX_CLIP` bytes → `too_large` "text is over 1 MiB";
  `clip_write{id: rid, text}`; pending `Wait::Clip { serial, write: true }`.
- **`ClipResult { id, text, sensitive, code, error }` from phone P on stream 0:** the pending
  entry `id` must be a `Wait::Clip` of P, else dropped (debug: id and serial). `code ==
  `"locked"` → `await_unlock(rid, P, true)`. Map `too_large` to `too_large` with the fixed
  message "the phone’s clipboard holds more than 1 MiB of text"; map every other non-empty
  code to `clip_unavailable` with the fixed message "the phone’s clipboard is unavailable".
  Never echo the helper’s `error` field. No code: a write → `ClipWritten { serial }`; a read
  → `Clip { serial, text, sensitive }`, except a `text` over `MAX_CLIP` → `clip_unavailable`.
  Deadline → `timeout` "the phone did not answer the clipboard request".
- Nothing here calls `clip_on`, `on_phone_clip`, `on_pc_clip`, `ClipFan` or `ClipHandle`: the
  tools work with `clipboard_sync = false`, and the PC and the other phones never see an agent
  write. The existing `Clip` arm is unchanged.

Notifications:
- **Feeding the list:** in `on_notif`, after the validity checks and before the focused-window
  check, when `notifs_on()`: a `Listed` with that key replaces the phone's entry in place, else
  it is pushed, and the oldest entry is dropped past `MAX_LISTED`. `NotifRemoved` with a valid
  key removes it. `session_down(serial)` removes the phone's list. A `notif_state` going from
  ready to unavailable empties it (where `session_ended(serial, session)` is called today).
- **`ListNotifs { serial }`:** live link; `!notifs_on()` → `notifs_off` "notifications are off
  in Lantern settings"; `Link.notif` is `Some((Unavailable, msg))` → `notifs_unavailable` with
  the access note for that phone if there is one, else `msg`, else "the phone's notifications
  are unavailable"; else `Notifs { serial, notifs }`, oldest first, `label` from 8a's
  `apps[serial].entries[(pkg, user)]` (`None` when absent).
- **`OpenNotif { serial, key }`:** `!valid_notif_key(key)` → `bad_request` "key is not a
  notification key"; live link; `notifs_off` as above; pause check; no entry with that key in
  the phone's list → `no_notification` "no current notification with that key; list them
  again". With the entry's `(pkg, user)` and the registry key `serial|pkg:user`:
  - claimed by window W and `opened(W)`: `notif_open{key, win: W}` to the helper (`to_helper`),
    answer `Opened { win: W, reused: true }`; nothing is sent to W's client;
  - claimed by W, not yet opened: pending `Wait::Open { serial, pkg, user, win: Some(W), notif:
    Some(key) }` with the `open` limit;
  - unclaimed: pending `Wait::Open { …, win: None, notif: Some(key) }`, joining or starting the
    spawn under A6's one-spawn-per-key rule (no activation token).
- **Resolving an `Open` with `notif: Some(key)`** (in A6's code, at the window's first
  `opened`) *(verifier 8b: `Hub::agents_opened` is a sync fn that `on_helper` calls before it forwards the `opened` to the window; `to_helper` is async, so the keys are taken there and their `notif_open`s sent after `send_to_client`, where `opened_clicks` sends Plan 6's. The `Wait::Open` patterns with `win: None` in `fail_agent_opens`, `spawn_pending` and `agents_bind` have no `..` and take the new field explicitly)*: if the key is still in the phone's list, `notif_open{key, win}` goes to the helper
  and the entry is answered `Opened { win, reused: false }`; if it is gone, nothing is sent and
  the entry is answered `no_notification` "the notification was removed before its app opened;
  window <win> is open". Its `error`, release, session end and deadline answer as A6 says.
- Plan 6's click path (`notif_click`, `clicks`, `opened_clicks`) is unchanged.
- Logs (info): `agent notif_open serial=… key=… pkg=… user=… win=…`; (debug) `notifications
  listed serial=… n=…`; never a title or text.

- [ ] **Step 1: Failing tests** (`tests/agent.rs`; unit tests for the list in `ipc_agents.rs`).
  - Clipboard:
    - `read_clip_relays_by_id`: `ReadClip` → the helper gets `clip_read{id: R}` on stream 0; it
      answers `clip_result{R, text, sensitive: true}` → `Clip { text, sensitive: true }`; an
      empty `clip_result{R}` → `Clip { text: None, sensitive: false }`.
    - `write_clip_relays_text_by_id`: the helper gets `clip_write{id: R, text}`; `clip_result{R}`
      → `ClipWritten`.
    - `agent_write_touches_only_its_phone`: two live phones and a PC clipboard
      (`ClipHandle::test_pair`): after a write to A, the PC receiver has nothing, helper B is
      quiet (`assert_quiet`), and a PC copy sent afterwards still reaches both phones (the
      `ClipFan` memory is untouched).
    - `agent_clip_works_with_sync_off`: a daemon whose settings have `clipboard_sync = false` →
      read and write both answer normally.
    - `clip_reply_for_another_id_or_phone_is_dropped`; `clip_times_out_and_the_late_reply_is_
      dropped` (clip limit 300 ms); `clip_errors_use_fixed_messages` (known and unknown
      codes, and a helper error containing the test marker, which never reaches the reply).
    - `locked_clip_reports_the_unlock_outcome`: the helper answers `locked{clipboard}` then
      `clip_result{R, code: locked}` → the prompt side gets `AgentAsk { ask: R }`; `AgentUnlock {
      R, Unlocked }` → error `locked` with msg `phone locked; unlock attempted: unlocked`;
      `Waiting`/`no saved PIN` → `phone locked; unlock attempted: waiting (no saved PIN)`.
      Without a prompt → `locked` "phone locked; Lantern's unlock prompt is not running" at
      once.
    - `write_refuses_empty_and_oversize` (`bad_request`, `too_large`; the helper gets nothing).
    - `oversize_text_from_the_helper_is_refused` (`clip_unavailable`).
  - Notifications:
    - `list_holds_what_was_forwarded`: two `notif`s and an update of the first → `Notifs` with
      two entries, the first holding the updated text and its place; `when`, `pkg`, `user`
      echoed; `label` from a catalogue `app` of that package, `None` without one.
    - `list_includes_the_focused_apps_notification`: its window has the PC focus (`focus` from
      its client) → no `NotifEvent::Show` reaches the notifications channel, and the list still
      holds it.
    - `removed_and_ended_notifications_leave_the_list`: `notif_removed` removes one; `notif_state`
      ready → unavailable empties the list and `ListNotifs` answers `notifs_unavailable` with
      that msg; a session end empties it (the next session's list starts empty).
    - `list_is_capped`: 257 notifications → 256, the first one gone (unit test).
    - `invalid_notifications_are_not_listed` (a bad key, a title over `MAX_NOTIF_TITLE`).
    - `notifications_off_empties_and_refuses`: the settings watch flips `notifications` to false
      → `ListNotifs` and `OpenNotif` answer `notifs_off`; flipped back on → an empty list, and
      a new `notif` is listed.
    - `open_notification_in_an_open_window`: Settings open as W, a `notif` of that package →
      `OpenNotif` → the helper gets `notif_open{key, win: W}`; `Opened { win: W, reused: true }`.
    - `open_notification_sends_nothing_to_the_window`: in that test W's client receives no
      frame within 300 ms.
    - `open_notification_spawns_without_a_token`: no window → the fake opener saw `(serial, pkg,
      user, None)`; the test plays the window; on its `opened` the helper gets `notif_open{key,
      win}` and the agent `Opened { reused: false }`; a second `OpenNotif` and an `OpenApp` for
      the same app sent before the window connects cause no second spawn and are all answered.
    - `open_of_a_removed_notification_opens_nothing`: `notif_removed` first → `no_notification`,
      the opener saw nothing; removed after the spawn and before `opened` → the helper gets no
      `notif_open` and the answer is `no_notification` naming the window.
    - `open_notification_bad_key_and_unknown_key` (`bad_request`, `no_notification`).
    - `open_notification_failures_answer_like_an_open`: the helper's `error` → `open_failed`;
      `locked{open}` first → `locked`; no window within a 300 ms open limit → `timeout`, and a
      window that opens afterwards sends no `notif_open`.
    - `his_input_pauses_write_and_open_notification` (`user_active` with `retry_ms`; the helper
      gets nothing) and `reads_and_unlock_work_while_paused` (`ReadClip`, `ListNotifs`, `Unlock`).
    - `plan6_click_path_is_unchanged`: a `NotifClick` with a token for the same notification
      still gives the window `focus{token}` and the helper `notif_open`.
  - `agent_clip_and_notif_paths_log_no_text` (capture): a write and a read of
    `zq7-agent-secret-5813`, a listed notification whose title and text hold it, an
    `OpenNotif` → no captured line contains it. 200 filtered runs.
  - `host_only_agent_frames_never_reach_a_helper` (8a's test) is extended: across these tests
    every frame the fake helper received is one of 8a's allowed types, `lock_query`,
    `clip_read`, `clip_write` or `notif_open`.
- [ ] **Step 2: Run** `cargo test --offline -p lantern --test agent`; the new tests fail.
- [ ] **Step 3: Implement** per the interfaces. Handlers stay synchronous except `to_helper`.
- [ ] **Step 4: Run** the agent tests 3 times, the capture test 200 times filtered, the
  workspace (`tests/ipc.rs` and Plan 6's notification tests unchanged and passing) and the
  lints; fingerprint clean.
- [ ] **Step 5: Commit** `feat(daemon): agents read and write a phone's clipboard (that phone
  only, also with sync off) and list and open the session's notifications (no focus, no token)`.

---

### Task 5: The five tools in `lantern mcp`, and device items 51–54

**Files:**
- Modify: `host/lantern/src/mcp/tools.rs` (`list`, `call`, `KNOWN`, `names_window`, `limit`,
  `render`, and the existing unit test `tools_list_shapes`, which asserts 15 tools and `names == KNOWN`) *(verifier 8b: the per-call limits are `tools::limit`; `link.rs` needs no change)*,
  `host/lantern/tests/mcp.rs`
- Modify: `tools/device_test.py` (items 51–54, `ITEMS`, `MANUAL`, `STEPS`, `AGENT_ITEMS`,
  `LOCKED_WARNING`), `tools/test_device_test.py` *(verifier 8b: its `self.assertEqual(len(dt.ITEMS), 50)` becomes 54, and its `LOCKED_WARNING` checks gain 52 and 54)*

**Interfaces:**
- Consumes: Tasks 1, 3, 4; A8–A11.
- Produces:
  - Tools (name, arguments, `required`): `unlock_phone {serial}`; `read_clipboard {serial}`;
    `write_clipboard {serial, text}`; `list_notifications {serial}`; `open_notification {serial,
    key}`. Descriptions say, in one or two sentences each: `unlock_phone` never returns the PIN,
    can take up to 80 s, and `waiting` means Lantern's unlock notice is on the user's desktop;
    `read_clipboard` reads the phone's clipboard only and marks a clip the phone flags as
    sensitive; `write_clipboard` changes the phone's clipboard only, never the PC's;
    `list_notifications` lists what arrived since the phone connected and is still on the
    phone; `open_notification` opens the notification in its app's Lantern window and returns
    that window's id.
  - Rendering (one text item each, JSON): `unlock_phone` → `{"serial", "outcome": "unlocked" |
    "already_unlocked" | "waiting", "detail"?, "note"?}` with `note` "Lantern showed its unlock
    notice; the user unlocks the phone. Call unlock_phone again to check." for `waiting`;
    `read_clipboard` → `{"serial", "text": <string or null>, "sensitive": bool}`;
    `write_clipboard` → `{"serial", "written": true}`; `list_notifications` → `{"serial",
    "notifications": [{"key", "package", "user", "app"?, "title", "text", "when"}]}`;
    `open_notification` → `{"window", "reused"}`, and the window id joins the known set (A8).
  - Limits per call (`tools::limit` *(verifier 8b: not `link`)*): `Unlock` = `LOCK_LIMIT + UNLOCK_LIMIT`; `ReadClip`/`WriteClip` =
    `CLIP_LIMIT + UNLOCK_LIMIT`; `ListNotifs` 2 s; `OpenNotif` = `OPEN_LIMIT`; each plus
    `MCP_MARGIN`.
  - `names_window` *(verifier 8b: its list of calls that name no window is a negative `matches!`: the five new calls join it, else `mcp::mod` sends them only on the connection whose window ids were checked and after a lanternd restart they are refused `no_window`)*.
  - The `initialize` `instructions` paragraph gains: "The phone's PIN is never available;
    unlock_phone only reports whether the phone got unlocked."

- [ ] **Step 1: Failing tests.**
  - Unit (`mcp::tools`): `tools_list_has_20` (each new schema an object with its `required`) *(verifier 8b: or 8a's `tools_list_shapes` updated to 20, not both asserting different counts)*;
    `write_clipboard_needs_text` (a missing or non-string `text` → a tool error naming `text`,
    never echoing a value); `render_unlock_waiting_has_the_note`; `render_clip_null_text`;
    `render_notifications_shape`; `open_notification_window_joins_the_known_set` (a later `tap`
    on that id passes the id check).
  - `tests/mcp.rs`: `end_to_end_clipboard` (write, then the fake helper's `clip_result`; read →
    the text item's JSON holds the text and `sensitive`); `end_to_end_unlock_already_unlocked`;
    `end_to_end_notifications` (a `notif` from the fake helper → `list_notifications` → its key
    → `open_notification` with the app's window open → `{"window": w, "reused": true}`);
    `stdout_is_only_protocol` (8a's) extended with the five tools at `LANTERN_LOG=debug`: stderr
    holds no clipboard or notification text.
  - `tools/test_device_test.py`: `test_items_51_54_registered` (in `ITEMS` with these numbers
    and names; 54 in `MANUAL` with `STEPS`; 52 and 54 listed in the locked-desktop warning);
    `test_item_51_restores_pc_clipboard_first` (the cleanup's first step restores Klipper's
    text, and removing that step fails the test); `test_item_51_never_prints_clipboard_text`
    (static, over the whole item source: the phone's previous clipboard text is never passed to
    `note`, `print`, `check` or a file); `test_item_54_refusals` (one per refusal below, each
    failing when its guard is removed); `test_item_54_types_no_pin_itself` (static: no `input
    text`, no `unlock` frame, no PIN literal); `test_agent_items_8b_leave_nothing` (each item's
    cleanup closes its windows, cancels its test notifications before disabling the test
    screen, each step guarded, inside `cleanup_block`; *(verifier 8b: windows closed through 8a's `agent_window_steps(lambda: mcp, wins)`, as `test_agent_items_leave_nothing` checks for 8a's items)*).
- [ ] **Step 2: Run** them; they fail.
- [ ] **Step 3: Implement** the tools, then the items (all through `McpClient`, on `SERIAL`
  unless marked, following `references/device-acceptance.md` §8):
  - **51 `agent_clipboard` (automatic).** Refuses a phone that reads locked or unreadable
    (`device_locked()`), before any change. Inside the `try`: save Klipper's text; read the
    phone's clipboard through `read_clipboard` and keep the result in memory only (for the
    restore). Abort before writing if it is sensitive or has no restorable plain text. Then:
    1. `write_clipboard` `lantern-agent-<tag>` → written; 2 s later Klipper's text is still the
       saved one, and again after step 3 (a negative check that can fail late).
    2. `read_clipboard` → that text, `sensitive` false.
    3. The test screen (enabled once the companion is ready on the current link), opened with
       `open_app` *(verifier 8b: through 8a's `agent_open(mcp, COMPANION, wins, "51")`, so the window is in the `agent_owed` state file and the item joins `AGENT_ITEMS`)*; `tap` its editable element; `press_key 279` (paste) → logcat `LanternTest`
       `text=lantern-agent-<tag>` within 10 s.
    4. The helper's logcat since step 1 has `clip: agent write (<n> chars) set on the phone`
       once and no `clip: phone copy (` line (the echo did not go to the PC), and no line holds
       the tag.
    5. With `clipboard_sync = false` (settings.toml saved and restored as item 17 does, applied
       within 2 s): a second write and read both succeed and Klipper is unchanged.
    Cleanup, in this order, each guarded: restore Klipper's text; restore settings.toml; write
    the phone's earlier text back when there was one and it was not sensitive (else say "the
    phone's clipboard holds the test text"); close the window; disable the test screen.
  - **52 `agent_notifications` (automatic; real desktop: refuses `--nested` with
    `real_bus_only(52)` and a locked desktop, where the active-window read means nothing;
    Lantern's own popups for the test notifications appear on his desktop, and the item does
    not depend on them).** `_notif_setup()`, no companion window open at the start (else refuse). Post a
    synthetic notification (`Lantern test 52 <marker>`); within 10 s `list_notifications` holds
    one entry whose title equals it (compared in memory) and whose package is the companion;
    the active window's class is read (8a item 48's KWin script); `open_notification` →
    `reused: false` and a window id *(verifier 8b: the window it spawns is an agent's spawn: recorded in `agent_owed` the way `agent_open` records `open_app`'s (the before-set of the companion's window ids, then the exact id), closed by `agent_window_steps`; the item joins `AGENT_ITEMS`)*; logcat `notif=<marker> display=<d>` with `d` a Lantern
    display other than 0; the active window's class is unchanged; within 5 s the list no longer
    holds that key. With the window still open: post a second one, `open_notification` →
    `reused: true`, the same window id, fired on the same display. Cleanup: close the window,
    cancel ids, disable the test screen (`notif_cleanup_steps`).
  - **53 `agent_unlock_when_unlocked` (automatic).** Refuses a phone that reads locked or
    unreadable. `unlock_phone` → `already_unlocked`; the helper's logcat since the call has
    `lock: agent query: unlocked` and no `lock: phone locked`; `lantern status` does not list
    the phone locked; a second call gives the same.
  - **54 `agent_unlock_pin_phone` (manual; the Motorola `ZD222LMDFV` only; real session bus).**
    Refuses before any change: `--nested`, without `--manual`, another phone, a locked desktop,
    Do Not Disturb, the phone locked or its lock unreadable, its "Remember <phone>'s PIN" row on
    (the record's `remember_pin`; the saved-PIN path is the run sheet's B4), clipboard sync
    off. Steps, with `NotifyMonitor("54")` started inside the `try`:
    1. `unlock_phone` → `already_unlocked`.
    2. `adb shell input keyevent KEYCODE_SLEEP`; wait for `deviceLocked=1` (15 s).
    3. `unlock_phone` → `waiting`, detail `no saved PIN`; the monitor saw one `Unlock your
       <name>` (the name from `lantern status`); `lantern status` lists the phone locked.
    4. `unlock_phone` twice more → `waiting` each; the monitor's `Unlock your <name>` calls all
       replace the first id; the helper's logcat since step 2 has no `router: unlock requested`.
    5. `read_clipboard` → error `locked` whose message starts `phone locked; unlock attempted:
       waiting`.
    6. `>>>` He clicks **Enter PIN…** and types the PIN (the only PIN entry of the item). Wait
       (`MANUAL_WAIT`) for the helper's `unlock: ok in` line (Lantern did it, not his hand),
       then `deviceLocked=0`.
    7. `unlock_phone` → `already_unlocked`; `read_clipboard` answers without an error.
    `STEPS`: keep the Motorola at hand and unlocked; when step 6 prints `>>>`, click Enter PIN…
    on "Unlock your <phone>" (in the notification history if the popup has gone, or the tray's
    Unlock row) and type the PIN once; a mistyped PIN counts toward the phone's lockout, and
    "Try again" brings the dialog back; don't unlock the phone by hand. Cleanup: stop the
    monitor; nothing on the phone was changed but its lock, which ends unlocked as it began (if
    the item fails before step 6, it says the phone is left locked and its notice open).
- [ ] **Step 4: Run** the unit and `tests/mcp.rs` tests (3 times), the workspace, the lints, the
  suite self-tests (`Ran` = baseline + the new ones) and syntax; fingerprint clean.
- [ ] **Step 5: Commit** `feat(mcp): unlock_phone, read_clipboard, write_clipboard,
  list_notifications and open_notification; device items 51-54`.
- [ ] **Device check (DEFERRED to Task 6's run sheet).**

---

### Task 6: Docs, `acc.py` and the acceptance run sheet

**Files:**
- Modify: `docs/protocol.md`, `README.md`, `docs/HANDOFF.md`,
  `docs/superpowers/specs/2026-11-22-lantern-mcp-design.md`, `tools/device_test.py` (module
  docstring only: 54 items *(verifier 8b: its count is stale at HEAD, "Items (49; …" for 50 items, and its usage lines list 44-50: both rewritten)*), `tools/acc.py`, `tools/test_acc.py`

- [ ] **Step 1: Docs.**
  - `protocol.md`: the control-message table (`lock_query`, `lock_state`, `clip_read`,
    `clip_write`, `clip_result`; `locked.reason` gains `"agent"`); "Lock rules" (what
    `lock_query` does, that `"agent"` is sent only in answer to it, that it starts a stretch
    like any other reason); "Text, clipboard, catalogue rules" (the agent read and write: the
    one-shot echo, nothing held while locked, sensitive clips marked, independent of
    `clipboard_sync`); "Notifications" (the in-memory list and its three emptying rules; the
    agent's open sends no `focus`); 8a's "Agents (MCP)" section (the five calls, their results
    and error codes, the limits, what is and is not paused); the later-additions paragraph and
    "Golden vectors" (the eight files).
  - The design doc, appended to "Amendments from planning" *(verifier 8b: it already holds 1–22 (8a's planning, reviews and acceptance), so this plan's are numbered **23–27**: 23 = the 12 below, 24 = 13, 25 = 14, 26 = 15, 27 = 16)*: 12 the five tool names; 13 the
    helper sends `locked{agent}` in answer to `lock_query` (Decision 2, replacing "the tool
    opens one" and the outline's "only lanternd creates"); 14 `unlock_phone`'s three outcomes,
    the `detail` list, the 80 s bound, not paused; 15 clipboard on a locked phone answers after
    the unlock outcome and holds nothing; the write's echo is suppressed once; 16 the
    notification list's cap and emptying rules; `open_notification` sends nothing to an open
    window.
  - `README.md` ("AI agents (MCP)"), in plain words: an agent can ask for the phone to be
    unlocked and learns only whether it got unlocked; with "Remember <phone>'s PIN" on, that
    uses the saved PIN once per lock, also while the PC is locked (as a PC copy does today),
    otherwise Lantern's notice asks him; an agent can read the phone's clipboard, including a
    password he copied there (marked sensitive), and can replace it, and never touches the PC's
    clipboard; an agent sees the titles and texts of the phone's notifications that arrived
    since it connected, also those of the app he has focused, and can open one, which removes
    it from the phone as his own click does; none of these texts is logged.
  - `HANDOFF.md`: "Where things stand" (Plan 8b on its branch, on top of 8a), "Plan 8b
    decisions" (1–11 above), "Still unverified" (below), Known minor issues (the ledger's
    deferred minors), "Next".
- [ ] **Step 2: `tools/acc.py mcp`** learns the five tools, printing a result word and fixed
  counts only: `unlock_phone` → `ok outcome=<word>` and `detail=<the fixed words>`;
  `read_clipboard` → `ok chars=<n> sensitive=<yes|no>` or `ok empty`; `write_clipboard` (its
  text is read from a file named in the arguments, never from argv) → `ok written`;
  `list_notifications` → `ok notifications=<n>`; `open_notification` → `ok window=<id>
  reused=<yes|no>`. `list_notifications` joins `READ_ONLY`; the others do not *(verifier 8b: `READ_ONLY` is acc.py's set of read-only subcommands; the tool tuples are `MCP_TOOLS` (all five join it) and `MCP_READ_ONLY` (only `list_notifications` joins it). `acc.py mcp`'s session limit is `--secs`, default `MCP_SECS = 60`, while `lantern mcp` waits up to 93 s for `unlock_phone`, `read_clipboard` and `write_clipboard` (8 + 80 + 5): those three get a default of at least 100 s, else B4 can end `TIMEOUT` while Plan 7's attempt still runs)*. Self-tests with
  the fake `lantern` on a scratch PATH: each result word, a clipboard text and a notification
  title holding the run's marker that must not appear in the output, an error result printed as
  its code only.
- [ ] **Step 3: Write the run sheet** into HANDOFF as "Plan 8b device acceptance (pending)",
  following `references/device-acceptance.md` §9 (paste its rules into this task's dispatch and
  its reviewer's named risks). When: after Plan 8a's sheet and its restore, in the same desk
  session if he likes, with its own marks in `~/lantern-acceptance`. Every step starts with
  `acc.py attached <serial>` and is skipped, not failed, when the phone is absent. Steps:
  - B0: what it costs. He types the Motorola's PIN once (item 54, step 6), once more per re-run
    of item 54, and never elsewhere. If his "Remember <phone>'s PIN" row is on (B4), Lantern
    types the saved PIN once by itself, which costs nothing when that PIN is right. The Xiaomi's
    clipboard is replaced by a test text and put back when it held plain text. Test
    notifications pop up on his desktop. The PC clipboard is not changed (items check it). Each
    phone's own Do Not Disturb is read first (`acc.py zen <serial>`): with it on the phone
    forwards no notification and item 52 fails; he switches it off himself.
  - B1: install (`build.py install`), record step 1 as the 8a sheet does.
  - B2 (Xiaomi): with Sahaj’s go-ahead, seed the phone clipboard with a disposable plain-text
    marker (item 51 refuses an empty, non-text or sensitive clip it cannot restore); run
    `device_test.py --only 51 52 53`.
  - B3 (Motorola, with him, only when its Remember row is off): `device_test.py --manual --only
    54`.
  - B4 (Motorola, only when `acc.py flags` shows its `remember_pin` on as step 1 found it and
    `acc.py saved-pins` reads the wallet open and counts one item; skipped otherwise and
    recorded as "the saved-PIN path through an agent was not run on a phone"; this sheet never
    switches the row on): he locks the phone with its power button and leaves it; the controller runs
    `acc.py mcp unlock_phone` for it → `ok outcome=unlocked`; `acc.py journal pin` shows one
    hand-off and its `ok` for that phone and no forget; no notice appeared (he says). Then
    `acc.py mcp unlock_phone` again → `ok outcome=already_unlocked`. No step restarts,
    disconnects or locks while the attempt is in flight.
  - B5: restore. Each phone's per-phone choice exactly as this sheet's step 1 recorded it, the
    test screen off, no test notification left, no Lantern window he didn't have, his PC
    clipboard as found, the Remember row as found.
- [ ] **Step 4:** run the host tests, `python3 tools/build.py all`, both suite self-tests and
  syntax; all pass, fingerprint clean.
- [ ] **Step 5: Commit** `docs: Plan 8b (protocol, README, design amendments 23-27, HANDOFF
  decisions and the Plan 8b acceptance run sheet); acc.py mcp for the five tools`.
- [ ] **Steps 6+ (acceptance, with Sahaj, after the final review):** run the sheet; record the
  results in HANDOFF in a separate docs commit.

**Still unverified until the run** (Task 6 writes these into HANDOFF): that the shell-uid
helper's `getPrimaryClip()` returns the clip at any moment, not only inside a change callback
(item 51); that `KEYCODE_PASTE` pastes into the test screen's field (item 51; if it does not,
the item's step 3 is dropped and step 2 stands alone); how long `dumpsys trust` takes on the
Motorola while it sleeps (inside `LOCK_LIMIT` or not: item 54 step 3); whether Plasma shows
Lantern's unlock notice at all while the PC is locked (it is in the history after he unlocks).
