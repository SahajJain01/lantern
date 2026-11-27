# Lantern wire protocol v1

Spoken between the host (`lanternd`, Rust: `host/proto`, crate `lantern-proto`) and the phone-side
server (Java) over a single byte stream.

## Wire format

- All integers are big-endian.
- Frame: `u32 len` (bytes after this field), `u8 kind`, `u32 stream`, `payload[len-5]`.
- Control payload: UTF-8 JSON. Stream `0` is the session (hello/bye/error, and the session-wide
  catalogue, `companion` and `clip` messages). Stream `N>0` is the window id assigned by `lanternd`.
- Video payload: `u64 pts_us`, `u8 flags` (bit0 config, bit1 key), then the codec bytes (Annex-B).
- Input payload: `u8 type` (1 pointer, 2 scroll, 3 key), then:
  - pointer: `u8 action` (0 down, 1 up, 2 move, 3 hover-move, 4 cancel), `u64 id`, `f32 x`, `f32 y`,
    `u32 buttons`, `f32 pressure`
  - scroll: `f32 x`, `f32 y`, `f32 h`, `f32 v`
  - key: `u8 action` (0 down, 1 up), `u32 keycode` (Android), `u32 meta`, `u32 repeat`
- Audio payload (window audio, see "Window audio"): `u64 pts_us` (the sender's monotonic clock at
  the block's first sample, for counters only; no side schedules by it), `u8 format` (`1` = s16le,
  48 kHz, stereo, the only format), then the samples: whole stereo frames, 4 to 9600 bytes
  (`MAX_AUDIO_SAMPLES`; 10 ms = 1920 bytes, `AUDIO_BLOCK`, in practice).

## Details

- Frame kinds: `1` Control, `2` Video, `3` Input, `4` Audio. Any other kind is a protocol error.
- Max payload is `8 << 20` bytes (8 MiB), so `len` must be in `5 ..= MAX_PAYLOAD + 5`; anything else
  is rejected as invalid data before the payload is read.
- EOF exactly at a frame boundary is a clean end of stream. EOF inside a frame (including inside the
  4-byte `len`) is an error.
- Pointer and scroll `x`/`y` are normalized to `0..1` of the video, i.e. of the part of the display the
  encoder captures: its top-left `align16(w)×align16(h)` (sizes aligned down to 16). The helper scales
  by that size, not the display's. `f32` is IEEE-754 binary32.
- Input payloads must be exactly the size of their type; trailing bytes are an error.

## Control messages

JSON objects tagged by `"t"` (snake_case). Example:
`{"t":"open","pkg":"com.android.settings","user":0,"w":1280,"h":800,"dpi":160}`

