# Lantern: pausing a hidden window's video (design)

Status: **design for the plan `../plans/2026-11-27-lantern-encoder-pause.md`**, 2026-11-27. Nothing
is built. The phone spike (S11) has **not** run: both phones were in other acceptance runs when
this was written, so every phone fact below is marked unverified and the plan's Task 2 is the
spike, with what is built for each outcome.

It is the roadmap's feature E (`2026-11-18-lantern-roadmap-draft.md`, "E. Pausing a hidden
window's encoder"), with Sahaj's decisions 14 and 15 of 2026-11-27 (recorded in the roadmap
draft's section "Sahaj's decisions, 2026-11-27 (F and E)", which is on the latency harness
branch until that merges) and that draft's "Planning notes, 2026-11-27".

## Intent

A Lantern window he is not looking at (minimised, on another virtual desktop, or behind the PC's
lock screen) stops costing the phone encoding work, USB traffic and the PC decoding work, while
its app keeps running on the phone. When he looks at it again it shows the current screen
almost at once. An AI agent's screenshot of such a window is still a picture of the app as it is
now.

## Sahaj's decisions (2026-11-27)

- **14 (a): a minimised Lantern app keeps running on the phone; only its video stops.** Music
  and games keep going.
- **15 (a): a window counts as hidden whenever KWin stops drawing it:** minimised, on another
  virtual desktop, or with the PC locked.
- Build order (2026-11-27): Plan 8b (and 8c if it is built), then window audio, then this.

## Goals

1. A hidden window's video stops within about a second of KWin no longer drawing it, and comes
   back, starting with a key frame of the current screen, when KWin draws it again.
2. The app notices nothing: no lifecycle change at the pause, its sound (window audio) and its
   input keep working, agents' tree reads, taps and typing keep working.
3. An agent's screenshot of a paused window shows the current screen, not the last picture from
   before the pause.
4. `lantern status` says which windows have their video paused.

## Non-goals

- Freeing the encoder (its slot stays taken; releasing and reconfiguring it is the path the
  known resize crash lives on).
