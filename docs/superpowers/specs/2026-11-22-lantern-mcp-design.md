# Lantern — MCP server for AI agents (design)

Date: 2026-11-22 · Status: approved by Sahaj 2026-11-22; spike S9 done · Builds on Plan 7 (saved PIN, branch
`plan7-saved-pin`), which builds on Plan 6 (notifications). Plans 5–6 still await device
acceptance; this plan branches from Plan 7's head.

## Intent

Sahaj wants AI agents on his PC (Hermes, Claude Code, any MCP client) to operate the phone apps
Lantern runs. Agents should read an app's screen as structured data (the element tree: text,
role, bounds, state) and act on elements. A screenshot is the fallback for screens the tree
can't describe (games, maps, canvas-drawn apps). Lantern provides the tools; the agent harness
decides what an agent may do (his decision: "we just provide all tooling and let the harness
decide security").

## Goals

1. **`lantern mcp`**: a local MCP server over stdio. Each agent starts its own process; it talks
   to lanternd over the existing daemon socket. Local only (his decision): no network listener,
   no login.
2. **Always visible** (his decision): an agent works only through visible Lantern windows. Its
   "open app" opens (or reuses) the normal KDE window for that app on that phone.
3. **Element tree first**: read the tree of the app in a Lantern window, read by the helper
   through Android's UI-automation connection (approach 1, chosen).
4. **Screenshot fallback**: the window's last decoded frame, the same pixels Sahaj sees.
5. **Everything Lantern can do**, as tools (below), except what is excluded by design.
6. **Sahaj wins**: his own input in any window of a phone pauses the agent's actions on that
   phone (see "Settled after the builder check").

## Non-goals

- Agents on other machines (VDS, Mac Mini), a network transport, authentication.
- Hidden or headless apps: no agent-only display that never gets a window. The one exception
  is the locked PC (below): there the window comes when he unlocks.
- Policy in Lantern: no allow/deny lists, confirmations or per-app rules. That is the
  harness's job.
- Driving the phone's own screen (display 0), its settings app outside a Lantern window, or
  system UI (shade, lock screen).
- Recording or replaying agent sessions.

## Anti-goals (failure even if it works)

- The phone PIN reaches an agent in any form (Plan 7 rule: tools may cause an unlock, never
  read the PIN).
- An agent's action lands in a window of a different app or phone than the one it named, or
  on display 0.
- An agent-opened window takes Sahaj's keyboard focus while he is typing elsewhere.
- An agent action is injected while Sahaj is using that same window.
- The UI-automation connection stays attached after the agent stopped reading (it blocks other
  tools' UI tests on that phone and can slow the phone), or Lantern breaks another project's
  running UI test by grabbing the connection.
- A phone setting changed and not restored. Approach 1 changes none; anything a later step
  adds must be journaled like stay-awake.
- Text from the tree, screenshots or typed input in lanternd's or the helper's logs (same rule
  as clipboard and notification text: sizes and counts only).

## Approaches considered (Sahaj chose 1)

1. **Helper reads the tree via UiAutomation** (chosen). The helper runs as the shell uid, the
   same position as Android's `uiautomator`. It connects a UiAutomation
   (`UiAutomationConnection` + `IAccessibilityManager.registerUiTestAutomationService`, as
   `uiautomator` does), reads `getWindowsOnAllDisplays()` for the Lantern display of the
   window, and disconnects after an idle period. No setting change, no install, and it reaches
   work-profile apps. Cost: Android allows one UiAutomation per device at a time, so it clashes
   with another project's UI test on the same phone while an agent reads. It must be proven on
   Lantern's virtual displays by a spike before the plan.
2. Companion as an AccessibilityService: live change events, but a protected secure setting to
   journal and restore, a visible "service on" indicator, and the Motorola's Intune work
   profile may allow only approved services. Kept as the fallback if the spike fails approach 1.
3. `uiautomator dump` per read: 1–3 s per read, same clash. Used only inside the spike as a
   baseline.

**MCP transport:** one sensible way: stdio JSON-RPC 2.0 (MCP 2025-06-18 tools subset),
implemented in the `lantern` binary with `serde_json`. The Rust MCP SDK (`rmcp`) is not in the
offline registry. Screenshots are returned as MCP image content (PNG).

## How (decided)

### Pieces

- **`lantern mcp`** (new subcommand): stdio MCP server. It translates tool calls into frames on
  the daemon socket and holds no phone state of its own. Several can run at once (one per
  agent).
- **lanternd**: a new host-only client kind. Its first frame `{"t":"agent"}` on stream 0 (like
  `status`/`daemon`) opens a long-lived agent connection. lanternd routes its requests to the
  right phone's helper or window client, and replies on the same connection. Host-only frames
  never reach a helper except the new helper messages below.
- **Helper**: new stream-0 request/reply messages for the tree (and, if needed, element
  actions). Protocol stays v1: new message types only. The helper attaches UiAutomation on
  the first tree request and detaches after 30 s without one (a builder may tune this), at
  session end, and in Cleanup.
- **Window (`lantern open`)**: answers a host-only frame request (lanternd → window on its
  stream) with its last decoded frame as PNG, and reports Sahaj's input (`user_input` on its
  stream, rate-limited) so lanternd can pause agents on that window.

### Tools (names are the builder's; the set is decided)

| Area | Tools |
|---|---|
| Phones | list phones (serial, name, state, locked, windows); connect / disconnect a phone; unlock (Plan 7's saved PIN; if none is saved, Plan 4a's notice for Sahaj; returns the outcome only) |
| Apps | list a phone's apps (pkg, user, label, work); open an app (returns its window id; reuses an open one); close a window; list open windows |
| Screen | read the element tree of a window; take a screenshot of a window |
| Input | tap / long-press an element (by id from the latest tree) or a point; type text (through the Lantern keyboard into the focused field); swipe / scroll; press a key (Back, Home, Enter, any keycode) |
| Clipboard | read the phone's clipboard; write it |
| Notifications | list a phone's current notifications; open one into a window (Plan 6) |

Excluded: "Remove Lantern from a phone" / undo-setup and lanternd's own settings (setup, not
app control; Sahaj can ask to add them). The PIN is never readable.

### Element tree