| `t` | fields |
|---|---|
| `hello` | `version: u32`, `token: string`, optional `keyboard: bool`, optional `screen_off: bool`, optional `notifications: bool` (each absent = true; lanternd → helper only) |
| `open` | `pkg: string`, `user: u32` (Android user/profile id, `0..=i32::MAX`), `w: u32`, `h: u32`, `dpi: u32`, optional `activation_token: string`, optional `phone: string` (window → daemon only), optional `sound: bool`, optional `mic: bool` (each absent = true; daemon → helper, see "Window audio") |
| `opened` | `display: i32`, `task: i32`, `codec: string`, `w: u32`, `h: u32`, optional `moved: bool` (absent = false), optional `label: string` (the app's launcher label), optional `work: bool` (absent = false; the app runs in a work profile) |
| `resize` | `w: u32`, `h: u32`, `dpi: u32` |
| `resized` | `w: u32`, `h: u32` |
| `focus` | optional `activation_token: string` |
| `close` | none |
| `closed` | `reason`: one of `"closed"`, `"app_exited"`, `"error"` |
| `error` | `msg: string`, optional `code: string`, optional `version: u32` |
| `bye` | none |
| `app` | `pkg: string`, `user: u32`, `label: string`, optional `work: bool` (absent = false), `icon: string` (base64 PNG, or `""`). Helper → daemon, stream 0 |
| `apps_end` | `count: u32` (the number of `app` messages in the full catalogue just sent). Helper → daemon, stream 0 |
| `app_removed` | `pkg: string`, `user: u32`. Helper → daemon, stream 0 |
| `companion` | `state`: one of `"ready"`, `"unavailable"`; optional `msg: string`. Helper → daemon, stream 0 |
| `clip` | `text: string`. Stream 0, both directions |
| `ime` | `op`: one of `"commit"`, `"compose"`, `"finish"`; `text: string` (`""` for `finish`). Window stream `N`, window → daemon → helper |
| `locked` | `reason`: one of `"clipboard"`, `"open"`, `"session"`, `"agent"` (Plan 8b: only in answer to `lock_query`). Helper → daemon, stream 0 |
| `unlocked` | none. Helper → daemon, stream 0 |
| `unlock` | `pin: string` (4–16 ASCII digits). Daemon → helper, stream 0. Never logged, no golden vector |
| `unlock_result` | `ok: bool`, optional `reason: string` (values under "Lock rules"). Helper → daemon, stream 0 |
| `notif` | `key: string` (32 lowercase hex), `pkg: string`, `user: u32`, `title: string`, `text: string`, `when: u64` (ms since the epoch), optional `silent: bool` (absent = false). Helper → daemon, stream 0. Title and text never logged |
| `notif_removed` | `key: string`. Helper → daemon, stream 0 |
| `notif_open` | `key: string`, `win: u32` (the window whose display the notification's intent opens on). Daemon → helper, stream 0 |
| `notif_state` | `state`: one of `"ready"`, `"unavailable"`; optional `msg: string`. Helper → daemon, stream 0 |
| `blur` | none. Host-only: window → daemon on the window's stream `N`; lanternd never forwards it |
| `lock_query` | `id: u64` (lanternd's request id). Daemon → helper, stream 0 (Plan 8b, "Lock rules") |
| `lock_state` | `id: u64`, `state`: one of `"locked"`, `"unlocked"`, `"unknown"`. Helper → daemon, stream 0, the one answer to `lock_query` |
| `clip_read` | `id: u64`. Daemon → helper, stream 0 (Plan 8b, an agent's read of the phone's clipboard) |
| `clip_write` | `id: u64`, `text: string` (1 byte to `MAX_CLIP`). Daemon → helper, stream 0 (an agent's write). Text never logged |
| `clip_result` | `id: u64`; on success optional `text: string` (a read; absent = the clipboard holds no text) and optional `sensitive: true` (absent = false); on failure `code: string` and `error: string`, no `text`. Helper → daemon, stream 0, the one answer to `clip_read`/`clip_write`. Text never logged |
| `audio_state` | `sound`, `mic`: each one of `"on"`, `"off"`, `"unavailable"` (`"pending"` is host-only; lanternd ignores it from a helper); optional `sound_msg: string`, optional `mic_msg: string` (why that half is `unavailable`; absent otherwise). Helper → daemon, window stream `N` (see "Window audio") |
| `recording` | `on: bool`. Helper → daemon, window stream `N`: the window's app started or stopped recording while its `mic` is `on` |

## Session rules (phone helper)

- The first frame must be `hello` on stream 0 with `version: 1` and the helper's token. The helper
  replies `hello{version:1, token:""}`; on a wrong token (or anything else first) it sends one
  `error{msg}` on stream 0 and closes the connection. On a wrong version it sends
  `error{msg, code:"version", version:<the helper's own version>}` instead (the helper never
  answers `hello` with another version). Phone state (stay-awake, keyboard, panel) only changes
  after a valid hello.
- lanternd sends `keyboard:false` when the user turned the Lantern keyboard off
  (`lantern_keyboard = false` in settings.toml, read at each session start); it is omitted when
  true, so that `hello` keeps its v1 bytes. The helper reads it before it starts the session; a
  non-boolean `keyboard` is a protocol error. With `keyboard:false` the session is stay-awake
  only: no keyboard setting is touched, no `ime_prev` goes to the companion, and `ime` from a
  window is dropped (logged once per stretch, never the text).
- lanternd sends `screen_off:false` unless the user turned "Turn the phone's screen off" on
  (`screen_off = true` in settings.toml, default false, read at each session start); `true` is
  omitted, so that `hello` keeps its v1 bytes and an absent field means the panel goes off. With
  `screen_off:false` the helper wakes the phone but leaves its panel on, and the unlock never turns
  it off afterwards. A non-boolean `screen_off` is a protocol error.
- `lanternd` treats a handshake `error` with `code:"version"` (or, from a helper predating
  `code`, a `msg` starting `protocol version mismatch`) as a version mismatch and exits 3 (see
  Exit statuses); any other handshake `error` is retried with backoff.
- `opened` is sent before any video for that window. `codec` is `"h265"` or `"h264"`.
  `moved:true` means the task on the display existed before the launch (the app was already open
  on the phone or in its recents, and Android moved that task onto the Lantern display: LauncherApps
  cannot request a new task, and singleTask apps reuse theirs). Closing the window quits it. The
  helper only sends `moved` when true, so an ordinary `opened` is the v1 bytes; the client prints
  one line about it on stderr. Before launching, the helper records the app's tasks for that user
  on every display; if no task reaches the Lantern display within 3 s, it removes any task of that
  app and user that was not in the record (wherever it landed, e.g. the phone's own screen), never
  one that existed before, and fails the open.
- `open.user`: the helper resolves `pkg`'s launcher activity in that user's package manager and
  starts it as that user (`am start --user N` semantics). For a user with the
  `no_debugging_features` restriction (Android bars the shell uid from such users) that is a profile
  of the current user (work profile, private space, clone), it resolves and starts the activity
  through LauncherApps instead (`ILauncherApps.getLauncherActivities` / `startActivityAsUser`, the
  launcher's profile-group-checked path). Before creating a display it refuses, as a per-window
  failure, a user that does not exist, is not running or not unlocked, bars adb and is not such a
  profile (or LauncherApps refuses it), and a `pkg` that is not installed for that user or has no
  launcher activity. If the helper's hidden user/package checks themselves fail on user 0, it falls
  back to `getLaunchIntentForPackage`. The `error.msg` is meant for the person at the PC (e.g.
  `open com.x failed: com.x is not installed for Android user 10`).
- `resized{w,h}` answers `resize`, and is also sent unprompted when the app rotates its display.
- A per-window failure (open, resize or the video stream) is `error{msg}` followed by
  `closed{reason:"error"}` on that window's stream; the session continues.
- Frames for an unknown or already-closed window are ignored. A protocol error (bad JSON, unknown
  `t`, bad input payload, video from the host, audio on stream 0 or an audio payload that does not
  decode, `audio_state` or `recording` from the host) ends the session with `error{msg}` on
  stream 0.
- `bye` (or EOF) ends the session: the helper closes every window without sending `closed`.

`code` and `version` on `error` are omitted when absent, so a plain error is still
`{"t":"error","msg":"..."}`. The only `code` defined in v1 is `"version"`.

Later additions (e.g. pausing a window's encoder, Plan 4) stay within protocol v1, without a
version bump: the helper jar is embedded in and deployed by `lanternd`, so both sides always ship
together. Plan 3 added only `hello.keyboard` (optional) on the helper side; everything else it
added is host-only (`daemon`, `status_report` state `paused`, the window-IPC errors below).

`label` and `work` on `opened`, `work` on `app`, and `msg` on `companion` are omitted when absent
(`work` when false), so an `opened` without them is still the v1 bytes. Plan 4a adds the new
types `locked`, `unlocked`, `unlock` and `unlock_result` (all stream 0, see "Lock rules"), within
v1. Plan 4b adds nothing on the helper side: only the host-only optional `open.phone`,
`daemon.serial` and `status_report.phones`, each omitted when absent, so every existing message
keeps its bytes (the golden vectors are unchanged). Plan 4c adds only the `locked.reason` value
`"session"` (see "Lock rules"); every existing golden vector keeps its bytes, and
`control_locked_session.bin` is the one new vector. Plan 6 adds the stream-0 types `notif`,
`notif_removed`, `notif_open` and `notif_state`, the optional `hello.notifications` (omitted when
true), the host-only `blur` and the optional host-only `status_report.phones[].notifications`, all
within v1 (see "Notifications"). Every existing golden vector keeps its bytes; the six new ones
are `control_notif`, `control_notif_removed`, `control_notif_open`, `control_notif_state`,
`control_hello_notifications_off` and `control_blur`. Plan 8b adds the stream-0 types
`lock_query`, `lock_state`, `clip_read`, `clip_write` and `clip_result` and the `locked.reason`
value `"agent"`, plus host-only `agent_call` ops and `agent_reply` results (see "Agents (MCP)"),
all within v1. Every existing golden vector keeps its bytes; the eight new ones are listed under
"Golden vectors". `build.py install` restarts lanternd, which ends every helper, so an old helper
never meets these types. Window audio adds frame kind `4` (Audio), the window-stream types
`audio_state` and `recording` (helper → daemon), the optional `open.sound` and `open.mic` (each
omitted when true) and the host-only optional `status_report.windows[].audio`, all within v1 (see
"Window audio"). Every existing golden vector keeps its bytes; the four new ones are listed under
"Golden vectors".

## Window audio

An app open in a Lantern window plays through the PC and records the PC's microphone, per window
(design `docs/superpowers/specs/2026-11-27-lantern-window-audio-design.md`).

- **Audio frames** (kind `4`, payload under "Wire format") travel only on a window stream `N`:
  helper → daemon the app's sound, daemon → helper the PC's microphone for the app. Stream `0` is
  reserved for a later whole-phone sound: an audio frame on stream 0 is a protocol error at the
  helper (`error{msg:"audio on stream 0"}`), and lanternd drops one from a helper with a debug
  line. A payload that does not decode (short header, format other than 1, no samples, a ragged
  stereo frame, more than 9600 sample bytes) is the helper's protocol error
  `"bad audio frame (<n> bytes)"`, which names the size only. An audio frame for an unknown or
  closing window is dropped silently. Neither side logs a sample.
- **`open.sound` / `open.mic`** (daemon → helper; absent = true, omitted when true so an `open`
  keeps its v1 bytes): whether the helper puts the app's sound on the PC (a "sound" rule for the
  app's uid) and feeds it the PC's microphone while it records (a "mic" rule). A non-boolean
  value is the protocol error `"open.sound: want boolean"` / `"open.mic: want boolean"` (never the
  value). An unwanted half is `off` and the app keeps the phone's own speaker or microphone.
  lanternd ignores both fields from a window client and decides them itself; a lanternd without
  its audio part sends `sound:false, mic:false` in every forwarded `open`.
- **`audio_state`** (helper → daemon, window stream `N`): sent once after `opened` (the window's
  rules decided) and again on every change (a rule that ends says `unavailable` with
  `"audio stopped (<class>)"`). `*_msg` says why a half is `unavailable`, for instance
  `"the phone's limit of audio rules is reached"`, `"the app's uid could not be read"`,
  `"a system app's sound stays on the phone"`, `"audio rule failed (<class>)"` or
  `"the phone does not say when the app records"`. A refused or failing rule never fails the
  open.
- **`recording{on}`** (helper → daemon, window stream `N`): the window's app started (`true`) or
  stopped (`false`) recording, sent only on a change and only while the window's `mic` is `on`.
  When a mic rule ends while its app records, the window gets `recording{on:false}` before the
  `audio_state` that says so.
- The helper sends nothing for a window (no `audio_state`, `recording` or audio frame) after it
  closed, and releases the window's rules with it on every path (`close`, app exit, stream
  failure, session end). Rules are counted per app uid: windows that share a uid share its rules,
  and the sound goes to the lowest window id of the uid.
- `audio_state` and `recording` from the host are protocol errors at the helper (like any type
  the host may not send).
- lanternd (window IPC): an audio frame from a window client is a protocol error for that client
  only (dropped as a disconnect; it never reaches the helper). The helper's audio frames,
  `audio_state` and `recording` are never forwarded to the window client.

### lanternd's side: the settings and what `status` shows (host-only)

- **The open's halves** are decided once per window, when lanternd forwards its `open`: `sound`
  from the `app_sound` setting, `mic` from `pc_microphone` (both in `settings.toml`, default
  `true`; tray rows 18 and 19). A window an agent opened (its `lantern open` process is one
  lanternd spawned for an agent) gets `sound:false, mic:false` whatever the settings say, and so
  does every window of a lanternd without its audio part. A change of `app_sound` or of
  `pc_microphone` to on applies to windows opened afterwards; an open window keeps its halves.
- **`pc_microphone` off applies at once:** every running PC capture ends, and every window that
  was open at that moment (also one not yet `opened`) is blocked: a later `recording{on:true}`
  from it starts nothing until it is reopened (its app then records the silence the helper
  feeds). lanternd counts each on→off edge of the setting before publishing it, so an off and an
  on in quick succession (the tray, or a hand edit and a tray click) still end the captures. Two
  hand edits of `settings.toml` inside one 2 s file poll are one change for lanternd: an off
  undone within the poll is never seen and has no effect.
- **`echo_cancel`** (tray row 20, default `true`) is read when a capture starts: a change applies
  at the next capture start, never to a running one. With it on, the capture records the echo
  canceller's source (`lantern.echo-cancel.source`, started with the first capture that wants it
  and ended with the last); when the canceller can't start, the plain default input
  (`echo: "unavailable"`).
- **The capture** follows the PC's default input: `pactl get-default-source` is read and checked
  at each capture start, and `pw-cat --record` names no `--target` except the echo canceller's
  source (echo on) or the source seam. An empty or unreadable default, or one ending in
  `.monitor`, refuses the capture. A capture already running is not checked again: if the default
  input is switched to a monitor while it runs, it follows it until the app's next recording
  start, which checks again. A player or capture that fails is restarted at most once per window and direction per
  minute.
- **`status_report.windows[].audio`** is the helper's `audio_state` with lanternd's own word laid
  over it: a half decided off is `off` with msg `"off in Lantern settings"` or `"opened by an
  agent"`; a microphone blocked by `pc_microphone` is `unavailable` with `"PC microphone turned
  off in Lantern settings"`; a PC player or capture that failed or was refused is `unavailable`
  with `"the PC player stopped; Lantern restarts it within a minute"`, `"the PC microphone
  stopped; Lantern restarts it within a minute"`, `"the PC's default input could not be read"` or
  `"the PC's default input is a monitor of an output; Lantern does not record it"`; otherwise the
  helper's half (`pending` until its first `audio_state`). `recording` is `true` only while the
  window's PC capture runs, and `echo` is present only then.
- **Test seams** (lanternd's environment, tests and the device suite only):
  `LANTERN_DEBUG_AUDIO_SINK` (the player's `--target`), `LANTERN_DEBUG_AUDIO_SOURCE` (replaces
  the default-input read; with it set the echo canceller never starts and `echo` is `off`),
  `LANTERN_AUDIO_TOOLS` (the directory holding `pw-cat`, `pipewire` and `pactl`). On the phone,
  `/data/local/tmp/lantern-test-audio-cap` holding `1`..`5` caps the number of app uids with
  rules (read once per helper session); the cap refuses like Android's own `-1`.

## Text, clipboard, catalogue rules

- Size limits, in UTF-8 bytes of the JSON string value (before escaping), the same constants on
  both sides (`lantern_proto::MAX_*`, `Proto.MAX_*`):
  - `clip.text`: at most `MAX_CLIP = 1 << 20` (1 MiB). Larger clipboard text is not sent.
  - `ime.text`: at most `MAX_IME_TEXT = 1 << 16` (64 KiB). Longer input is split into several
    `commit`s on character boundaries by the window. The daemon does not forward a larger `ime`
    (a protocol error for that client); the helper treats one as a protocol error.
  - `app.icon`: the PNG is at most `MAX_ICON = 1 << 20` bytes (1 MiB) before base64; a larger
    icon is sent as `""`.
- `ime` ops: `commit` inserts `text` at the cursor (replacing any composing text); `compose` sets
  the composing (preedit) text to `text` (`""` clears it); `finish` ends composition, keeping the
  composing text, and carries `text: ""`.
- `ime` is only meaningful for a live window: the helper drops (logs and ignores) an `ime` for a
  window that is unknown, closing or already closed, like any other window frame. An unknown `op`
  or a `text` over `MAX_IME_TEXT` is a protocol error (checked before the window lookup).
  `ime` on stream 0 is a protocol error.
- Catalogue: once the session is up and the companion is linked, the helper relays a full
  catalogue (one `app` per launcher app per profile, then `apps_end{count}`), then live `app`
  (added or changed) and `app_removed` messages. A full catalogue whose `apps_end.count` matches
  the `app` messages received replaces the previous one (apps missing from it are removed); a
  partial one (the link dropped mid-list, or the count differs) removes nothing.
- Several phones: see "KDE menu (catalogue layout)" below. A matching full catalogue from phone S
  removes only S's own entries that it did not list (only for the Android users that sent at
  least one `app`); `app_removed` removes S's one entry.
- `companion{state}` is sent after the hello reply: `"ready"` when the companion linked and the
  Lantern keyboard is selected, `"ready"` with `msg:"keyboard off in Lantern settings"` when it
  linked and the hello said `keyboard:false`, `"unavailable"` (with a `msg`) otherwise:
  `"companion did not connect"`, or `"keyboard switch failed: <reason>"` when the companion
  linked but selecting its keyboard failed (the catalogue still syncs; only PC text input is
  missing). Without the
  companion the session still works, with no catalogue and no PC text input.
- `clip` carries plain text only, on stream 0, and only changes sync: nothing is pushed when a
  session starts. Each side suppresses only the echo of the text it last received from the
  other side (setting a clipboard fires its own change notification, and Klipper may re-own the
  PC selection with the same text); it never remembers its own sent text, so a re-copy is always
  sent. Any other local change, synced or not (sensitive or secret, over `MAX_CLIP`, no text or
  empty text), clears the received text, so copying it again later is sent. Android fires its
  listener twice per copy: the helper skips a change whose `ClipDescription.getTimestamp()`
  equals the last handled one. Neither side sends empty
  text or text over `MAX_CLIP`; a `clip` from lanternd over `MAX_CLIP` is a protocol error on
  the helper (checked before anything else). `clip` on a window stream is a protocol error.
- Secrets stay put: the helper never sends a phone clip whose description has the extra
  `android.content.extra.IS_SENSITIVE = true`; lanternd never sends a PC selection that offers
  `x-kde-passwordManagerHint` with content `secret` (or whose hint can't be read).
- Clipboard sync off (`clipboard_sync = false` in settings.toml, applied within 2 s, no
  restart): nothing crosses either way. lanternd sends no `clip` and discards the helper's `clip`
  without touching the PC clipboard; the helper is not told (it still sends phone copies, which go
  no further than lanternd). Turning it back on forgets the remembered echo text.
- lanternd reads the PC clipboard (the regular selection only, never the primary selection)
  through `ext_data_control_v1` on its own thread and connection, preferring the mime types
  `text/plain;charset=utf-8`, `UTF8_STRING`, `text/plain` in that order, and offers all three
  when it sets the selection. Each read has a 1 s timeout and a `MAX_CLIP + 1` byte cap. The
  helper listens for phone clipboard changes on its own `lantern-clip` Looper thread, from the
  session-up hook until teardown. Neither side ever logs clipboard text, only its length.
- Several live phones (Plan 4c): lanternd keeps one echo memory (the rules above) per live phone,
  and the fan-out goes through the PC selection:
  - A PC copy goes to every live phone, each through its own memory.
  - A phone copy is set on the PC selection only. When that selection's own change event comes
    back, it goes on to every other live phone; its source's memory suppresses it, so a phone
    never gets its own copy back. Without a PC clipboard (no Wayland) phone copies reach no other
    phone.
  - lanternd keeps the phone texts it put on the PC whose event hasn't come back yet, oldest
    first, at most 8 (the *in-flight list*). An event whose text is in the list removes that
    entry and every older one; if a newer phone text is still in flight, it is a **stale echo**
    (both phones copied before the first copy's event came back) and goes nowhere, changing no
    memory, so it never overwrites the newer copy. An unsyncable PC change clears every memory.
  - Sends to the phones never block: lanternd `try_send`s to every live helper first; the helpers
    whose queue is full share one 1 s wait. A helper still full after that wait counts as wedged,
    and only its own session ends.
- An agent's read and write (Plan 8b, `clip_read`/`clip_write` → `clip_result`, stream 0): they
  are independent of `clipboard_sync` (both work with it off) and of the PC clipboard. Both run on
  the helper's `lantern-clip` thread, one at a time behind the other clipboard work there.
  - The read is a fresh `getPrimaryClip()`: the text (at most `MAX_CLIP`; more is `code:
    "too_large"`, no text), or no `text` when the clipboard is empty or holds no text (an image, a
    file link). A clip the phone marks sensitive (`IS_SENSITIVE`) **is returned**, with
    `sensitive: true` (one helper constant, `AgentClip.RETURN_SENSITIVE`); clipboard sync still
    never sends such a clip to the PC.
  - The write sets the phone's clipboard only (`newPlainText`): lanternd sends nothing to the PC
    clipboard, to other phones or to the fan-out memory. Its own change event is not sent to the
    PC: `ClipSync` skips the phone change that echoes the agent's text (not the PC echo memory).
    On a phone whose clips carry a `ClipDescription` timestamp, the first such change spends the
    skip (a repeat fire of it is dropped by the stamp check), so his own later copy of the same
    text, a new timestamp, is sent. On a phone whose clips carry none (timestamp 0), a fire can't
    be told from its repeat, so the skip holds until a change with other text arrives: the
    agent's text never reaches the PC, and the cost is that his own copy of the very same text
    on that phone is not sent to the PC either until he copies something else. A change with
    other text clears the skip in both cases; a null or empty read (the phone locked between two
    fires, or an empty clip) is not other text: it neither records its timestamp nor spends or
    clears the skip. An agent's write drops a PC copy the helper holds for after the unlock (the
    agent's text is newer).
  - A write more than 5 s (`WRITE_STALE_MS`, monotonic) past its receipt, checked when it starts
    and again right before the set, sets nothing and is answered `code: "stale"` (lanternd answers
    the agent `stale` with `retry_ms` 500, as 8a's `ui_type`).
  - On a phone whose lock reads locked (`dumpsys trust`, a sure read) neither reads nor writes:
    the helper opens the stretch as for any clipboard obstacle (`locked{reason:"clipboard"}`,
    "Lock rules") and answers `code: "locked"`. Nothing is written or held for later. A read that
    returns no clip while the lock can't be read is `code: "clip_unavailable"`.
  - `error` on a failed `clip_result` names only an exception's class, never the text, and lanternd
    never forwards it: it maps `code` to fixed agent messages. Neither side logs the text (the
    helper logs `clip: agent read: <n> chars[, sensitive]` or the outcome word, and `clip: agent
    write (<n> chars) set on the phone`; Rust holds it as `ClipText`, whose `Debug` prints `ClipText(<n>
    bytes)`).

## Lock rules (PIN keyguard)

While the phone's secure keyguard is locked (`dumpsys trust`: `deviceLocked=1` on the
`(current)` user's line), Android returns null for every clipboard read and apps may fail to
start. The helper reads that state with `dumpsys trust` (3 s timeout); an unknown state (no
current-user line, a failing or slow `dumpsys`) counts as unlocked when deciding whether to
report a lock, so Lantern only reports a lock it is sure of (it never ends a stretch, see below).
A work profile's own `deviceLocked` line is ignored.

- `locked{reason}` is sent once per locked stretch, when the lock first gets in the way:
  `"clipboard"` when a PC `clip` arrives or a phone clipboard change reads back null while
  locked, `"open"` when a window's open fails while locked (sent before that window's
  `error`/`closed`, which keep the helper's message; `locked` itself is stream 0 only), and
  `"session"` once per helper session at session-up (right after the hello reply) when a sure
  read says locked; an unknown or unlocked read sends nothing then. lanternd treats it like any
  other reason (one notice per stretch, so a PIN-locked phone asks for its PIN as soon as its
  session is ready, unless its PIN is remembered (Plan 7, below); a swipe-only phone never
  reads as locked and never prompts).
- Every phone has its own stretch (Plan 4c): its own notification and tray Unlock row, and its
  `locked`/`unlocked`/`unlock_result` never touch another phone's. There is one PIN dialog at a
  time across phones: a click for phone B while A's dialog is open is queued (at most once per
  phone; dropped when B unlocks) and B's dialog opens after A's answer if B is still in the
  stretch it was clicked in. A click for a phone that already has a PIN awaiting its result
  (typed or saved) waits the same way: its dialog opens when that attempt ends (its result, its
  60 s expiry, a PIN that was not sent, a new session of that phone, a late result that drops
  the waiting typed PIN, or a wallet lookup that hands nothing on), so one attempt per phone is
  in flight at a time and a result is never credited to a PIN typed after the one it answers.
  The answer is pinned to the phone it was asked for and to the session it was asked in: an
  answer that comes after its stretch ended is wiped, and once handed on, lanternd sends the
  `unlock` only while that phone's session with that number is up and the phone reads locked;
  otherwise the PIN is wiped unsent and the "not sent" answer carries that PIN's hand-off number
  (the prompt numbers every PIN it hands on, never reusing a number while lanternd runs), so
  only the attempt, or the typed PIN awaiting its result, with that number takes it; the session
  number decides only whether lanternd sends. The hand-off to lanternd's run loop is a queue of
  one: a PIN that finds it full waits up to 2 s for the slot (so two phones locking together
  both get their automatic attempt, the second up to 2 s later); after that a typed PIN is
  dropped and a saved one is not used (`busy`). The PIN is tied to its session, not to its lock
  stretch: within one session, a PIN handed on at one lock can still be typed at the next lock
  (the phone unlocked and locked again before it was sent); it is then that lock's one attempt
  and its result is credited to it. That lock shows the plain "Unlock your {name}" notice until
  the result comes, where an automatic attempt otherwise shows none. A dialog still open when
  lanternd stops is killed.
- `lock_query{id}` (Plan 8b, `unlock_phone`) asks the helper for one fresh read (`dumpsys
  trust`, the same 3 s cap, on the `lantern-clip` thread). On a sure read of locked with no
  stretch open the helper opens one with `locked{reason:"agent"}` (Plan 7's automatic attempt
  then runs as for any reason); inside a stretch, or after the session's teardown, it sends no
  `locked`. Then it answers `lock_state{id, state}`: `"locked"`, `"unlocked"`, or `"unknown"` (the
  read failed or was not sure). The helper sends `"agent"` only in answer to `lock_query`, and
  `locked` always goes before the `lock_state` that reports it. An `"agent"` stretch ends like any
  other, on the helper's own poll.
- During a stretch the helper re-reads the lock every 2 s. Only a successful read of unlocked
  (`deviceLocked=0`) ends it: the helper sends `unlocked` (the next obstacle starts a new
  stretch). An unknown read mid-stretch keeps polling. A session that ends mid-stretch sends no
  `unlocked` and drops the held PC copy.
- A PC `clip` that arrives while locked is not written: the helper holds the latest one and
  writes it right after the unlock (its echo is suppressed as usual). A phone copy read after
  it drops the held copy, being newer.
- `unlock{pin}` (stream 0 only) asks the helper for one unlock attempt; it answers with exactly
  one `unlock_result{ok, reason?}` (`reason` omitted when absent). The attempt runs off the
  control thread: re-read the lock, wake display 0, swipe up, check that display 0's focus is
  the keyguard, re-read the lock, type the digits and ENTER on display 0 only, then poll the
  lock for 3 s. Every key and the swipe target display 0 explicitly or the attempt fails; there
  is no retry, and the panel goes back off afterwards if the session had turned it off.
  `reason` is one of:

  | `ok` | `reason` | Meaning |
  |---|---|---|
  | `true` | omitted | the PIN unlocked the phone (a read of `deviceLocked=0` after ENTER) |
  | `true` | `"already unlocked"` | unlocked before anything was typed; no digit sent |
  | `false` | `"wrong PIN"` | a successful read after ENTER still says locked |
  | `false` | `"unlock not confirmed"` | no read after ENTER succeeded: not the user's error |
  | `false` | `"lock screen not reached"` | display 0's focus was not the keyguard; nothing typed |
  | `false` | `"lock state unknown"` | the lock could not be read before typing; nothing typed |
  | `false` | `"busy"` | another attempt is still running; this PIN was dropped untyped |
  | `false` | `"unlock failed"` | the attempt could not run or threw (e.g. key injection failed) |

  lanternd shows "That PIN didn't unlock {name}" only for `"wrong PIN"`, and "Couldn't unlock
  {name}" with the reason (a "check the phone" text for `"unlock not confirmed"`) otherwise.
  For a saved PIN (Plan 7, below) the texts differ: `"wrong PIN"` shows "The saved PIN didn't
  unlock {name}" / "Lantern forgot it."; a maybe-typed outcome (`"unlock not confirmed"`,
  `"unlock failed"`, an unknown reason, no result within 60 s, or the phone's session ending
  before its result) the "check the phone" text
  ("Couldn't unlock {name}"); and an untyped one (`"lock screen not reached"`, `"lock state
  unknown"`, `"busy"`) the plain "Unlock your {name}" notice. Each has the action **Enter
  PIN…**. A saved PIN that unlocks the phone shows nothing.
- PIN rules: a PIN is 4–16 ASCII digits. lanternd checks that before sending (the dialog's one
  trailing newline is trimmed), and the helper accepts nothing else: any other `pin` value is
  the protocol error `bad unlock`, which never quotes the value. lanternd sends a PIN only (a)
  on a user's click (the notification's action or the tray's Unlock row, one dialog at a time
  across phones), only to the phone whose notice or row was clicked, only while the session it
  was asked in is up and the phone reads locked (an answer that comes after its stretch ended is
  wiped), and only once per answer; or (b) for a phone whose "Remember {name}'s PIN" option is
  on, once per locked stretch from the desktop's Secret Service, only to the phone whose serial
  the item was saved under (the search names the serial and the item's attributes must read it
  back), and only into the session it was looked up for while the phone reads locked (a PIN
  whose session has ended is wiped unsent; within one session, a saved PIN whose lookup began at
  one lock can be typed at the next lock, as that lock's one automatic attempt, its result
  credited to it, with the plain "Unlock your {name}" notice showing until the result comes). A
  saved PIN the phone rejected, or whose result was not confirmed (`"unlock not confirmed"`,
  `"unlock failed"`, an unknown reason, no `unlock_result` within 60 s, or a new session of that
  phone before its result: an `unlock` queued to a session that then ended counts as sent), is
  forgotten before anything else (the device record is marked `pin_rejected`, then the item is
  deleted; a delete that fails, such as on a closed wallet, stays owed and is retried at that
  phone's next session start or stretch start) and never sent again; a result where nothing was
  typed keeps it (the stretch gets no second automatic attempt; the next stretch tries it
  again). Three more rules keep a saved PIN from being typed twice toward the phone's lockout:
  - The record is marked `pin_rejected` **before** a saved PIN is handed to the session. It is
    cleared again, only while the option is still on, by that attempt's unlock (`ok`, any
    reason), its untyped end, a hand-off lanternd couldn't make (its queue still full after 2 s)
    or a "not sent" answer carrying that attempt's hand-off number, or a typed PIN's save; and,
    only while the option is off, by a confirmed delete of the phone's items. So a lanternd that
    stops, crashes or is killed mid-attempt never sends that PIN again: the phone's next
    connection or lock deletes the item (the user types the PIN once more), and an owed delete
    is never run while that phone's own attempt is in flight (its wallet queue is held until the
    attempt ends).
  - No result crosses a session: when a phone starts a new session, its attempts from the old
    one end at once (a saved PIN is forgotten as maybe typed, also when it is then wiped unsent
    because its session ended: lanternd can't know in time, and the user types it once more; a
    typed PIN awaiting its result is dropped unsaved). Within one session, an `unlock_result`
    that arrives after an attempt's 60 s limit belongs to no attempt: it is logged (with its
    reason and serial), nothing is saved or forgotten because of it, a typed PIN still awaiting
    its own result is dropped unsaved, and no notice is shown (an `ok` still ends the stretch).
    A `"busy"` reply doesn't count as that late result (the helper answers `"busy"` at once for
    the newer PIN). Only that expiry marks a late result as expected; a new session clears the
    mark.
  - Remove and `lantern undo-setup` delete the item (also when the phone's record file exists
    but can't be read: they try the delete and print its outcome). After the tray's Remove
    lanternd also forgets it once more, after any save still queued for that phone (best effort
    when it runs as lanternd stops); `lantern undo-setup` runs only while lanternd is down, so
    no save can be queued then.
  A typed PIN is saved only after a clean `ok` (no reason; never after `"already unlocked"`) in
  the session it was sent in, only while the option is on, and never for a wireless or generic
  serial. Nothing changes on the wire: a saved PIN travels as the same `unlock{pin}` and gets
  the same `unlock_result`. lanternd keeps the PIN only in the Secret Service (one item per
  phone, a `plain` session over the user's own session bus, no prompt ever run) and searches
  only the default collection (`Collection.SearchItems` on the collection `ReadAlias("default")`
  names, right after reading it unlocked; never the service-wide search). It never starts the
  Secret Service: every call carries the no-auto-start flag, and with no service running a saved
  PIN is not used (`no secret service`) and nothing is saved. lanternd never logs it. Neither
  side ever logs the PIN or a decode error of a frame that may carry it (the helper logs only
  `router: unlock requested`; the Rust `Control::Unlock` holds a `SecretPin`, whose `Debug`
  prints `SecretPin(<redacted>)`; lanternd logs only `unlock sent to the helper`). The PIN is
  never a process argument (the dialog prints it on stdout), and the helper zeroes its `char[]`
  when done. No golden vector holds an `unlock`. `locked`, `unlocked` and `unlock_result` from
  lanternd, and `unlock` on a window stream, are protocol errors.

## Notifications

A connected phone's notifications reach the PC as `notif`/`notif_removed`, and a click on the PC
comes back as `notif_open`.

- Stream 0 only: `notif`, `notif_removed` and `notif_state` go helper → lanternd, `notif_open`
  lanternd → helper.
- `hello.notifications:false` (lanternd's `notifications` setting off, read when the hello is
  built, so a switch during a long start counts) means the session forwards no notification; `true` is omitted, so that `hello` keeps its v1 bytes and an absent field
  means on. The session then reports
  `notif_state{state:"unavailable", msg:"notifications off in Lantern settings"}`.
- `notif_state` says whether the phone's notifications reach the PC: `"ready"`, or
  `"unavailable"` with a `msg` (`"notifications off in Lantern settings"`, `"companion
  unavailable"`, `"notification access not granted"`). It never fails or delays a session.
  lanternd shows the last one in `status_report.phones[].notifications` (`{state, msg?}`, absent
  when unknown). The helper sends `"companion unavailable"` at session up when no companion
  link is up at that moment (also one lost between the connect wait and the session-up hook).
  Once notifications have started, each loss of the current companion link sends
  `notif_state{state:"unavailable", msg:"companion unavailable"}` once, and the next link's
  `notif_ready` makes it `"ready"` again.
- When a phone's `notif_state` goes from `"ready"` to `"unavailable"` within a session, the
  phone can no longer remove or open what it forwarded: lanternd closes that phone's
  notifications of the session the way a session end does, without ending the session.
  Notifications shown after the next `"ready"` are unaffected; a second `"unavailable"` does
  nothing more.
- `key` is an opaque id the companion makes per Android notification: exactly
  `NOTIF_KEY_LEN = 32` characters of `[0-9a-f]` (`lantern_proto::valid_notif_key`,
  `Proto.validNotifKey`). No tag or package is in it.
- Caps, in UTF-8 bytes of the JSON string value (before escaping), the same constants on both
  sides: `title` at most `MAX_NOTIF_TITLE = 1 << 10` (1 KiB), `text` at most
  `MAX_NOTIF_TEXT = 1 << 12` (4 KiB). The companion cuts longer ones on a character boundary;
  the helper and lanternd enforce the same caps.
- `when` is the notification's post time in ms since the epoch. `silent:true` marks an update
  that must not alert again (alert-once); it is omitted when false.
- `notif_open{key, win}`: open notification `key` on window `win`'s display. The phone fires only
  the intent the notification itself holds; nothing in the message chooses an intent, package or
  component.
- `blur` is host-only: a window sends it to lanternd on its own stream when it loses the
  keyboard focus (it sends `focus` when it gains it). lanternd never forwards it, and it is not a
  helper type.
- Agents (Plan 8b): lanternd keeps, per live session, the notifications forwarded during that
  session and not yet removed, in memory only (never on disk, never in a log), fed before the
  focused-window filter, so the app he has focused is listed too. At most `MAX_LISTED = 256` per
  phone (the companion's own cap), oldest dropped first; an update replaces its entry in place.
  The list is emptied when the session ends, when that phone's `notif_state` goes from `"ready"`
  to `"unavailable"` (nothing listed could be opened any more), and when the `notifications`
  setting reads off. An agent's open sends only `notif_open{key, win}` to the helper: **no
  `focus` and no activation token** to the notification's window (Plan 6's click path, which
  sends the click's token with `focus`, is unchanged). See "Agents (MCP)".
- Titles and texts are never logged, on either side: no log line, journal, logcat, error message,
  panic or `Debug` output holds them, only sizes and counts (with `key`, `pkg`, `user`). The Rust
  `Control::Notif` holds them as `NotifText`, whose `Debug` prints `NotifText(<n> bytes)`. A
  decode error of a frame that may carry them is reported by size only (`Control::decode`; the
  Java side never logs a parser's message for them).

## Companion link (helper ↔ companion)

The helper talks to the companion app (`dev.lantern.companion`, shipped inside `lantern` with the
helper jar) over its own connection, never through lanternd. It uses the same frames as above,
all on stream 0, with control JSON.

The companion cannot dial the helper: SELinux denies an app `connectto` on the shell's Unix
sockets, and the phone's network policy can block the companion's loopback TCP (the background
firewall chain while it is cached; on Xiaomi also the restricted-networking chain, whatever its
state). So the helper hands the connection over instead:

1. The helper makes a 32-hex link token (not the session token) and two pipes.
2. It acquires the companion's provider `content://dev.lantern.companion.link` as an external
   client and calls `call("link", <token>, {in, out})`: `in` is the read end of the
   helper→companion pipe, `out` the write end of the companion→helper pipe. The provider requires
   `android.permission.DUMP` and refuses any caller but the shell (or root); it answers
   `{ok:true}`, or `{ok:false}` for a malformed token or missing pipes. The helper holds the
   provider until the session ends, which keeps the companion's process un-frozen
   (`ext-provider`). If the provider is missing (companion not installed) the link fails at once.
   Before the call the helper checks the provider's owner: its package must be
   `dev.lantern.companion`, its uid must be that package's uid in user 0, and the package must
   have exactly one current signer whose certificate SHA-256 equals the pin `tools/build.py`
   generates into the helper from the companion signing key. On any mismatch the helper releases
   the provider, logs `companion link refused: <reason>` and treats the companion as unavailable,
   so an app squatting the authority never sees the token or the pipes.
3. The companion sends `hello{version:1, token}` on its pipe.
4. The helper answers `hello{version:1, token:""}`.
5. A connection whose first frame is not a `hello` with the right version and token within 2 s is
   closed. One authenticated companion is linked at a time: a new authenticated one replaces the
   old.

The helper waits up to 3 s for the companion's hello before it starts the session (twice on the
keyboard-less fallback path, about 9 s in all), so lanternd allows 20 s for the hello reply.

The companion's `LinkReceiver` (also DUMP-only) takes one test-only command, `am broadcast --user
0 -n dev.lantern.companion/.LinkReceiver -a dev.lantern.companion.TEST_ACTIVITY --es enabled
true|false`, which enables its `TestActivity` or returns it to disabled. The shell may not
`pm enable` another package's component (only a testOnly package's), so device tests use this.
`TestActivity` is one EditText that logs `text=<content>` with tag `LanternTest` on every change;
it is disabled outside tests. On every new link the companion returns it to disabled if it was
left enabled (a test run killed before its cleanup); no device test spans a relink.

A second test-only command posts synthetic notifications for the device suite (items 40-42), so
no test depends on, fires or cancels anything of a real app: `am broadcast --user 0 -n
dev.lantern.companion/.LinkReceiver -a dev.lantern.companion.TEST_NOTIFY --es op post|cancel --es
id <1-6 digits> [--es title T --es text X --es marker M]` (result 1 = done, 2 = malformed or
refused). `post` works only while `TestActivity` is enabled; `cancel` always works, so a killed
run's leftover test notification can be cancelled with the test screen off. `post` needs the
companion's `POST_NOTIFICATIONS` (declared in its manifest, granted only by the suite) and
posts on the channel `lantern-test`; its click opens `TestActivity` with the extra `notif=M`, which logs
`notif=<M> display=<d>` (tag `LanternTest`). `M` is `[A-Za-z0-9._-]{1,64}`; the suite uses
`lantern-test-<pid>-<n>` and titles that start with `Lantern test`. The companion logs the
op and id, never the title or text.

Messages on the link:

| direction | `t` | fields |
|---|---|---|
| companion → helper | `app`, `apps_end`, `app_removed` | as above; the helper relays them to lanternd on stream 0 |
| helper → companion | `ime` | `op`, `text`, as above (the helper forwards a window's `ime`), plus the link-only `display: u32`, the Android display of the window it was typed in |
| helper → companion | `ime_prev` | `id: string`: the keyboard to restore if the link is lost (the session journal's original `default_input_method`, or `""`) |
| helper → companion | `sync` | none: send the full app catalogue now |
| helper → companion | `notif_sync` | none: start forwarding notifications on this link (only when `hello.notifications` is not false) |
| companion → helper | `notif`, `notif_removed` | as above; the helper checks and rebuilds them, then relays them to lanternd on stream 0 |
| companion → helper | `notif_ready` | `ok: bool`, optional `msg: string`: whether the companion's notification listener is connected; the helper turns it into `notif_state` |

`ime_prev`, `sync`, `notif_sync` and `notif_ready` are link-only (`Msg.LINK_ONLY`): they never
travel between the helper and lanternd. So is
`ime.display`: lanternd's `ime` (v1) has no `display`; the helper adds it, from the window's
stream, only on the link. The
helper sends `ime_prev` once the session's journal exists, and again to a newly linked companion.
Any other `t` from the companion is logged and dropped.

Keyboard on the link:

- When the companion linked, the session's journaled changes are `stay_on_while_plugged_in`,
  then `secure/enabled_input_methods` with `dev.lantern.companion/.LanternIme` appended (unless
  an entry's component already is it; subtypes kept), then `default_input_method` set to it
  (`ime set`). They are restored in reverse at the end, by Cleanup if the helper dies, each only
  while it still holds Lantern's value. Without the companion only `stay_on_while_plugged_in`
  changes. `ime_prev.id` is the journal's original `default_input_method`, or `""` when it was
  absent or is Lantern's own.
- The Lantern keyboard is never a restore target. Originals are cleaned before they are
  journaled: the `enabled_input_methods` original loses every `dev.lantern.companion/.LanternIme`
  entry (recorded absent when nothing is left, so the restore deletes the key), and a
  `default_input_method` original that is absent or Lantern's own becomes the first keyboard of
  the cleaned list, or is recorded absent when there is no other keyboard. The restore applies the same cleaning to a
  journal an older helper wrote. One exception to "only while it still holds Lantern's value":
  an `enabled_input_methods` someone changed during the session that still lists the Lantern
  keyboard loses only that entry; everything else they changed is kept. When the restore deletes
  `default_input_method` (its original was absent or Lantern's own), then after the last entry
  it selects the first other keyboard in the restored `enabled_input_methods` (e.g. one enabled
  during the session). Only when that list holds no other keyboard (absent, or Lantern's alone)
  does it run `ime reset` (5 s bound), which also resets the enabled list to the system
  defaults; a reset that picks the Lantern keyboard is deleted again, and a failed selection or
  reset is only logged.
- During a session the helper reads `default_input_method` on its own thread, at most once per
  10 s and only when an `ime` frame arrives, and logs `keyboard: default_input_method is <id>,
  not the Lantern keyboard` once per distinct value (then `keyboard: the Lantern keyboard is
  selected again`). It only logs; it never re-selects.
- The keyboard is optional: if the session start with the keyboard changes fails (e.g. `ime set`
  refused) and its own rollback succeeded (every setting back, that attempt's Cleanup disarmed),
  the helper starts the session again with `stay_on_while_plugged_in` only, under a fresh Cleanup,
  sends no `ime_prev`, keeps the companion link (catalogue), and reports
  `companion{state:"unavailable", msg:"keyboard switch failed: <reason>"}`. If that rollback
  itself failed, the start fails as before (the phone may be mid-restore; Cleanup and the journal
  own it).
- The helper forwards a live window's `ime` in order from its own sender thread, so a companion
  that stops reading never stalls the session; at most 256 wait, newer ones are dropped. An `ime`
  that arrives while no companion is linked is dropped. Each dropping stretch is logged once,
  never per frame, and never with the text. Writes to a companion never hold the link's lock, so
  a jammed companion cannot block the link's close or a new link.
- The companion's `LanternIme` draws nothing (no input view, never fullscreen) and lets hardware
  keys pass. `commit` is `commitText(text, 1)`, `compose` is `setComposingText(text, 1)`,
  `finish` is `finishComposingText()`. It logs only `ime op=<op> ok=<bool> len=<n>`.
- Text is bound to its window: the IME applies an `ime` only if its own display (the IME lives on
  the focused editor's display under `LOCAL`; read from its window, else its window context)
  equals `ime.display`. Otherwise (e.g. right after a switch to another Lantern window, before
  the IME moved) it drops it, logging `ime op=<op> dropped len=<n>: typed for display <a>, the
  keyboard is on display <b>`, never the text. If either display is unknown it applies the
  `ime` (typing never breaks), logging that once per IME instance.
- Lantern displays use the IME display policy `LOCAL` only while the session selected the Lantern
  keyboard, and `HIDE` otherwise (the keyboard-less fallback session). Under `HIDE` Android keeps
  the input connection on the launcher on display 0, so commits would never reach the app; under
  `LOCAL` any keyboard that draws (the phone's own) would appear inside the PC window.
- The companion persists the last non-empty `ime_prev.id` in its device-protected storage
  (readable before the first unlock), so it survives a reboot or battery death. An empty
  `ime_prev` never erases it; the next non-empty one replaces it; a watchdog restore that took
  clears it. Each new link marks the in-memory `ime_prev` stale but keeps the persisted one, so a
  link lost before the new session's `ime_prev` still restores the previous original (checked
  against the enabled keyboards, with the fallback below).
- Watchdog: it arms when the link is lost, or when the Lantern IME is created while no link is up
  (the phone rebooted or died mid-session: the setting survives, the helper and Cleanup do not,
  and the system binds the still-selected Lantern IME). The IME (polling every 500 ms) then
  switches to the restore target (this link's `ime_prev.id`, else the persisted one) once 5 s
  have passed, if the Lantern IME is still the current keyboard. With no target known it goes
  straight to the fallback below. A link that comes up within the 5 s (a new session) cancels
  it. A link that a newer one replaced does not count as lost.
- A watchdog switch that throws or does not take is retried every 2 s while the Lantern IME is
  still current, up to 5 attempts. After that, or at once if the target is not among the
  enabled keyboards (`InputMethodManager.getEnabledInputMethodList()`) or no target is known, it
  switches to the first enabled keyboard that is neither Lantern's nor the original, logging
  `ime_restored fallback=<id>`. A fallback that does not take, or no candidate, is logged
  (`ime_restore gave up: <reason>`) and it stops; the Lantern keyboard then stays selected until
  the next session ends or the user picks another keyboard. Once another keyboard is current
  after a switch, it is done for that loss (`ime_restore done`, and the persisted target is
  cleared).
- The watchdog switches only `default_input_method` (the companion has no settings permission):
  after a reboot mid-session, `enabled_input_methods` keeps the Lantern entry and the journal
  stays on the phone until the next session, which restores both from it as usual.

Notifications on the link:

- The companion's `Notifs` is a `NotificationListenerService` (bound only by the system,
  user 0). lanternd grants and revokes its access over adb (see "Notification access" under
  "Connect rules"). It forwards nothing until the helper sends `notif_sync` on the current link,
  and only notifications posted or updated after that (nothing already in the shade). It answers
  `notif_ready{ok}` (with `msg` when not connected) on each `notif_sync`, and sends
  `notif_ready{ok:true}` again when the listener connects later. A listener that disconnects
  mid-session clears the companion's key table (texts and intents with it) and sends
  `notif_ready{ok:false, msg:"notification access not granted"}` on the synced link; the
  reconnect's `notif_ready{ok:true}` makes it ready again (Android replays nothing posted during
  the gap). The helper turns `notif_ready` into
  `notif_state`, and itself reports `notif_state` unavailable ("companion unavailable") once per
  loss of the current companion link while notifications are wanted; a `notif_ready` from a link
  that is no longer current is dropped.
- Filter (true = skip, spike S8): ongoing, `FLAG_GROUP_SUMMARY`, a progress bar, importance set
  and below default, suspended, not matching the interruption filter (Do Not Disturb),
  `FLAG_LOCAL_ONLY`, a user id below 0 (system notifications), and the companion's own, except
  channel `lantern-test` while `TestActivity` is enabled. A work-profile app's notification
  carries its user (`user: 10`).
- Each forwarded notification gets its opaque `key` (the first 16 bytes of SHA-256 of a
  per-process random salt and Android's key, as hex). The companion keeps key → the live
  `StatusBarNotification`, at most 256 per link, oldest dropped first; a key dropped at the cap
  also gets its `notif_removed`, so the PC closes it too. When the current link goes down, the
  whole table (keys, texts, intents) is dropped at once. Title and text are cut to the caps on a
  character boundary. An alert-once update goes as `silent:true`.
- The click: on `notif_open{key, win}` the helper starts the companion's trampoline activity
  `dev.lantern.companion/.NotifOpen` on window `win`'s display with the string extra `key` (and
  nothing else). Right before the start (on its own thread, after any queue wait) it checks
  again that notifications are wanted, a companion is linked and that display still belongs to an
  open window; otherwise it starts nothing (`notif: notif_open ignored: …`). `NotifOpen`
  (DUMP-only, `Theme.NoDisplay`, no history or recents entry) checks that the launching uid is
  the shell's (or root's), that it runs on a display other than 0 (never the phone's own
  screen: there it fires and cancels nothing), that a synced link exists and that it holds `key`; it then sends the
  notification's own `contentIntent` with `setLaunchDisplayId(<its display>)` and the
  background-start mode allowed, cancels the notification on the phone (so `notif_removed` flows
  back) and finishes. A notification
  without a content intent is only cancelled; a key it doesn't hold does nothing. The helper
  treats a malformed key from lanternd as a protocol error (lanternd checks keys before
  sending); a well-formed key the companion no longer holds is ignored. The send gives no
  usable result, so nothing is retried: the app's window is already open.

Catalogue on the link:

- The companion starts a full catalogue only when it receives `sync`. The helper sends `sync`
  right after its `hello` reply to lanternd (and the `companion{state}` that follows it), so the
  catalogue goes straight to lanternd instead of being held while the session starts. A
  companion that links later while the session is up gets `sync` right after its own `hello`
  reply (after `ime_prev`, if any).
- Full catalogue: for every profile in `LauncherApps.getProfiles()`, one `app` per package (its
  first `getActivityList` entry): `label` is the activity's label, `icon` its badged icon drawn
  at 192×192 ARGB, PNG, base64 without line breaks (`""` if the PNG is over `MAX_ICON`); then
  `apps_end{count}`. `user` is the profile's Android user id.
- Live updates (`LauncherApps.Callback`, per profile): `app` for an added or changed package
  (or `app_removed` if it has no launcher activity left), `app_removed` for a removed one. A
  profile becoming available or unavailable, or being added or removed, triggers a full
  catalogue. Updates that happen before the first `sync` are dropped (the sync covers them).
- The helper never relays a companion message as is. It rebuilds `app` as
  `pkg, user, label, [work], icon`, setting `work:true` itself when `user` is a managed (work)
  profile (`IUserManager.getUserInfo(user).isManagedProfile()`; false on any error) and ignoring
  any `work` the companion sent. It drops (and logs) an `app`, `app_removed` or `apps_end` with a
  missing or out-of-range field, since lanternd would treat it as a protocol error, and blanks an
  icon whose base64 is longer than `MAX_ICON` allows. It keeps the labels it relayed (by
  `pkg` and `user`; `app_removed` forgets one) for `opened.label`.
- `opened` carries `label` when the helper has a catalogue label for that `pkg` and `user`, and
  `work:true` when `open.user` is a managed profile.

`activation_token` is an XDG activation token used only between `lanternd` and window clients.
It is omitted from the JSON when absent (so `{"t":"focus"}` is the plain focus), the daemon never
sends it to the helper, and the helper ignores unknown keys.

`open.phone` is the serial of the phone the window wants (`lantern open --phone <serial>`). It is
window → daemon only: omitted when absent (so a v1 `open` is byte-identical), and the daemon
strips it, like `activation_token`, before forwarding the `open` to the helper. lanternd routes
by it (see "Window IPC").

## KDE menu (catalogue layout, host-only)

lanternd keeps one `.desktop` file per (phone, app, Android user) in
`$XDG_DATA_HOME/applications`, icons in `$XDG_DATA_HOME/lantern/icons/<app_id>.png`.

- **Ownership:** a `.desktop` file is Lantern's only if it has an `X-Lantern-Serial=` line (the
  phone it belongs to). lanternd never modifies or deletes any other file, including at a path it
  would like to write (that entry is skipped with a warning). There is no `X-Lantern-Serials=`
  line any more; the one-time migration below removes it.
- **Names:** one *primary* phone keeps the pre-4b names: file `lantern.<pkg>[-u<N>].desktop`,
  window app_id `lantern.<pkg>[-u<N>]`, `windows.json` size key `<pkg>[:<N>]`, so its pinned
  launchers keep working. Every other phone gets `-p<tag>` on the file stem and app_id
  (`lantern.<pkg>[-u<N>]-p<tag>`) and `@<serial>` on the size key. `<tag>` is the serial with
  every character outside `[A-Za-z0-9_]` turned into `_`, at most 64 chars. `-` never occurs in a
  package name, so no app_id collides. Window app_id = `.desktop` stem = `StartupWMClass`. Two
  serials with the same tag: the second phone's entries are refused with a warning and the first
  phone's files stay untouched.
- **Entry:** `Name` (the app's label), `Exec=<lantern> open --phone <serial> [--user N] <pkg>`,
  `Icon`, `Categories=X-Lantern-<tag>;`, `StartupWMClass=<app_id>`, `X-Lantern-Serial=<serial>`,
  `X-Lantern-Package`, `X-Lantern-User`.
- **Folders:** `$XDG_CONFIG_HOME/menus/applications-merged/lantern.menu` makes each phone a
  **top-level** submenu of Applications (`<Name>lantern-<tag></Name>`, folder file
  `lantern-phone-<tag>.directory` named after the phone and carrying `X-Lantern-Serial=`),
  sorted by name, each holding `X-Lantern-<tag>`. There is no "Phone" parent: Plasma 6 Kickoff
  shows only top-level categories and flattens nested submenus into one list. A phone's folder
  file goes with its last entry; `lantern.menu` goes only when no Lantern entry is left.
  lanternd rewrites the menu at every start and session start, so an older nested menu becomes
  top-level once; the old parent's `lantern-phone.directory` is deleted only while it holds
  exactly what Lantern wrote (`Name=Phone`, `Icon=smartphone`, no `X-Lantern-Serial`).
- **Primary:** `$XDG_STATE_HOME/lantern/menu.json` = `{"version":2,"primary":"<serial>"|null}`,
  written (temp + fsync + rename) before lanternd serves any session. On a fresh install the
  first phone that starts a session becomes primary.
- **Migration** (once, at lanternd start, while `menu.json` is absent or older than version 2):
  each Plan 3 shared file (`X-Lantern-Serials=a;b;`, or a Plan 2 single `X-Lantern-Serial=`) is
  split into one file per phone. The primary is the phone with the most legacy entries pinned in
  Plasma's task manager (`launchers=` in `plasma-org.kde.plasma.desktop-appletsrc`, read only),
  then the most entries, then the smallest serial. The file that is itself a target is rewritten
  last, so a run cut short still lists every phone and a rerun finishes it without duplicates.
  `menu.json` is written last; the journal logs `menu migrated: primary=… written=… removed=…`.
- **Sync rules:** a session only writes, prunes and removes its own phone's files. Unplugging
  changes no entry. `lantern undo-setup` (and the tray's Remove) deletes that phone's entries,
  icons and folder; other phones' files are untouched.

## Window IPC (lanternd ↔ `lantern open`)

The same frames, over the Unix socket `$XDG_RUNTIME_DIR/lantern/daemon.sock`. Its directory is
created mode `0700` (umask `077`) and must be owned by the user; a stale socket file is replaced
on start, a live one means another daemon is running. The daemon listens even without a phone.

- One client per window. Its first frame must be `open` on stream 0, carrying the client's
  `XDG_ACTIVATION_TOKEN` as `activation_token` if it has one. Anything else first gets
  `error{msg}` on stream 0 and the connection is closed.
- **`open` with `phone`** (`lantern open --phone S`, which every menu entry uses):
  - S has a live session (its helper is up): the `open` goes to S's helper (without `phone`);
    the "app not on this phone" check below is skipped. Other live phones play no part.
  - Otherwise, while lanternd's connect prompt runs and its notifications get through (the
    server answered its last `Notify` or `GetServerInformation`), and S is a phone lanternd lists
    that isn't being undone: `error{msg:"phone not connected; Lantern offered to connect it"}`
    (`CONNECT_OFFERED`) on stream 0, then close. lanternd itself shows "Connect your <phone>"
    with a **Connect** button; a click is `connect` for S with this app (a pending
    connect-and-open, see "Daemon commands"). The window shows nothing of its own and exits 1.
  - Otherwise (no prompt, an unhealthy notification server, a serial lanternd doesn't list, which
    includes every other phone under `$LANTERN_SERIAL`): `"phone disconnected in Lantern"` when S
    is switched off, else `"phone not connected"`.
- **`open` without `phone`** (old pins, hand-typed commands) goes to the **default phone**: the
  phone whose session came up most recently in this run. Plan 3's rules apply against it:
  - No live phone: `error{msg:"phone not connected"}` on stream 0, then close. If the phone
    was disconnected in Lantern (`status_report` state `paused`) the `msg` is
    `"phone disconnected in Lantern"` instead.
  - App on other phones only: once the default phone's first full catalogue has arrived (its
    count matched), an `open` whose app has menu entries, none of them that phone's, gets
    `error{msg:"app not on this phone"}` on stream 0, then close. Before that first sync, or for
    an app with no entry, the `open` is forwarded as usual (so a newly installed app is never
    refused by a stale list).
- `lantern open` without `--phone` picks its phone before connecting: from `lantern status`'s
  `phones` and the menu entries for the app, the live phone that has the app (the most recently
  connected one if several), else the live phone for an app no entry lists, else (no phone with
  the app is live) the phone with the app that was connected last, which it then names as
  `phone`. Only when none applies does it send `open` without `phone`.
- `lantern open` turns `"phone not connected"`, `"phone disconnected in Lantern"` and
  `"app not on this phone"` (on stream 0, before any `opened`) into its own desktop
  notification and exits 1: "Connect your <phone name>" (with `--phone`, only that phone; else
  the phones the app's entries belong to, named from their device records, else their serials;
  "Connect your phone" when none), with the body naming the connected phone that lacks the app;
  or "Lantern is disconnected" for the paused case. For `CONNECT_OFFERED` it shows nothing (only
  logs `connect notice: Connect your <name>`).
- New `pkg`/`user` on that phone: the daemon assigns window id `N` and forwards the `open` to
  that phone's helper on stream `N` without `activation_token` and `phone`. Ids come from one
  registry for lanternd's whole run: from 1, unique across phones and never reused within the
  run (they no longer start over with each session). The helper's `opened`, `video`, `resized`,
  `error` and `closed` on `N` reach the client unchanged. A window belongs to its phone: frames
  only ever travel between a window and its own phone's helper, so the same app open on two
  phones is two windows with two ids.
- Already open on that phone as window `M` (single instance is keyed on phone, package and
  user): the existing window's client gets `focus{activation_token}` on
  stream `M` (it activates its window with that token); the new client gets `focus` with stream
  `M` and is closed. It should exit 0.
- A client that sends no frame within 5 s of connecting is closed.
- If the existing window's client cannot take the `focus` (it is dropped, as below), its window
  is closed and released and the new `open` is handled as a new window instead.
- After `opened`, the client sends `resize`, `focus`, `close` and input on stream `N`, forwarded
  unchanged, except that `focus` reaches the helper without `activation_token`. A frame on any
  other stream, video, audio, another control type, or an input payload that does not decode is
  a protocol error: only that client is dropped (as a disconnect), and the bad frame never reaches
  the helper, where it would end the whole session. The `open`'s own `sound`/`mic` are ignored:
  lanternd decides them (see "Window audio"; without its audio part both are `false`).
- The helper's audio frames, `audio_state` and `recording` on `N` stay in lanternd: they never
  reach the client. An audio frame from the helper on stream 0 is dropped (debug line).
- `closed` from the helper is forwarded, then the client is closed and `N` released.
- Client disconnect (or drop) without `closed`: the daemon sends `close` on `N` (close = quit)
  and releases `N`.
- A client that falls 240 frames behind is dropped, as a disconnect. The helper is never
  blocked by a slow window.
- A phone's helper session end or restart: that phone's window clients read EOF and exit; other
  phones' windows are untouched. Daemon shutdown or death: every window client reads EOF and
  exits.

### Status (`lantern status`)

Host-only; the helper never sees these, and the daemon never forwards them.

- A client whose first frame is `{"t":"status"}` on stream 0 gets one `status_report` on stream 0
  and is closed. It works with or without a phone session.
- `status_report`: the top level describes the **default phone** (the phone whose session came up
  most recently in this run; see "Window IPC"). `state` (`"ready"`: the default phone's live
  session; with no live phone `"starting"` for the first phone in view order whose start is in
  flight, else `"paused"`: the phone switched off in Lantern most recently in this run is still
  plugged in and off, else `"idle"`), `serial` (the phone being served, started or paused, else
  `null`), `helper` (the default phone's helper jar SHA-256 when `ready`, else `null`) and
  `windows`: `[{id: u32, pkg: string, user: u32, phone?: string, audio?: {...}}]`, every open
  window of every phone sorted by id; `phone` is the window's phone serial (omitted when absent,
  so an older report is unchanged). Optional `audio` (window audio; omitted when lanternd made no
  audio decision for the window): `{sound: {state, msg?}, mic: {state, msg?}, recording?: true,
  echo?: "on"|"off"|"unavailable"}`, each `state` one of `"pending"` (the helper has not said
  yet), `"on"`, `"off"`, `"unavailable"`, with `msg` saying why; `recording` is omitted when false,
  `echo` (whether the capture runs through the echo canceller) when unknown.
  Optional `companion` (`"ready"` or `"unavailable"`): the default phone's companion link
  state, omitted when unknown (so a report without it is unchanged).
  Optional `phones`: every known (it has a device record) or plugged-in phone, omitted when
  empty (so a report without it is unchanged). Each is
  `{serial: string, name?: string, state, plugged: bool, off?: bool, connected_at?: u64}`:
  `name` is its recorded name, `off: true` (omitted when false) that the user switched it off in
  Lantern, `connected_at` when it last became ready (unix seconds). `state` is one of
  `"unplugged"` (known, not plugged in), `"waiting"` (plugged in, not connected), `"off"`
  (plugged in and switched off), `"starting"` (a session start in flight or due), `"ready"`
  (live session), `"retrying"` (a start failed; retrying after a backoff), `"reconnecting"` (went
  offline while connected; within the unplug grace) or `"undoing"` (Lantern is undoing its
  setup). `"starting"`, `"ready"`, `"retrying"` and `"reconnecting"` count as live; several
  phones can be live at once.
  Optional `notifications` on each phone (Plan 6): `{state: "ready"|"unavailable", msg?:
  string}`, the phone's last `notif_state` from its live link, omitted without a live link or
  before the first one. While the `notifications` setting is off it is
  `{state:"unavailable", msg:"notifications off in Lantern settings"}` for every phone with a
  live link (also before its first `notif_state`), whatever the helper said last. While it is
  `unavailable`, lanternd's own note from that connection's access step (`notification access
  not granted: <first line>`, `notification access not confirmed`, `companion unavailable`)
  replaces the helper's `msg` until the
  connection's first `ready`; after that the helper's own `msg` stands. lanternd fills it from its
  hub when it answers `status`; the published view the tray reads has no such field.
- `status` after a window's `open` (on any stream) is a protocol error for that client, like any
  other unexpected control type.

`lantern status` prints the report without `t`, e.g.
`{"state":"ready","serial":"20e9318","helper":"ae30…","windows":[{"id":1,"pkg":"com.android.settings","user":0,"phone":"20e9318"}],"companion":"ready"}`.

### Daemon commands (`lantern connect|disconnect`)

Host-only, like `status`.

- A client whose first frame is `{"t":"daemon","cmd":"connect"|"disconnect"}` on stream 0 gets
  one `status_report` (the state before the command applies) on stream 0 and is closed. The
  daemon queues the command. As anything but the first frame it is a protocol error.
- Optional `serial: string` names the phone the command is for
  (`{"t":"daemon","cmd":"connect","serial":"20e9318"}`); omitted when absent, so the plain form is
  unchanged. Without it the command is for the only plugged-in phone; with none or several
  plugged in nothing is queued and the reply is `error{msg}` instead of the report:
  `"no phone is plugged in"`, or `"several phones are plugged in: <name> (<serial>), …; name one:
  lantern connect|disconnect <serial>"` (the verb of the command sent).
- A named serial must be a phone lanternd lists (plugged in, or with a device record); otherwise
  nothing is queued and the reply is `error{"no phone <serial> is plugged in or known; known
  phones: <name> (<serial>), …"}` (`…; no phone is known` when there are none), so a typo
  creates no record and no tray row.
- Under `$LANTERN_SERIAL=<s>` a command naming any other serial is refused, nothing queued:
  `error{"phone <serial> is not served: lanternd serves only <s> because LANTERN_SERIAL=<s> is
  set"}`.

`lantern connect [<serial>]` and `lantern disconnect [<serial>]` print the report like
`lantern status` and exit 0 (1 if lanternd is unreachable or answers an error; 2 for more than one
argument, an empty serial or one starting with `-`). The tray's phone rows and the connect
prompt's **Connect** button send the same commands in-process, always naming a phone lanternd
lists.

### Connect rules (lanternd, per phone)

Every phone that qualifies has its own live session at the same time (Plan 4c): its own helper,
adb forward (the port adb chose with `forward tcp:0`), retry backoff, unplug grace, companion
state, lock stretch and restore. One phone's failure, retry, offline, Disconnect or Undo never
closes, restarts or sends frames to another phone's session or windows. Each device record `$XDG_STATE_HOME/lantern/devices/<serial>.json` keeps the phone's own flags next to its
`name` and setup state, written under an flock on `devices/.lock` (temp + fsync + rename):

- `off: true`: the user switched the phone off in Lantern (`disconnect`, unchecking its tray row,
  Remove/undo-setup). An off phone never connects by itself, across unplugging and lanternd
  restarts, until it gets `connect`.
- `live: true`: the phone was connected when lanternd last stopped (`connected_at`: unix seconds
  of its last ready). It reconnects without asking after a lanternd restart (login,
  `build.py install`, a crash). `live` is cleared by a real unplug (absent past the unplug
  grace), unchecking, Undo, the tray's **Quit** (every phone's), and lanternd starting while
  that phone stays absent until adb's first device list was handled and the grace passed (at
  the latest grace + 30 s after start), so a stale flag can't connect a phone plugged in days
  later. SIGTERM/SIGINT (`systemctl stop/restart`) keep it.
- `autoconnect` (`settings.toml`, default **false**; the tray's "Connect phones when plugged in"):
  on, a plugged-in phone that isn't off connects by itself; off, Lantern asks.

When a phone comes online, the first rule that applies decides:

1. `$LANTERN_SERIAL` is set: that phone connects (whatever its `off` flag or `autoconnect`);
   every other serial is ignored: not listed in `phones`, never prompted, never started, and
   commands for it are refused (above). An explicit `disconnect` still switches the configured
   phone off until it comes online again.
2. A pending connect request for it (with or without an app): it connects.
3. Its `live` flag: it connects.
4. `autoconnect` on and not `off`: it connects.
5. `autoconnect` on and `off`: it waits, silently.
6. `autoconnect` off: lanternd shows "<phone> is plugged in" with a **Connect** button.

Other live phones play no part in these rules: a phone that qualifies connects whatever else is
live, and the others keep their sessions.

Commands:

- `connect` (S): clears S's `off`. A plugged-in S connects (a start in backoff is retried at
  once); other live phones keep their sessions. An S that isn't plugged in gets the notification
  "Plug in your <phone>" and a pending connect request (below): plugged in within 120 s, it
  connects without asking.
- `disconnect` (S): sets S's `off` and clears `live` **before** its session closes; if S is being
  served, started, retried or reconnected, that session ends with `bye` (the helper restores the
  phone). S's notice closes and its pending request (and any offered app) is dropped. With no
  other phone live, the top-level status then reads `paused` while S stays plugged in.
- Undo (`lantern undo-setup` or the tray's Remove): sets `off`, clears `live`, drops S's notice
  and pending request, closes S's session if it has one, then runs. **One undo at a time:**
  commands for other phones run normally during it; a `connect` for the phone being undone and
  an Undo of a second phone are refused with a notification saying why ("Lantern is still being
  removed from <phone>" / "Lantern is busy removing itself from <phone>").
- Quit (tray): clears every live phone's `live`, ends every session with `bye`, then lanternd
  exits. A stop signal changes no flag. Either way lanternd closes every notice its prompts show
  (waiting at most 3 s), and an open PIN dialog is killed.

**Unplug grace (10 s).** A brief adb drop or a loose cable is not an unplug:

- A live phone going offline closes only its own session and enters the grace
  (`reconnecting`). Back within it, it restarts at once with no prompt; past it, it is unplugged
  for real (journal: `unplugged (offline past the grace)`): its `live` is cleared and nothing
  else starts.
- Every phone that isn't live gets the same grace (waiting, off, or released mid-grace by
  Disconnect or Undo, which keeps the rest of its grace). Back within it
  is a blip: nothing changes and it is **not** asked again, so a blip never prompts and a loose
  cable never re-pops a notice. Past it, its notice closes.
- A phone's notice closes when it gets ready, when it is switched off (Disconnect, Undo) or when
  it is gone for good (the end of its grace).

**Pending connect (120 s).** A `connect` for S that isn't plugged in stores a request for S, so
plugging S in within 120 s connects it (rule 2). A **Connect** click on "Connect your <phone>" (a
refused `open` with `phone`) also stores (app, user) and connects S. When S becomes ready
lanternd runs `lantern open --phone S [--user N] -- <pkg>` once; a request older than 120 s is
dropped. A later request for S replaces it; a `connect` without an app keeps the app still
asked for. Requests are independent per phone: a choice for one phone never drops another
phone's request; `disconnect`/Undo drop S's own. `connect` with an app while S is already ready
opens it at once. A replug while "Connect your <phone>" is shown keeps the offered app: the new
"<phone> is plugged in" names it, and its **Connect** opens it.

Notifications (lanternd's connect prompt, its own session-bus connection, every call with a 5 s
timeout; titles plain text, phone and app names escaped in the body only; at most one notice per
phone, replaced by id):

| Notice | When | Button |
|---|---|---|
| "<phone> is plugged in" | rule 6 | **Connect** (also opens an offered app it replaced) |
| "Connect your <phone>" | an `open` refused with `CONNECT_OFFERED` | **Connect** (also opens the app) |
| "Plug in your <phone>" | `connect` for a phone that isn't plugged in | none |

Without a session bus there is no prompt: rule 6 then only waits (use the tray or `lantern
connect`), and refused opens get the window's own notices. A notice he dismisses
(`NotificationClosed` reason 2) is forgotten with any app it offered, so a later replug's notice
doesn't name that app.

**Notification access (Plan 6).** Next to the companion install, before every session start,
lanternd reads the phone's `enabled_notification_listeners` (user 0) once and lets the
`notifications` setting decide (read at this step, after the install, so a switch during a long
install counts):

| setting | companion | listener listed | record `notif_access` | step |
|---|---|---|---|---|
| on | missing | any | any | nothing (status: `companion unavailable`) |
| on | installed | no | any | grant: record true, `cmd notification allow_listener dev.lantern.companion/.Notifs 0`, read back; the record stays true only when the read-back lists the listener, else it goes back to false |
| on | installed | yes | false | adopt: record true (nothing on the phone) |
| on | installed | yes | true | nothing |
| on | installed | unreadable | any | nothing (status: `notification access not confirmed`) |
| off | any | yes | any | revoke: `disallow_listener`, read back, then record false |
| off | any | unreadable | true | revoke |
| off | any | no | true | forget: record false |
| off | any | no or unreadable | false | nothing |

- The record never decides whether a grant is tried: access removed in the phone's own settings
  comes back at the next connection, with the notice below shown again. The tray row "Show phone
  notifications" is the off switch. The record is written before a grant and lets Remove revoke
  without a read.
- Read-back: every 250 ms for up to 3 s. The whole step is bounded by 5 s and never fails or
  holds up the session.
- A grant keeps `notif_access` true only once the read-back lists the listener. Every other way
  out of a grant writes the record back to false (under the record lock, so his `off`/`live`
  choice in the same record is kept): a refused command (status `notification access not
  granted: <first line>`), an adb error, a read-back that doesn't confirm, the 5 s limit (status
  `notification access not confirmed` for these three), and a session start dropped part-way
  through the grant (the phone going offline, Disconnect, Remove / undo-setup, lanternd stopping
  or quitting). If the grant landed
  after all, the next connection finds the phone listed with the record false, adopts it and
  shows the notice below; if not, it grants again. The
  one gap: a lanternd crash between the record write and the read-back leaves the record true
  unconfirmed; the next connection still makes the phone match the setting, only the notice
  can be missed.
- The 5 s limit cutting a read or a revoke leaves the record as it is (the next connection reads
  the phone again).
- A confirmed grant or an adopt on a phone that was already set up shows "Lantern now shows your
  <phone>'s notifications here" (body: the tray row to switch it off). A first setup says it in
  "Lantern set up your phone" instead.
- Access changes go only through `cmd notification allow_listener|disallow_listener`; Lantern
  never writes the setting. `undo-setup` and the tray's Remove run `disallow_listener` (and read
  back) before the uninstall when the record says granted, the list holds the listener, or the
  list can't be read (`notifications: access removed`, `notifications: not granted` or
  `notifications: FAILED: …`).

**Phone notifications on the PC (Plan 6).** A notifications task with its own session-bus
connection (every call with a 5 s timeout, its own health probe every 3 s while the server
doesn't answer) shows what the hub hands it:

- The hub checks each `notif` (key, package, user, caps; an invalid one is dropped and the
  session goes on) and numbers each phone's `session_up` (1, 2, … for the run). A `notif` for the
  app whose Lantern window on that phone has the keyboard focus is not shown: the window sends
  `focus` on gaining focus and `blur` on losing it, and only that window's own `blur` (or its
  end) clears the focus.
- Shown with `Notify`: summary = the title (the app's label when the title is blank, plain
  text), body = the text escaped for markup, one action `default` labelled "Open", hint
  `x-kde-origin-name` = the phone's name. With a menu entry on that phone: `app_name` = the app's
  label, icon `""`, hint `desktop-entry` = its app id; without one: `app_name` = the phone's name,
  icon `smartphone`. Every U+0000 in a string becomes U+FFFD (the bus drops a connection that
  sends NUL).
- One table per phone, key → KDE id, at most 256 (the oldest is closed and dropped). A known key
  replaces its id; `notif_removed` closes and forgets it. `NotificationClosed` reason 2
  (dismissed) or 3 (closed by a call) forgets the key; 1 (expired) and 4 keep it, so a click from
  Plasma's history and a later removal on the phone still work. A close the server sent before
  its reply to a later re-show of the same id (an update racing a dismissal; ordered by the
  server's message serial numbers) is about the old popup and keeps the key.
- Rate limit per (phone, package, user): a burst of 5, then one every 2 s; every non-silent
  `Notify` counts. A `silent` update only replaces a tracked key and never counts; otherwise it
  is dropped. Each over-limit stretch logs one line with the count.
- A session's end closes its phone's notifications of that session and earlier ones (never a
  later session's), also when the hand-over channel was full. A `notif_state` from `ready` to
  `unavailable` closes the current session's the same way, and no later event overtakes it. The setting switched off closes
  every one at once and drops new ones. lanternd stopping closes them within 3 s.
- Shown only while the notification server answers. An id belongs to the server instance that
  gave it: when another unique bus name answers `Notify`, every id and token is forgotten
  without a close, and the next one is sent as new.
- A click (`ActionInvoked(id, "default")` from the server that answered, with the
  `ActivationToken` it sent, kept 30 s) goes to the run loop with the phone, its session number
  and the key. If that phone's link has another session number, it is dropped. If the app's
  window on that phone is open, it gets `focus{activation_token}` and the helper `notif_open{key,
  win}` at once; otherwise lanternd runs `lantern open --phone S [--user N] -- <pkg>` with
  `XDG_ACTIVATION_TOKEN` in that child's environment only and sends `notif_open` when the
  window's `opened` arrives within 10 s, else drops the click. Nothing here connects a phone.
- Test seam: with `LANTERN_TEST_NOTIF_ANY_SENDER=1` in lanternd's environment (logged once as a
  warning), `ActionInvoked` and `ActivationToken` are accepted from any sender, so the device
  suite can click with `busctl emit`. Unset, only the server that answered `Notify` counts. The
  suite never leaves it set (its preflight removes a leftover one).
- Journal lines carry serial, key, package, user, ids and counts only: `phone notification
  shown`, `phone notification removed`, `phone notification clicked … token=<bool>`, `phone
  notification click: notif_open`, `phone notifications from <pkg> over the rate limit: <n>
  dropped`, `the notification server restarted: earlier phone notifications forgotten`.

### Exit statuses (`lantern`)

`0` ok; `1` runtime failure (daemon unreachable, adb gone, window error); `2` usage error only;
`3` (`lantern daemon` only) the helper broke the protocol handshake: a version mismatch (the
helper's `error{code:"version"}`, or a `hello` echo with another version) or a token echo:
`lanternd.service` has `RestartPreventExitStatus=3`, because a respawn meets the same helper.

## Agents (MCP)

Plan 8a. `lantern mcp` is a local MCP server (JSON-RPC 2.0 on its stdin/stdout, MCP 2025-06-18,
tools only) for an AI agent on this PC. It reaches phones only through lanternd, over the same
Unix socket as the windows, as a third kind of host-only client. Protocol stays v1: nine new
message types (`ui_type` and `ui_type_result` since fix round 6, design amendment 21), no change
to any existing message or golden.

### The new types

| `t` | fields | between |
|---|---|---|
| `agent` | none | `lantern mcp` → lanternd, stream 0, the connection's first frame |
| `agent_call` | `id: u64`, `call: AgentCall` (an object tagged by `op`, below) | `lantern mcp` → lanternd, stream 0 |
| `agent_reply` | `id: u64`, exactly one of `ok: AgentResult` (tagged by `op`) and `err: {code, msg, retry_ms?}` | lanternd → `lantern mcp`, stream 0 |
| `ui_tree` | `id: u64`, `win: u32` | lanternd → helper, stream 0 |
| `ui_tree_result` | `id`, `win`, `w`, `h` (the display's size); `nodes: string` (the node list as JSON, below) and optional `truncated: true`; or, on failure, no `nodes` and `error: string`, `code: string` | helper → lanternd, stream 0 |
| `ui_type` | `id: u64`, `win: u32`, `text: string` (1 byte to `MAX_IME_TEXT` 64 KiB of UTF-8) | lanternd → helper, stream 0 |
| `ui_type_result` | `id`, `win`; on success nothing else (`done`); on failure `error: string`, `code: string` (`no_field`, `not_applied`, `ui_in_use`, `no_content`, `no_window`, `busy`, `stale`, `session_ended`, `ui_unavailable`) | helper → lanternd, stream 0 |
| `shot` | `id: u64` | lanternd → window, on the window's stream |
| `shot_result` | `id`, `w`, `h` (the frame's size, the captured video size), `scale` (1, 2 or 4; absent = 1) and `png: string` (base64); or, on failure, no `png` and `error`, `code` (`no_picture`, `busy`, `encode_failed`, `too_large`) | window → lanternd, on the window's stream |

`agent`, `agent_call`, `agent_reply`, `shot` and `shot_result` are host-only: lanternd never
forwards them to a helper (test `host_only_agent_frames_never_reach_a_helper`). Each optional
field is omitted when absent; `phones[].name` and `windows[].label` are `null` when unknown.

`AgentCall` ops: `list_phones`; `connect {serial}`; `disconnect {serial}`; `list_apps {serial}`;
`open_app {serial, pkg, user?}`; `close_window {win}`; `list_windows {serial?}`; `read_tree
{win}`; `screenshot {win}`; `tap {win, x, y, size?}`; `long_press {win, x, y, ms, size?}`; `swipe
{win, x1, y1, x2, y2, ms, size?}`; `scroll {win, x, y, dx, dy, size?}` (notches); `key {win,
keycode}`; `type {win, text}`; Plan 8b: `unlock {serial}`, `read_clip {serial}`, `write_clip
{serial, text}`, `list_notifs {serial}`, `open_notif {serial, key}`. Coordinates are whole pixels of the window (the phone display's
pixels: the tree's bounds and the screenshot use the same space). `size` is the `[w, h]` of the
tree snapshot an element point came from; absent for a plain point.

`AgentResult` ops: `phones {phones: [{serial, name|null, state, locked, windows}]}`; `queued` (connect,
disconnect); `apps {serial, synced, apps: [{pkg, user, label, work}]}`; `opened {win, reused}`;
`closed {win}`; `windows {windows: [{win, serial, pkg, user, label|null, w, h, opened}]}`; `tree {win,
w, h, nodes, truncated}`; `shot {win, w, h, scale, png}`; `done {win, w, h}` (every action; the
window's size when lanternd answers); Plan 8b: `unlock {serial, outcome, detail?}`, `clip {serial,
text?, sensitive}`, `clip_written {serial}`, `notifs {serial, notifs: [{key, pkg, user, label?,
title, text, when}]}` (`open_notif` answers `opened`).

Error codes (`err.code`): `not_connected`, `no_phone`, `no_window`, `not_opened`, `user_active`
(with `retry_ms`), `busy`, `too_many`, `timeout`, `stale_tree`, `outside`, `ui_in_use`,
`ui_unavailable`, `no_content`, `locked`, `refused_key`, `no_field`, `not_applied`, `stale`
(with `retry_ms`), `session_ended`, `window_closed`, `open_failed`, `not_on_phone`, `too_large`, `bad_request`
(`keyboard_unavailable` is no longer sent: `type` needs no keyboard since amendment 21); Plan 8b:
`lock_unknown`, `unlock_unavailable`, `clip_unavailable`, `notifs_off`, `notifs_unavailable`,
`no_notification`.
`msg` is for people and never quotes screen or typed text.

### Request ids (each reply goes only to the request with its id)

- MCP client ↔ `lantern mcp`: the JSON-RPC `id`. Calls run concurrently; replies may come out of
  order.
- `lantern mcp` → lanternd: `agent_call.id`, `lantern mcp`'s own counter (from 1, never reused in
  its process); `agent_reply.id` echoes it. When a call's limit passes, `lantern mcp` removes its
  entry, so a late reply finds nothing. A call whose frame could not be written whole (the write
  failed, or the call's limit passed or the call was cancelled mid-frame) ends the connection:
  `lantern mcp` shuts the socket, answers every waiting call `not_connected` at once and removes
  their entries; the next call connects again (a cut frame would make lanternd misread every
  later one). A write never waits unbounded while it holds the connection.
- lanternd → helper (`ui_tree.id`, `ui_type.id`) and lanternd → window (`shot.id`): one counter for lanternd's
  run, from 1, never reused. The reply echoes it, and lanternd also checks the reply's phone
  (helper) or stream (window) against the waiting entry.
- Every agent request lanternd cannot answer at once has a waiting entry with a deadline (the
  rest, such as the lists, `connect` and refusals, are answered at once); each is answered
  exactly once: its result, an error, `timeout`, or the end of what it waits on (`session_ended`,
  `window_closed`; an agent connection that ends drops its entries). A phone's session end
  answers that phone's entries before its windows are released (a close → `closed`, everything
  else → `session_ended`). A reply after its deadline finds no entry and is dropped (debug log,
  id only).

### Limits

lanternd: `TREE_LIMIT` 10 s (for `ui_tree_result` and `ui_type_result`), `SHOT_LIMIT` 5 s,
`OPEN_LIMIT` 20 s (for the new window's `opened`), `CLOSE_LIMIT` 5 s; an action's deadline is its
length (the time of its last step) + `ACT_MARGIN` 2 s.
`MAX_AGENTS` 16 connections: a further connection's `agent` frame is answered
`error{msg:"too many agent connections"}` and the connection is closed (`lantern mcp` reports
`not_connected` "lanternd has too many agent connections; try again later");
`MAX_INFLIGHT` 8 waiting requests per connection (more: `too_many`). An agent connection that
stops reading is dropped like a slow window; its reply queue is capped by frame count, and a
screenshot is the largest frame it holds. Gestures: `ms` 10–5000 (required on the wire), one
move every 16 ms; a tap is a 50 ms press. Every action uses one touch pointer (id 1, no
buttons, pressure 1.0); scroll is the existing scroll event at the point.

`lantern mcp`: a long press without `ms` is 2000 ms, a swipe 300 ms. It waits for lanternd at
most its own figure for the call (a tree 10 s, a screenshot 5 s, an open 20 s, a close 5 s, a
gesture its `ms` + 1 s, a tap 50 ms + 1 s, a `type` 10 s, anything else 2 s)
plus `MCP_MARGIN` 5 s, which is never shorter than lanternd's own limit; a stdin line is at most
`MAX_MCP_LINE` = 6 × `MAX_CLIP` + 64 KiB (Plan 8b: so a `write_clipboard` of 1 MiB of text fits
even when every byte is JSON-escaped to six; longer: `-32600` "message too large", the server
goes on); stdin EOF waits at most 2 s for
running calls, then exits 0. Its stdout carries only JSON-RPC; its logs (`mcp: call <tool>
id=<rpc id> ok=<bool> ms=<t>`, never arguments or results) go to stderr.

The tree: at most `MAX_UI_NODES` 2000 nodes, each `t`/`d` at most `MAX_UI_TEXT` 1 KiB (UTF-8, cut
on a character boundary), the node list's JSON at most `MAX_UI_TREE` 3 MiB, and the walk stops
after `WALK_LIMIT_MS` 3 s; past any of these the reply says `truncated`. A screenshot's PNG is at
most `MAX_SHOT_PNG` 5 MiB: over it the window halves the picture (2×2 average) and tries again,
at most twice (`scale` 2, then 4); still over → `too_large`. Encoding a big window with busy
content (a photo maximised on a 4K screen) can take longer than `SHOT_LIMIT`: then `timeout`,
never a hang (a known minor issue). Keycodes: 1..=316 (`MAX_KEYCODE`).

### Windows, elements and phones

- Window ids are lanternd's (unique in its run, never reused; they restart from 1 with each run).
  `lantern mcp` accepts a window id only when lanternd returned it on the current connection
  (`list_windows`, `list_phones`, `open_app`); after a reconnect (a lanternd restart) the set and
  every tree snapshot are cleared, and an id not in the set fails `no_window` "lanternd restarted
  or this window was not listed; list windows again".
- Element ids are `"<snapshot>:<node>"`. `lantern mcp` numbers every tree it returns (from 1 in
  each process) and keeps only the latest snapshot per window. An element of an older snapshot
  fails `stale_tree` in `lantern mcp`; one of the latest is sent as the centre of its bounds
  clipped to the captured video, with the snapshot's `size`, and lanternd fails `stale_tree`
  when the window's current size differs. Plain points get no stale check.
- `read_tree` marks an element whose bounds, clipped to the captured video, are empty (a list row
  scrolled out of a short window, which Android's tree still lists) with `"offscreen": true`; the
  key is absent otherwise. It is the same test as the element's `outside` refusal (an unmarked
  element is never refused `outside`; it may still fail `stale_tree`, `user_active` or a closing
  window), whose message says "(read_tree marks it offscreen); scroll it into view and read the
  tree again".
- A point outside the captured video (`align16` down of the display size) fails `outside`.
  lanternd converts a point to the input path's normalized form by the captured video size.
- `open_app` spawns `lantern open --phone S [--user N] -- pkg` with no activation token and
  answers when its `opened` arrives. The new window takes no keyboard focus: lanternd lists the
  spawned pid for Lantern's KWin script (below) until the process exits. The spawn alone has
  `LANTERN_AGENT_WINDOW=1` in its environment (his opens never do; the window removes it): such a
  window starts at the `windows.json` size of its key but never writes it. An app already open on
  that phone (single instance by phone, package and user) is reused and nothing is sent to its
  window. A second `open_app` for a spawn still on its way joins it. `user` defaults to 0; a
  package the synced catalogue lists only for other users fails `not_on_phone` naming the users;
  a package it doesn't list at all is opened anyway and the helper's own error answers. A phone
  whose lock stretch is open answers `locked` (Plan 7's prompt path runs as for any open); after
  that phone's unlock lanternd's run loop spawns the app again as an agent's (same environment,
  same KWin listing), not the unlock prompt (which reopens only his blocked opens, with any
  inherited `LANTERN_AGENT_WINDOW`/`XDG_ACTIVATION_TOKEN` removed); if a window of that app on
  that phone is open by then, it is reused instead (no spawn, nothing sent to it). A window is
  an agent's when its connection's peer pid is one lanternd spawned for an agent (the KWin
  script's listing), checked as it claims its app; it stays one when he reuses it (clicks the
  app while it is open): a resize he makes there is not saved.
- `list_apps` comes from the session's catalogue in memory (`synced` = a matching full sync
  arrived).
- `disconnect` sets the phone's per-phone `off` choice exactly like `lantern disconnect`;
  `connect` clears it and sets `live`, like `lantern connect`.
- Input goes only as Input and `focus` frames on the named window's own stream to that window's
  phone's helper, and `type` as one `ui_type` on stream 0 naming the window, only after its
  `opened` (`not_opened` before). Never display 0.
- `type` (design amendment 21) sends the helper one `ui_type{id, win, text}` (at most
  `MAX_IME_TEXT`) and answers with its `ui_type_result`: `done {win, w, h}` (the window's current
  size), or the helper's code (`stale` gets `retry_ms` 500). No `focus` or `ime` frame goes
  before it; the Lantern keyboard is not needed. Refused `user_active` while he uses the phone,
  `busy` while another agent action (or type) on that phone waits for its answer, `locked` while
  its lock stretch is open, `bad_request` for empty text or over the size limit; nothing is sent
  then. Android's accessibility set moves the phone's focus to the agent's window, so the phone's
  focus may move there for the moment of the type and lanternd hands it back: a waiting type is
  the phone's one agent action (taps and other types are refused `busy`, an agent window's
  `opened` sends no focus-back), lanternd counts the phone's focus on the type's window from the
  send, and after the `ui_type_result` (any outcome) it sends `focus` for his PC-focused Lantern
  window of that phone, as an action's restore. His input on that phone while the type waits
  marks it cancelled before his frame is forwarded, but it keeps waiting and keeps the phone
  (fix 6 round 2): the helper's result gives the agent the real outcome (`done`/`not_applied`
  when the set happened, never `user_active`; any other code as it is), then the restore. It
  waits like a tree read (`TREE_LIMIT`, then `timeout`, as do the session's end, the window's
  release and the agent leaving). A result after the timeout or after its agent left answers no
  one (matched by its id, phone and window, kept until then or the session's or window's end),
  but still sends the restore unless another agent action runs on that phone.
- His window keeps the phone's focus: when an agent action on window A ends and the PC-focused
  Lantern window of the same phone is another window B (read at the action's end), lanternd sends
  `focus` for B. His own input after the action's last frame drops the restore (his input
  decides the phone's focus then).
- His typing lands in his window whatever ended an agent action: before lanternd forwards his
  key, `ime` or scroll frame from window B, if the phone's last focused Lantern window
  (`focused_on_phone`) is not B (an agent action moved it and was stopped, or its restore was
  dropped), it first sends `focus` for B on B's stream to that helper, through the same send
  path and after any owed releases, and records B. His pointer down needs nothing extra: it
  moves the phone's focus itself. The keyboard needs about 300 ms to follow, so his first
  character or two right after such a switch may be lost.
- One action at a time per phone (taps, gestures, scrolls, keys): a second one gets `busy`.

### An agent's window and KWin's focus (`dev.lantern.AgentFocus`)

KWin (6.6, focus stealing prevention "Low", Plasma's default) activates every new window, with
or without an activation token. At the first agent `open_app` of a run, lanternd writes
`$XDG_RUNTIME_DIR/lantern/kwin-agent-focus.js` (from `host/lantern/assets/`, with lanternd's
unique bus name filled in) and has KWin run it: `org.kde.KWin /Scripting
org.kde.kwin.Scripting.unloadScript("lantern-agent-focus")` (one a lanternd that died left),
`loadScript(<file>, "lantern-agent-focus")` → id, then `/Scripting/Script<id>
org.kde.kwin.Script.run`. At each later agent open it asks `isScriptLoaded` and loads it again
if KWin lost it. At its stop it calls `unloadScript` and removes the file; `tools/build.py
uninstall` does the same best effort. No KWin configuration is written.

lanternd serves, on the same connection, `/dev/lantern/AgentFocus`
`dev.lantern.AgentFocus.AgentPids(s seen) -> (s generation, s pids)`: the process ids of the
agents' `lantern open` processes, comma-separated, ascending, listed from the spawn until the
process exits. A call whose `seen` is the current generation is held until the list changes or
20 s pass (the script's watchdog is 30 s; then it forgets the list and asks again). Strings both
ways, because a KWin script's numbers have no fixed D-Bus type.

The script remembers the window that had focus (an agent's window being added never counts; any
other window activated while it is added does, such as his window that took the focus by
mapping). When
KWin adds a window that it made active and whose pid is listed, the script activates that
previous window in the same call, so no key reaches the agent's window; any other window is
left alone. A load that fails (no KWin, refused) logs one warning for lanternd's run, and agents'
windows open as before (and may take focus).

The phone's focus after an agent's open (design amendment 19): Android focuses the launched
app's display at the launch, and the agent's window sends `focus` at its map (KWin's enter, before
the script's hand-back, whose leave is a host-only `blur`). So when one of his Lantern windows of
the same phone holds the PC focus (the last window whose `focus` lanternd saw, not since blurred),
lanternd sends `focus` (no token) for that window to the phone's helper twice: right after it
handled the agent window's first `opened` (a window whose process lanternd spawned for an agent:
an `open_app`, or an agent's open reopened after the unlock), and again when the agent window's first `blur` follows its own
`focus` (the map-time enter/leave); lanternd then counts his window as focused again. The second
is not sent when another window's `focus` came in between, when he gave the agent window input,
or when either window is released. His window's own `focus` does not count as another window's:
at the map KWin's script makes his window active again, so his window's leave and enter reach
lanternd on its own connection and may come before the agent window's enter and leave (design
amendment 20); the agent window's leave still gives his window the phone's focus back then. Neither is sent while an agent action runs on that phone: the
action's own restore gives his window the phone's focus at its end. The agent window's own `focus` is forwarded as before (without
the script, the agent's window keeps the PC focus and his typing there needs the phone's focus).
No PC (KWin) focus is moved. With none of his Lantern windows of that phone focused, nothing is
sent and the phone's focus may stay on the agent's display until that window closes or he focuses
one of his windows. His own opens send nothing extra.

### Sahaj's input pauses agent actions (`user_active`)

lanternd marks a phone "in use" from the input frames his windows already send through it
(pointer down, up, move and cancel, scroll, key, `ime`; a hover move does not count). Actions
(`open_app`, `close_window`, `disconnect`, `tap`, `long_press`, `swipe`, `scroll`, `key`, and
`type`, which is no gesture but is refused the same) on that phone are refused `user_active` with `retry_ms` until `USER_PAUSE` 3 s after his last
input in any window of that phone. What he holds pressed keeps the phone in use however long he
holds it still (a still button sends no frames): lanternd tracks per phone a pointer from its
down until its up or cancel (per pointer id and window; a cancel releases every pointer of
that window) and a key from its down until its up; while anything is held, actions answer
`user_active` (`retry_ms` = the whole pause), and the 3 s run from the last release. A held entry
is cleared when its window is released or the phone's session ends. Reads (`list_*`,
`read_tree`, `screenshot`) and `connect` always run. Plan 8b: `write_clipboard` and
`open_notification` are actions (refused the same); `read_clipboard`, `list_notifications` and
`unlock_phone` always run. A gesture already running when his input
arrives is stopped by the hub before it
forwards his frame: the agent's pointer gets a `Cancel` (id 1) and a pressed key its key up, sent
to the helper ahead of his frame, and the action answers `user_active`. Any other stop after a
down (the agent gone, the deadline) also releases what is pressed; a release the helper's queue
can't take at once is kept owed and sent before every later frame lanternd sends that phone's
helper (his input, focus, close, open, tree read, unlock, the PC clipboard's `clip`, and Plan
8b's stream-0 requests: `lock_query`, `clip_read`/`clip_write` and `notif_open`), and by
the run loop within 100 ms. An action that had already sent its last frame answers `done`.
A hover from his mouse during an agent's long press or swipe can still cancel the agent's
gesture on the phone (never his own; unchecked on a device, a known minor issue).

### Refused keys (`refused_key`)

Keys that act on the whole phone, not a window: HOME 3, CALL 5, ENDCALL 6, VOLUME_UP 24,
VOLUME_DOWN 25, POWER 26, CAMERA 27, EXPLORER 64, ENVELOPE 65, HEADSETHOOK 79, FOCUS 80,
NOTIFICATION 83, SEARCH 84, MEDIA_* 85–90 and 126–130, MUTE 91, SYSRQ 120, VOLUME_MUTE 164,
SETTINGS 176, APP_SWITCH 187, MANNER_MODE 205, CONTACTS 207, CALENDAR 208, MUSIC 209, CALCULATOR
210, ASSIST 219, BRIGHTNESS_DOWN 220, BRIGHTNESS_UP 221, MEDIA_AUDIO_TRACK 222, SLEEP 223, WAKEUP
224, VOICE_ASSIST 231, MEDIA_SKIP/STEP_* 272–275, SOFT_SLEEP 276, SYSTEM_NAVIGATION_* 280–283,
ALL_APPS 284, RECENT_APPS 312, and anything outside 1..=316. `lantern mcp`'s `press_key` names:
`back` 4, `enter` 66, `tab` 61, `escape` 111, `backspace` 67, `delete` 112, `up` 19, `down` 20,
`left` 21, `right` 22, `space` 62, `page_up` 92, `page_down` 93, `move_home` 122, `move_end` 123,
`menu` 82; `home` is not a name.

### The helper's `ui_tree`

- Read through a UiAutomation the helper connects on the first `ui_tree` (flag
  `FLAG_DONT_SUPPRESS_ACCESSIBILITY_SERVICES` = 1 only, its own `HandlerThread`), of the windows
  of that window's display only (never display 0). Reads run one at a time on one thread; at most
  4 wait (more: `busy` at once), and a read that waited longer than 10 s is answered `busy`
  without reading.
- It disconnects 2 s after the last read ends, at session end, and (the system) on helper death.
  A connect another tool holds fails `ui_in_use` ("UI automation is in use by another tool") and
  is not retried by itself: the refused connection's own looper thread (which the platform starts
  before the system refuses) is stopped by reflection, best effort, and for 1 s after an in-use
  answer new reads answer `ui_in_use` without connecting, so no thread is left per refusal. Any
  other connect failure is `ui_unavailable` and the half-made connection is disconnected.
  Lantern never writes, journals or restores `accessibility_enabled`, `accelerometer_rotation` or
  `user_rotation`: Android sets `accessibility_enabled` to 1 itself while the connection is up and
  puts it back after it closes, and at each detach Android's `UiAutomationConnection` itself
  writes both rotation keys back to the rotation state it stored at connect (normally his own
  values; with his rotation lock on while an app had turned the phone's own screen at connect,
  `user_rotation` ends at that turned rotation). Lantern does not fight it (that would itself be
  a write); the suite's items 44–49 and the run sheet compare all three before and after.
- The node list: `[{"i", "p", "c", "t"?, "d"?, "r"?, "b": [l, t, r, b], "f"}]`, `i` the node's
  index, `p` its parent's (-1 for a root), `c` the class, `t` text, `d` content description, `r`
  resource id, `b` bounds in the display's pixels, `f` flags one letter each (`c` clickable, `l`
  long-clickable, `f` focusable, `F` focused, `e` editable, `k` checked, `n` enabled, `s`
  scrollable, `S` selected, `p` password). A password field's text is never read.
- Privacy: the tree's text travels only in `nodes`; the helper logs counts (`ui: attached`, `ui:
  detached` only when a connection was attached or a timed-out connect was really unregistered,
  node counts) and, on a failure, the exception's class name only.

### The helper's `ui_type` (design amendment 21)

- `ui_type{id, win, text}` on stream 0 (`id` ≥ 0, `win` 1..2³¹−1, `text` a non-empty string of
  at most `MAX_IME_TEXT` UTF-8 bytes; anything else, or `ui_type` on a window stream, is the
  protocol error `bad ui_type`, which never names a value). An unknown or closing window is
  answered at once `ui_type_result{code: "no_window", error: "window not open"}`.
- It goes into the same queue, on the same thread and UiAutomation connection as `ui_tree` (the
  attach, the 4-request queue and `busy`, the 10 s stale drop, the fresh-attach window poll, the
  2 s idle detach after the last request, the in-use cool-down; never a second connection). A
  type more than 1 s (`TYPE_STALE_MS`, monotonic) past its receipt, checked before it runs and
  again right before `ACTION_SET_TEXT` (after the attach, a fresh attach's window poll and the
  field search), sets nothing and is answered `stale` "the type waited too long behind other UI
  requests; nothing was set" (lanternd checked his pause when it sent the type; he may be using
  the phone by then). So every set starts within 1 s of the type's receipt.
- The field: in the windows of that window's display (system order), the root's
  `findFocus(FOCUS_INPUT)`, the first that is editable; none → `no_field` "no text field has
  input focus in this window; tap a text field first" (nothing is typed anywhere else, no key
  event, no keyboard).
- The text set: the field's text (empty when it shows its hint, `isShowingHintText`) followed by
  `text`, by `ACTION_SET_TEXT`; then `ACTION_SET_SELECTION` at the end; then the node is
  refreshed and read: `done` (no `error`/`code`) only when its text now ends with `text`, else
  `not_applied` "the field did not take the text (the app may not accept it this way)" (also when
  the set action is refused). A password field is never read: it is set to `text` alone (what it
  held is replaced) and judged by the set action's answer.
- Privacy: the text goes only into the field. The helper logs `router: ui_type id=… win=…
  display=…`, `ui: type win=<win> <done|no_field|not_applied|stale|session_ended|no window|failed
  (<class>)> [ms=<n>]` and `ui: type win=<win> stale after waiting <n> ms`; lanternd logs ids, the window, the phone and the code.

### Unlock, clipboard and notifications (Plan 8b)

Five more tools on the same agent connection, each one `agent_call` answered exactly once through
the same waiting entries. None of them names a window, so `lantern mcp` sends them on whatever
connection it has (after a lanternd restart they go to the new one; no window-id check).

- **`unlock_phone {serial}` → `unlock {serial, outcome, detail?}`.** lanternd never makes an
  attempt for an agent and never sees a PIN on this path. It sends `lock_query{id}` (the call's
  request id, see "Request ids") and waits `LOCK_LIMIT` 8 s for `lock_state`: `unlocked` →
  `outcome: "already_unlocked"`; `unknown` → `lock_unknown`; `locked` → it asks the unlock prompt
  how the phone's lock stretch ends (an internal `AgentAsk` numbered by the request id) and waits
  at most `UNLOCK_LIMIT` 80 s. The prompt answers `unlocked` when the stretch ends in an unlock
  (Plan 7's saved PIN, a PIN he typed in Lantern's dialog, or his unlock by hand, seen on the
  helper's 2 s poll), or `waiting` with a `detail` from a fixed list: `no saved PIN` (the stretch
  had no automatic attempt), `saved PIN already tried` (its one automatic attempt was used before
  this call), or how the attempt it waited for ended: `wrong PIN`, `unlock not confirmed`, `lock
  screen not reached`, `lock state unknown`, `busy`, `unlock failed` (any other helper reason is
  `unlock failed`). An attempt's result is credited only to asks of the stretch it belongs to; an
  ask of a newer stretch whose saved PIN could not be tried because an older attempt still ran
  gets `busy`. A result that belongs to no attempt (it came after its attempt's 60 s limit) gives
  the asks waiting on the current one `unlock not confirmed`. With `waiting`, an agent's ask shows
  "Unlock your <phone>" only when no Lantern notice for that phone is on screen (it never replaces
  Plan 7's failure notices), so a Lantern unlock notice for that phone is on screen unless he
  dismissed it, and the tray's Unlock row stays. The ask never starts a wallet lookup, never hands
  a PIN on and never sends `unlock` (the `locked{agent}` its `lock_query` may cause does, as any
  stretch start: Plan 7's automatic attempt). No prompt (lanternd started without a session bus)
  or a prompt that has gone (its channels closed, an event refused): `unlock_unavailable` at
  once, before any lock read (so also for an unlocked phone), and for every ask still waiting. Not paused by his input (it injects nothing into a Lantern window).
  The session's end answers `session_ended`; the 80 s pass answers `timeout` and a late answer is
  dropped. `UNLOCK_LIMIT` covers wallet `OP_LIMIT` 10 s + `HANDOFF_WAIT` 2 s + `ATTEMPT_LIMIT` 60 s
  ≈ 72 s plus a possible wait for the wallet's mutex; in the rare case that is not enough the agent
  gets `timeout`; a retry starts with a fresh `lock_query`, so it answers `already_unlocked` (the
  phone unlocked since), `unlocked`, or `waiting` with the stretch's detail (usually `saved PIN
  already tried`; another reason when the attempt still ran and then ended so, e.g. `wrong PIN`,
  or `no saved PIN` when the wallet lookup handed nothing on).
- **`read_clipboard {serial}` → `clip {serial, text?, sensitive}`; `write_clipboard {serial, text}`
  → `clip_written {serial}`.** lanternd sends `clip_read{id}` / `clip_write{id, text}` and waits
  `CLIP_LIMIT` 8 s for `clip_result` (the helper's lock read is capped at 3 s and can queue behind
  one other read on `lantern-clip`). A write is refused before it is sent: `user_active` while he
  uses the phone, `bad_request` for empty text, `too_large` over `MAX_CLIP`. The helper's `locked`
  makes lanternd wait for the unlock outcome as `unlock_phone` does (up to `UNLOCK_LIMIT`), then
  answer the error `locked` with the message `phone locked; unlock attempted: unlocked` or `phone
  locked; unlock attempted: waiting (<detail>)` (the prompt's detail as it is); without a prompt
  at once `phone locked; Lantern's unlock prompt is not running`. Nothing was read or written: the
  agent calls again. `stale` (a write that waited over 5 s on the phone) has `retry_ms` 500;
  `too_large` and every other helper code map to fixed messages (`too_large` "the phone's clipboard
  holds more than 1 MiB of text", else `clip_unavailable` "the phone's clipboard is
  unavailable"); the helper's `error` text is never passed on. Reads are not paused. Nothing on
  this path touches the PC clipboard, another phone or `clipboard_sync`.
- **`list_notifications {serial}` → `notifs {serial, notifs}`**, oldest first (the list in
  "Notifications"); `label` is the app's launcher label from the session's catalogue, absent
  when unknown. `notifs_off` while the setting is off; `notifs_unavailable` once the phone's
  `notif_state` is `unavailable` (with the access note or the phone's `msg`); before any
  `notif_state` the list (empty) is returned. Not paused.
- **`open_notification {serial, key}` → `opened {win, reused}`** (exactly `open_app`'s result).
  `bad_request` for a key that is not 32 lowercase hex; `notifs_off`; `user_active` while he uses
  the phone (an action); `no_notification` when no listed entry has that key. The app's window
  open and opened: `notif_open{key, win}` to the helper, answer `reused: true` at once, nothing to
  that window's client; no lock check runs on this path and the helper reports no result, so on
  a locked phone the agent gets `opened` whether or not the lock let the notification's intent
  through (Plan 6's click behaviour); then, when another of his Lantern windows of that phone has the PC focus,
  lanternd gives that window the phone's focus back as at an agent action's end (`focus` for it to
  the helper). No window: an agent's spawn as `open_app`'s (no token, Lantern's KWin script, one
  spawn per app), and at the window's first `opened` lanternd sends `notif_open` if the key is
  still listed (`reused: false`), else nothing and `no_notification` "the notification was removed
  before its app opened; window <win> is open" (checked first). A key still listed is checked
  against his input once more at that `opened`: if he is using the phone then (input within
  `USER_PAUSE` 3 s, or something held), the call is answered `user_active` with `retry_ms` and
  nothing is sent to the phone (the window stays open; the answer does not name it). When the
  window has to be spawned and the phone's lock blocks that open, the call answers `locked`;
  after the unlock lanternd reopens the app as an agent's, but not the notification: the agent
  calls `open_notification` again. The
  spawned window's failures answer as `open_app`'s.
- Request ids: `lock_query.id`, `clip_read.id` and `clip_write.id` are lanternd's request id; the
  reply echoes it and must come from the phone of the waiting entry, else it is dropped (debug,
  id and serial).
- Limits as `lantern mcp` waits for them (each lanternd's own plus `MCP_MARGIN` 5 s):
  `unlock_phone`, `read_clipboard`, `write_clipboard` 8 + 80 + 5 = 93 s; `list_notifications` 2 +
  5 s; `open_notification` `OPEN_LIMIT` 20 + 5 s.
- Privacy: clipboard texts and notification titles and texts travel only in the agent's reply.
  lanternd logs ids, serials, byte counts, `sensitive`, `key`/`pkg`/`user`/`win` and counts;
  `lantern mcp` logs only the tool, its id, ok and the time.

### Old peers

`build.py install` restarts lanternd, which ends every helper and window, so a new lanternd meets
only its own helper and windows. Still: an old helper ends its session on the unknown `ui_tree`
or `ui_type` (and on Plan 8b's `lock_query`, `clip_read` or `clip_write`);
an old window logs and ignores `shot` (lanternd answers `timeout`); an old lanternd answers
`agent` with "first frame must be open on stream 0", which `lantern mcp` reports as
`not_connected` "lanternd is older than this lantern; restart it (or install the same build)".
The one `error` that does not mean an older lanternd is "too many agent connections"
(`MAX_AGENTS`, above), which `lantern mcp` reports as such.

## Golden vectors

`host/proto/golden/*.bin` are complete encoded frames (header + payload) used by both the Rust and
Java test suites. The values they encode are listed at the top of `host/proto/tests/golden.rs`.
Regenerate with `LANTERN_WRITE_GOLDEN=1 cargo test -p lantern-proto --test golden`.
On the phone the helper's org.json writes `/` as `\/` (every resource id has one), so a real
`ui_tree_result`'s bytes differ from `control_ui_tree_result`; the meaning is the same
(`Control::decode` reads `\/` as `/`).

The files: `control_open`, `control_open_token`, `control_opened_moved`, `control_focus`,
`control_ime`, `control_app`, `control_hello_keyboard_off`, `control_hello_screen_on`,
`control_hello_notifications_off`, `control_locked`, `control_locked_session`,
`control_unlock_result`, `control_notif`, `control_notif_removed`, `control_notif_open`,
`control_notif_state`, `control_blur`, `input_pointer`, `input_key`, `video_key`, and Plan 8a's
nine: `control_agent`, `control_agent_call` (a `tap` with `size`), `control_agent_reply_err`
(`user_active` with `retry_ms`), `control_ui_tree`, `control_ui_tree_result` (two nodes,
`truncated`), `control_shot`, `control_shot_result_err` (`no_picture`), `control_ui_type` (a
non-ASCII text) and `control_ui_type_result` (`not_applied`), and Plan 8b's eight:
`control_locked_agent` (reason `agent`), `control_lock_query` (id 51), `control_lock_state` (id
51, `locked`), `control_clip_read` (id 52), `control_clip_write` (id 53, a synthetic non-ASCII
text), `control_clip_result` (id 52, the same text, `sensitive: true`), `control_clip_result_err`
(id 53, `code: "locked"`) and `control_agent_reply_unlock` (`waiting`, `no saved PIN`), and window
audio's four: `audio_block` (kind 4, stream 3, `pts_us` 1000000, format 1, samples
`[1,0,2,0,255,255,0,128]`), `control_audio_state` (stream 3, sound `on`, mic `unavailable` with
`mic_msg` "the phone's limit of audio rules is reached"), `control_recording` (stream 3, `on:
true`) and `control_open_audio_off` (stream 3, the `control_open` app with `sound: false, mic:
false`). None holds a PIN (`unlock` has no golden), a real screen text, a PNG or a recorded
sample.