- Putting the app to sleep (decision 14).
- A setting or tray row to switch pausing off (planner's call 6).
- Pausing a window that is only covered by another window: KWin 6.6.7 keeps drawing it (measured,
  below), so by decision 15 it is not hidden.
- Pausing an agent-held window of Plan 8c (that plan is gated and unbuilt; see "Later").
- Pausing the window's sound or microphone.

## Anti-goals (each with the check that catches it)

| A paused window must never… | Caught by |
|---|---|
| hand an agent a picture from before the pause | `shot_of_a_paused_window_resumes_and_waits_for_the_next_frame`, `paused_shot_times_out_as_no_picture` (window); device item `paused_window_screenshot_is_fresh` |
| show an old screen after he restores it, when the app changed while hidden and then stood still | `silentResumeRefreshesTheDisplay` (helper); spike S11 question 3; device item `paused_window_screenshot_is_fresh` |
| stay paused while KWin draws it | `redraw_resumes`, `a_stall_then_a_redraw_pauses_and_resumes_once` (window) |
| send the decoder a delta frame after a gap | `resumeDropsUntilAKeyFrame` (helper) |
| end or stall the phone session, or another window | `throwingSetPausedNeverEndsTheSession`, `pauseGatesOnlyItsWindow` (helper); `pause_on_another_stream_drops_only_that_client` (lanternd) |
| change a phone setting | none is touched (a codec parameter of Lantern's own encoder); the suite's settings baseline around every item |
| count as his input (it would stop agents' actions) | `pause_and_resume_are_not_his_input` (lanternd) |
| log anything but window ids, counts and times | the log lines are fixed in the plan; reviewers' named risk |

## Facts

### Measured on this PC (2026-11-27, KWin 6.6.7, a private headless KWin, a test client that redraws on every frame callback)

| The window is… | Frame callbacks |
|---|---|
| visible | 60 a second, longest gap 33 ms |
| minimised | none; they stop within 60–300 ms of the minimise; the first one comes 50–115 ms after the restore |
| on another virtual desktop | they go on for about 0.9 s (the desktop switch animation), then none; the first one comes 60–115 ms after switching back |
| fully covered by another window | 60 a second: KWin keeps drawing it |

Not measured: the real (DRM) session, and a covering window that declares an opaque region
(the test client declares none). The device items find out on the real desktop. A locked Plasma
session gives windows no frames at all (known from Plan 2's acceptance).

**A side effect found while measuring, fixed by the plan's Task 1.** A private session bus
started as `dbus-daemon --session` activates services from the system's service directories.
`xdg-desktop-portal-kde`, started that way without a display, aborts, and every abort put a
crash dialog on the real desktop (64 in four minutes). `tools/device_test.py`'s `Nested` starts
its bus the same way. A private bus must be started from a configuration file without service
directories.

### Read from the code (Plan 8b's head `681a3b0`; winit 0.30.13 in the offline registry)

- The window draws only on `RedrawRequested`. `render.rs` `draw()` calls
  `pre_present_notify()`, so winit asks for a frame callback before every present and holds the
  next `RedrawRequested` back until that callback arrives. A hidden window therefore gets no
  `RedrawRequested`, and one that was asked for stays pending and fires when KWin draws the
  window again.
- The window's reader thread decodes every packet into a one-frame slot and sends `FrameReady`
  (which asks for a redraw) only when the slot was empty. While hidden the slot stays full, the
  decode keeps running, and the event loop hears nothing more. The first frame after hiding is
  still drawn once (no callback is outstanding yet); the second one is the one that waits.
- winit drops xdg-shell's `suspended` state, so the window cannot read it.
- A screenshot (`shot`) is answered by the reader's `ShotServer` from the last decoded frame,
  off the event loop; lanternd waits 5 s for it (`SHOT_LIMIT`).
- The helper's `Router.Win` is each window's video sink; `DisplayHandle.requestKeyframe()`
  exists (used by `focus`); `AppDisplay.resize` already detaches and re-attaches the display's
  surface around an encoder reconfigure.
- The encoder is configured to repeat the previous frame after 100 ms.

### Unverified (the spike, S11; each has a safe behaviour either way)

1. `MediaCodec.setParameters(PARAMETER_KEY_SUSPEND = 1)` stops the encoder's output on both
   phones, without a codec error, and `= 0` starts it again.
2. After a resume, an app that keeps drawing gives a frame at once.
3. After a resume, an app that changed while suspended and then stood still gives **no** current
   frame by itself (Android's input surface discards frames while suspended and can only repeat
   the last one it kept). Expected from Android's sources; not seen on these phones.
4. Detaching and re-attaching the display's surface (`setSurface(null)`, then the encoder's
   surface again) makes Android draw the display's current content, and the app sees no
   lifecycle change from it.
5. The time from the resume to the first key frame.

## Approaches

**Knowing the window is hidden**

1. *A frame waits undrawn (chosen).* A decoded frame that has waited 500 ms for its redraw means
   KWin is not drawing the window; the next redraw means it is. Needs nothing new from winit or
   KWin, covers minimise, another desktop and the locked PC alike, and is exactly decision 15.
   Cost: a hidden window whose app shows a still screen is not paused until the app draws again
   (two frames after hiding), which costs nothing meanwhile because a still app sends nothing.
2. xdg-shell `suspended`. The compositor's own word, but winit throws it away; using it means a
   second Wayland connection or patching winit.
3. A KWin script reporting minimise and desktop changes over D-Bus. Covers only what the script
   lists, not the lock screen, and adds an installed script.

**Stopping the video on the phone**

1. *Suspend the encoder's input, behind a gate in the helper (chosen, subject to the spike).*
   The helper's per-window sink stops forwarding video at `pause` and forwards again from the
   first key frame after `resume`; that part is plain Java and is tested on the PC. Under it the
   encoder is told to suspend, which is what saves the phone's work. After a resume the helper
   asks for a key frame; if none has come after 150 ms (a still app), it re-attaches the
   display's surface so Android draws the current screen.
2. Detach the display's surface while hidden. Saves the most, but Android puts the app to sleep:
   ruled out by decision 14.
3. The gate alone. Always correct, saves USB traffic and PC decoding but not the phone's
   encoding. This is what remains if the spike shows the encoder cannot be suspended safely.

## How it works

**Window (`lantern open`).** A small state machine (`Pauser`) fed by three things: a frame is
waiting, a redraw happened, time passed. A frame undrawn for `HIDE_AFTER = 500 ms` sends `pause`
on the window's stream; the next redraw sends `resume`. The switch that sends them
(`VideoSwitch`) is shared with the screenshot server, and the flag and the frame change under
one lock, so the order on the wire is the order of the state.

**Screenshots.** A `shot` for a window whose video is paused sends `resume`, waits for the first
frame decoded after it (at most `FRESH_WAIT = 2 s`) and answers from that frame. No frame in
time is answered `no_picture` ("the video did not resume in time"), never with the old picture.
While the shot waits the window does not pause again; after it, the 500 ms run anew, so a
hidden window pauses again by itself. A window that is not paused answers from its last frame
as today: without a pause, the last frame is the current screen.

**lanternd** forwards `pause` and `resume` unchanged to the window's own helper, remembers the
state per window for `lantern status` (`windows[].video_paused`, omitted when false), and
forgets it with the window. They are not his input.

**Helper.** `Router.Win` is the gate: after `pause` no video packet of that window goes out
(codec configuration packets still do, the decoder needs the newest one); after `resume` the
first video packet is a key frame. `resume` for a window that is not paused only asks for a key
frame. `DisplayHandle` gets `setPaused(boolean)` (the encoder may suspend) and `refresh()` (make
the display produce a current key frame). The encoder remembers that it is suspended and
applies it again after a reconfigure (a resize or rotation while hidden).

**Wire (protocol v1, additions only).** `pause` and `resume`, no fields, window stream N, window
→ lanternd → helper. Host-only `status_report.windows[].video_paused`. Goldens
`control_pause.bin`, `control_resume.bin`. Nothing existing changes a byte.

## Planner's calls (Sahaj may overturn each)

1. **The spike is the build's first phone step, not a precondition of the plan.** The phones
   were busy. What is built for each spike outcome is fixed in the plan above its Task 1, and
   the part that depends on it (the encoder's suspend) is one task. Cost: the plan's helper task
   may shrink to nothing if the spike fails; the rest still gives the USB and PC savings.
2. **A screenshot wakes the video** (rather than agents' windows never pausing). An agent's
   window is hidden most of the time, so exempting them would leave the feature off where it
   saves most. Cost: the first screenshot of a paused window takes up to about half a second
   longer, and at worst 2 s before it fails honestly.
3. **`resume` re-attaches the display's surface only when no frame came within 150 ms**, so an
   app that is drawing (a video, a game) never sees it. Whether a still app notices the
   re-attach is spike question 4.
4. **500 ms** before a window counts as hidden. A stall that long on a visible window costs one
   pause and one key frame, nothing else.
5. **The status field is `video_paused`**, not the roadmap's `paused`: `paused` already means
   "the phone is switched off in Lantern" in the same report.
6. **No setting, no tray row, no environment switch.** The window has one test seam, a
   `LANTERN_DEBUG_INPUT` step `pause`, for the device items.
7. **A still app's hidden window is not shown as paused until the app draws.** Making it exact
   would need the window to ask for a redraw every second while idle.
8. **A window covered by another window is not paused**, because KWin still draws it.
9. **`no_picture` when the video does not come back**, instead of the old picture.

## What it costs him

- The first picture after restoring a window can be up to about half a second old-looking: the
  window shows its last picture until the key frame arrives (expected 100–400 ms; the spike and
  the device items measure it).
- An agent's first screenshot of a hidden window is slower by about the same.
- A window he restores after the app changed and stood still may flicker once on phones where
  the re-attach shows (spike question 4).
- The phone's encoder slot stays taken; six windows are still the limit found in spike S1.

## Later (not in this plan)

- **Plan 8c's agent-held windows.** If 8c is built, its holder can send `pause` after `opened`
  and `resume` in place of its `keyframe` request before each screenshot; one small task.
- A settings switch, if pausing ever needs one.

## Amendments from the build

(none yet; the plan's last task adds what the build and the spike change, numbered from 1, and
those win over the text above)
