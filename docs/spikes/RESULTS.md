# Lantern risk spikes — results

Date: 2026-11-07 · Device: Xiaomi 11T Pro `20e9318` · **Android 17 (SDK 37), LineageOS 24**
(the phone was updated since the design's Android 16 assumption) · scrcpy 5.0.1 · no root.
Before testing, the four old freeform/desktop developer flags were set to 0 with Sahaj's approval and
left at 0. No reboot was done.

Raw evidence (recordings, logs, private settings snapshots) is in gitignored `spikes/raw/` and
`spikes/baseline/`. The run IDs are given below.

## Summary

| Risk (spec §9) | Result | Key number |
|---|---|---|
| 1 Encoder concurrency | **Pass** | 6 × 1280×800 sustained ~55–57 fps for 30 s with light 2D content; up to 5: ~59.7 fps; 3 @1080p: 59.8 fps. Whole pipeline measured, single run each, no thermal soak |
| 6 Resize cost | **Pass (borderline)** | Median 144–156 ms resize → first encoded frame (80/80, HEVC, full encoder recreate). App redraws ~47 ms *before* the encoder — encoder recreate is the bottleneck |
| 2 Locked phone | **Partial** | Only after the phone is woken: normal flags → keyguard clock (1 frame); ALWAYS_UNLOCKED → live app. Asleep → no frames. Wake → keyguard → panel-off, and >8 s, untested |
| 4 Focus routing | **Routing pass; latency not isolated** | `setFocusedTask` and tap both routed 20/20 per flag set. `setFocusedDisplay` **not tested** (probe bug). Not tested with ALWAYS_UNLOCKED |
| 5 Hidden IME | **Partial pass** | Unicode commit + compose exact through one input connection. Policy effect on rebind/visibility untested (no rebind happened). Restore wrote the setting back after 5 s; actual bound IME not checked |
| 3 Notification click → display | **Weak pass** | Own PendingIntent, sender in foreground, new task forced — the easy case. Background listener firing another app's intent: see S8 (blocked from the listener; works through a trampoline) |
| 7 App compatibility | **No refusals seen** | 5/5 launchable apps rendered (2 games at splash/updating screens) |

### Design impact

- **Codec:** both held ~60 fps up to 5 streams; at 6, H.264 56.6 vs H.265 55.3 (separate runs, not a
  fair comparison). S1 does not favour either codec; choose HEVC on bandwidth grounds if at all. Light
  multitasking (3–4 windows) has clear headroom; a hard cap needs a longer, heavier, thermal test.
- **Display flags:** use scrcpy 5's set, **including `ALWAYS_UNLOCKED`** (the shell may set it on this
  ROM) and `OWN_FOCUS`. Without `ALWAYS_UNLOCKED`, a Lantern display shows the lock screen.
- **The phone must stay awake:** a dozing/asleep phone produced no frames even with
  `ALWAYS_UNLOCKED`. This confirms spec §8.2: keep the phone awake and power the panel off (scrcpy
  `--turn-screen-off` style). Never send the sleep key.
- **Resize:** ~150 ms per resize, dominated by encoder teardown/recreate (the app had already
  redrawn ~47 ms earlier). Testing encoder reuse/reconfigure is the **main lever** and comes before
  relying on debouncing. The app was also paused/resumed on every resize despite handling config
  changes — matters for games.
- **Focus:** `IActivityTaskManager.setFocusedTask(taskId)` works and avoids injected touches (side
  effects not observed visually). `setFocusedDisplay` still needs a proper test via the working
  WindowManager wrapper.
- **IME:** the hidden companion IME delivers exact Unicode/compose text; keep the design. Still to
  prove: which display policy behaves best across a rebind, and that restore switches the *bound*
  keyboard, not just the setting.
- **Notifications:** only the easy case is proven. A background listener firing another app's
  PendingIntent is untested; keep the spec §8.5 fallback.
- **Locked phone:** the helper must wake the phone before creating displays; the wake → keyguard →
  panel-off sequence needs its own test.

## Details

### S1 Encoders (`spikes/raw/s1_1794053398923064606`, `s1_1794054026195797547`)
30 s per run, AnimActivity redrawing every vsync, `--max-fps=60`, Qualcomm `c2.qti.{avc,hevc}.encoder`.

| Streams @1280×800 | H.264 fps (each) | H.265 fps (each) |
|---|---|---|
| 1 | 59.8 | 59.8 |
| 2 | 59.8 ×2 | 59.8 ×2 |
| 3 | 59.8 ×3 | 59.8 ×3 |
| 4 | 59.7–59.8 | 59.7–59.8 |
| 5 | 59.4–59.8 | 59.6–59.8 |
| 6 | 56.5–56.8 | 55.2–55.4 |
| 3 @1920×1080 | 59.7–59.8 | 59.8 |

