# Lantern: window apps sound and listen through the PC (design)

Date: 2026-11-27 · Owner: Sahaj · Status: his decisions of 2026-11-27 are in "Decisions"; the
phone side is proven by spike S10 (`docs/spikes/RESULTS.md`); the calls under "Planner's calls" are
his to overturn. Plan: `../plans/2026-11-27-lantern-window-audio.md`. The build changed a few
things: "Amendments from the build" at the end wins over the text above it.

Builds on the main design (`2026-11-07-lantern-design.md` §2 goal 9, §3, §4, §8.6), the roadmap
draft's section C (`2026-11-18-lantern-roadmap-draft.md`) and `docs/protocol.md`.

## Intent

Sahaj attends Teams meetings through a Lantern window: Microsoft's Windows App runs in the Motorola's
work profile and shows his work desktop, and the phone lies on the desk. He wants to hear the meeting
in the earphones plugged into the PC and speak into the PC's microphone, as with any PC program.

On the morning of 2026-11-27 this was made to work outside Lantern, over Bluetooth: the PC paired as
the phone's headset, plus a script and a systemd unit that hold the phone's call route on that
headset (`bt-call-mode`, `bt-call-route.service`, a shell helper `ScoPin`). He then asked for it to
be part of Lantern.

Lantern does it over its own USB link instead, with no Bluetooth: **while an app is open in a Lantern
window, everything that app plays comes out of the PC, and the PC's microphone is that app's
microphone.** The phone itself stays silent for that app. Everything else on the phone is left alone.

**This reverses a rule of the main design.** Its §3 lists "PC microphone or webcam feeding Android
apps (needs root; future optional add-on). Apps use the phone's own mic/camera" as a non-goal. The
spike shows the microphone half needs no root. The new rule: an app in a Lantern window uses the PC's
microphone. The webcam half of that non-goal stands.

**It also changes goal 9** ("Audio from the phone plays on the PC (one mixed stream). The phone's
speaker stays silent"): the sound of apps *in windows* now comes per window, not as one mix of the
whole phone. What is left of the roadmap's section C is the sound of everything that has no window
(notification sounds, a music player left running in the background); that stays a later plan.

## Decisions (Sahaj, 2026-11-27)

1. **Transport: Lantern's own link, not Bluetooth.** He chose to test the USB way on the Motorola
   first and to build the Bluetooth way only if that test failed. It passed (below), so the
   Bluetooth way is not built.
2. **Scope: every app in a Lantern window, automatically.** Not a list of "call apps", not a switch
   he flips per call. He was told this is the larger idea and replaces most of the planned
   phone-audio feature.
3. **The test ran on the Motorola the same day**, by his word, while his work window was open; the
   Teams test call was his.
4. **Build order: right after Plans 8b and 8c**, before pausing hidden windows and the other
   waiting features.
5. **If Bluetooth had been needed:** ordinary phone calls would have been left to Android (he
   switches a call back to the phone on its call screen). Recorded here; it applies to nothing
   that is built.
6. **Finish it end to end** (same day): design, then the implementation plan, then a build
   workstream.

## What the spike established (S10, Motorola, Android 16)

Full table in `docs/spikes/RESULTS.md` "S10". In short:

- The helper's position (shell uid, `app_process`) may register Android audio rules that apply to
  **one app's uid**: a rule that hands Lantern everything that uid plays (and plays none of it on
  the phone), and a rule that makes Lantern the source of everything that uid records. No root, no
  phone setting, no permission grant, no Bluetooth.
- Sound and microphone samples pass unchanged, for call-type and media-type streams. Streams that
  were already open when the rule arrived are taken over within about a second and given back when
  it goes (that the samples of a taken-over stream are also unchanged was not separately measured).
- When the process holding the rules dies, Android removes them within a second and the app goes on
  with the phone's own speaker and microphone, without an error.
- The phone takes **10 rules** (5 apps with sound and microphone); the 11th is refused.
- The helper can read a work-profile app's uid and is told within half a second when an app starts
  and stops recording, also while the microphone rule is in place (that is how it was measured).
