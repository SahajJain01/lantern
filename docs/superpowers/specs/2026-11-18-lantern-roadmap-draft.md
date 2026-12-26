# Lantern: remaining features (roadmap draft)

Status: **draft for Sahaj's decisions**, 2026-11-18. The follow-ups became Plan 5 (field fixes), so the
plans below are numbered one higher than written here: notifications (A) is Plan 6. Its decisions 1–4
and the plan order were accepted by default on 2026-11-18 (see `2026-11-18-lantern-notifications-design.md`);
every other decision is still open.
It covers the "Still open from earlier lists" in `docs/HANDOFF.md`: notifications (A), drag and
drop (B), audio (C), gamepads (D), encoder pause (E), latency harness (F) and a settings window (G).
It builds on the main design (`2026-11-07-lantern-design.md`, §2, §8.5, §8.6, §9, §9a, §9b, §11),
`docs/protocol.md` and `docs/spikes/RESULTS.md`.

HANDOFF's "Next" items 1–2 (adb outside the boot PATH, the poisoned `enabled_input_methods` original,
the suite's `serves()` race, item 26, and Ctrl shortcuts in Windows App) are not in this draft. They
come first, as their own small plan.

## New feature request: connected camera as a PC webcam

Sahaj requested a Lantern feature to use the connected camera as a webcam on the PC. This is an
idea to scope later, not an approved design or implementation. The camera source, connection,
PC application compatibility and privacy controls remain to be clarified before planning.

## New feature request: send files to the phone from KDE

Add a **Send to phone** action to the KDE file context menu, so files selected on the PC can be
sent to a phone through Lantern. This is a future feature request, not an approved design or
implementation; destination, device selection, transfer behavior and security remain to be scoped.

## New feature request: wireless ADB pairing and automatic reconnect over Tailscale

Add guided wireless ADB setup for a phone already on the PC's Tailscale tailnet: select the phone
by name, complete Android's pairing approval (QR code or pairing code), and let Lantern handle
connection and reconnection. **No typing IP addresses, hostnames, ports or adb commands**, during
either initial setup or subsequent reconnects.

- Remember the paired, trusted phone and discover its current ADB endpoint automatically,
  including changes to its address or wireless-debugging port.
- Reconnect after temporary network/tailnet loss, PC sleep/wake or a Lantern restart without
  repeating pairing while its authorization remains valid. Respect an explicit Disconnect or Remove.
- Recognise USB and wireless connections as the same phone, preserving its settings and menu
  entries rather than creating duplicates.
- Show a clear recovery action when the phone is offline, pairing is revoked or wireless debugging
  needs enabling, instead of asking for an IP address or silently retrying forever.

This is a future feature request, not an approved design or implementation. Before planning, spike
ADB endpoint/port discovery across the tailnet rather than assuming LAN mDNS works there, and check
Android/OEM Wi-Fi and reboot restrictions. Any unavoidable phone-side approval or re-enable step
must be explicit. Pairing credentials must not reach logs; do not fall back to unauthenticated ADB.
This scopes the later Wi-Fi/Tailscale roadmap item around wireless ADB; a separate native network
transport is not required by this request.

## Ground rules for everything below

- **Protocol stays v1.** Only new message types, new enum values, new optional fields omitted when
  absent, and (for audio) one new frame kind. Every existing golden vector keeps its bytes; each new
  message gets its own vector. The helper jar and companion ship inside `lantern`, so both sides
  always match.
- **Every phone change is journaled and restored** (spec §4). A feature that needs a phone grant
  records it at setup and `undo-setup` takes it back.
- **An optional feature never fails a session.** If notifications, audio or gamepads can't start,
  the session runs without them and reports why (like `companion{unavailable, msg}`).
- **Nothing private is logged.** Notification text, file names and paths in logs are sizes or
  counts only, like typed and clipboard text today.