The first 6-stream H.264 run lost one stream to scrcpy's 5-port local range ("Server connection
failed" after 27183–27187 were taken). That was not an encoder failure. It was re-run with explicit
ports, and all six streams succeeded. Lantern uses one connection, so this limit doesn't apply.

### S6 Resize (`spikes/raw/s6_1794054085468710309`)
Own display and encoder through probe-shell. Each resize tears down and recreates the encoder.
20 reps × 4 sizes.

| Size | min | median | p95 (ms to first encoded frame) |
|---|---|---|---|
| 1280×800 | 95 | 146.5 | 163 |
| 1600×900 | 94 | 152 | 164 |
| 1000×1000 | 95 | 155.5 | 169 |
| 800×1280 | 131 | 144.5 | 158 |

App redraw at the new size: measured for the last 54/80 resizes (the first 26 fell before the
retained logcat window — buffer wrap, not coalescing). All 54 redrew; median 108.5 ms, p95 121
(computed ad hoc, not by `s6_resize.py`). In every match the app drew 37–56 ms *before* the first
encoded frame. Rep 1 includes a no-op 1280×800→1280×800 resize. Codec: HEVC. The pass bar (median
≤150 ms) was met, narrowly.

### S6 follow-up: encoder reuse vs recreate (helper Task 4, 2026-11-07)
`Main --display-test com.android.settings` with the production `AppDisplay`/`Encoder`
(HEVC `c2.qti.hevc.encoder`, display flags per spec §9b). Each run resizes 1280×800 → 1000×1000
(encoder 992×992) → 800×1280 → 1280×800. `resize_ms` = from `Encoder.reconfigure` start to the
first encoded non-config frame at the new size (the spike's metric also included the
`setSurface(null)` call, which is negligible).

| Path | Samples | min | median | max (ms) |
|---|---|---|---|---|
| Reuse: `stop(); configure(); createInputSurface(); start()` on the same `MediaCodec` | 12 (4 runs) | 102 | 112.5 | 123 |
| Recreate: `release()` + `createByCodecName` (forced with `--recreate`) | 9 (3 runs) | 128 | 134 | 150 |

Reuse never failed on this phone, so recreate is only the fallback. Reuse saves ~20 ms per resize.
The synchronous part on the caller's thread (`setup_ms`) was 51–56 ms with reuse; the rest is the
app redrawing and the first frame encoding. Debounce drags regardless.

### S2 Locked (`spikes/raw/s2_1794054293385894258`)
The phone has a **swipe keyguard, not a PIN**. A secure lock was not tested, because Sahaj's lock
settings were left untouched.
- Asleep or dozing with the keyguard showing: the probe display produced no frames, with either
  flag set. scrcpy's recording was empty too.
- Awake with the keyguard showing (ad-hoc commands, **not** in committed `s2_locked.py`; keyguard and
  power state not captured during these runs): normal flags gave 1 frame showing a lock-screen clock;
  `ALWAYS_UNLOCKED` gave 710 frames of the live probe app in 5.85 s (`compare.png`, uncapped fps).
  Stock scrcpy 5 (which sets `ALWAYS_UNLOCKED`) recorded 943 frames of the app.
- Spec §9.2's real case (phone asleep and locked at plug-in → wake → keyguard → panel off, sustained)
  is **untested**.

### S4 Focus (`spikes/raw/s4_1794054109225052713`)
Two displays, each running a probe task. KEYCODE_A was injected with display −1 (how unattributed
UHID or keyboard input arrives).

| Method | OWN_FOCUS off | OWN_FOCUS on |
|---|---|---|
| `setFocusedTask` | 10/10 | 10/10 |
| tap on target display | 10/10 | 10/10 |
| `IWindowManager.setFocusedDisplay` | not tested — probe failed fetching the service (`ApplicationSharedMemory not initialized`) | not tested |

The host round trip, which includes two adb stdin hops, had a median of 94 ms (settask) and
120 ms (tap); the plan's ≤100 ms on-device bar was **not measured**. "OWN_FOCUS on" also set
DEVICE_DISPLAY_GROUP, so those two flags are confounded; ALWAYS_UNLOCKED was not included; both
displays ran the same app process. 20 reps per method per flag set (40 total).

### S5 IME (`spikes/raw/s5_1794054133689564106`)
The probe IME (no input view) was set as the default for the test. The test committed the
Vietnamese and emoji string, then a composing `việ` and finish. Every insert landed at the cursor
(offset 3, after an earlier tap) and is byte-exact (checked by decomposition; the script's own check
is a weak substring match). Only one `ime_start` occurred, before the policy changes, so all three
policies reused one input connection — the policies were **not** really compared, and the plan's
display-0 screenshot was not taken. Restore: with no heartbeat, the IME wrote `default_input_method`
back after ~5 s (setting readback only; the bound IME wasn't checked, and the driver's `finally`
would mask a failure).