- It works as the helper runs: registered from a thread while the process's main looper never
  runs, with the rule's callbacks on a looper thread of their own (spike row 13).
- A second process may hold rules for the same uid at the same time; neither is refused (row 14).
  So a helper that starts while an old one is still dying is not blocked.
- The real case worked: Windows App in the work profile, a Teams test call, Bluetooth disconnected,
  the PC's earphones and microphone. The phone reported Lantern's route as the only input and the
  only playing output during the calls.

Unverified, and where it is found out: Android 17 (the Xiaomi); latency; clock drift over an
hour-long call; how the phone's own ringtone and an ordinary phone call behave while rules are
held; the recording notice for an app *in the work profile* (the phone's own recording list showed
that app's recording during the real call, and the notice is fed from that list, but the notice
itself was measured with a personal-profile app). All go to the acceptance run, except Android 17:
the first acceptance runs on the Motorola only (amendment 14), so Android 17 stays open; the feature must
fail safe on each (see Anti-goals). One side effect seen and not explained: for a few seconds after
a test the phone's audio service listed one extra call-route client, gone at the next read.

## Goals

1. An app opened in a Lantern window plays through the PC's default output. Each window is its own
   entry in KDE's volume applet, named after the app, with its own slider and mute.
2. The same app's microphone is the PC's default input. The PC's microphone is open **only while
   that app is recording**; KDE's microphone indicator shows it like any PC program's.
3. It needs nothing from him: no pairing, no switch per call, no setup step on the phone.
4. A call sounds right: no echo of the far side in what he sends (see "The echo"), no audible gaps
   in normal use, delay small enough for conversation.
5. Closing the window, unplugging the phone, stopping Lantern or a crash of any Lantern part puts
   the app back on the phone's own speaker and microphone by itself.
6. Three settings, all on by default: play window apps' sound on the PC; use the PC's microphone
   in window apps; remove echo from the microphone. With the second off, apps opened afterwards
   keep the phone's microphone.
7. Today's Bluetooth workaround can be switched off cleanly once this is accepted (see
   "Replacing the Bluetooth workaround").

## Non-goals

- Sound of apps that have no Lantern window, the phone's ringtone, notification sounds, ordinary
  phone calls. They stay on the phone exactly as today. (Roadmap C, later.)
- A PC webcam as the phone's camera.
- Recording calls. His OBS recorder (`rec`) is separate and keeps working: it records the PC's
  default output and default input, which is where this feature plays and listens.
- Choosing a PC device inside Lantern. Lantern uses the PC's default output and default input;
  KDE's audio settings and volume applet are the controls.
- Per-app choice ("this app yes, that app no"). One rule for all windows; a per-app switch waits
  for the settings window.
- Bluetooth of any kind. Lantern neither needs nor manages it.
- Surround sound, sample rates other than 48 kHz, compressed audio (only needed for a Wi-Fi link).

## Anti-goals (a failure even if it works), each with the check that catches it

- **The PC's microphone reaching an app when it should not.** Never while no window app is
  recording, never for an app whose window is closed, never for a window an agent opened (see
  Planner's calls), never with the microphone setting off. Check: host tests on the capture
  process's lifetime for each case; a device item that reads KDE's recording streams while the test
  app is and is not recording.
- **Recording what the PC plays.** The capture that feeds an app never reads a monitor of an
  output: it reads the default input or the echo canceller's cleaned source, nothing else. (The
  echo canceller itself listens to the default output's monitor as its reference, to subtract it;
  that stream feeds no app.) Check: a host test on the capture command's target rule, and the
  device item reads the link list of the capture.
- **The phone left changed.** No setting is written, so nothing is journaled; the rules live in the
  helper process and die with it. Check: the settings table before, during and after in the device
  item; a kill of the helper mid-sound, after which `dumpsys audio` shows no rule of ours.
- **Sound stalling the picture or the keyboard.** Audio never waits on a PC audio process and never
  blocks the link's writer or lanternd's relay. A stuck `pw-cat` loses sound, nothing else. Check:
  host tests with a player that never reads.