- One snapshot per request: nodes with a per-snapshot id, class/role, text, content
  description, resource id, bounds in **window pixels** (the same space screenshots and taps
  use), and flags (clickable, focusable, focused, editable, checked, enabled, scrollable,
  selected). The builder picks the JSON shape and a size cap.
- Element ids are valid only for the snapshot they came from. A tap by id resolves to the
  centre of its bounds from that snapshot. If the window was resized since, the tool fails with
  "stale tree" instead of guessing.
- When the tree is empty or unavailable (secure or canvas app, UiAutomation held by another
  tool), the reply says why, so the agent can switch to the screenshot. If another tool holds
  UiAutomation, Lantern does not take it over.

### Actions and Sahaj's input

- Taps, swipes and keys go through the existing input path of that window's stream (as if
  the window sent them), so they are bound to the window's display; the helper's display
  binding rules apply unchanged. Text goes through the Lantern keyboard (`ime` commit).
- When Sahaj clicks, scrolls or types in a window, every agent action on that window is
  refused with "user is using this window" until 3 s after his last input (my call). Reads
  (tree, screenshot) still work.
- An agent-opened window does not take keyboard focus: the window is shown without an
  activation token, and Lantern's KWin script hands focus back to the window that had it
  (amendment 16; the assumption that KWin's focus-stealing prevention alone keeps focus where
  it is failed in acceptance).

### Locked phone

- An agent action on a locked phone runs Plan 7's path (`locked` → saved-PIN unlock). The tool
  reply says "phone locked; unlock attempted: <outcome>", so the agent can retry.

## Spike (after approval, before the plan; no lanternd, `spikes/` harness)

On the Xiaomi (and passively on the Motorola if another project is using it):
1. Can a shell-uid `app_process` connect UiAutomation and read windows of a Lantern-style
   virtual display (`Session` in `spikes/session.py`)? How long do connect, read and
   disconnect take?
2. Does a work-profile app's tree come through? (Motorola, unlocked, with Sahaj.)
3. What happens when `uiautomator dump` (standing in for another tool) is already connected:
   which error, and does ours fail cleanly without breaking the other?
4. Does attaching UiAutomation change anything visible (TalkBack suppressed, animations, an
   indicator)? Which flags avoid it?
5. Do window bounds from the tree match the virtual display's pixels?
"Unverified, because …" is an allowed answer. Findings go into this doc and
`references/phone-platform.md`, then the plan is written from them.

## Spike S9 result (2026-11-22, Xiaomi 11T Pro, live Lantern session untouched; `spikes/s9_uitree.py`, commit `1564d15`, numbers in `docs/spikes/RESULTS.md` "S9")

**Approach 1 is viable, with limits.** These findings are binding for the plan and win over
the text above where they differ.

- **It works.** A shell-uid UiAutomation reads the tree of a Lantern-style virtual display.
  Connect takes 10–29 ms, the first read about 250 ms, a repeat 14–20 ms, disconnect about
  10 ms. Settings' top page is 138 nodes and 16 KB of JSON. Lantern's own helper on the same
  phone is unaffected. A read also works with the phone's panel off.
- **Bounds** (`getBoundsInScreen`) are in the Lantern display's pixels, the space the
  window's input path uses: a tap at a node's centre hit that node. `ACTION_CLICK` through
  the connection works too, and the focused editable field is identifiable.
- **Connect with `FLAG_DONT_SUPPRESS_ACCESSIBILITY_SERVICES` only.** Flag 0 would unbind the
  user's own accessibility services (a password manager's, say) and `FLAG_NOT_ACCESSIBILITY_TOOL`
  hides windows. The UiAutomation runs on its own `HandlerThread`.
- **`secure accessibility_enabled` reads 1 while connected** (0 → 1, whatever the flags), and
  the system puts it back on disconnect and within about 155 ms of the helper dying. This
  corrects "approach 1 changes none". Lantern never writes, journals or restores this
  setting: a restore would fight the system or another tool's live connection. While an agent
  reads, apps on the phone can see accessibility as switched on. Nothing shows in the status
  bar.
- **One connection per phone, and the loser crashes.** If another tool holds it, Lantern's
  connect fails cleanly ("already registered"): the tool replies "UI automation is in use by
  another tool" and does not retry by itself. The reverse is worse: while Lantern is
  connected, another project's `uiautomator dump` or UI test crashes at start. So the helper
  **detaches 2 s after the last tree request** (replaces the 30 s above; my call: a
  reconnect costs about 0.3 s), at session end and in Cleanup. The anti-goal "Lantern breaks
  another project's UI test" is met only as far as that window is short. An agent polling
  constantly holds the connection constantly.
- **Late-joining decoder** (agent-held windows, attach on PC unlock): a sync frame on demand
  arrives in under 100 ms on a static screen, but carries no codec config. lanternd keeps
  each stream's latest config packet (VPS/SPS/PPS) and replays it before the sync frame.
- **Still unverified, for acceptance with Sahaj on the Motorola:** a work-profile app's tree,
  the Intune profile's reaction, whether his enabled accessibility services stay bound, a
  dozing phone, a resized window and a dialog not at 0,0, and whether an existing window
  keeps decoding while the PC is locked.

## Settled after the builder check (2026-11-22; my calls unless marked)

- **Order.** This doc is approved first. Then the spike runs, then the plan is written: after
  Plan 7's plan is approved, against its Interfaces blocks. It is built after Plan 7. The plan
  targets approach 1. Approach 2 is planned only if the spike rules out approach 1, and then
  this doc gets an amendment first.
- **Sahaj's input pauses the whole phone, not one window.** A phone has one focused display
  and one Lantern keyboard, so agent typing or tapping in window B would pull focus and the
  keyboard away from Sahaj typing in window A. His input in any window of a phone refuses
  agent actions on every window of that phone until 3 s after his last input. Reads (tree,
  screenshot) still work. Another phone is unaffected.
- **Locked phone.** Actions don't pre-check the lock (Lantern displays render behind the
  keyguard, so taps and tree reads may work; a check costs up to 3 s). Open and clipboard
  trigger Plan 7's path as today. The **unlock** tool asks the helper for a fresh lock read
  (a new stream-0 request). If the phone is locked and no stretch is open, the tool opens one
  with a new `locked.reason` `"agent"`, which runs Plan 7's one automatic attempt. If this
  stretch's automatic attempt was already used, it returns "saved PIN already tried; waiting
  for Sahaj" and shows Plan 4a's notice. It never makes a second attempt. Results: unlocked
  / already unlocked / waiting for Sahaj / the helper's failure reason.