- **Phone facts:** Xiaomi 11T Pro (`20e9318`, LineageOS 24 / Android 17, swipe keyguard) and Motorola
  edge 50 pro (`ZD222LMDFV`, Android 16, PIN keyguard, Intune work profile user 10 with
  `no_debugging_features`). The helper is the shell uid; the companion is an ordinary app in user 0
  only (the shell can't install into user 10).
- **Host facts checked today:** KWin offers `xdg_wm_base` v6 (has the `suspended` state) and
  `wl_data_device_manager` v3. **winit 0.30.13 handles neither on Wayland**: it drops
  `SUSPENDED` from the toplevel state and has no Wayland drag and drop. `pw-cat`/`pw-play` and
  `libpipewire-0.3-dev` are installed, but no `pipewire`, `evdev`, `gilrs` or SDL crate is in the
  offline registry. `egui`/`eframe` 0.36 are in the registry and use the same wgpu 30 and winit
  0.30.13 as the window. There is no `qml` runtime, no Qt/KF6 dev package and no PyQt.

## A. Phone notifications in KDE (§8.5)

**For Sahaj:** a WhatsApp or Teams message on a phone shows up as a normal KDE notification with the
app's name and icon. Clicking it opens that app's Lantern window (or focuses it) at the chat, not just
the app's home screen. Dismissing it on the phone removes it from KDE.

**Follow-up: View active phone notifications.** Open a list in Lantern for each connected phone
showing all notifications still in its notification shade, including those posted before Lantern
connected. Keep the list in sync as notifications arrive, change or disappear. Unlike Plan 6's
live alerts, this view includes existing notifications without replaying them as KDE pop-ups.
It does not keep a history of dismissed notifications.

**Feasibility.**
- A `NotificationListenerService` must live in the companion; the shell uid can't listen itself.
  Access is a user grant (`enabled_notification_listeners`). The shell can grant it without the
  Settings UI: `cmd notification allow_listener dev.lantern.companion/.Notifs`. That also goes
  around Android 15+ "restricted settings" for apps installed from adb, which would grey out the
  toggle in Settings. **Spike:** that it works on both phones and survives a reboot.
- Work profile: a listener in user 0 normally receives the managed profile's notifications, but the
  profile owner can restrict that (`setPermittedCrossProfileNotificationListeners`). Intune may do so.
  **Spike on the Motorola:** do work-profile notifications (Teams, Outlook) arrive?
- Android 15+ can hide one-time codes from untrusted listeners ("sensitive notifications"). Lantern
  then gets the redacted text. Accept it.
- **The click.** The spike only proved the easy case: the probe fired its own PendingIntent with
  `launchDisplayId`. A background listener firing another app's intent can be blocked by background
  activity launch rules (stricter since Android 14). The shell holds
  `START_ACTIVITIES_FROM_BACKGROUND`, so the helper can start a small companion activity on the
  window's display. That activity is in the foreground there, so it can send the PendingIntent with
  `setLaunchDisplayId(d)` and background launches allowed, then finish. If Android refuses, or the
  app's intent ignores the display, fall back to launching the app's main activity on its display
  (already Lantern's open path). **Spike:** a third-party app on each phone (WhatsApp or Telegram on
  the Xiaomi, Teams in the Motorola's work profile).
- Icons: the PC already has every app's icon from the catalogue, so notifications carry no image
  bytes. A notification from an app with no menu entry uses the phone's icon.
- A locked PIN phone: opening may fail behind the keyguard. The existing `locked{reason:"open"}`
  path covers it ("Unlock your edge 50 pro", then reopen).

**Approaches.**
1. **Companion listener → helper → lanternd → KDE, click through a companion trampoline activity
   (recommended).** Fits the existing link. Text goes only over the link and the frame stream.
2. Helper polls `dumpsys notification --noredact` as shell. No grant is needed, but it's slow and
   needs parsing, it has no PendingIntents (clicks can only open the app) and the output format
   changes between Android versions. Fallback if the grant is refused.
3. Mirror Android's notification shade into a Lantern window. It looks foreign, isn't a KDE
   notification, and doesn't meet goal 5.

**Protocol (v1, additive).** All of these are on stream 0:
- `notif{key, pkg, user, title, text, when, [silent]}` from the helper to lanternd. `key` is an
  opaque id (a hash of Android's key, so it doesn't leak a tag).
- `notif_removed{key}` from the helper.
- `notif_open{key, win}` from lanternd. The helper fires the intent onto window `win`'s display.
- `notif_dismiss{key}` from lanternd, only if dismissing goes both ways (decision 3).
- Optional `hello.notifications:false`, omitted when on.
- The same `notif` and `notif_removed` cross the link. `notif_open` reaches the companion as the
  link-only `notif_open{key, display}`.
- Size caps: `title` 1 KiB, `text` 4 KiB, truncated on a character boundary by the companion.

**PC side.** `org.freedesktop.Notifications.Notify` with the hint `desktop-entry` = the app's
`app_id`. Plasma then groups the notification under that app and shows its icon and name. The
default action opens the app. lanternd replaces notifications by `key` and closes them on
`notif_removed` or when the session ends. It needs the `NotificationClosed` subscription anyway, the
same plumbing as the deferred R10(2). Every call has a 5 s timeout, as today.

**Click flow.** lanternd focuses the app's window, or spawns `lantern open --phone S [--user N] pkg`
and waits for `opened`. It then sends `notif_open{key, win}`. If the open is refused (no window
within 10 s, or `unlock_result` never comes), it only logs.

**Risks.**
- Grant persistence and undo. The grant is a secure setting: record it in the device record at
  setup and revoke it in undo-setup only if Lantern added it. RESULTS.md saw an empty
  `enabled_notification_listeners` reappear after a revoke; treat empty as absent.
- Background launch refusal (the reason for the spike).
- Notification floods (a chat group, a download progress bar): drop ongoing and progress
  notifications, and rate-limit per app.
- With two phones live, the same app on both phones gives two sources. The `desktop-entry` is
  per-phone (`-p<tag>`), so they are told apart.

**Size:** 6 tasks.
1. Companion listener, link messages and the setup grant/undo.
2. Helper relay and proto (golden vectors).
3. lanternd → KDE notifications (replace, close, `NotificationClosed`).
4. Click: focus or open, `notif_open`, companion trampoline and fallback.
5. Setting, tray row and dismissal sync.
6. Device items and docs.

**Spike first:** shell grant on both phones, work-profile delivery on the Motorola, and a
trampoline firing a third-party PendingIntent onto a Lantern display (and whether that lands the
chat or only the app).

## B. Drag and drop PC → phone

**For Sahaj:** drop a file from Dolphin onto, say, the WhatsApp window. WhatsApp's share screen
opens in that window with the file attached. If the app can't take files of that type, the file
lands in the phone's Downloads and a KDE notification says "Saved to Downloads on Xiaomi 11T Pro".

**Feasibility.**
- **PC:** winit 0.30.13 has no Wayland drag and drop. The window can bind `wl_data_device` itself
  on winit's own `wl_display`: `wayland-backend` with `client_system` (already a dependency) can
  wrap the foreign display, and `raw-window-handle` gives the `wl_surface`. It accepts
  `text/uri-list` drops on its surface. **Spike:** a scratch binary on this KWin.
- **Getting the file onto the phone:** the shell can write `/data/local/tmp`, but apps can't read
  it (SELinux). So the helper opens the pushed file and hands its descriptor to the companion. It
  uses the same provider `call` that hands over the link pipes today (`call("receive", token,
  {fd, name, mime})`) and keeps the owner/signer check. The companion copies it into its own
  storage and serves it through a `FileProvider`.
- **Sharing:** the URI grant must come from the companion (the shell holds no grant on the
  companion's provider). So the helper starts a companion `ShareActivity` (shell-only, DUMP) on
  the window's display. It fires `ACTION_SEND`/`ACTION_SEND_MULTIPLE` with `setPackage(<the
  window's app>)` and `FLAG_GRANT_READ_URI_PERMISSION`, and finishes. If no activity of that
  package takes the type, it saves the file to Downloads through `MediaStore.Downloads` (no
  permission needed for its own inserts) and reports back.
- **Work profile:** the companion lives in user 0. Sharing into a user-10 app crosses profiles, and
  Intune commonly blocks personal → work sharing. Expected result: work apps get the Downloads
  fallback in the *personal* Downloads, and the notice says so. **Spike on the Motorola.**

**Approaches for moving the bytes.**
1. **`adb push` from lanternd to `/data/local/tmp/lantern-drop/<id>/` (recommended).** It's fast over
   USB, needs no protocol bytes, has no 8 MiB frame limit and doesn't stall video. Keep it behind
   a small `Transfer` trait so a future Wi-Fi transport can swap it.
2. Chunked file frames over the session stream. This works over any transport, but a large file
   competes with every window's video on the one stream (latency spikes), and it needs flow
   control. Worth it only when Wi-Fi arrives.
3. Skip the transfer: the PC serves the file and the phone pulls it (adb reverse + HTTP). It's
   more moving parts, and the phone's network policy has already blocked the companion's loopback
   once.

**Protocol (v1, additive).**
- Host-only: the window sends `drop{paths[]}` to lanternd on its stream (never forwarded).
- `share{win, files:[{path, name, mime, size}]}` from lanternd to the helper, on stream 0. `path` is
  under `/data/local/tmp/lantern-drop/` only; the helper refuses anything else.
- `share_result{win, outcome:"shared"|"downloads"|"failed", count, msg?}` from the helper.
- Link-only: `receive` (the provider call) and `share` (to the companion).

**Risks.**
- Leftover files. `/data/local/tmp/lantern-drop` is removed when the share finishes, at session end,
  by Cleanup and by `--forget`. The companion's copies are kept until the receiving app is done
  (no signal for that), so prune them after 24 h and at each link.
- Big files: cap the size, or ask (decision 6).
- Folders and multiple files. `text/uri-list` from Dolphin can include directories.
- The receiving app may not read a `FileProvider` URI on another display: rare, and falls under
  "app compatibility".

**Size:** 6 tasks.
1. Window Wayland drop target and `drop` IPC.
2. lanternd transfer (`adb push`, temp dir lifecycle).
3. Helper `share`, the fd handoff to the companion and cleanup.
4. Companion receive, `FileProvider`, `ShareActivity` and the Downloads fallback.
5. Result notification and work-profile behaviour.
6. Device items and docs.

**Spike first:** the foreign-display `wl_data_device` on this KWin, the fd handoff through the
provider call, `ShareActivity` on a Lantern display into a real app, and the Motorola's work-profile
outcome.

## C. One phone audio stream

> **2026-11-27:** Sahaj decided that the sound and the microphone of apps *in Lantern windows* go
> through the PC per window, over Lantern's own link (design
> `2026-11-27-lantern-window-audio-design.md`, spike S10, built right after Plans 8b and 8c). That
> covers most of what this section was for, by a different mechanism (per-app audio rules, not the
> whole-phone mix), and it carries calls, which this section could not. What remains here is the
> sound of everything without a window (notification sounds, a player left running). Decision 6 is
> answered for window apps (silent on the phone); decisions 5 and 7 are still open for the rest.
> The audio frame kind sketched below is taken by that design for window streams; stream 0 stays
> free for this section.

**For Sahaj:** sound from the phone's apps (a video, a game, notification sounds) plays through the
PC's speakers or headset. It shows up in KDE's volume applet as "Lantern — Xiaomi 11T Pro", where
it can be turned down or muted.

**Feasibility (what scrcpy does).**
- scrcpy 2.0+ captures as the shell uid in its server, the same position as Lantern's helper.
  There are two sources:
  - **`output` (default):** `AudioRecord` on `REMOTE_SUBMIX`, which needs `CAPTURE_AUDIO_OUTPUT`
    (the shell has it). It captures the whole mix and **silences the phone's speaker while capture
    runs**. Android 11 needed an activity started first; Android 12+ doesn't. When capture stops
    (including helper death), the speaker comes back by itself, so no setting needs journaling.
  - **`playback` (Android 13+):** `AudioPlaybackCaptureConfiguration`. Sound can play on both the
    phone and the PC (`--audio-dup`), but apps that opt out of capture are missing.
- Encoding: scrcpy defaults to Opus 128 kbps through `MediaCodec`, with a ~50 ms client buffer.
  Over USB Lantern can send raw 48 kHz stereo s16 PCM (192 KB/s): no encoder, no decoder and the
  lowest latency.
- Calls: the call's own audio stays on the phone; neither source captures it. Bluetooth headphones
  on the phone lose audio while the submix is active.
- **Spike on both phones:** submix capture from Lantern's helper on Android 16 and 17 (scrcpy 5.0.1
  `--audio-source=output` is the quick check), speaker silence, and behaviour with the phone locked
  (PIN Motorola).
- PC playback: no PipeWire crate offline. `pw-cat --playback --raw` fed by lanternd through a pipe
  works today and appears in KDE's mixer with whatever `media.name` and `application.name` Lantern
  sets. The open question is clock drift between the phone and the PC over long runs. **Spike:**
  30 minutes, watching the latency grow.

**Approaches.**
1. **`REMOTE_SUBMIX` raw PCM → `pw-cat` per phone (recommended).** This is spec goal 9 as written
   ("the phone's speaker stays silent"). Simplest on both ends; vendor scrcpy's
   `AudioDirectCapture` and add no codec.
2. `playback` capture (Android 13+), with optional duplication. The phone can keep playing, but
   apps that opt out are silent on the PC (some games and DRM apps).
3. Opus through `MediaCodec`, with decoding on the PC. Only needed for Wi-Fi later; keep the frame
   format codec-tagged so this can be added without a new frame kind.

**Protocol (v1, additive).**
- **New frame kind `4` Audio**, stream 0: `u64 pts_us`, `u8 codec` (`1` = s16le 48 kHz stereo;
  `2` = Opus later), then the data. Today "any other kind is a protocol error". A new kind is the
  additive change, legal because both sides ship together. The golden vector is
  `audio_pcm.bin`.
- `audio{on: bool}` from lanternd to the helper starts and stops capture.
  `audio_state{state:"playing"|"off"|"unavailable", msg?}` comes from the helper.
- Optional `hello.audio:false`, omitted when on.

**Risks.**
- Drift and underruns (the reason for the spike). A jitter buffer with a 20–40 ms target: drop
  samples when it runs over and pad with silence when it runs under.
- Audio packets on the same stream as video. They are small and frequent, and the Router must not
  queue them behind a 400 KB keyframe. The window relay is per window, so this mainly concerns the
  helper's single writer: give audio priority, or accept and measure with the harness (F).
- A second app capturing the submix (a screen recorder) may make `AudioRecord` fail. Report it
  `unavailable`; never fail the session.
- Two live phones: two streams, both playing (decision 5).

**Size:** 5 tasks.
1. Helper capture (vendored scrcpy audio) and the writer.
2. Proto: frame kind 4, `audio`, `audio_state` and golden vectors.
3. lanternd `pw-cat` player per phone, with jitter handling and start/stop rules.
4. Setting and tray row.
5. Device items (a tone from a test activity, recorded on the PC with `pw-record` from the Lantern
   stream's monitor) and docs.

**Spike first:** submix capture, speaker silence and the locked case on both phones; drift over
30 minutes with `pw-cat`.

## D. Gamepads

**For Sahaj:** plug the GameSir (or any pad) into the PC. Every Lantern game window sees a real
Xbox-style controller. The pad drives whichever Lantern window is focused, and moves with focus.

**Feasibility.**
- **Phone, creating the pad:** scrcpy 5's `UhidManager` creates UHID devices from the shell uid,
  which RESULTS.md proved on the Xiaomi (137 presses delivered). PhoneDesk's patch sets the UHID bus
  to USB so games accept the pad as external (the Diablo Immortal fix).
- **Phone, routing:** on API 35+ scrcpy calls `InputManager.addUniqueIdAssociationByPort(port,
  displayUniqueId)`, which pins the pad to one display. The spike saw every press go to the pinned
  display even after `setFocusedTask` moved focus. Three ways to route:
  1. **Re-associate on focus:** on each window `focus`, the helper re-points the pad's port at that
     window's display (remove and add the association). This is deterministic if Android applies it
     to a live device without a reconnect. **Unverified.**
  2. **No association:** the pad's events have no display and follow the focused display, which
     Lantern already moves (`setFocusedTask`). This is the simplest, but the pad is wherever
     Android's focus is (a dialog on display 0, the keyguard).
  3. **Recreate the UHID device on the new display at each focus change.** This always works, but
     games see a disconnect and reconnect (many pause or show "controller disconnected").

  **Spike:** 1 and 2 on both phones, with a game open (Diablo Immortal) and the test activity
  logging gamepad key events per display. Recommend 1 if it works live, else 2, and 3 only as a
  last resort.
- **PC, reading the pad:** no evdev or SDL crate is offline. The pad can be read with raw evdev
  ioctls through `libc`: find nodes under `/dev/input/by-id/*-event-joystick`, read
  `EVIOCGBIT`/`EVIOCGABS`, then `read()` `input_event`. Joystick nodes normally get a `uaccess` ACL
  for the logged-in user (the user is not in the `input` group). **Check with the GameSir plugged
  in.** Map the Linux gamepad codes (`BTN_SOUTH`…, `ABS_X`…, hats) to one fixed Xbox report, as
  scrcpy's client maps SDL gamepads to its `hid_gamepad` descriptor. Don't grab the pad
  (`EVIOCGRAB`), so PC games still see it.
- **GameSir churn:** it re-enumerates every 2–3 s while no program has it open. lanternd holds every
  pad open (decision 8 sets how long). That alone stops the churn.

**Approaches (PC side).**
1. **Raw evdev in lanternd through `libc`, with one fixed Xbox report (recommended).** No new
   crate, works headless, and lanternd already outlives windows.
2. SDL3 through `dlopen` (`libsdl3-0` is installed, but there are no headers or crate). It has
   better pad mapping (SDL's controller database), at the cost of FFI work and a runtime dependency.
3. Read in the focused window process. Rejected: pads must stay open with no window, and focus
   changes would hand the pad between processes.

**Protocol (v1, additive).**
- `pad_add{pad: u8, name, vid: u16, pid: u16}` and `pad_remove{pad}` go from lanternd to the
  helper on stream 0.
- **Input type `4` gamepad**, stream 0 only: `u8 pad`, `u32 buttons`, `i16 lx, ly, rx, ry`,
  `u16 lt, rt`, `u8 hat`. It is a fixed size, so "exact size" validation still holds. The helper
  builds the HID report from it, so the descriptor never crosses the wire.
- Routing reuses the existing `focus` on window streams. Nothing new is needed for that.
- Later and optional: `pad_rumble{pad, strong, weak, ms}` from the helper (a UHID output report)
  → evdev `EV_FF`.

**Risks.**
- Live re-association (the reason for the spike).
- Games that check the pad's vendor and product id: use the real pad's ids or a fixed Xbox id
  (Microsoft 045e:028e).
- Several phones: the pad must exist on the focused window's phone only, so a focus change across
  phones removes it from one and adds it on the other (decision 9).
- Cleanup: UHID devices vanish when the helper's fd closes, including on helper death. Nothing is
  journaled.

**Size:** 6 tasks.
1. lanternd evdev reader, hold-open and hotplug.
2. Proto: `pad_add`/`pad_remove` and input type 4, with golden vectors.
3. Helper UHID with the USB-bus patch, plus routing as picked by the spike.
4. lanternd routing to the focused Lantern window's phone.
5. Setting and tray row.
6. Device items (the GameSir, a test activity logging pad events per display) and docs.

**Spike first:** live re-association against no association on both phones with a real game; the
GameSir's evdev node permissions on this PC.

## E. Pausing a hidden window's encoder

**For Sahaj:** minimised Lantern windows (or windows on another virtual desktop, or all of them
while the PC is locked) stop costing phone battery, heat and encoder slots. Restoring one shows a
fresh picture almost at once.

**Feasibility.**
- **Knowing the window is hidden:** KWin sends xdg-shell v6 `suspended` for minimised windows, but
  winit 0.30.13 throws that state away. KWin also stops frame callbacks to windows it doesn't
  paint, and winit's `RedrawRequested` is driven by them. So **video frames arriving with no
  `RedrawRequested` for ~500 ms** means hidden, and the next `RedrawRequested` means shown. This
  already fits a known fact: a locked Plasma session gives windows no frames. **Spike:** the gap on
  minimise, another desktop and a fully covered window on this KWin.
- **Pausing on the phone:** three ways.
  1. **`MediaCodec.setParameters(PARAMETER_KEY_SUSPEND=1)` (recommended):** the encoder drops its
     input. The virtual display stays on and the app keeps running (music keeps playing, a game
     keeps its state). Resume = `SUSPEND=0` plus `PARAMETER_KEY_REQUEST_SYNC_FRAME`. This saves
     encoding power and USB traffic, not the app's own drawing.
  2. **Detach the display's surface** (`setSurface(null)`): the display goes off, so Android puts
     the app to sleep (it stops). This saves the most battery, but a minimised video or game
     pauses, and resuming takes longer (a redraw plus a new frame).
  3. Drop frames in the helper and keep encoding. Saves USB only.

  **Spike:** time from resume to the first key frame for 1 and 2. Also check whether a static app
  produces a frame on resume at all. If it doesn't, repeat the last frame
  (`KEY_REPEAT_PREVIOUS_FRAME_AFTER`) or briefly toggle the surface.
- Stay away from `stop()`/`configure()` for pausing. The known resize crash (`c2.qti.hevc.encoder`
  "work failed to complete: 14") lives on that path.

**Protocol (v1, additive).** `pause` and `resume` (no fields) on window stream N, from the window
through lanternd (forwarded unchanged) to the helper. A `resume` is answered by a key frame. Golden
vectors: `control_pause.bin` and `control_resume.bin`.

**Risks.**
- False "hidden" while a window is visible but KWin briefly skips callbacks: debounce, and resume
  at once on any redraw.
- The device suite's nested KWin and the locked desktop give no frame callbacks, so every window
  would pause. Debug steps must force "shown" (`LANTERN_DEBUG_INPUT` gets a `visible` step), or
  tests time out waiting for video.
- `lantern status` should show paused windows (an optional `paused: true` on `windows[]`).

**Size:** 3 tasks.
1. Window hidden detection and `pause`/`resume` messages (golden vectors).
2. Helper suspend/resume plus a sync frame, and the lanternd pass-through and status.
3. Device item (minimise through a KWin script: the helper log shows suspend and video stops;
   restoring gives a key frame within the measured bound) and docs.

**Spike first:** frame-callback gaps on this KWin; suspend vs detach on both phones (resume time,
the app's lifecycle).

## F. Latency harness (target: no more than 5 ms worse than scrcpy)

**For Sahaj:** a script that answers "is Lantern as quick as scrcpy?" with a number, rerunnable
after any change that might slow it down.

**Approaches.**
1. **Side-by-side timecode in one PC screenshot (recommended).** A test activity draws the phone's
   monotonic clock as a high-contrast binary stripe (e.g. 32 blocks, Gray-coded) every vsync. One
   copy runs in a Lantern window, another in `scrcpy --new-display=WxH
   --start-app=dev.lantern.companion/.LatencyActivity --no-audio` with the same codec, bitrate and
   max-fps. The windows sit side by side, placed by a KWin script. The tool takes ~300 screen
   captures and decodes both stripes from each. **The difference between the two codes in one
   capture is the latency difference.** It needs no clock sync and no hardware, and the capture
   method's own delay cancels out. Swap the window positions halfway to cancel scan-out order.
   - Capture with KWin's `org.kde.KWin.ScreenShot2` (the caller needs a `.desktop` with
     `X-KDE-DBUS-Restricted-Interfaces`), or `spectacle -b -n` as a slower fallback. The sample
     rate doesn't matter; each capture is one compositor frame.
   - Both encoders run at once (the spike sustained 5–6 streams), so also run each alone and
     compare against the absolute variant below.
2. Absolute glass-to-glass: the same stripe, plus the phone↔PC clock offset taken over adb (the
   helper answers with its uptime clock; the minimum round trip over 50 tries). Gives "Lantern is
   N ms", not just relative. Useful but a second error source; build after 1.
3. A camera or photodiode filming the phone and the PC monitor. The most honest number, but it
   needs hardware and Sahaj at the desk for every run.

**Feasibility:** all PC-side. The phone side is a new disabled-by-default `LatencyActivity`,
toggled like `TestActivity` through the DUMP-only broadcast. `Choreographer` drives the stripe.
**Spike:** whether ScreenShot2 is allowed from a script on this Plasma, and the decode reliability
at 1280×800.

**Protocol:** none (a test tool). If the target is missed, spec §9a's next step is handing the
window its channel directly (fd passing). That is its own plan.

**Risks.** Encoder settings must truly match (codec, bitrate, max-fps, size). Lantern's window
captures the 16-aligned top-left part; place the stripe away from the right and bottom edges.

**Size:** 4 tasks.
1. `LatencyActivity` and its toggle.
2. `tools/latency.py`: launch both, place the windows, capture, decode.
3. Statistics (median, p95, swapped runs) and a report in `docs/spikes/RESULTS.md`.
4. First real run on both phones, plus a run against E (resume time) if E has landed.

## G. Settings window

**For Sahaj:** a "Lantern Settings" entry in the app menu (and a "Settings…" row in the tray) opens
one window that shows:
- every phone, with its state and Connect, Disconnect and Remove;
- the options: autoconnect, clipboard, Lantern keyboard, screen off, start at login, plus this
  draft's new ones (notifications, audio, gamepads).

The tray is getting long; it holds every setting today.

**Approaches.**
1. **`lantern settings` in Rust with egui/eframe (recommended to start).** It's in the offline
   registry on the same wgpu 30 and winit 0.30.13 already built. It reads and writes through
   `SettingsHandle` and the existing daemon commands (`status`/`daemon`), so lanternd needs nothing
   new, and it's one process with app_id `dev.lantern.Settings`. Downside: it doesn't look like
   Breeze (it can follow the dark/light colour scheme and fonts, but its widgets are egui's).
   **Check first** that it resolves offline, by the skill's scratch `cargo check --offline` rule.
2. Kirigami/QML (`FormCard`, which looks exactly like KDE's own settings). Kirigami's runtime is
   installed, but there's no `qml` runtime binary, no Qt/KF6 dev packages and no PyQt. It needs
   `apt install` (Sahaj's sudo) plus a C++ or Python layer and a second build toolchain.
3. A `kdialog --checklist` form. Native, almost free, but checkboxes only: no phone list, no live
   state.

**Protocol:** none, host-only. The new settings keys follow `references/user-settings.md`
(settings key → tray/window row → optional `hello` field → helper).

**Risks.** Host-test isolation (scratch XDG, a dead bus) for every test that spawns it; a second
writer to `settings.toml` (use the same flock and read-modify-write as the tray, and fix the
deferred "tray toggle reads then sets outside the lock" here); single instance (a second launch
focuses the first, through XDG activation).

**Size:** 5 tasks.
1. Offline dependency proof, window skeleton, `.desktop` and single instance.
2. Phones section.
3. Settings section, with live reload and start at login.
4. Tray changes and its "Settings…" row.
5. Tests and docs.

## Recommended plan order

0. **Plan 5a, follow-ups** (already in HANDOFF "Next"): adb path, poisoned IME original, suite
   race, item 26, Ctrl shortcuts. 4–5 tasks.
1. **Plan 5, notifications (A).** 6 tasks. This is the most daily value, and it builds the companion
   activity trampoline and the `NotificationClosed` plumbing that B reuses.
2. **Plan 6, latency harness plus encoder pause (F + E).** 7 tasks. The harness first, so audio,
   gamepads and pausing are measured against scrcpy from the start; pause is small and the harness
   times its resume.
3. **Plan 7, audio (C).** 5 tasks. It touches the helper's single writer, which F can then check
   for video regressions.
4. **Plan 8, gamepads (D).** 6 tasks. It uses the harness for input-to-photon checks in games.
5. **Plan 9, drag and drop (B).** 6 tasks. It reuses A's trampoline pattern; the most PC-side
   Wayland work.
6. **Plan 10, settings window (G).** 5 tasks. Last, so it gathers every new setting at once instead
   of being redone per feature; until then each feature adds a tray row.

Spikes: one phone-side spike session per plan, run right after the design for that plan is
approved (skill rule), with findings written into this doc and `references/phone-platform.md`. A and
C's spikes are cheap (an hour each with both phones); D's needs the GameSir and a game; B's needs a
scratch Wayland binary.

## Decisions for Sahaj

Each has the recommended option first.

1. **Which phone notifications should appear in KDE?**
   (a) All apps, except silent, ongoing and progress ones (music players, downloads), with a
   per-app mute added later in the settings window.
   (b) Only apps that have a Lantern menu entry.
   (c) Only apps you pick from a list.
2. **Should a notification still pop up when that app's Lantern window is already focused?**
   (a) No: skip it while the window is focused (Android does the same for the app in front).
   (b) Yes, always.
3. **Should dismissing go both ways?**
   (a) Phone → PC only. Clearing it on the phone clears it in KDE; closing it in KDE leaves it on
   the phone, but clicking it (opening) clears it on the phone.
   (b) Both ways: closing it in KDE also clears it on the phone (the original spec's call).
   (c) Neither: KDE notifications just expire.
4. **How should Lantern get notification access on the phone?**
   (a) Grant it through adb at first setup, stated in the "Lantern set up your phone" notice, and
   revoked by Remove/undo-setup.
   (b) Ask first with a Connect-style "Show this phone's notifications on the PC?" button, then
   grant.
   (c) You turn it on by hand in the phone's Settings.
5. **With two phones connected, whose audio plays?**
   (a) Both, each as its own stream in KDE's volume applet.
   (b) Only the phone whose window was focused last.
   (c) Only the first phone connected.
6. **What happens to the phone's own speaker while Lantern plays its audio on the PC?**
   (a) Silent (the spec's goal; all apps captured; Android 11+).
   (b) Plays on both the phone and the PC (Android 13+; apps that refuse capture are missing on
   the PC).
7. **When should phone audio come to the PC?**
   (a) Whenever the phone is connected, with an on/off setting (default on).
   (b) Only while at least one of that phone's windows is open.
   (c) Off by default; you switch it on.
8. **How long should Lantern hold PC gamepads open (this is what stops the GameSir reconnecting)?**
   (a) Whenever lanternd runs, even with no phone connected.
   (b) Only while a phone is connected.
   (c) Only while a Lantern window is focused.
9. **With two phones connected, where does the pad go?**
   (a) To the phone of the focused Lantern window; it moves when you switch (a game on the other
   phone sees it disconnect).
   (b) It stays on the first phone it joined until that phone disconnects.
10. **Where does the pad go while a non-Lantern PC window is focused?**
    (a) It stays with the last focused Lantern window.
    (b) Nowhere (no input reaches the phone).
11. **Controller rumble (the phone game shakes the PC pad)?**
    (a) Later, after the gamepad plan works.
    (b) In the gamepad plan.
12. **What may be dropped onto a window?**
    (a) Files only (several at once). Folders are refused with a notice. Up to 2 GiB per drop.
    (b) Files and folders (folders zipped first).
    (c) Files only, no size cap.
13. **A file dropped onto a work-profile app when Intune blocks personal → work sharing:**
    (a) Save it to the personal Downloads and say "couldn't hand it to <app> (work profile)".
    (b) Refuse the drop with a notice and copy nothing.
14. **Should a minimised Lantern app keep running on the phone?**
    (a) Yes: stop only the video (music and games keep going; restoring is near-instant).
    (b) No: let Android put it to sleep (saves the most battery; a video or game pauses while
    minimised).
15. **When should a window count as "hidden" for pausing?**
    (a) Whenever KWin stops drawing it: minimised, on another virtual desktop, or the PC locked.
    (b) Only when minimised (needs a KWin script and more work).
16. **How should the latency comparison work?**
    (a) Side by side with scrcpy in one PC screenshot (relative number, no hardware, rerun any
    time).
    (b) Also an absolute glass-to-glass number with a phone↔PC clock sync.
    (c) A camera filming the screens (most honest, needs you at the desk).
17. **If Lantern is more than 5 ms behind scrcpy, what next?**
    (a) A plan for handing windows their stream directly (spec §9a), before any other feature.
    (b) Record the gap and continue with features; fix later.
18. **What should the settings window be built with?**
    (a) Rust/egui inside `lantern` (works now offline, but doesn't look exactly like KDE).
    (b) Kirigami, which looks like KDE's own settings (needs `sudo apt install` of the Qt/KF6 dev
    packages and a second toolchain).
    (c) A plain `kdialog` checklist (native, checkboxes only).
19. **Once the settings window exists, what stays in the tray?**
    (a) Phone rows, Unlock rows, "Settings…" and Quit; the option checkboxes move to the window.
    (b) Everything stays, and the window is added.
20. **Is this plan order right?**
    (a) Follow-ups → notifications → latency + pause → audio → gamepads → drag and drop → settings
    window.
    (b) Gamepads and audio first (games are the priority).
    (c) Your own order.