- **A sixth window failing to open.** When the phone refuses another rule, the window opens and
  works; its sound stays on the phone and the status says so. Check: a helper test with a backend
  that refuses, and a device item that lowers the limit with a test-only cap on the phone (the cap
  refuses through the same path as Android's own refusal), so no six real apps are needed.
- **A session failing because audio could not start.** As every optional feature: the session runs
  without it and reports why.
- **Anything of a call in a log.** No sample, no level per app that could be read as speech
  activity, only counts and states.

## Approaches considered

| | What | Verdict |
|---|---|---|
| A | **Bluetooth, Lantern holds the call route** (today's workaround moved into the helper) | Not built. Works today, but: 16 kHz mono; needs pairing and a live Bluetooth link; while the route is held the phone keeps the call link open, so every Bluetooth sound from the phone is call quality and ordinary phone calls go to the PC; the route must be held before the app opens its streams |
| B | **Per-app audio rules over Lantern's link** (dynamic audio policy, per uid) | **Chosen** (decision 1). 48 kHz stereo, no Bluetooth, only the window's app is affected, cleans itself up on any death, proven on the Motorola including the work profile |
| C | Whole-phone capture (`REMOTE_SUBMIX`, the roadmap's C) plus B's microphone rule | Rejected for this plan: silences the whole phone, and a call's sound is not in that mix (roadmap C, "Calls") |

Within B, how rules map to windows:

| | What | Verdict |
|---|---|---|
| B1 | **One pair of rules per window** (its app's uid), made when the window opens, dropped when it closes | **Chosen** (planner's call). Windows are independent: opening or closing one never touches another's sound. Each window is its own stream on the PC. Cost: 5 windows per phone get PC audio (the phone's limit of 10 rules) |
| B2 | One shared pair listing every window's uid | More windows, but every open and close re-registers the rule (a gap in a running call), or relies on `updateMixingRules`, which is unmeasured |
| B3 | Sound per window, microphone rule only while an app records | Up to 9 windows, at the cost of the first second of each recording coming from the phone's microphone. Kept as the way out if 5 is too few |

## How it works

```
 Phone (helper, shell uid)                              PC
 window N's app  --plays-->  [sound rule, uid]  --> audio frames, stream N --> player process --> default output
 window N's app  <-records-  [mic rule, uid]    <-- audio frames, stream N <-- capture process <-- default input
                                                     (only while the app records)              (echo-cancelled)
```

### Phone side (helper)

- When a window opens and audio is wanted for it, the helper resolves the app's uid for its Android
  user and registers the two rules for that uid (spike rows 1 and 9). Sound and microphone are
  independent: either may be off by setting, and either may fail alone.
- Sound: a thread reads the rule's sink in blocks of 10 ms and sends each block as an audio frame
  on the window's stream. Blocks of pure silence are not sent while the app plays nothing.
- Microphone: audio frames arriving on the window's stream are written to the rule's source without
  blocking; when nothing arrives the app records silence.
- The helper listens for recording activity (spike row 10) and tells lanternd, per window, when
  that window's app starts and stops recording. That message is what opens and closes the PC's
  microphone.
- When the window closes, when its app's last task goes, and at session end, the window's rules are
  unregistered. If the helper dies, Android removes them (spike row 6).
- A second window of an app whose uid already has rules (the same app in two Android users has two
  uids, so this means a shared-uid app) shares them: rules are counted per uid, not per window. The
  sound then goes to the lowest-numbered of those windows.
- **System apps get no rules.** Apps that run as a system uid (Settings, for one) share that uid
  with the system's own sounds and with each other; a rule for it would take all of them. Such a
  window keeps the phone's speaker and microphone and its status says "a system app's sound stays
  on the phone".
- While no PC audio arrives for the microphone rule, the helper feeds it silence, so the app's
  recording runs on instead of stalling.
- Listener callbacks get their own looper thread (the helper's main looper never runs).

### PC side

- Sound: one player process per window (`pw-cat --playback`, raw 48 kHz stereo), started at the
  window's first audio frame and ended with the window. It carries the app's name and Lantern's
  icon so the volume applet shows "‹app› — ‹phone›". A small jitter buffer (target 40 ms) absorbs
  bursts; when it overruns, the oldest audio is dropped.
- Microphone: one capture process per recording window (`pw-cat --record`), started when the helper
  reports that window's app recording and ended when it stops, when the window closes, when the
  setting goes off, or when the session ends. Its frames go to the helper on the window's stream.
- lanternd owns both kinds of process (it already relays every frame and outlives windows); the
  window processes are not involved.
- Neither process may hold up anything else: bounded queues, drop on overflow, a dead or stuck
  process is ended and reported, and restarted at most once per window per minute.
- Locked PC: nothing changes. A call continues while the screen is locked, like a PC call program's.

### The echo, and the rule that follows

In the test call Sahaj heard the far side's prompt, quietly, inside his own recording. The cause is
the PC, not the phone and not the link (measured with no phone in the path, RESULTS "S10", last
paragraph): this PC's headphone output leaks electrically into the microphone input of the same
jack, 34 to 47 dB down, and a call program's automatic gain makes that audible. The same microphone
fed the Bluetooth workaround, so it was there too.

Rules:
1. **The capture reads a real input, never a monitor.** It follows the PC's default input (so a
   headset he plugs in mid-call is used), or reads the echo canceller's cleaned source; when the
   default input is itself a monitor of an output, the capture is refused and the status says so.
2. **Echo cancellation is on by default** (a third setting, on). While any window's microphone is
   open, lanternd runs PipeWire's echo canceller as a child process of its own, in the mode where
   the reference is the default output's monitor: *everything the PC plays* (the bleed carries
   every PC sound, not only the call). The capture reads its cleaned source. **It changes nothing
   else on the PC:** it makes no output device, its source has the lowest priority and never
   becomes the default input, no PC program is moved, and it is gone when the last microphone
   closes; `rec` and every other program keep the devices they had. When the canceller cannot
   start, the capture uses the plain default input and the status says "echo cancellation
   unavailable".
3. **Its effect is measured, not assumed.** On this PC the canceller process was started with the
   plan's configuration on 2026-11-27: its source appeared, it was linked to the default input and
   to the default output's monitor, the default devices stayed as they were, and it ended cleanly.
   Whether it removes this bleed is not yet measured. The plan carries a small measuring tool
   (plays a test sound, reads the capture, prints the leak with and without the canceller) and the
   acceptance run uses it. If the canceller does not reduce the leak by at least 15 dB on this PC,
   that goes to Sahaj with the two other ways out: the laptop's built-in microphone as the default
   input, or a lower capture gain.

### Protocol (stays v1; additions only)

Both ends are always the same build (the helper ships inside `lantern` and is pushed at each
session), so the new frame kind needs no capability flag; "any other kind is a protocol error"
becomes "any kind but these four".

- A new frame kind for audio on window streams, both directions: a time stamp, a format tag (one
  value now: signed 16 bit, little-endian, 48 kHz, stereo), then samples. Stream 0 is reserved for
  the later whole-phone sound: until then the helper treats audio on it as a protocol error and
  lanternd drops it. An audio frame from a window process ends that window's connection only.
- A per-window message from the helper with the state of each half (on, off, unavailable, with a
  reason such as "the phone's limit of sound rules is reached"), and one for "this window's app
  started / stopped recording".
- Two optional fields on `open`, omitted when true, by which lanternd says "no sound rule" and
  "no microphone rule" for this window (the setting is off, or an agent opened it). Nothing is
  added to `hello`: the choice is made per window, when it opens.
- `lantern status` shows each window's audio state.

Names, numbers and golden vectors are the plan's.

### Settings and tray

Three check rows, all on by default, following `references/user-settings.md`:
"Play window apps' sound on this PC", "Use this PC's microphone in window apps", "Remove echo from
the microphone". The first two apply to windows opened after the change (an open window keeps what
it has; say so in the label). One exception, in the safe direction: turning the microphone setting
off closes every open PC capture at once and none starts again; an app whose window is already open
then records silence until its window is reopened. The third applies the next time a microphone
opens.