- **Notifications.** "Current" means the phone's notifications forwarded during this session
  and not yet removed. lanternd keeps them in memory only, never on disk or in logs, and drops
  them at session end. The tools work whether or not a popup was shown. With the
  `notifications` setting off they return "notifications are off in Lantern settings". The
  phone's shade from before the session is not listed: that needs a companion change, so it is
  left for later.
- **Clipboard.** Read is a fresh helper read of the phone clipboard (a new stream-0 request).
  While the phone is locked it returns "phone locked" plus Plan 7's unlock outcome. A clip
  marked sensitive is returned with `sensitive: true`: no policy in Lantern, and the harness
  decides. Write sets the phone clipboard only. It does not change the PC clipboard or other
  phones, so an agent never overwrites what Sahaj copied. Its echo is suppressed like a PC
  `clip`. Both tools work with `clipboard_sync = false`. (Amendment 26 replaces "an agent never
  overwrites what Sahaj copied" (a PC copy held for after the unlock is dropped by an agent's
  write, T2-R1) and "suppressed like a PC `clip`" (the echo is a skip of its own in `ClipSync`,
  not the PC echo memory).)
- **Opening and reuse.** lanternd spawns `lantern open --phone S [--user N] -- pkg` itself
  without an activation token (like a notification click) and replies once `opened` arrives
  (or with the open's error). An app already open on that phone is reused, and nothing is
  sent to its window: no `focus`, no raise. The window id is returned. `user` defaults to 0.
  An app that exists only in a work profile needs `user` given, and the error names the users
  that have it.

## Locked PC (Sahaj's decision, 2026-11-22: "agents keep working on a locked pc")

A locked Plasma session gives windows no frames, and a new window never finishes coming up
(HANDOFF, "A locked Plasma session gives windows no frames"). Agents must keep working anyway.
"Always visible" therefore becomes: **every app an agent uses has, or gets, a normal KDE
window; while the PC is locked the window may not exist yet, and it appears when Sahaj
unlocks.**

- **Knowing the PC is locked:** lanternd reads `org.freedesktop.ScreenSaver` `GetActive` and
  follows `ActiveChanged` on the session bus. An unknown state counts as unlocked (today's
  behaviour).
- **Windows already open** keep running while the PC is locked: their sessions, input and
  tree reads are unaffected. Their screenshot is the window's last *decoded* frame. Whether
  the window keeps decoding while the compositor draws nothing is checked in acceptance. If
  it doesn't, they use the path below.
- **Opening an app while the PC is locked:** lanternd itself opens the app on the phone
  (an `open` on a new stream N with the size remembered in `windows.json` for that app, else
  a default). It holds stream N as an **agent-held window**: it owns the video stream, and
  input, tree and clipboard work as for any window. Single-instance rules treat it like any
  window, so a second open reuses it.
- **Screenshots of an agent-held window:** lanternd decodes that stream on demand with the
  same decoder `lantern open` uses, asking the helper for a sync frame first if needed.
- **When Sahaj unlocks the PC:** for each agent-held window, lanternd spawns
  `lantern open --phone S` in a new attach mode. The window takes over the running stream N
  (same display, same app task, no relaunch), then resizes as usual. lanternd stops decoding
  it. So everything the agent touched is on his screen when he comes back.
- **Closing:** an agent can close an agent-held window like any other (close = quit). If
  lanternd stops, agent-held windows close the same way.
- New spike question 6: can lanternd's decoder start mid-stream from a requested sync frame
  (cost and delay), and does an existing window keep decoding while the PC is locked?

## Left to the builder

- Tool names, argument and result JSON shapes, the tree size cap, the idle-detach time.
- The exact host-only frame names and fields (following protocol.md's conventions).
- How `lantern mcp` is registered with Hermes/Claude Code (a README snippet).

## Amendments from planning (2026-11-23; these win over the text above)

The plan was written and then checked against the code by a second reader. Where they found the
text above wrong or not buildable, the rule is changed here. My calls unless marked.

1. **Three consecutive plans.** 8a: the server, phones, apps, the element tree, the screenshot,
   input, and his input pausing the phone, with the PC unlocked. 8b: the unlock tool, clipboard,
   notifications. 8c: the locked PC, see 7. Plans:
   `docs/superpowers/plans/2026-11-23-lantern-mcp-a.md` and `…-mcp-outline.md`.
2. **No detach "in Cleanup".** Cleanup is a separate process and cannot hold or drop the
   helper's UiAutomation connection. The helper detaches 2 s after the last tree read and at
   session end; when the helper dies, Android drops the registration itself (S9: about 155 ms).
3. **No `user_input` message from the window.** Every input frame of his already passes through
   lanternd, which marks the phone "in use" from those frames (pointer down, up, move, cancel,
   scroll, key, `ime`; a hover does not count). A separate report could arrive after the input
   it reports.
4. **His window gets the phone's focus back.** The Lantern keyboard belongs to one display at a
   time and drops text typed for another. After an agent action in window A of a phone whose
   PC-focused Lantern window is another window B of that phone, lanternd sends `focus` for B to
   the helper (300 ms after typed text, so the text is not cut off). Nothing is sent to his
   window on the PC.
5. **One agent action per phone at a time.** A second action on any window of a phone while one
   is running gets `busy`, for the same reason as 4. Reads are not limited by it.
6. **What the pause covers.** Besides taps, swipes, scrolls, keys and text: open, close and
   disconnect are actions and wait for the 3 s too. Reads and connect always run. An agent
   gesture in flight when his input arrives is cancelled before his input is forwarded.
7. **Locked PC: the section above is the design of Plan 8c, which is written only if it is
   needed.** Its sentence "a new window never finishes coming up" overstates the evidence:
   in Plan 2's acceptance on a locked desktop, `lantern open` got `opened`, its phone display
   and a KWin entry; frames and configure acks were what was missing, and the window's reader
   thread decodes without drawing. So 8a opens apps the same way whatever the PC's screen lock,
   and 8a's acceptance step R7 shows whether an agent's window opens, answers tree, screenshot
   and input on a locked PC and appears after he unlocks. If it does, his decision ("agents
   keep working on a locked pc") is met without agent-held windows and 8c shrinks to what R7
   shows missing. If not, 8c builds the section above. Cost until R7 has run: on a locked PC an
   agent's open either works or ends in `timeout` after 20 s with no reason; it never hangs.
8. **Window ids restart when lanternd restarts.** `lantern mcp` refuses a window id it has not
   been given since it last reconnected, so an id from before a restart cannot name another
   app or phone.
9. **Limits the builder set** (the text above left them open): tree at most 2000 nodes, 1 KiB
   per text, 3 MiB in all, the walk at most 3 s, then `truncated`; a password field's text is
   never read; screenshot PNG at most 5 MiB, halved up to twice above that; tree 10 s,
   screenshot 5 s, open 20 s, close 5 s; 16 agent connections, 8 requests in flight each; long
   press 2000 ms by default.
10. **Typing** is refused with a reason while that phone is locked or the Lantern keyboard is
    off, instead of being sent into the keyguard or nowhere.
11. **OPEN, Sahaj's call: keys that act on the whole phone.** The tools table says "press a key
    (Back, Home, Enter, any keycode)" and Non-goals says "no allow/deny lists". The plan as
    written refuses Home, power, volume, media, call, camera, assistant, brightness, app-switch
    and app-launcher keys (`refused_key`), because Android handles them for the whole phone
    whatever display they are sent to (the phone locks, its volume changes, another app starts
    on the phone's own screen), which meets "nothing on display 0" and "no phone setting
    changed"; Home because a Lantern display has no home screen and where it lands is not
    verified. Until he answers, the plan keeps the refusal; this item is replaced by his answer.

12. **The rotation keys are the system's too (final review, 2026-11-25).** Like
    `accessibility_enabled`, Android's own `UiAutomationConnection` stores the rotation state at
    connect and writes it back at every disconnect (`freezeRotation` or `thawRotation`), which
    writes `system accelerometer_rotation` and `user_rotation`. Lantern's helper writes neither
    and never "restores" them (that would itself be a write, and fight the platform). The values
    end as he had them unless (a) his rotation lock was on while an app had turned the phone's
    own screen at connect (then `user_rotation` ends at that turned rotation) or (b) he changed
    auto-rotate on the phone while a connection was held (an agent that polls holds it). Spike
    S9's fingerprint had no rotation keys, so this was never measured. The suite's items 44–49
    read both keys (with `accessibility_enabled`) before and after and fail if either differs at
    the item's end; the run sheet records them in step R1 and compares in R10.
13. **What he holds keeps the phone busy (final review).** A mouse button or key he holds still
    sends no frames, so "in use" is not only "a frame came within 3 s": lanternd tracks, per
    phone, the pointers (per window and pointer id, until up or cancel) and keys (until up) his
    windows hold pressed; while anything is held, actions answer `user_active`, and the 3 s run
    from the last release. A window's release or the session's end clears what it held.
14. **His typing follows his window, whatever ended the agent's action (final review).** 4's
    restore is skipped when the action was stopped or his input came first, so the phone's focus
    could stay on the agent's window and his typing be dropped. Before lanternd forwards his
    key, `ime` or scroll from window B while the phone's last focused window is another one, it
    sends `focus` for B first (after any owed releases). His pointer down moves the focus itself.
    Cost: the keyboard follows in about 300 ms, so his first character or two may be lost.
15. **A first read may take up to 2 s longer (acceptance run 1, 2026-11-25).** Right after a
    fresh UiAutomation connect the platform's window list for the display is often still empty.
    A read that made the connection itself asks for the display's windows again every 50 ms
    until one shows or 2 s have passed since the connect, and only then answers `no_content`
    ("no window on this display yet"); a read on a still-attached connection answers at once. The
    session's end stops the poll at once (the read answers `session_ended`, the detach follows).
16. **An agent's window gives KWin's focus back (acceptance run 2, 2026-11-25; Sahaj approved).**
    The text's assumption failed: KWin 6.6 at Plasma's default focus stealing prevention (Low)
    activates every new window, token or not (`Workspace::addWaylandWindow` activates it before
    any script hears of it), so an agent's Settings window took the keyboard focus about 0.7 s
    after `open_app` (item 48 failed twice). A window rule cannot express "no focus at map only"
    (`acceptfocus` would refuse his clicks too, and the rule file is his), and the global level
    is his. So lanternd owns a KWin script (`host/lantern/assets/kwin-agent-focus.js`), loaded
    over `org.kde.KWin /Scripting` (`loadScript`, `run`) at the first agent open of a run and
    unloaded at lanternd's stop (and by `tools/build.py uninstall`); it writes no KWin
    configuration, only the script file in lanternd's runtime dir. The script touches only
    windows whose process id lanternd lists as an agent's `lantern open` (from its spawn until it
    exits; a long poll `dev.lantern.AgentFocus.AgentPids` on lanternd's own bus name): in the
    same KWin call that activated such a window it activates the window that had focus before,
    so no key reaches the agent's window. His opens (menu, tray, a notification click, the
    unlock reopen of his own blocked opens, connect-and-open) are never listed and keep KWin's behaviour. Costs: the
    agent's window gets a keyboard enter and leave at map, and comes up behind his window (it is
    raised again when he clicks it); if the script can't be loaded (no KWin, D-Bus refused)
    lanternd logs one warning for the run and the window opens and may take focus as before; the
    pid is listed right after the spawn and the poll answers within milliseconds, while the window
    maps later (about 0.7 s after `open_app` in acceptance); a window that mapped before the
    script heard of its pid would keep the focus.
17. **The tree marks what the window doesn't show (acceptance run 3, 2026-11-26).** Android's
    tree lists views the window doesn't show (Settings' top page read 138 elements in a 900x900
    and in a 900x702 window alike), so an agent could pick an element `tap` then refuses
    `outside` (item 45 failed three times on Battery, below the fold of a 702-high window). Each
    element whose bounds, clipped to the captured video, are empty gets `"offscreen": true` in
    `read_tree`, decided by the same function as `tap`'s `outside` check (so an unmarked element
    is never refused `outside`, a marked one always is); the `outside` message and `read_tree`'s
    description say to scroll it into view and read the tree again. Elements are still all
    listed (ids and parents stay intact). Item 45 taps only an unmarked target and scrolls the
    page up (at most 6 times, 3 notches) while neither target is unmarked (offscreen, or not
    laid out at all; the failure line says which).