### S3 Notifications (`spikes/raw/s3_1794054160321109372`)
The probe posted its own notification. The NotificationListener sent its `contentIntent` with
`ActivityOptions.setLaunchDisplayId(71)` and BAL mode ALLOWED. AnimActivity resumed on display 71
with `from=notif`. Caveats: the same app created and sent the intent; the probe also had a visible,
resumed activity on display 0 (task 86), so background-launch rules were trivially met; the intent
forced a new task.

### S7 Compatibility (`spikes/raw/s7_1794054216526443026/contact-sheet.png`)
Every launcher app was tested except PhoneDesk and the probe: the third-party apps, plus Jelly,
Settings and Messaging. That was 5 apps.

| App | Seen on Lantern display after 12 s |
|---|---|
| Zenless Zone Zero (`com.HoYoverse.Nap`) | HoYoverse splash |
| Diablo Immortal | Launcher art, "Updating files" |
| Jelly browser | Full Google page |
| Settings | Developer options page |
| Messaging | Conversation list |

None refused the display or rendered black. The games were not played past their splash or
update screens.

## Follow-up tests with Sahaj present (2026-11-07 evening)

**S2 locked phone, real case: PASS** (`spikes/raw/s2real_1794057894`). The phone was asleep with the
keyguard showing (`Dozing`, `showing=true`, screen off). It was woken with the power key, so the
keyguard was still showing. Then stock scrcpy 5 (`ALWAYS_UNLOCKED`) ran with `--new-display` and
`--turn-screen-off` for 30 s: 3,641 frames in 29.8 s. Frames at 2, 15 and 29 s all show the live
probe app with its counter advancing (238 → 1830 → 3543), and the keyguard stayed up throughout.
**The helper must wake the phone but does not need to unlock it.** The 2 s frame shows a
system taskbar on the virtual display, which comes from scrcpy's system-decorations flag. Lantern
must leave `SHOULD_SHOW_SYSTEM_DECORATIONS` unset.

**S4 real gamepad, GameSir over scrcpy UHID: delivered, but pinned to a display**
(`spikes/raw/s4pad_1794057457915006316`). 137 button presses (keycodes 96/97/100/102/103/62/23)
reached the probe as gamepad-source key events. All of them went to the display scrcpy was
mirroring, including after `setFocusedTask` moved focus to the other display (`FocusedDisplayId:
89` confirmed). The cause is in scrcpy 5's `UhidManager`: on API 35+ it calls
`InputManager.addUniqueIdAssociationByPort(port, displayUniqueId)`, which pins the UHID device to
one display. **Design impact:** Lantern should re-associate each pad's input port to the active
window's display when PC focus changes. That is more deterministic than following focus.

**S5 IME, physical USB unplug: setting restored by the phone alone**
(`spikes/raw/s5yank_1794057546594114700`). The test was armed and heartbeats ran for about 287 s.
Sahaj then unplugged the cable for 10.1 s. The device log shows `ime_restored ok=true` about 5 s
after the last heartbeat, while unplugged, and `default_input_method` read `LatinIME` right after
replug. The script's bound-IME check matched nothing because Android 17's `dumpsys input_method`
has different field names (it has `imeToken=… [component]`), so its "pass=false" is a check bug.
The bound IME was not independently confirmed before cleanup ran.

**Host finding, not about the phone:** the GameSir Tegenaria Lite (3537:1093) re-enumerates on USB
every 2–3 s whenever no program has its evdev node open. Autosuspend is already off
(`power/control=on`). While a reader held it open for 15 s there were 0 disconnects, and the
disconnects resumed right after it was released. Windows keeps it stable because its HID game
stack always reads controllers. **Design impact:** `lanternd` should open gamepads for the whole
session; that also prevents this churn.

## Plan 2 Task 8: IME display policy (2026-11-10)

Lantern displays now use `DISPLAY_IME_POLICY_LOCAL` (0) instead of `HIDE` (2), the plan's fallback.
Under `HIDE`, PC text never reached the app. The companion's `TestActivity` ran on a Lantern
display with its EditText focused, and the window's `focus` had moved the phone's top focus there
(`mTopFocusedDisplayId` = the Lantern display). Even so, `dumpsys input_method` still showed
`curClient` = the launcher on display 0 (`mSelfReportedDisplayId=0`, `packageName=com.android.launcher3`).
The server logged `onRequestHide ... reason HIDE_DISPLAY_IME_POLICY_HIDE` for the app's
`startInput`. `LanternIme` reported `ime op=commit ok=true`, but its input connection was the
launcher's dummy one, and `LanternTest` logged nothing.