## Limits he will meet

- **Five windows per phone have PC audio.** A sixth opens and works, but its sound plays on the
  phone and it uses the phone's microphone; `lantern status` says which.
- **Settings and other system apps keep the phone's speaker and microphone.**
- **A window an agent opened stays on the phone's speaker and microphone** until he closes and
  reopens it himself.
- **The app's own audio choices do nothing.** A call app's "speaker / earpiece / Bluetooth" picker
  still shows, but its sound and microphone are Lantern's while its window is open.
- **The phone's volume keys do not change a window app's loudness**; KDE's slider for that window
  does.
- **An app that was already recording when its window opened** switches to the PC's microphone
  within about a second, not instantly.
- **Sound keeps playing while a window is minimised** (as decided for pausing: the app keeps
  running).
- **Bluetooth headphones on the phone** get nothing from window apps while their windows are open.

## Replacing the Bluetooth workaround

The workaround is his setup outside this repository: `~/.local/bin/bt-call-mode`,
`~/.config/systemd/user/bt-call-route.service`, `~/.local/share/bt-call-route/` and
`/data/local/tmp/scopin.dex` on the Motorola. Lantern never reads, starts, stops or deletes any of
it.

- Both can run at once: with the Bluetooth route held, a window app's sound and microphone still
  follow Lantern's rules (spike row 12). So the workaround stays on until this feature is accepted,
  and his meetings are never without one of the two.