18. **An agent's window never writes his saved size (ruling on acceptance fix 3's review).** The
    900x702 of item 45's runs was saved by an agent's window (25 Nov 19:37) under the
    `windows.json` key his own windows of that app and phone use. lanternd now spawns an
    agent's `lantern open` (`OpenFor::Agent` only) with `LANTERN_AGENT_WINDOW=1` in its
    environment (not in its arguments, title or app_id; the window removes it so its children
    don't inherit it). Such a window still starts at his saved size, but never writes it at
    close; his windows read and write exactly as before. An agent's window stays an agent's
    window for its life: when he reuses it (he clicks the app while it is open, so lanternd
    focuses that window instead of opening a second one), a resize he makes in it is not saved
    either (fails safe: his remembered size only changes from windows he opened). An agent's
    `open_app` that the phone's lock blocked is reopened after the unlock as an agent's (the run
    loop's opener with `OpenFor::Agent`: the marker, the KWin script's pid listing, no token),
    never by the unlock prompt (fix round 4, N0); the prompt reopens only his blocked opens, with
    an inherited marker or activation token removed (N1, the same `open_command` as his other
    opens). A window is the agent's when its connection's process (its peer pid, read when
    lanternd accepts it) is one lanternd spawned for an agent, the pids the KWin script reads,
    as it claims its app (fix 4 round 1): his click on the app while an agent's spawn of it is in
    flight is his window, and an agent's window whose agent stopped waiting before the lock's
    error is still reopened as an agent's. If he and an agent both opened the app while the
    phone was locked, his open wins (one window, his). An agent's reopen whose app has an opened
    window on that phone by the unlock reuses it, as `open_app` does: no spawn, nothing sent to
    that window.
19. **His focused window keeps the phone's focus after an agent's open (W34's finding on
    `ef1ef29`; Sahaj's choice).** An agent's open moved the phone's top focused display
    (`mTopFocusedDisplayId`) to the agent's display until that window closed, while his Lantern
    window kept the PC's focus: Android focuses the launched app's display, the agent window's
    map-time `focus` (KWin's enter, amendment 16's known cost) went to the phone, and the script's
    hand-back yields only a host-side `blur`. Now, when one of his Lantern windows of the same
    phone holds the PC focus (`focused` in lanternd), lanternd sends `focus` for it after the
    agent window's first `opened` (after the launch's own move) and once more after that window's
    map-time leave (its first `blur` right after its own `focus`), the same frame as an agent
    action's restore (4); his window counts as focused again. The agent window's map-time `focus`
    is not dropped: without Lantern's KWin script that window keeps the PC focus, and dropping it
    would leave his typing there with the phone focused elsewhere. The hand-back is disarmed by
    another window's `focus`, his input in the agent window, or a release. Neither send happens
    while an agent action runs on that phone (a `type` between its `focus` and its commit would
    lose its text): that action's own restore gives his window the phone's focus at its end
    (fix 4 round 1). It never moves PC (KWin) focus. Costs: up to two extra `setFocusedTask` calls and the agent window's display
    focused for a moment at the map. No Lantern window of that phone focused (his terminal, a
    browser): nothing is restored, and the phone's focus may stay on the agent's display until
    that window closes or he focuses one of his windows. Without the script, a later leave of an
    agent window he never gave input (he switches to another program) also restores, and lanternd
    then counts his window as focused (it only hides that app's phone notifications until a
    window's next `focus`/`blur`).
20. **His own map-time enter keeps the hand-back armed; what the agent's typing needs is open
    (W34's re-run on `f47bbcd`, fix round 5; Sahaj approved the round).** (a) At the agent
    window's map KWin activates it and Lantern's script activates his window again, so his
    window sends a `blur` and a `focus` and the agent window a `focus` and a `blur`, on two
    connections: lanternd may read his two before the agent window's two. 19's rule "another
    window's `focus` disarms the hand-back" then dropped the hand-back on his own enter, the agent
    window's enter was forwarded last (the phone's focus on the agent's display) and its leave
    cleared lanternd's focused window, which stayed unset while his window kept KWin's focus (no
    new enter): every later agent action had no restore and every later open no focus-back. On
    the device the phone's focus moved in exactly the runs whose journal shows `restore=""` (3 of
    6). Now a `focus` from the hand-back's own target (his window) leaves it armed; any other
    window's `focus`, his input in the agent window or a release still disarm it. All six
    interleavings end with his window's `focus` last and his window counted focused. Cost: when
    no agent-window enter/leave ever comes, the hand-back stays armed until that window's first
    leave (19's known cost without the script, now also with it). (b) An agent's `type_text`
    into its own window did not arrive while his Settings window was focused (0 of 4), with the
    same lanternd frames as item 46 in three of them: the loss is on the phone, between
    `setFocusedTask` on a Lantern display (`OWN_FOCUS`) and the Lantern keyboard's binding to
    that display's editor. Leading hypothesis (fix round 5's review): Android binds the keyboard
    only to a client on the top-focused display, and lanternd's focus-back at the agent window's
    `opened` (19) makes his display top before the launched activity's window gains focus, so
    its first bind is refused and the keyboard stays with his window; under `OWN_FOCUS` a later
    `setFocusedTask` to the agent's display brings that window no new focus gain, so it never
    binds and every commit is dropped (`typed for display A, the keyboard is on display H`). The
    other candidates: the keyboard slow to follow, never following `setFocusedTask` after a
    first bind, a stale display check in the keyboard, a dead input connection. Not decided from
    code: device item 50 (below) reads the phone's log from before his window opens (the
    keyboard's own `ime …` lines and Android's `InputMethodManagerService` refused-bind and
    `startInputOrWindowGainedFocus` lines, whole-line matches with numbers and component names
    only) and times the focused display after his window is active, after the agent's open,
    after the tap, before the type and after it; on a (b) failure it prints that timeline. The
    fix is a design decision once the device names the cause (no product change in this round).
    Android 17's `dumpsys input_method` has no keyboard-token display field (spike S5), so item
    50 doesn't read one. (c) Device item 50
    `agent_types_while_his_window_is_focused` opens his Settings window as he does (`lantern open
    --phone`), makes it KWin-active and checks (a) and (b) and his focus after the type; the run
    sheet's hand lines open his window from his menu or a clean-environment shell, never through
    an agent.
21. **An agent's `type_text` sets the field's text through UI automation, never the keyboard
    (Sahaj's decision, 26 Nov, option 1 of the clarify on fix 5 (b); fix round 6).** For agents
    this replaces the keyboard parts of 4 (the 300 ms before the restore), 10 (the keyboard-off
    refusal) and 20 (b); his own typing is unchanged until R6 runs on the device. lanternd sends the window's phone's helper one
    `ui_type{id, win, text}` on stream 0; the helper, on the connection and queue `read_tree`
    uses (same attach, 2 s idle detach, fresh-attach window poll, in-use cool-down; no second
    UiAutomation), takes the node with input focus (`findFocus(FOCUS_INPUT)` on each window root
    of that display, the first editable one) and sets its text to its current text (nothing of a
    hint, `isShowingHintText`) plus the new text (`ACTION_SET_TEXT`), puts the cursor at the end
    (`ACTION_SET_SELECTION`) and reads the field back. It answers `ui_type_result`: `done` only
    when the field now ends with the new text; `not_applied` otherwise; `no_field` ("tap a text
    field first") when no text field has input focus, with no keyboard fallback; `ui_in_use`
    while another tool holds UI automation; `no_content`, `session_ended`, `busy`,
    `ui_unavailable` as a read. No `focus` or `ime` frame goes before it and the Lantern keyboard
    is not needed. *(Fix 6 round 1.)* The set does move the phone's focus: Android's
    `performAccessibilityAction` moves focus to the target window for every action but the
    accessibility-focus ones (AOSP `AbstractAccessibilityServiceConnection`), so the phone's
    focus may move to the agent's window for the moment of the type, and lanternd hands it back:
    a waiting type is the phone's one agent action (5: a tap or a second type is refused `busy`,
    a type is refused `busy` while a gesture runs, and an agent window's open sends no focus-back
    while it waits, 19), lanternd counts the phone's focus on the agent's window from the send
    (his key, `ime` or scroll then sends `focus` for his window first, 14), and after the type's
    result (`done`, `not_applied` or an error) it sends `focus` for his PC-focused window of that
    phone, the per-action restore of 14/19. His pause (`user_active`, 3 s), the phone's lock
    (`locked`), empty text (`bad_request`, never sent to the helper, which treats it as a
    protocol error) and the 64 KiB limit refuse it before it is sent. *(Fix 6 rounds 1 and 2: his
    input between the send and the set.)* His pause is checked when lanternd sends the type, and
    the type can wait behind reads in the helper's queue and then in the attach and a fresh
    attach's window poll (up to 2 s), so two layers stop a late set. The helper checks the type
    against 1 s (`TYPE_STALE_MS`, monotonic, from its receipt) before it runs and again right
    before `ACTION_SET_TEXT`; past it, it sets nothing and answers `stale` ("the type waited too
    long behind other UI requests; nothing was set"), which lanternd passes on with `retry_ms`
    500 for the agent to try again. So every set starts within 1 s of the type's receipt. His
    input on that phone while the type waits marks it cancelled in lanternd, before his frame
    is forwarded, but keeps it waiting: it stays the phone's one agent action (no other agent
    action runs on that phone until the helper answers), and when the helper's result comes the
    agent gets the real outcome (`done` or `not_applied` when the set happened, never
    `user_active`; `stale`, `no_field` and the rest as they are), then lanternd sends `focus` for
    his PC-focused window of that phone. That restore runs after his frames, so a set that moved
    the phone's focus after his input gives it back, and lanternd's count of the phone's focus
    is right again. What is left: a set that starts (within 1 s of its receipt) just after his
    input reaches the phone still happens, and in the moment between the set and the restore his
    key could land in the agent's field. A cancelled type the helper never answers goes the
    usual ways: its deadline (`timeout`), its phone's session ending, its window closing, or its
    agent leaving. After its deadline or its agent leaving, the type no longer holds the phone,
    but lanternd keeps its id, phone and window until the helper's result, its session or its
    window ends: a late result answers no one, and still sends the restore for his PC-focused
    window unless another agent action is running on that phone (that action's own restore
    comes at its end). lanternd waits for a type as for a tree read (10 s, then `timeout`). A
    password field is never read (9): its text is set to the new text alone and judged by the set action's answer. Nothing of
    the text is logged by lanternd, `lantern mcp` or the helper (`UiText`; the helper logs the
    window, the outcome and the time). No element id parameter: the field is the one the agent's
    tap focused (an element id would need the helper to find a snapshot index in a tree that
    may have changed since). Costs: the field's text is replaced by read + append, so an app
    that changes it in between loses that change; some apps ignore `ACTION_SET_TEXT` or rewrite
    the text (`not_applied`); composing (an input method's suggestions) and key events per
    character don't happen; typing needs UI automation free (`ui_in_use` while uiautomator or a
    UI test holds it, and the connection is held for 2 s after a type, as after a read); a
    read+append can also lose characters he typed into that field in between, which the two
    layers above keep to a set that starts within 1 s of the type's receipt. Device
    items 46 and 50 (b) check that the text arrives this way: the helper's `ui: type win=<win>
    done`, no keyboard commit, and (50) the phone's focused display his window's again within 3 s
    after the type (lanternd's restore; the read right after the type is a diagnostic, as is the
    one before it); 20 (b)'s keyboard diagnostics are dropped from item 50. His own typing after
    switching between his Lantern windows (R6) is still the open device check.
22. **The hand-back goes to the window he has, also one that took the focus by mapping (W34's
    re-run on `3b4b74e`, item 50 failed 4 of 4; fix round 7, Sahaj approved P21).** Lantern's
    KWin script (16) remembered the window active before an agent's window by `windowActivated`,
    but skipped every window still being added, because KWin activates a new window before
    `windowAdded`. That skip was meant for the agent's own window and also dropped his: a Lantern
    window he opens takes the focus by mapping (Plasma's "Low" activates every new window), and
    KWin sends no second `windowActivated` when that window is activated again while it is active.
    So with the script already loaded (an earlier agent open in the same lanternd run: item 48,
    then item 50, run 1), the next agent window handed the focus to the window he had before his
    new one (`dev.conduit`, `KWin's active window is not his`). Reproduced with scratch windows
    (a copy of the script in a scratch-named KWin script, three scratch Wayland windows: the
    agent's window handed the focus to the window before his in 5 of 5 runs; with the fix to his
    in 4 of 4, held 3 s until closed). Now only an agent's window being added (its pid listed)
    is skipped; any other window activated while it is added counts, so the hand-back target is
    the window active right before the agent's window, whatever made it active. Node tests:
    `test_his_window_that_mapped_after_the_load_gets_focus_back` and
    `test_a_second_agent_window_never_hands_focus_to_the_first`; the fake KWin now sends no
    `windowActivated` for the window already active, as KWin's `setActiveWindow` does.
    *Not explained by this, and open:* in runs 2-4 the script was loaded after his window mapped
    and handed the focus back to his window within a millisecond; 1.02 s and 1.16 s later (the
    two runs W34 watched) the window he had before (`dev.conduit`, `google-chrome`) became active
    again. KWin 6.6.7's source has no delayed activation on these paths (the script hands back
    inside `addWaylandWindow`; `activateNextWindow` runs only for a removed, minimised, hidden or
    rule-refused active window and would pick the agent's window first; the ping timer only
    marks a window unresponsive), and scratch windows never showed it with the pointer still
    (9 runs). *Probable cause (fix 7 round 1), outside Lantern:* item 50 made his window active
    by script, which is no input, so KWin's last input (`lastInteractionSerial`) stayed with
    the app he last touched. KWin grants an xdg-activation token to a client whose serial is at
    least that one (`requestToken`) and then lets it activate (`mayActivate`; the token check
    comes before every focus-stealing level but Extreme, so the `kwinrulesrc` Chrome rule at
    level 3 does not stop it). A scratch client that had the last click got a token and
    activated itself after another window was activated by script (3 of 3); after a real click
    into that other window its request was refused (`not-granted-666`, attention only; 3 of 3).
    What makes Conduit or Chrome ask about 1 s after the agent's window maps is unknown; the
    spike's own unexplained re-activations of the app last touched (Chrome, Conduit) fit the
    same cause. In real use his window has his input (he clicked or typed in it), and then no
    other app can take the focus this way. Nothing in Lantern re-activates anything later.
    Device item 50 decides it with three hands-off arms (the suite's activation, a passive
    Konsole holding the last input, and `--manual`: his own click on his window's title bar)
    and an input watcher (HANDOFF, item 50 notes); if only the scripted arm fails, item 50 is
    accepted by hand and the result recorded here.
    *The phone's focus with no Lantern window focused (19, kept):* when his PC focus is in
    another program, lanternd restores nothing after an agent action, and the phone's focus may
    stay on the agent's display until he focuses one of his Lantern windows, whose own `focus`
    then moves it (14). Restoring to his last focused Lantern window instead would move the
    phone's keyboard to a window he isn't using and needs no change while his window's enter
    does it. *(Fix round 7, part C.)* A late type result that sends no restore (another agent
    action runs on that phone, or no other window of his has the PC focus) now counts the
    phone's focus on the late type's window, so his next key, `ime` or scroll in his window
    sends its `focus` first (14); a running action's later restore is newer and wins.

### Plan 8b (planning 2026-11-25, its verifier, pre-flight rulings P1–P4 and the task reviews)

Plan 8b is `docs/superpowers/plans/2026-11-25-lantern-mcp-b.md`; its "Decisions made in this plan"
are in HANDOFF ("Plan 8b decisions"). These amendments win over the text above, as 1–22 do.

23. **The five tools and where they sit.** `unlock_phone {serial}`, `read_clipboard {serial}`,
    `write_clipboard {serial, text}`, `list_notifications {serial}`, `open_notification {serial,
    key}`: with 8a's fifteen, twenty. None of them names a window: `lantern mcp` sends them on
    whatever lanternd connection it has, so after a lanternd restart they reach the new lanternd
    instead of being refused `no_window` (they are in `tools::names_window`'s list of calls that
    name no window). Their device items are 51–54 (8a's item 50 already exists): 51 clipboard
    (Xiaomi), 52 notifications (real desktop), 53 unlock of an unlocked phone, 54 the PIN phone
    with Sahaj (`--manual`, Motorola).
24. **The helper opens the agent's stretch, not lanternd (replaces "the tool opens one" above and
    the outline's "only lanternd creates").** A stretch ends only when the helper's own 2 s poll
    reads the phone unlocked; a stretch the helper did not know about would never end after he
    unlocks by hand, and `list_phones` would say `locked` until the session ends. So `unlock_phone`
    sends the helper a new `lock_query`; on a sure read of locked with no stretch open the helper
    sends `locked{reason:"agent"}` (one new value, one new golden, protocol v1) before its
    `lock_state` answer. `"agent"` is sent only in answer to `lock_query`; it starts Plan 7's
    stretch like any other reason, with its one automatic saved-PIN attempt.
25. **`unlock_phone`: three outcomes, a fixed detail, bounded, not paused.** It never makes an
    attempt of its own and never sees a PIN. Outcomes: `already_unlocked` (the fresh read),
    `unlocked` (the stretch ended in an unlock while it waited: Plan 7's saved PIN, his PIN in
    Lantern's dialog, or his unlock by hand), or `waiting` with a `detail` from a fixed list: `no
    saved PIN`, `saved PIN already tried`, or how the attempt it waited for ended (`wrong PIN`,
    `unlock not confirmed`, `lock screen not reached`, `lock state unknown`, `busy`, `unlock
    failed`; any other reason is `unlock failed`). It is not paused by his input: it injects
    nothing into a Lantern window, and the attempt is Plan 7's own, the one a PC copy triggers.
    *Decision 3 amended (Task 3 re-review):* with `waiting`, a Lantern unlock notice for that
    phone is on screen unless he dismissed it; the tray's Unlock row remains. An agent's ask shows
    "Unlock your <phone>" only when no Lantern notice for that phone is on screen, so it never
    replaces Plan 7's failure notices ("Lantern forgot it", "check the phone"), and a notice he
    dismissed is not shown again by later asks (cost: an agent that loops sees `waiting` with no
    new popup; the row and the history still have it).
    *Results per stretch (Task 3 fix round):* an attempt's result answers only the asks of the
    lock stretch it was made for. An ask of a newer stretch whose saved PIN could not be tried
    because an older attempt was still running answers `busy`; it means Lantern did not try the
    saved PIN at this lock, and calling again does not make it try (he unlocks the phone, or the
    next lock gets its own attempt).
    *Verifier corrections that change meaning:* a result that belongs to no attempt (it came
    after its attempt's 60 s limit and dropped a typed PIN that waited) answers the waiting asks
    `unlock not confirmed`, never the old attempt's reason. A prompt that is gone (its channel
    closed, an event refused) answers every waiting ask `unlock_unavailable` at once, and every
    later ask too; nothing waits out the limit for a party that is gone.
    *The bound (ruling P3):* `UNLOCK_LIMIT` stays 80 s: the wallet's `OP_LIMIT` 10 s +
    `HANDOFF_WAIT` 2 s + `ATTEMPT_LIMIT` 60 s ≈ 72 s, plus a possible wait for the wallet's mutex.
    In the rare case that is not enough the agent gets `timeout` and the late answer is dropped.
    A retry starts with a fresh lock read, so it answers `already_unlocked` (unlocked since),
    `unlocked`, or `waiting` with the stretch's detail: usually `saved PIN already tried`; the
    attempt's own reason (e.g. `wrong PIN`) when it was still running and then ended so; `no saved
    PIN` when the slow wallet lookup then handed nothing on. `lantern mcp` waits
    `LOCK_LIMIT` 8 s + 80 s + its 5 s margin = 93 s.
    *What `waiting` tells the agent (ruling C5, Task 5 re-review):* `unlock_phone`'s description
    and the note on a `waiting` result say that Lantern has made the lock known, that its unlock
    notice is shown unless he dismissed it, that the tray's Unlock row remains, and to call
    `unlock_phone` again to check (matching Decision 3 as amended; no promise that a retry makes
    Lantern try). Built in the final code wave (`02a8f38`): `WAITING_NOTE` reads "Lantern has
    made the lock known: its unlock notice is shown unless the user dismissed it, and the tray's
    Unlock row remains. The user unlocks the phone. Call unlock_phone again to check." (it
    replaced "Lantern showed its unlock notice; …", which a dismissed notice made untrue).
26. **Clipboard on a locked phone, and the write's echo.** On a phone whose lock reads locked
    the read and the write answer after the unlock outcome (the same wait as `unlock_phone`) with
    the error `locked`, message `phone locked; unlock attempted: unlocked` or `… waiting
    (<detail>)`, the prompt's own detail as it is (Task 3 fix round: never re-mapped to `unlock
    failed`). Nothing is written and nothing is held for later: the agent calls again. The
    write's echo is skipped by `ClipSync` itself, not by the PC echo memory: using that memory
    would also swallow his own later copy of the same text on the phone, which the PC never had.
    On a phone whose clips carry a timestamp the skip is spent by the first change that echoes
    the agent's text (its repeat fire is dropped by the timestamp), so his later copy of the same
    text is sent. *Stamp 0 (ruling C1, wave A):* on a phone whose clips carry no timestamp, a fire
    can't be told from its repeat, so the skip holds until a change with other text arrives, and
    the agent's text never reaches the PC. Cost: on such a phone, his own copy of the very same
    text is not sent to the PC until he copies something else. *A blank read between two fires
    (phone F1, final code wave `120ae4f`):* a null or empty read (the phone locked between two
    fires of one clip, or an empty clip) is not other text: it neither records its timestamp nor
    spends or clears the skip, so a repeat fire of the agent's write is still skipped.
    *An agent write supersedes a held PC copy (ruling T2-R1):* a PC copy the helper holds for
    after the unlock is dropped by an agent's write, so the older PC copy never overwrites the
    agent's later text. Cost: a PC copy made while the phone was locked is lost if an agent writes
    first.
    *A late write is refused (ruling P1, as 8a's `ui_type` `stale`):* the helper sets nothing when
    the write would start more than 5 s after its receipt and answers `stale`; lanternd answers the
    agent `stale` with `retry_ms` 500. *(Ruling T2-R2)* The stale rule is checked again right before
    the set, so a late write is bounded at 5 s, not about 8 s. Cost: one more retry.
    A sensitive clip is returned marked `sensitive: true` (no policy in Lantern; the harness
    decides), and clipboard sync still never sends one to the PC. Both tools work with
    `clipboard_sync = false` and never touch the PC clipboard or another phone.
27. **The notification list and `open_notification`.** Per live session at most 256 entries (the
    companion's cap), oldest dropped first, an update replaced in place, fed before the
    focused-window filter (so the app he has focused is listed too). Emptied when the session
    ends, when that phone's `notif_state` goes from ready to unavailable (the companion's key table
    is gone, so nothing listed could be opened), and when the `notifications` setting reads off.
    Never on disk, never in a log. `open_notification` sends nothing to the notification's window:
    no `focus`, no activation token (a token-less `focus` makes the window ask for attention); the
    agent path sends only the helper's `notif_open`.
    *His window gets the phone's focus back (ruling P2):* when the app's window is already open,
    lanternd then gives his PC-focused Lantern window of that phone the phone's focus as at the
    end of an agent action (8a's restore, read when the open is handled), because firing the
    intent on the app window's display can move the phone's focus there (the same bug class as
    amendments 14, 19 and 22). Still nothing is sent to the
    notification's own window. A spawned window relies on 8a's focus-back after an agent open
    (amendment 19). Cost: one extra focus frame for his own window.
    *The result (ruling P4):* `open_notification` returns exactly `open_app`'s `Opened`
    (`{"op":"opened","win":…,"reused":…}`).
    *The lock:* when the app's window has to be spawned, an open that the phone's lock blocks
    answers `locked`; after the unlock lanternd reopens the app as an agent's (amendment 18) but
    does not replay the notification: the agent calls `open_notification` again. When the app's
    window is already open, the call answers `opened` (`reused`) at once with no lock check: on a
    locked phone that may be an open the lock stopped (Plan 6's click behaviour, unchanged).
    *The deferred open is paused too (ruling C3, wave A):* a notification open waiting for its
    spawned window's first `opened` is checked against his input once more when the window opens
    (after the key is found still listed): if he is using the phone then (input within 3 s, or
    something held), the call is answered `user_active` with `retry_ms` and nothing is sent to the
    phone. Input earlier in the wait that is over by then does not refuse it.