With `LOCAL`, the same run bound `curClient` to the companion on the Lantern display
(`mSelfReportedDisplayId=<lantern display>`). `LanternTest` logged `text=Tiếng Việt 👍` after the
commit, then `text=Tiếng Việt 👍việ` after the compose. Debug keys `a`, `b`, `c` arrived as key
events. `Ctrl+A` followed by a commit replaced the whole text (`text=ok`). The Lantern keyboard
draws nothing, so with it selected `LOCAL` shows no on-screen keyboard. Any other keyboard would
draw into the Lantern display's video under `LOCAL`, so the policy is chosen per session
(`AppDisplay.Policy.imePolicy`): `LOCAL` only when the session selected the Lantern keyboard, and
`HIDE` in the keyboard-less fallback session (Ruling 15), where the phone's own keyboard stays
selected. The IME service is destroyed and recreated each time the keyboard moves to a different
display (`ime destroyed`/`ime created`). Its watchdog state is static (`ImeState`), so that state
survives the recreation.

Test setup: the PC's Plasma session was locked, so the window got no frame callbacks there. The
run used a nested `kwin_wayland --virtual` (text-input-v3 present) and the `focus` debug step,
because that compositor gives the window no keyboard focus.

## S8 Notifications in the background (2026-11-18)

Driver `spikes/s8_notif.py` (phases `moto`, `xiaomi-grant`, `xiaomi-bg`, `xiaomi-kill`, `xiaomi-click`,
`xiaomi-5d`, `xiaomi-cleanup`, `check`), probe `dev.lantern.probe` (listener, two trampolines) and a
second throwaway package `dev.lantern.probe.other` (own signer, target SDK 36) that posts notifications
whose `contentIntent` opens its own activity with a `link` extra. Raw run: `spikes/raw/s8_1794963*`
(git-ignored). Xiaomi `20e9318` (Android 17, swipe keyguard) got the full run; the Motorola
`ZD222LMDFV` (Android 16, PIN, work profile) only install, grant, read, revoke, uninstall, while locked
and dozing. Latencies are phone-clock (`logcat -v epoch`) from a mark logged just before the adb command,
so they include the `am broadcast` round trip unless marked "app-side".