- After acceptance the run sheet has one step, done with his word: `bt-call-mode off` (the
  workaround's own off switch: it stops the unit and clears the held route). The unit has no
  install section, so nothing starts it again by itself. Deleting its four files and unpairing the
  PC are offered as a second, separate step.
- What gets better when it is off: the phone stops holding its call link to the PC open, so music
  from the phone over Bluetooth is full quality again and ordinary phone calls stop going to the PC.
- `rec` (the OBS recorder) is unaffected either way.

## Planner's calls (his to overturn)

1. **One pair of rules per window, five windows per phone** (B1), not a shared pair.
2. **Windows an agent opened get no PC sound and no PC microphone.** An agent can open any app
   while he is away; its sound should not start on the PC and the PC's microphone must not feed an
   app he did not open. Such a window behaves as today (the phone's own speaker and microphone).
   Cost: an agent-opened call app is not usable for a call until he closes and reopens it himself.
3. **Audio processes belong to lanternd**, one per window and direction, as `pw-cat` children (no
   audio crate is available offline).
4. **Echo cancellation on by default**, with the PC's whole output as its reference.
5. **Raw, uncompressed audio.** About 190 KB/s per playing window on a USB link that carries
   megabytes per second of video.
6. **No setting on the phone is touched and nothing is journaled.** If the acceptance run finds a
   phone setting that Android changes while rules are held, that is a design change, not a fix.
7. **Three settings, not one.** The microphone is the sensitive half and gets its own switch.
8. **The settings apply to windows opened afterwards**, not to open ones, to keep the first build
   small.
9. **Lantern does not detect or warn about the Bluetooth workaround.**
10. **Sound shares the link with the picture; no fast lane in the first build.** Audio blocks are
    small and are written between video frames; a burst of picture (a key frame) can hold a block
    back for some milliseconds, which the PC player's 40 ms buffer and a 100 ms queue absorb. The
    target is a delay he does not notice in conversation (about 150 ms each way). It is judged in
    the acceptance call, not measured by a tool; if a call lags or crackles when the picture is
    busy, a priority lane for audio on both ends is the follow-up.
11. **A daemon started without its audio part** (tests) tells the helper "no sound rule, no
    microphone rule", so an app is never left silent with nobody playing it.
12. **Test seams.** lanternd takes a test-only player target and capture source from its
    environment (as `LANTERN_DEBUG_INPUT` is a test seam), and the helper reads a test-only cap on
    the number of apps with rules from a file under `/data/local/tmp`. With the capture seam set
    the echo canceller never starts, so no automatic test can reach his real microphone.

## Left to the builder

Settled in the plan (its "Decisions made in this plan"): names of messages, fields, settings keys,
tray row ids, device item numbers and golden files; the buffers' exact numbers; how the player is
named for KDE; the echo canceller's configuration. Left to the builder: the test doubles for
`pw-cat` and for the phone's audio service, and everything the plan's signatures and tests leave
open.

## Open after this design

- Whether five windows is enough in daily use (B3 is the way out).
- The rest of roadmap C (sound of apps without a window), and whether its decisions 5 to 7 still
  need asking once this is in use.
- A per-app switch, in the settings window (roadmap G).

## Amendments from the build (win over the text above)

Each is what the build (Tasks 1–7 of the plan and their review rounds) had to change or settle
beyond this design, with its reason. Where one differs from a section above, the amendment holds.

1. **Device items 55–60, not 57–62.** Plan 8c was not built before this plan, so the six device
   items follow Plan 8b's 51–54 (pre-flight ruling A12): 55 `window_sound_reaches_the_pc`, 56
   `window_microphone_only_while_recording`, 57 `window_audio_settings_off`, 58
   `agent_window_gets_no_audio`, 59 `helper_kill_leaves_no_audio_rule`, 60
   `audio_rule_limit_is_reported`.
2. **lanternd forks every audio child on one spawner thread that lives as long as lanternd.**
   Linux's parent-death signal follows the *thread* that forked, and tokio's worker threads come
   and go, so a player forked on one could be killed about 10 s later while lanternd lived (Task 2
   review A1, probe-confirmed). Starts only queue a request to that thread; when the thread can't
   be created every start fails as a `Failed` player or capture (its status reads "the PC player
   stopped; Lantern restarts it within a minute" or the microphone's twin), never a panic. A child whose parent changed between fork and `prctl` exits at once. Cost: forks
   are serialized.
3. **"The microphone setting off" is counted, not only read** (Task 5 fix round G1, ruling R6).
   lanternd's settings count every on→off edge of `pc_microphone` inside the same publish that
   makes it visible, on every path (tray write, file poll, tests), and the hub treats an edge it
   has not seen as an off. So an off quickly followed by an on still ends every capture and blocks
   every window open at that moment (including a window whose `open` is not answered yet, D8).
   What remains: two hand edits of `settings.toml` inside one 2 s file poll are one change, so an
   off undone within the poll never reaches lanternd and has no effect (the README says so; the
   tray applies at once).
4. **`echo_cancel` is read only when a capture starts** (Task 2 review A5): a change never
   restarts a running capture. This is "the third applies the next time a microphone opens"
   above, made exact: a call already recording keeps its capture as it started.
5. **`lantern status` lays lanternd's own word over the helper's** (Task 5): a half decided off says
   `off` with "off in Lantern settings" or "opened by an agent"; a microphone blocked by the
   setting says `unavailable` "PC microphone turned off in Lantern settings"; a failed or refused
   PC player or capture says `unavailable` with its reason (stopped and restarted within a minute,
   the default input unreadable or a monitor); `pending` until the helper's first `audio_state`.
   `recording` is the PC capture's state (`true` once its `pw-cat --record` has started), not
   the helper's last `recording` message, and `echo` is shown only while it records.
6. **"The phone's limit of audio rules is reached" is reported for any refused registration.**
   Android's `registerAudioPolicy` answers `-1` for every failure, not only for "no room" (Task 1
   review M6, ruling R2); the helper can't tell them apart, so a `-1` for another reason also
   reads as the limit. The window still opens with the phone's own speaker and microphone.
7. **The test cap is read once per helper session, and a cap file that can't be read is no cap**
   (pre-flight D2): only a `DeviceAudio` that can't be built makes the session's audio
   "unavailable". Audio never fails a session start.
8. **Closing audio at session end is bounded, not instant** (Task 4 fix round, its re-review
   A-N1): queued audio work ends before the audio looper quits, in at most twice the close limit
   (about 4 s), and a window that closes while it is still opening gets no rule at all.
9. **The device items restart lanternd at their start and their end** (Task 6). To point lanternd
   at the test sink and source, each of 55–60 restarts it with the two test seams and again
   without them, which closes every Lantern window and restarts each served phone's session. The
   acceptance run sheet counts that cost and runs the items only while the Motorola is free.
10. **Device items prove the route before any sound, and never pass what they can't judge**
    (Task 6 fix round, G1, and pre-flight S4). Before the first tone or capture, items 55–60 read
    both test seams in lanternd's own environment, play at amplitude 1 of 32767 (inaudible) until the window's player
    is shown linked only to the suite's test sink, and accept a capture only linked from the test
    source; a link anywhere else fails the item at once, a route not shown refuses it. A refusal
    is `SKIP <n> <name> (REFUSED: <why>)`, never a PASS. This is the device check of the anti-goals
    "never his real microphone" and "never record what the PC plays" for the suite itself.
11. **The helper's audio runs on one single-thread executor, and a microphone rule that ends tells
    lanternd first** (Task 1 review, ruling R1 a, b, f): the helper's audio work runs in order on
    that one thread (registrations, releases and the follow-ups of their callbacks); when a
    microphone rule ends while its app records, through a read or write failure (`ruleEnded`) or
    the recording watch stopping (`stopWatchIfNoMic`), the window gets `recording{on:false}`
    before the `audio_state` that says so (a closed window gets nothing), so lanternd never keeps a PC
    capture open for a rule that is gone; at session end the helper closes `WindowAudio` before
    `DeviceAudio`.
12. **`AudioSession` starts the helper's audio and never fails the session** (Task 4 fix round,
    G2/A5): it builds `DeviceAudio` and catches any `Throwable` (or a null) as a broken backend,
    so every window then reports both halves `unavailable`; it reads the test cap once.
13. **A third environment seam, `LANTERN_AUDIO_TOOLS`** (pre-flight D3): a directory holding
    `pw-cat`, `pipewire` and `pactl`, read by lanternd itself (not only by tests); tests point it at
    stubs or a missing path, so no test reaches the real programs. Planner's call 12 named only
    the two device seams and the cap.
14. **The first acceptance runs on the Motorola only** (pre-flight D4, Sahaj on 27 Nov: the Xiaomi
    is off-limits). Android 17, `setLooper` on the audio policy included, stays unverified after
    it; the run sheet keeps the Xiaomi's block, marked not run.
15. **An audio frame's `Debug` prints its size only, never a sample** (Task 4 fix round, G4): a
    frame logged anywhere shows the byte count.
16. **The echo status is a word, not a sentence:** a window whose canceller could not start shows
    `echo: "unavailable"` in `lantern status` (not the text "echo cancellation unavailable" of
    "The echo" above); its capture then reads the plain default input.
17. **The capture's "not a monitor" check is made at each capture start** (Task 7 review B2): a
    capture that already runs follows the PC's default input and is not checked again; if he
    switches the default input to a monitor while an app records, the next check is at that app's
    next recording start. The capture names no `--target` except the echo canceller's source
    (echo on) or the test seam.
18. **`echo_cancel` stays on by default although the desk measurement failed** (acceptance W6,
    28 Nov, Sahaj's choice P80): his earphones leak into the headset mic at about -47 dB; the
    canceller removed 33.5 dB at 1 kHz and 7.9 dB at 3 kHz (the bar was not met at 3 kHz), and
    his real Teams test call had no echo. The tray row turns it off.
19. **Bluetooth is out of scope** (Sahaj, 28 Nov): a Bluetooth headset is connected to the PC,
    and Lantern carries the call between the PC's default devices and the phone over USB. The
    `bt-call-route` workaround is retired.

Deferred minor issues of the build are listed in `docs/HANDOFF.md`, "Known minor issues".