| # | Question | Answer |
|---|---|---|
| 1 | Shell grant | **Works, no UI, on both phones.** `cmd notification allow_listener dev.lantern.probe/.ProbeNls 0` prints nothing and binds the listener of a **never-launched** app (`stopped=true notLaunched=true` before, both false after the bind). No restricted-settings flag: adb install has installer `null`, `packageSource=1`, and `appops get … ACCESS_RESTRICTED_SETTINGS` shows no entry. Connect: Xiaomi 420 ms; Motorola ~1.9 s (host vs phone clock). The setting is written asynchronously (a read right after the command still showed the old value on both phones). Entries are kept and the list is re-joined in ascending `String.hashCode` order (ArraySet): the Motorola's five entries kept their order and the probe went 5th of 6. `disallow_listener` unbinds (`onDestroy`) and the Motorola's list was byte-identical afterwards; Xiaomi returned to its empty value. The probe stays in the service's "Has user set" record after `disallow` until the package is uninstalled |
| 2 | Background delivery | **Yes**, with no probe activity on any display. Xiaomi dozing with keyguard showing: posted 609–716 ms, removed 347–380 ms (reason 8 = app cancel), n=3; app-side `notify()` → `onNotificationPosted` 204–216 ms (n=12). Forced deep idle (`dumpsys deviceidle force-idle`, unforced after): 541–607 / 379–387 ms. Shell `cmd notification post` (pkg `com.android.shell`): posted 571 ms. `am kill`: no effect (bound process, same pid), delivery fine. `pm install -r`: grant kept, rebound 677 ms after the install command started. `am force-stop`: grant kept, rebound by itself in 492 ms |
| 3 | Fields | All readable: key, package, user (`getUser().hashCode()`, `getIdentifier()` is not in the SDK stubs), title/text, `when`, ongoing, clearable, group-summary flag, category, progress extras, `contentIntent != null`, ranking importance, `isSuspended`, `matchesInterruptionFilter`, channel id; `Ranking.hasSensitiveContent()` only by reflection. Active at connect: Xiaomi 2 (both user -1, both ongoing, 1 below default importance, 0 summary/progress/no-intent); Motorola 5 (user 0: 2, user -1: 3; ongoing 2, below default 2, no content intent 1, not clearable 2, summary/progress 0). The predicate below skips 2/2 and 3/5 |
| 4 | Work profile | **Inconclusive.** No user-10 notification was active (listener and `dumpsys notification` both: user 0: 2, user -1: 3). `dumpsys device_policy` has no permitted-notification-listener entry for either admin (AOSP prints the field only when it is set, so no restriction is recorded) |
| 5a | Listener sends | **Blocked**, all three option sets: sender `MODE_BACKGROUND_ACTIVITY_START_ALLOWED`, sender `ALLOW_ALWAYS`, sender ALLOWED + creator ALLOWED. `Background activity launch blocked! … realCallingPackage: dev.lantern.probe; realCallingUidHasVisibleActivity: false; realCallingUidProcState: BOUND_FOREGROUND_SERVICE; … balAllowedByPiSender: BSP.ALLOW_BAL; resultIfPiSenderAllowsBal: BAL_BLOCK` → `(BAL_BLOCK) result code=102`. `PendingIntent.send` raises nothing and `OnFinished` reports code 0 |
| 5b | Trampoline | **Works.** Shell `am start --display D -n dev.lantern.probe/.Trampoline --es key K` (`BAL_ALLOW_PERMISSION`); the trampoline sends with `launchDisplayId=D` + sender ALLOWED → `(BAL_ALLOW_VISIBLE_WINDOW [realCaller]) result code=0`. Target resumed on D in a new task with its extra, 4–34 ms after the trampoline's `onCreate`. Same for `Theme.NoDisplay` and `Theme.Translucent.NoTitleBar`. The trampoline's own task was gone within 3.5 s and never appeared in recents (only the target app's task did) |
| 5c | Target already on D | Same task reused, `onNewIntent` with the new extra, stays on D (intent flags `NEW_TASK|CLEAR_TOP|SINGLE_TOP`, standard launch mode) |
| 5d | Target only on display 0 | The existing task is **moved to D**: `onNewIntent` with the extra arrives while still on display 0, then a configuration change reports display D; `dumpsys` shows the task on D 0.5 s later (2/2 runs) |
| 5e | Options | Sender `setPendingIntentBackgroundActivityStartMode(MODE_BACKGROUND_ACTIVITY_START_ALLOWED)` is **required** (unset → `BAL_BLOCK`, logged "Without BAL hardening this activity start would be allowed"). No creator option is needed |
| 6 | Clearing | The notification **stays** after the trampoline click (auto-cancel is SystemUI's job). `cancelNotification(key)` from the listener removed the other package's notification (reason 10, listener cancel) and the shell's |
| 7 | One-time code | Real text delivered on the Xiaomi: marker and full length (57) intact, `hasSensitiveContent=false`. Android 17 has `cmd notification redact_otp_from_untrusted_listeners` (not touched), so other builds may redact. Not testable on the Motorola (no posting there) |
| 8 | Locked PIN phone | Motorola locked (`deviceLocked=1`, dozing): the listener connected and all 5 active notifications had non-zero title and text lengths |
| 9 | Reboot survival | **Unverified** (no reboots allowed) |

**Proposed filter** ("skip silent, ongoing and progress"): skip when `sbn.isOngoing()` ‖
`flags & FLAG_GROUP_SUMMARY` ‖ `extras.getInt(EXTRA_PROGRESS_MAX) > 0` ‖
`extras.getBoolean(EXTRA_PROGRESS_INDETERMINATE)` ‖ (`ranking.getImportance() != IMPORTANCE_UNSPECIFIED`
&& `< IMPORTANCE_DEFAULT`) ‖ `ranking.isSuspended()` ‖ `!ranking.matchesInterruptionFilter()`.
On the test package it kept chat, OTP and no-intent posts and skipped progress, ongoing, silent
(importance 2) and group summary.

**Trampoline that worked:** exported activity guarded by `android:permission="android.permission.DUMP"`,
`android:theme="@android:style/Theme.NoDisplay"`, `excludeFromRecents="true"`, `noHistory="true"`,
`taskAffinity=""`, `resizeableActivity="true"`; in `onCreate`: `ActivityOptions.makeBasic()
.setLaunchDisplayId(getDisplay().getDisplayId())
.setPendingIntentBackgroundActivityStartMode(MODE_BACKGROUND_ACTIVITY_START_ALLOWED)`,
`pi.send(ctx, 0, null, onFinished, handler, null, opts.toBundle())`, `finish()`.

Phone state afterwards: both phones' `enabled_notification_listeners`, `stay_on_while_plugged_in`,
`default_input_method` and `enabled_input_methods` byte-identical to before; probe packages
uninstalled; no spike file in `/data/local/tmp`; no `LanternProbe` display. The Xiaomi left USB (`usb 1-1: USB disconnect`, kernel log 07:56:58) right after these checks had passed; it did not re-enumerate, so a re-check after replug is outstanding. The Xiaomi was woken and its
swipe keyguard dismissed for the click phase and was left awake (no sleep key sent).

## S9 Element tree of a Lantern display through UiAutomation (2026-11-22)

Driver `spikes/s9_uitree.py` (phases `baseline`, `main`, `clash`, `sync`, `cleanup`, `check`), shell probe
`dev.lantern.probeshell.UiProbe` (a second shell-uid `app_process` holding `UiAutomationConnection` +
`UiAutomation(looper, connection).connect(flags)`, as `uiautomator` does). Xiaomi `20e9318` only, without
lanternd (its live session on the phone was left running). Display: Lantern flags (as S8, incl.
`ALWAYS_UNLOCKED`, `OWN_FOCUS`), 720x1440 at 320 dpi, Settings' top page; the probe's EditText activity for
the focus check. Raw run: `spikes/raw/s9_1795357961008071364` (git-ignored, holds the tree JSON). The Motorola was
not touched (in use): everything below is unverified there.

| # | Question | Answer |
|---|---|---|
| 1 | Connect and read | **Works.** `getWindowsOnAllDisplays()` lists the virtual display (1 window, `TYPE_APPLICATION`, bounds 0,0-720,1440). Connect 10-29 ms (n=6) + `setServiceInfo` 4-11 ms; first read 252 ms (walk 240 ms), repeat 14-20 ms; disconnect 9-10 ms. First read after a later reconnect 94-95 ms |
| 2 | Beside Lantern's helper | No interference: helper pid unchanged, 0 `lantern`-tag log lines during both phases, `lantern status` identical before/after |
| 3 | Another tool holds it | Ours fails cleanly: `IllegalStateException: UiAutomationService … already registered!` in 23 ms, our process stays alive, the holder (`uiautomator events`) survives. Ours attaches 39 ms (first try) after the holder exits. Reverse: `uiautomator dump` while ours is connected crashes with the same exception (exit 137, 266 ms, no file); ours keeps reading. Ours right after a finished `dump`: connects first try |
| 4 | Side effects | `secure accessibility_enabled` is **written 0→1 by the system** while any UiAutomation (ours or `uiautomator`) is registered, with flags 0, 1 and 5 alike; back to 0 on disconnect and 155 ms after `kill -9` (binder death, "owner died"). `BatterySaverPolicy: accessibility changed to true` logged. Animation scales, IME and stay-awake keys unchanged; no status-bar icon (`dumpsys statusbar` mIcons empty). Flag 2 (`DONT_USE_ACCESSIBILITY`) cannot read the tree. Flag 4 (`NOT_ACCESSIBILITY_TOOL`) hid display 0's window. Suppression of enabled a11y services: none enabled on the Xiaomi, so not observable. After `kill -9` a fresh process connected first try (1.06 s incl. its JVM start) |
| 5 | Bounds | `getBoundsInScreen` is in the virtual display's own pixels: `input -d <id> tap` at a top-page entry's centre opened that entry (`Settings` → `SubSettings`, sub-page title matched). `getBoundsInWindow` equalled it for every node (full-screen window at 0,0) |
| 6 | Tree quality | Settings' top page: 138 nodes, depth 12, 16 090 bytes JSON (class, text, desc, res id, bounds, 9 flags), serialise 4-5 ms. `performAction(ACTION_CLICK)` on the same entry: `ok=true` in 26 ms, sub-page opened; Back returned to 138 nodes. Focused editable: `findFocus(FOCUS_INPUT)` returns the probe's EditText (`editable=true`); none on Settings' top page |
| 7 | Sync frame | `PARAMETER_KEY_REQUEST_SYNC_FRAME` on a static Settings screen: with the helper's `REPEAT_PREVIOUS_FRAME_AFTER` 100 ms an IDR came 42-89 ms after the request (n=3) with no content change; without it (probe default) no frame until the content changed. The IDR carries only NAL 19; VPS/SPS/PPS (one 82-byte config buffer, NAL 32/33/34) are emitted once at encoder start and not repeated |
| 8 | Phone screen off | Panel off by the helper's `SurfaceControl` power-mode call (wakefulness stayed Awake): read OK, 138 nodes, 18 ms; panel restored. Dozing/asleep: **unverified** (needs a sleep key) |

Phone state afterwards: all 8 keys of the settings table identical to before (`accessibility_enabled` 0);
probe uninstalled; `/data/local/tmp` as before (ART had created an empty `dalvik-cache/arm64` beside the
probe's classpath; removed); no `LanternProbe` display; no `uiautomator` or probe process; the live
helper and its Cleanup unchanged.

## S10 One app's sound and microphone over adb, per uid (2026-11-27)

Driver `spikes/s10_audio.py` (phases in its docstring), shell probe `dev.lantern.probeshell.AudioMix`
(a second shell-uid `app_process`, as the helper is), probe app `dev.lantern.probe.audio` (its own uid: a
shell-only foreground service that plays a tone and looks for a tone in what it records; numbers only,
nothing stored). Motorola `ZD222LMDFV` only (Android 16, PIN keyguard, Intune work profile), with
lanternd's session and a Lantern window left running. The Xiaomi was not touched: everything below is
unverified on Android 17. Raw run: `spikes/raw/s10_ZD222LMDFV_*` (git-ignored). Every step first read
the phone's audio mode and refused unless it was `MODE_NORMAL`; the probe never set the mode.

The mechanism is Android's dynamic audio policy (`android.media.audiopolicy`, hidden system API, by
reflection): `AudioManager.registerAudioPolicy` with one `AudioMix` whose rule is `RULE_MATCH_UID` and
whose route flag is `ROUTE_FLAG_LOOP_BACK`, PCM 16 bit, 48 kHz, stereo.
- **Sound:** a players mix. `AudioPolicy.createAudioRecordSink(mix)` gives an `AudioRecord` that reads
  everything the uid plays; nothing of it reaches a real output.
- **Microphone:** a mix with `setTargetMixRole(MIX_ROLE_INJECTOR)`. `createAudioTrackSource(mix)` gives an
  `AudioTrack`; what is written to it is what the uid's `AudioRecord`s read, instead of a microphone.
The shell holds what registration checks (`MODIFY_AUDIO_ROUTING`, `CAPTURE_AUDIO_OUTPUT`, `RECORD_AUDIO`).
The context was scrcpy's `FakeContext` after `Workarounds.apply()`; rows 1 to 12 ran with the probe's
main looper looping, row 13 without.

| # | Question | Answer |
|---|---|---|
| 1 | Register from the shell uid | **Works.** `registerAudioPolicy` returned 0 in 13-40 ms (players) and 71-235 ms (injector) |
| 2 | The app's sound, rule first | **Captured, bit for bit.** A 1 kHz tone of peak 1600 arrived as rms 1131 with a tone share of 1.0, for voice-call usage and for media usage alike. The app's `AudioTrack.getRoutedDevice()` read type 25 (`REMOTE_SUBMIX`) throughout: nothing went to the speaker or to Bluetooth. The level is fixed (the phone's volume does not scale it) |
| 3 | The app's microphone, rule first | **Fed, bit for bit.** A 440 Hz tone of peak 8000 written by the probe was read by the app as rms 5656, share 1.0, for `VOICE_COMMUNICATION` and for `MIC`; routed device 25, `isClientSilenced` false |
| 4 | Both at once | Works; the app's own 1 kHz playback did not appear in what it recorded (share of 440 Hz stayed 1.0), so the phone does not mix an app's sound into its microphone |
| 5 | Streams already open | **Taken over and given back.** An app already recording switched to our samples within the same second the rule was registered, and back to the phone's then-current microphone when it was removed; an app already playing moved to `REMOTE_SUBMIX` within about a second and back afterwards. No error in the app either way |
| 6 | The rule holder dies | `kill -9` of the probe: both rules gone 0.6 s later (`dumpsys audio` shows the one system policy with 0 mixes again); the app kept playing and recording on the phone's own devices, no error |
| 7 | Real samples over adb | `adb shell -T` carries raw PCM both ways (stdout clean, stderr separate). A PC file went mic leg -> app -> the app's echo -> sound leg -> PC file unchanged (rms 5656, share 1.0 for 9 of 9 full seconds) |
| 8 | How many rules | **10.** Five sound + microphone pairs registered (uids nobody uses); the 11th `registerAudioPolicy` returned -1. Everything was released |
| 9 | A work-profile app's uid | Readable by the shell on this phone although its admin sets `no_debugging_features`: `IPackageManager.getPackageUid(pkg, 0, user)`, `getApplicationInfo(pkg, 0, user).uid` and `ILauncherApps.getApplicationInfo(...)` all gave the uid in user 10; `getPackageUid(pkg, MATCH_ANY_USER, 0)` gave the user-0 uid of the same app id. (`pm list packages --user 10` from the shell throws.) |
| 10 | Knowing when the app records | `AudioManager.registerAudioRecordingCallback` on a `HandlerThread`, with the microphone rule for that app in place: the callback came 0.3 s after the app started recording and 0.4 s after it stopped, and `AudioRecordingConfiguration.getClientUid()` (hidden) was readable. Measured with the probe app (personal profile); for the work-profile app of row 11 `dumpsys audio`'s recording list showed its uid, the callback itself was not run |
| 11 | The real case, with Sahaj | **Works.** A work-profile remote-desktop app in a Lantern window, a Teams test call inside it, Bluetooth between phone and PC disconnected: `pw-cat --playback` fed by the sound leg and `pw-cat --record` (the PC's default source) feeding the microphone leg. During both calls (51 s and 40 s) `dumpsys media.audio_policy` showed `AUDIO_DEVICE_IN_REMOTE_SUBMIX` as the only input device and `AUDIO_DEVICE_OUT_REMOTE_SUBMIX` as the only playing output. He heard the far side and his own recording. The app itself set its communication device to the phone's speaker and earpiece during the call; that had no effect on where its streams went |
| 12 | Beside a held Bluetooth call route | With another shell process holding `setCommunicationDevice(BT SCO)` (the earlier workaround) the rules still won for the matched uid (routed device 25, not 7) |
| 13 | As the helper runs: no running main looper | **Works.** `audio-nolooper`: the main looper prepared and never looping, both rules registered from the calling thread (result 0, 31-174 ms), the sink delivered 48000 frames each second and the source took its blocks; the same with `AudioPolicy.Builder.setLooper(<a HandlerThread's looper>)`, which exists on Android 16 |
| 14 | Two holders for one uid | Two probe processes each registered a sound and a microphone rule for the same (unused) uid 1.2 s apart: all four registrations returned 0 and all were released. Which holder gets the sound while both live was not measured |

Side effects looked for: the settings table (`default_input_method`, `enabled_input_methods`,
`accessibility_enabled`, `stay_on_while_plugged_in`, `mode_ringer`, two volume keys) was identical before
and after; the audio mode was never changed by the probe; `dumpsys audio` listed one extra
`CommunicationRouteClient` for some seconds after a test in two of four reads (not explained; gone at the
next read). Starting the probe's microphone foreground service with `am start-foreground-service` from
the shell worked without an activity.

Not measured: latency of either direction; clock drift over a long call; Android 17 (the Xiaomi); an app
that sets `ALLOW_CAPTURE_BY_NONE` (a players mix without the render flag is not subject to the opt-out in
AOSP, read from source); which of two holders of the same uid's rule gets the sound; `AudioPolicy.updateMixingRules`;
the phone's own ringtone and an ordinary phone call while a rule is held.

Phone state afterwards: probe uninstalled, `/data/local/tmp` as before, no probe process, one system audio
policy with 0 mixes, the live helper and its window unchanged.

**The echo Sahaj heard in row 11** (the far side's prompt, quietly, in his own recording) was not the
phone. Measured on the PC alone, with no phone in the path: a 19 kHz tone played at -20 dBFS to the
earphone output appeared in the PC's capture at -54 dBFS (floor -119), and a 1 kHz tone at -46 dBFS
appeared at -93 dBFS (floor -110). The PC's capture input is the combo jack's headset microphone
(`Headset Mic`, +18 dB), `Loopback Mixing` is disabled, and the capture stream was linked to the default
source, not to a monitor. Coupling that grows with frequency is electrical, in the jack or the cable, not
sound leaking from an earbud. No echo canceller runs on this PC; PipeWire's
`libpipewire-module-echo-cancel` and `libspa-aec-webrtc` are installed, and
`pactl load-module module-echo-cancel` loaded and unloaded without changing the default sink or source.
Whether it removes this bleed is **not measured** (one attempt with quiet noise was inconclusive).
Started the way Lantern would (a `pipewire -c <conf>` client of its own running the module with
`monitor.mode = true`, the WebRTC canceller, a source of `priority.session = 0`, passive capture and
reference streams), its source appeared within 3 s, its capture was linked from the default input and its
reference from the default output's monitor, the default sink and source did not change, a running OBS and
a running call program kept their links, and nothing was left after it was ended. No sound was played.

## Not verified (needs Sahaj or a later test)

- **Gamepad re-association** to a different display (Lantern's own UHID path); scrcpy pins it.
- **Third-party app notification** click targeting. No third-party messaging app is installed.
- **Bound IME** after a physical yank (setting restore is proven; see follow-ups).
- **Text input into real apps** (browser address bar, messaging). Only the probe EditText was tested.
- **Another IME bound during a session under `LOCAL`** (e.g. the user or an app switches keyboards
  while the Lantern keyboard session runs): that keyboard could draw into a Lantern display's video.
- **Secure (PIN) keyguard** with `ALWAYS_UNLOCKED` (the swipe-keyguard real case passes).
- **Encoder reconfigure without recreate**, and end-to-end latency versus scrcpy.

## Phone state after the spikes

Probe APK uninstalled, `/data/local/tmp` cleaned, no virtual displays left, keyguard dismissed
(it was a swipe lock). Final diff `before.json` → `after2.json`:
- `input_methods_subtype_history`: the probe entry was added by the IME switch, then **restored** to
  the original value.
- `enabled_notification_listeners`: after the probe's listener was granted and revoked, this key
  holds an empty value where none existed before. I deleted it, and the OS recreated it as empty
  within minutes. An empty list behaves the same as an absent one: no listeners are enabled.
- System churn, left as is: `screen_brightness` 39→1 (adaptive brightness mode is on, so the
  system writes it), plus new empty `credential_service` and `uids_allowed_on_restricted_networks`
  keys created by the OS.
- `stay_on_while_plugged_in` = 15, the original value.
- Kept deliberately (approved): the four freeform/desktop flags are now 0.
- Seen in the S7 Settings screenshot: Developer options shows **"Enable desktop experience features"**
  on (greyed out). That is separate from the four reset flags and, with no reboot, may still affect
  secondary-display windowing.

## Test-method caveats
- The probe's AnimActivity (task 86) stayed visible with KEEP_SCREEN_ON on display 0 for all spikes,
  affecting wakefulness (S1, S7), background-launch rights (S3) and IME targets (S5).
- No driver checked keyguard/sleep state at start (plan Review Focus 2); S1's 59.8 fps of animated
  output shows it was not an issue there.
- Two earlier S7 runs produced no rows (a regex bug, since fixed).
