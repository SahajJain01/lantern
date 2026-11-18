# Lantern Phone Notifications (Plan 6) Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

> **Standing instruction for execution:** device steps are DEFERRED to one acceptance run with
> Sahaj at the end (Task 7). Implementers write and run every host test, the helper and companion
> builds and the suite's self-tests. They also write each task's `device_test.py` items. They run
> no `build.py install`, no `device_test.py`, no `adb` (the one exception is the fingerprint
> check's read-only `adb devices`) and nothing against a phone or the real lanternd. They report
> each device step as DEFERRED, never as done.

**Goal:** a notification posted on a connected phone shows as an ordinary KDE notification under
the app's name and icon. It closes when it goes away on the phone or the session ends. A click
opens that app's Lantern window on that phone and fires the notification's own intent there. A
`notifications` setting (tray row "Show phone notifications") switches it off. Lantern grants and
revokes the companion's notification access over adb.

**Architecture:**
- **Companion.** A `NotificationListenerService` (`Notifs`) filters posts with the S8 predicate
  and caps their text. It gives each forwarded notification an opaque key and keeps the live
  `StatusBarNotification` per key. It forwards only after the helper's link-only `notif_sync`.
  A DUMP-only `Theme.NoDisplay` trampoline activity (`NotifOpen`) fires a notification's own
  `PendingIntent` on its own display, then cancels the notification.
- **Helper.** It relays `notif`/`notif_removed` to lanternd on stream 0, and turns the
  companion's `notif_ready` into `notif_state`. It sends `notif_sync` from the session-up hook
  (only when `hello.notifications` is not false). On lanternd's `notif_open{key, win}` it starts
  the trampoline on that window's display.
- **lanternd.** The hub validates each `notif`, applies the focus rule (a new host-only `blur`
  message tells it when a window loses focus) and tags it with the session it came from. A
  notifications task on its own bus connection rate-limits it, shows it (`desktop-entry`,
  `x-kde-origin-name`), closes and forgets it, and follows `NotificationClosed` and
  `ActivationToken`. A click comes back to the run loop: the hub focuses the window (or has
  `lantern open` start it with the activation token), waits for `opened` and sends `notif_open`
  only to the same session.
- **Access.** Each session start grants or revokes access next to the companion install
  (`cmd notification allow_listener|disallow_listener`, read-back retry, bounded). The result is
  recorded as `notif_access` in the device record. undo-setup and the tray's Remove take access
  back.

**Tech Stack:** Rust (tokio, zbus 5, existing crates only), Java helper and companion
(host-JVM tests, no Gradle), Python 3 (`tools/device_test.py`, `unittest` self-tests).

**Spec:** `docs/superpowers/specs/2026-11-18-lantern-notifications-design.md` (goals N1–N6,
non-goals, anti-goals, "Who can call what" and "Spike S8 findings" are binding). Also read the
main spec `docs/superpowers/specs/2026-11-07-lantern-design.md` §4 and §8.5, `docs/protocol.md`
and `docs/spikes/RESULTS.md` §S8.

**Out of scope:** dismissing on the PC clearing the phone (decision 3), reply fields, action
buttons, images, per-app mute, history, notifications of a phone that is not connected, the
`dumpsys` fallback, audio, gamepads, drag and drop, a settings window.

**Known minor issues folded in** (HANDOFF "Known minor issues"):
- R10(2): the connect prompt keeps its `shown` entry when the user dismisses a notice
  (Task 5, `connect.rs`: the new `NotificationClosed` subscription).
- "A tray toggle reads then sets outside the settings lock, so two quick clicks can lose a flip"
  (Task 4, `SettingsHandle::toggle`).
- "On focus loss, keys are released in press order instead of reverse order" (Task 6,
  `window/input.rs`, the same handler gains `blur`).

## Decisions made in this plan (Sahaj may override)

1. **The grant is journaled first.** lanternd writes `notif_access:true` under the record lock
   *before* it runs `allow_listener`, and clears it if the command fails. A crash between the two
   leaves `true`, and the next Remove then disallows (harmless). The design said "once the
   command succeeded". The skill's rule "record before you change the phone" wins.
2. **Remove disallows when the record says so *or* the phone's list holds Lantern's listener.**
   The listener is Lantern's own component, and it goes anyway.
3. **The setting decides, at every connection** (controller ruling R14, which replaces the
   earlier "a recorded grant is not re-granted" and R7/R13). Each connection reads the phone's
   listener list once. Setting on and not listed → grant; setting off and listed → revoke. The
   record `notif_access` no longer decides whether a grant is tried, so no crash, timeout or
   reinstall can leave access stuck off. Access he removes on the phone itself comes back at the
   next connection, with the notice of Decision 4 shown again; the tray row is the off switch.
4. **One-time notice:** every grant that turns `notif_access` false→true on a phone that was
   already set up shows "Lantern now shows your {name}'s notifications here". A first setup says
   it in the setup notice instead. There is no extra record key.
5. **Focus loss is a new host-only `blur`.** It goes window → lanternd only, and lanternd never
   forwards it. Today a window sends only `focus` on gain, so lanternd can't know focus left
   Lantern.
6. **Click flow:** if the window exists and is open, lanternd sends it `focus{activation_token}`
   directly and sends `notif_open` at once. Otherwise it runs `lantern open --phone S [--user N]
   -- pkg` with `XDG_ACTIVATION_TOKEN` in its environment and sends `notif_open` when that
   window's `opened` arrives, within 10 s. A failed open or the 10 s drop the click.
7. **Session identity:** the hub numbers each `session_up` (1, 2, … for the run). Every shown
   notification and every click carries that number, and `notif_open` goes out only while the
   phone's link has the same number.
8. **`NotificationClosed`:** reason 2 (dismissed) and 3 (closed by a call) forget the key. Reason
   1 (expired) and 4 (undefined) keep it, so a click from Plasma's history and a later phone
   removal still work. Keeping a dead id costs one bounded table entry.
9. **Rate limit:** per phone, package and user, a burst of 5, then 1 every 2 s (token bucket).
   It counts every non-silent `Notify`, new or replacing. A `silent` update skips the limiter but
   only replaces a tracked key; otherwise it is dropped. Each over-limit stretch ends with one
   log line giving the count.
10. **Opaque key** = the first 16 bytes of SHA-256(per-process random salt ‖ Android key) as 32
    lowercase hex. The salt makes a low-entropy tag unguessable from the key.
11. **Texts:** the summary is the title, or the app label when the title is blank. The body is
    the text escaped for markup. With a menu entry: `app_name` = the app label, icon `""`, hint
    `desktop-entry`. Without one: `app_name` = the phone name, icon `smartphone`. Always hint
    `x-kde-origin-name` = the phone name. One action: `default` labelled "Open".
12. **Test seam:** with `LANTERN_TEST_NOTIF_ANY_SENDER=1` in lanternd's environment, its
    notifications task accepts `ActionInvoked`/`ActivationToken` from any sender, so the suite
    can click with `busctl emit`. Unset, only the server that answered `Notify` counts.
13. **Test notification:** the companion's DUMP-only `TEST_NOTIFY` broadcast posts one on channel
    `lantern-test`. It works only while the test screen is enabled. The companion declares
    `POST_NOTIFICATIONS`; the suite grants it for its items and the run sheet's final restore
    puts it back (no item revokes it: a revoke kills the companion's process). The
    filter skips the companion's own notifications, except channel `lantern-test` while the test
    screen is enabled.
14. **`HelloOpts`** replaces the `keyboard`/`screen_off` bool pair in `start`,
    `start_with_companion` and `handshake`.
15. **Titles and texts get a redacting type**, `lantern_proto::NotifText` (as `SecretPin`). Its
    `Debug` prints only the byte count.

## Global Constraints

- Phones: Xiaomi 11T Pro `20e9318` (swipe, Android 17), Motorola edge 50 pro `ZD222LMDFV` (PIN,
  Android 16, work profile user 10). No root.
- **Protocol stays v1.** Only new message types and optional fields omitted when absent. Every
  existing golden file keeps its bytes (`git status --porcelain host/proto/golden` lists only the
  six new files, as `??`, and no modified one; `git diff` never shows untracked files). Each new
  message has its own golden vector, tested in Rust and Java.
- **Device steps are deferred** (see the standing instruction above). Device items follow the
  manual-item rules: print every step up front, never read stdin, wait on observed state up to
  `LANTERN_MANUAL_WAIT` (default 3600 s), fail at once on an observable operator mistake, and
  need no notification from any real app of his.
- **Privacy (anti-goal, every task that carries them):** notification titles and texts never
  appear in a log line, journal, logcat, error message, panic or assert message of the real
  suite, process argument or `Debug` output, on any side. Log key/pkg/user, sizes and counts
  only, as for `ime`/`clip`. Decode errors of frames that may carry them are logged by size
  (`Control::decode` already does this; Java: never `e.getMessage()` of a `Msg.str` on a notif
  field). Java: never concatenate a `Msg` into a log line or exception (`Msg.toString()` prints
  every field), and log exceptions on these paths by class name only. The helper's stdout lines
  reach lanternd's journal (`lantern::helper`, debug), so a helper log line is a journal line.
  Phone notifications go to D-Bus directly, never through `notify-send` (its summary and body are
  process arguments). Test fixtures use obviously synthetic text ("Synthetic title",
  "lantern-test-…").
- **Access changes go only through** `cmd notification allow_listener|disallow_listener
  dev.lantern.companion/.Notifs 0`. They are never written with `settings put`, are recorded in
  the device record under its flock, and never fail a session or delay it past 5 s.
- **Feature state never fails a session:** listener not connected, companion unavailable, the
  keyboard-less fallback session and `hello.notifications:false` each give `notif_state`
  (`unavailable` + msg) and nothing else.
- **The click acts only on its own phone and notification:** the serial and session number travel
  with it, they are re-checked where `notif_open` is sent, and nothing from the PC picks an
  intent, package or component.
- **Every D-Bus call keeps a 5 s timeout.** Phone notifications are shown only while the shared
  `connect::Health` is healthy.
- **Values (exact):**
  - Caps: `MAX_NOTIF_TITLE = 1024`, `MAX_NOTIF_TEXT = 4096` UTF-8 bytes; key 32 lowercase hex.
  - Tables: 256 keys per link (companion) and 256 per phone (lanternd), oldest dropped first.
  - Rate: burst 5, refill one per 2 s, per (serial, pkg, user).
  - Waits: click 10 s; activation token kept 30 s; access step 5 s overall, read-back every
    250 ms for up to 3 s.
  - Names: listener component `dev.lantern.companion/.Notifs` (in the setting:
    `dev.lantern.companion/dev.lantern.companion.Notifs`); trampoline
    `dev.lantern.companion/.NotifOpen` with string extra `key`.
  - Settings: key `notifications` (default true); tray row id 17 "Show phone notifications".
  - Record and status: device-record key `notif_access`; status field
    `phones[].notifications`.
  - Test hooks: test channel `lantern-test`; test broadcast
    `dev.lantern.companion.TEST_NOTIFY`; test seam env `LANTERN_TEST_NOTIF_ANY_SENDER`.
  - `notif_state` msgs: `notifications off in Lantern settings`, `companion unavailable`,
    `notification access not granted`. lanternd's notes: `notification access not granted:
    <first line>` and `notification access not confirmed`.
- **Host test isolation (binding, every task).** Every `lantern` process a test spawns past
  argument parsing gets the following, and spawned daemons stop through drop guards:
  - scratch `XDG_DATA_HOME`/`XDG_CONFIG_HOME`/`XDG_STATE_HOME`/`XDG_CACHE_HOME`;
  - `DBUS_SESSION_BUS_ADDRESS` = a dead socket;
  - `LANTERN_ADB` = the stub or a missing scratch path;
  - stubbed `kbuildsycoca6`/`notify-send`/`kdialog` first on PATH, each writing a marker the test
    asserts.

  Notification tests run on a private `dbus-daemon` (no service dirs, `tests/common::Bus`) with
  the fake `org.freedesktop.Notifications`. No test shows anything on the real desktop or touches
  the real session bus. In-process tests never call `Dirs::from_env()`/`companion::state_dir()`.
  Keep `TMPDIR` short (`~/.hermes/cache/scratch/p6`). Python self-tests never call `adb`,
  `systemctl`, `busctl` or `journalctl`.
- **Log assertions** use one global test subscriber with a thread-local buffer
  (`crate::test_log`, Task 5, moved from `adb_locate_tests.rs`; integration binaries use
  `tests/common::capture`) and `current_thread` runtimes. Prove any new capture test with 200
  filtered runs.
- **Fingerprint check (every implementer, every fix round),** real environment (`unset
  XDG_DATA_HOME XDG_CONFIG_HOME XDG_CACHE_HOME XDG_STATE_HOME`), before and after a full `cargo
  test --workspace --offline`:
  ```sh
  find ~/.local/share/applications ~/.local/share/lantern ~/.local/share/desktop-directories \
       ~/.config/menus ~/.config/lantern ~/.local/state/lantern -printf '%p %T@ %s\n' 2>/dev/null | sort > fp
  ls ~/.cache | grep ksycoca6 >> fp
  ```
  The two files must be identical. These must all be empty: `ps -eo pid,args | grep
  target/debug/lantern`, `systemctl --user show-environment | grep LANTERN`, `ps -eo args | grep
  '[d]bus-daemon --nofork'`. `adb devices` must be identical before and after.

## Review Focus

1. **A burst** (a busy group chat, a reconnect, many keys within a second): at most 5 popups per
   app, then one per 2 s. lanternd's run loop never waits on the notification server. Pinned by
   Task 5 `burst_of_twenty_shows_five_then_one_per_refill` and Task 6
   `full_notif_channel_never_blocks_the_hub`.
2. **Hostile or odd text** (`<b>`, `&`, newlines, RTL, emoji, 5 KiB, a title that looks like a
   log key): it shows literally, the body is escaped, it is cut on a character boundary, and it
   is never logged. Pinned by Task 2 `cutKeepsWholeCharacters`, Task 5
   `shows_title_and_escaped_body_with_hints` and `titles_never_logged`, and Task 6
   `invalid_notif_dropped_session_lives`.
3. **The phone goes away while a click waits for its window** (unplug, helper restart, Disconnect
   within the 10 s): nothing fires on a later session. Pinned by Task 6
   `click_waiting_for_window_dropped_when_session_replaced` and
   `click_for_a_replaced_session_does_nothing`.
4. **Two phones with the same app** (both have WhatsApp; keys could even collide): each phone has
   its own table, and a click goes only to its own phone's window. Pinned by Task 6
   `two_phones_same_app_click_goes_to_its_phone` and Task 5
   `session_end_closes_only_that_phone`.
5. **Plasma expiring a popup into its history, or him dismissing it,** then the phone removing
   it: the right id is closed once, and a dismissed key is forgotten. Pinned by Task 5
   `dismissed_forgets_expired_keeps`, plus the acceptance observation in item 42.

---

## File Structure

```
host/proto/src/lib.rs, host/proto/tests/golden.rs, host/proto/golden/*.bin (6 new)   T1
android/helper/src/dev/lantern/helper/{Msg,Proto}.java, test/.../ProtoTest.java      T1
android/companion/src/dev/lantern/companion/LinkClient.java (LINK_ONLY alias)        T1
android/companion/AndroidManifest.xml                                                T2
android/companion/src/dev/lantern/companion/{Notifs,NotifRules,NotifTable,NotifGate,NotifOpen}.java  T2 NEW
android/companion/src/dev/lantern/companion/{Link,LinkClient,LinkReceiver,TestActivity}.java         T2
android/companion/test/dev/lantern/companion/{NotifRulesTest,NotifTableTest,NotifGateTest}.java      T2 NEW
android/helper/src/dev/lantern/helper/{Router,CompanionLink,Main}.java                T3
android/helper/src/dev/lantern/helper/{NotifRelay,DeviceTrampoline}.java              T3 NEW
host/lantern/src/{settings.rs,tray/menu.rs,tray/mod.rs,undo.rs}                       T4
host/lantern/src/daemon/{session.rs,companion.rs,mod.rs,ipc.rs (stub)}                T4
host/lantern/tests/{fake_adb.rs,fake_helper.rs,ipc.rs,tray.rs}                        T4
host/lantern/src/{notices.rs,connect.rs,unlock.rs,lib.rs,test_log.rs,adb_locate_tests.rs} T5
host/lantern/src/notifs/{mod.rs,table.rs}                                             T5 NEW
host/lantern/tests/{common/mod.rs,connect.rs,unlock.rs,notifs.rs}                     T5
host/lantern/src/daemon/{ipc.rs,ipc_notif_tests.rs,mod.rs,control.rs,catalog.rs}      T6
host/lantern/src/tray/{menu.rs,mod.rs}, tests/{tray.rs,unlock.rs} (`PhoneView {`)     T6
host/lantern/src/window/{mod.rs,input.rs}                                             T6
tools/device_test.py, tools/test_device_test.py                                       T4, T6, T7
README.md, docs/protocol.md, docs/HANDOFF.md                                          T1 (protocol), T7
```

Test commands:
- Host: `cd host && export PATH="$HOME/.cargo/bin:$PATH" && cargo test --workspace --offline`
- Lint: `cargo clippy --workspace --offline --all-targets -- -D warnings` and `cargo fmt --check`
- Helper and companion (a fresh worktree needs both builds before `cargo test`):
  `source ~/.local/opt/pd-toolchain/env.sh && python3 tools/build.py all`
- Goldens: `LANTERN_WRITE_GOLDEN=1 cargo test -p lantern-proto --test golden`, then `git status
  host/proto/golden` must show only the new files
- Suite self-tests: `TMPDIR=$(mktemp -d) python3 -m unittest tools/test_device_test.py -v`
- Suite syntax: `python3 -m py_compile tools/device_test.py && python3 tools/device_test.py --help`
- Install and device run: Task 7 only.

Commits: one per task, with the message given in the task. Use the repo identity
`git -c user.name='Sahaj Jain' -c user.email='jainsahaj@gmail.com' commit`.

---

### Task 1: Protocol v1 additions for notifications

**Files:**
- Modify: `host/proto/src/lib.rs`, `host/proto/tests/golden.rs`
- Create: `host/proto/golden/control_notif.bin`, `control_notif_removed.bin`,
  `control_notif_open.bin`, `control_notif_state.bin`, `control_hello_notifications_off.bin`,
  `control_blur.bin`
- Modify: every `Control::Hello {` literal or pattern and every `PhoneReport {` literal under
  `host/` (find them with `grep -rn 'Control::Hello {\|PhoneReport {' host`)
- Modify: `android/helper/src/dev/lantern/helper/Msg.java`, `Proto.java`,
  `android/helper/test/dev/lantern/helper/ProtoTest.java`,
  `android/companion/src/dev/lantern/companion/LinkClient.java` (its `LINK_ONLY` and
  `LINK_TYPES` become aliases: `static final Set<String> LINK_ONLY = Msg.LINK_ONLY`, `LINK_TYPES =
  Msg.LINK_TYPES`; `Link.java` keeps using `LinkClient.LINK_TYPES`)
- Modify: `docs/protocol.md` (control table rows, a "Notifications" section, link table rows)

**Interfaces (Produces):**
- `lantern_proto`:
  ```rust
  pub const MAX_NOTIF_TITLE: usize = 1 << 10;
  pub const MAX_NOTIF_TEXT: usize = 1 << 12;
  pub const NOTIF_KEY_LEN: usize = 32;
  /// Exactly NOTIF_KEY_LEN chars of [0-9a-f].
  pub fn valid_notif_key(key: &str) -> bool;
  /// A notification title or text: the bare string on the wire; Debug prints `NotifText(<n> bytes)`.
  #[derive(Clone, PartialEq, Eq, Serialize, Deserialize)] #[serde(transparent)]
  pub struct NotifText(String);
  impl NotifText { pub fn new(s: String) -> Self; pub fn expose(&self) -> &str;
                   pub fn len(&self) -> usize; pub fn is_empty(&self) -> bool; }
  #[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
  pub struct NotifStatus { pub state: CompanionState,
      #[serde(default, skip_serializing_if = "Option::is_none")] pub msg: Option<String> }
  ```
- `Control` gains, in this field order (serde order = wire order):
  - `Hello { …, #[serde(default = "yes", skip_serializing_if = "is_true")] notifications: bool }`,
    after `screen_off`.
  - `Notif { key: String, pkg: String, user: u32, title: NotifText, text: NotifText, when: u64,
    #[serde(default, skip_serializing_if = "is_false")] silent: bool }`: helper → daemon, stream
    0. `when` is in ms since the epoch.
  - `NotifRemoved { key: String }`: helper → daemon, stream 0.
  - `NotifOpen { key: String, win: u32 }`: daemon → helper, stream 0.
  - `NotifState { state: CompanionState, #[serde(default, skip_serializing_if =
    "Option::is_none")] msg: Option<String> }`: helper → daemon, stream 0.
  - `Blur`: host-only, window → daemon on the window's stream. lanternd never forwards it.
- `PhoneReport` gains `#[serde(default, skip_serializing_if = "Option::is_none")] pub
  notifications: Option<NotifStatus>` (last field).
- Until Task 4 threads the setting, `session::handshake` sends `notifications: true`.
- Java `Msg`:
  - `TYPES` gains `"notif", "notif_removed", "notif_open", "notif_state"` (never `"blur"`).
  - `public static final Set<String> LINK_ONLY` = `ime_prev`, `sync`, `notif_sync`,
    `notif_ready`.
  - `public static final Set<String> LINK_TYPES` = `TYPES` ∪ `LINK_ONLY`.
- Java `Proto` (all `public`: the companion, in another package, uses them):
  `public static final int MAX_NOTIF_TITLE = 1 << 10`, `MAX_NOTIF_TEXT = 1 << 12`,
  `NOTIF_KEY_LEN = 32`, `public static boolean validNotifKey(String k)` (null → false).
- Golden values (stream 0 unless noted; `K` = `0123456789abcdef0123456789abcdef`):
  - `control_notif`:
    `{"t":"notif","key":K,"pkg":"com.example.chat","user":0,"title":"Synthetic title","text":"Synthetic text ✓ <b>&","when":1794960000000}`
    (raw UTF-8).
  - `control_notif_removed`: `{"t":"notif_removed","key":K}`.
  - `control_notif_open`: `{"t":"notif_open","key":K,"win":3}`.
  - `control_notif_state`:
    `{"t":"notif_state","state":"unavailable","msg":"notification access not granted"}`.
  - `control_hello_notifications_off`: `Hello { version: 1, token: "t", keyboard: true,
    screen_off: true, notifications: false }` =
    `{"t":"hello","version":1,"token":"t","notifications":false}`.
  - `control_blur`, stream 1: `{"t":"blur"}`.

- [ ] **Step 1: Failing tests**
  - Rust `host/proto/src/lib.rs` tests:
    - `notif_text_debug_is_redacted`: `format!("{:?}", Control::Notif{.. title "Synthetic
      title" ..})` contains neither "Synthetic title" nor the text, and contains `15 bytes`.
    - `notif_silent_omitted_when_false`: the encoding has no `silent`; with `true` it ends
      `,"silent":true}`.
    - `hello_notifications_omitted_when_true`: an all-true `Hello` gives the v1 bytes
      `{"t":"hello","version":1,"token":"t"}`; decoding those gives `notifications: true`.
    - `valid_notif_key_accepts_32_lower_hex_only`: K is true; 31 or 33 chars, uppercase, `g`
      and the empty string are false.
    - `phone_report_without_notifications_is_unchanged`: a report with `notifications: None`
      serializes without the key.
    - `blur_is_its_own_type`: `Control::Blur.encode()` is `{"t":"blur"}`.
  - `host/proto/tests/golden.rs`: the six vectors above added to `vectors()` and documented in
    the header block. `golden_files_decode` covers them.
  - Java `ProtoTest`, each registered in `main()`'s case table:
    - `goldenNotifMatchesRust` checks fields, the raw UTF-8 text and re-encoded frame bytes.
    - `goldenNotifRemovedMatchesRust`, `goldenNotifOpenMatchesRust` and
      `goldenNotifStateMatchesRust` do the same.
    - `goldenHelloNotificationsOff` checks that `notifications` is `Boolean.FALSE`.
    - `goldenBlurIsHostOnly`: it decodes with `Control.codec(Set.of("blur"))`-equivalent
      `TestCodec`, and `!Msg.TYPES.contains("blur")`.
    - `validNotifKeyMatchesRust`: the same cases as the Rust test.
    - `linkTypesAddLinkOnly`: `LINK_TYPES` contains `notif_sync` and `notif_ready`, and `TYPES`
      contains neither.
- [ ] **Step 2:** Run `cargo test -p lantern-proto` and the helper build. Expected: FAIL (missing
  names, missing goldens).
- [ ] **Step 3:** Implement. Write the goldens with `LANTERN_WRITE_GOLDEN=1`. Fix every `Hello` and
  `PhoneReport` literal/pattern the compiler finds (`notifications: true` / `None`, or `..` in
  patterns). protocol.md:
  - control rows for the five new types and `hello.notifications`;
  - a "Notifications" section (stream-0 rules, caps, key format, `blur` host-only, decode errors
    by size, never logged);
  - link rows for `notif_sync`, `notif`, `notif_removed`, `notif_ready{ok: bool, msg?}`;
  - "Plan 6 adds …" in the additions paragraph.
- [ ] **Step 4:** Run the host tests, clippy, fmt and `python3 tools/build.py all`. Expected:
  PASS. `git status --porcelain host/proto/golden` lists only the six new files (`??`), and the
  fingerprint check is clean.
- [ ] **Step 5:** Commit with `feat(proto): notif, notif_removed, notif_open, notif_state, hello.notifications and the host-only blur (v1, additive)`.

Reviewer risks: every existing golden keeps its bytes. `NotifText`'s `Debug` really hides the text
(also inside `Control`'s derived `Debug`). `blur` is not in the helper's `Msg.TYPES`.

### Task 2: Companion: listener, filter, keys, trampoline, test hook

**Files:**
- Modify: `android/companion/AndroidManifest.xml`
- Create: `android/companion/src/dev/lantern/companion/Notifs.java`, `NotifRules.java`,
  `NotifTable.java`, `NotifGate.java`, `NotifOpen.java`
- Modify: `Link.java` (handler `notifSync`, gate link up/down), `LinkClient.java` (`notif_sync`
  dispatch), `LinkReceiver.java` (`TEST_NOTIFY`), `TestActivity.java` (intent log)
- Test: create `android/companion/test/dev/lantern/companion/NotifRulesTest.java`,
  `NotifTableTest.java`, `NotifGateTest.java`; modify `LinkClientTest.java`

**Interfaces:**
- Consumes: `Msg.LINK_ONLY`/`LINK_TYPES` and `Proto.MAX_NOTIF_*`/`validNotifKey` (Task 1).
- Produces:
  - Manifest:
    - `<uses-permission android:name="android.permission.POST_NOTIFICATIONS"/>` (the suite
      grants it only during items; nothing else posts). Update the header comment.
    - `<service android:name=".Notifs" android:exported="true"
      android:permission="android.permission.BIND_NOTIFICATION_LISTENER_SERVICE">` with action
      `android.service.notification.NotificationListenerService`.
    - `<activity android:name=".NotifOpen" android:exported="true"
      android:permission="android.permission.DUMP" android:theme="@android:style/Theme.NoDisplay"
      android:excludeFromRecents="true" android:noHistory="true" android:taskAffinity=""
      android:resizeableActivity="true"/>`.
    - `LinkReceiver` gains action `dev.lantern.companion.TEST_NOTIFY`.
  - `NotifRules` (pure, host-tested):
    - `static final class Facts { boolean ongoing, groupSummary, localOnly; int progressMax;
      boolean progressIndeterminate; int importance; boolean suspended, matchesFilter; int user;
      String pkg, channel; }` (`importance` is `IMPORTANCE_UNSPECIFIED = -1000` when the ranking
      has none; `localOnly` = `FLAG_LOCAL_ONLY`, which the design's filter lists).
    - `static boolean skip(Facts f, boolean testScreenEnabled)`. True when any of these holds:
      - the S8 predicate: ongoing ‖ groupSummary ‖ progressMax > 0 ‖ progressIndeterminate ‖
        (importance != -1000 && importance < 3) ‖ suspended ‖ !matchesFilter;
      - `localOnly` (design, "Filter");
      - `user < 0`;
      - `pkg` is `dev.lantern.companion` and it isn't (`testScreenEnabled` &&
        `"lantern-test".equals(channel)`).
    - `static String cut(String s, int maxBytes)`: null → `""`; the longest prefix whose UTF-8 is
      ≤ maxBytes that never splits a code point.
    - `static String opaqueKey(byte[] salt, String androidKey)` (Decision 10).
    - `static Msg notif(String key, String pkg, int user, String title, String text, long when,
      boolean silent)`: title/text cut to the caps, `when` clamped ≥ 0, `silent` put only when
      true.
    - Constants `TEST_CHANNEL = "lantern-test"` and `NOT_GRANTED = "notification access not
      granted"`.
  - `NotifTable<T>`:
    - `NotifTable(int cap)` and `CAP = 256`;
    - `put(String key, T v)`: replacing keeps one entry and makes it newest; past `cap` the
      oldest is dropped;
    - `T get(String)`, `T remove(String)`, `boolean contains(String)`, `void clear()`, `int
      size()`.
  - `NotifGate`: `void linkUp(Object link)` (unsynced), `void synced(Object link)` (only the
    current link), `void linkDown(Object link)` (only the current link), `boolean allowed()`.
  - `LinkClient.Handler.notifSync()`, called for `notif_sync`.
  - `Notifs extends NotificationListenerService`:
    - static `GATE`, static `TABLE` (`NotifTable<StatusBarNotification>`), and a salt from
      `SecureRandom` per process;
    - one sender thread `lantern-notif` with a queue of 64 (newest dropped, one log per
      dropping stretch) for all link writes.
    - `onListenerConnected`: connected = true; when the gate allows, it sends
      `notif_ready{ok:true}`. `onListenerDisconnected`: connected = false.
    - `onNotificationPosted(sbn, rankingMap)`: builds `Facts` from `sbn` and its `Ranking` (user
      = `sbn.getUser().hashCode()`).
      - Gate closed: nothing.
      - Skip: if the key is tracked, it is removed and `notif_removed` sent; else nothing.
      - Else it tracks the key and sends `notif`. Title = `EXTRA_TITLE`; text = `EXTRA_TEXT`,
        else `EXTRA_BIG_TEXT`. `silent` = the key was already tracked && `FLAG_ONLY_ALERT_ONCE`.
    - `onNotificationRemoved(sbn)`: tracked → removed and `notif_removed{key}`.
    - `static void syncRequested(Object link)` (from `Link`'s handler):
      - `GATE.synced(link)` and `TABLE.clear()`;
      - sends `notif_ready{ok: connected}`, plus `msg: NOT_GRANTED` when it isn't connected.
    - `static StatusBarNotification lookup(String key)`.
    - `static void cancel(String key)`: `cancelNotification(sbn.getKey())` on the live
      instance, then the entry is removed and `notif_removed` sent.
    - Logs only counts, pkg and user; an exception in these callbacks is caught and logged by
      class name only.
  - `Link.run`: `Notifs.GATE.linkUp(this)` after the handshake, `Notifs.GATE.linkDown(this)` in
    `finally`; `Notifs.TABLE.clear()` on each new link. Its handler's `notifSync()` calls
    `Notifs.syncRequested(this)`.
  - `NotifOpen extends Activity`, `onCreate`, always `finish()`:
    - it refuses unless `LinkClient.callerAllowed(getLaunchedFromUid())` and the gate allows.
      Log `notif_open refused: caller uid <n>` / `…: no synced link`.
    - `key` extra unknown → log `notif_open: unknown key`.
    - Else it sends the notification's `contentIntent` (if any) with
      `ActivityOptions.makeBasic().setLaunchDisplayId(getDisplay().getDisplayId())
      .setPendingIntentBackgroundActivityStartMode(MODE_BACKGROUND_ACTIVITY_START_ALLOWED)`,
      then calls `Notifs.cancel(key)`.
    - A `PendingIntent.CanceledException` is logged by class and still cancels.
  - `LinkReceiver` `TEST_NOTIFY`, extras `op`=`post|cancel` and `id` (decimal ≤ 6 digits),
    plus for post `title`, `text` and `marker`:
    - result 2 (logged, nothing posted) when the test screen is not enabled or an extra is
      malformed;
    - post: channel `lantern-test` (created `IMPORTANCE_DEFAULT`, name "Lantern test"), tag
      `lantern-test`, icon `android.R.drawable.stat_notify_chat`, auto-cancel. Its
      `contentIntent` is `PendingIntent.getActivity(ctx, id, Intent(TestActivity)` with extra
      `notif=marker` and flags `NEW_TASK|CLEAR_TOP|SINGLE_TOP`, `FLAG_IMMUTABLE|FLAG_UPDATE_CURRENT)`;
    - cancel: cancels tag/id;
    - result 1; logs `test notification <op> id=<id>`.
  - `TestActivity`: in `onCreate` and `onNewIntent`, when extra `notif` is present, it logs (tag
    `LanternTest`) exactly `notif=<marker> display=<displayId>`. Layout and focus are unchanged.

- [ ] **Step 1: Failing tests**
  - `NotifRulesTest`:
    - `skipMatchesSpikeS8`, one case per S8 class:
      - forwarded: chat (importance 3), otp, no-intent, unspecified importance;
      - skipped: progress (max 100), indeterminate, ongoing, silent (importance 2), group
        summary, suspended, DND-filtered, local-only, user -1;
      - the companion's own: skipped; channel `lantern-test` forwarded only with
        `testScreenEnabled`.
    - `cutKeepsWholeCharacters`: `"a"` + 600×`"✓"` at 1024 gives ≤ 1024 bytes that decode
      cleanly; a surrogate-pair emoji at the edge is not split; null gives `""`; a short string
      is unchanged.
    - `opaqueKeyIsStableHexPerSalt`: 32 lowercase hex; the same salt and key give the same
      value; another salt gives another; it doesn't contain the pkg or tag.
    - `notifMsgCapsAndOmitsSilent`: a 2000-byte title gives 1024; `silent` false is absent and
      true is `Boolean.TRUE`; `when` -5 gives 0.
  - `NotifTableTest`: `evictsOldestPastCap` (cap 3), `replaceKeepsOneEntryAndIsNewest`,
    `removeForgets`.
  - `NotifGateTest`: `dropsUntilSyncedForThisLink`, `newLinkNeedsItsOwnSync`,
    `oldLinkDownDoesNotCloseTheNewOne`.
  - `LinkClientTest`: `notifSyncReachesTheHandler`; `linkOnlyIsMsgLinkOnly`.
- [ ] **Step 2:** Run `python3 tools/build.py companion`. Expected: FAIL.
- [ ] **Step 3:** Implement. Keep every Android type out of the pure classes: the tests run without
  `android.jar`.
- [ ] **Step 4:** Run `python3 tools/build.py all` and the host tests. Expected: PASS (every
  `*Test: N passed`).
- [ ] **Step 5: Device check** (DEFERRED, Task 6 items 40–42 and Task 7).
- [ ] **Step 6:** Commit with `feat(companion): notification listener with the S8 filter, opaque keys and a DUMP-only trampoline; TEST_NOTIFY hook`.

Reviewer risks: privacy (no title/text in logcat, including exceptions). Who can call what: the
listener is bound only by the system, `NotifOpen` is DUMP plus a caller-uid check, and
`TEST_NOTIFY` is DUMP and works only with the test screen enabled. Nothing leaves the companion
except on a synced link. The filter matches S8 exactly.

### Task 3: Helper: relay, `hello.notifications`, `notif_open` → trampoline

**Files:**
- Modify: `android/helper/src/dev/lantern/helper/Router.java`, `CompanionLink.java`, `Main.java`
  (wiring)
- Create: `android/helper/src/dev/lantern/helper/NotifRelay.java` (pure),
  `DeviceTrampoline.java` (device only)
- Test: `RouterTest.java`, `CompanionLinkTest.java`; create `NotifRelayTest.java`

**Interfaces:**
- Consumes: Task 1 names. The companion's link messages (Task 2): `notif`, `notif_removed`,
  `notif_ready{ok, msg?}` in; `notif_sync` out. The trampoline is
  `dev.lantern.companion/.NotifOpen` with extra `key`.
- Produces:
  - `Router`:
    - `public boolean notificationsWanted()`: the hello's `notifications` (absent = true). It is
      read before the session starter, and a non-boolean is
      `ProtocolError("hello.notifications: want boolean, got " + v)` (same shape as `keyboard`).
    - Stream 0 `notif_open`:
      - `key` must pass `Proto.validNotifKey`, else `ProtocolError("bad notif_open")` (never
        the value). `win` is `range(m, "win", 1, Integer.MAX_VALUE)`.
      - An unknown or closing window logs `router: notif_open for unknown or closing win=<n>,
        ignored`.
      - Else it calls `extras.notifOpen(displayId, key)` and logs `router: notif_open win=<n>
        display=<d>`; a throw is logged by class.
    - `notif_open` on a window stream stays a protocol error.
  - `Router.Extras.notifOpen(int display, String key)`: default no-op.
  - `CompanionLink`:
    - `RELAYED` += `notif`, `notif_removed`.
    - `relayable` rebuilds `notif` with exactly `key, pkg, user, title, text, when, [silent]`
      and drops it (log `companion: malformed notif dropped: <field>`, never a value or
      `getMessage()`) when:
      - the key is invalid;
      - `pkg` is empty, over 255 chars or outside `[A-Za-z0-9_.]`;
      - `user` is outside `0..Integer.MAX_VALUE`;
      - the title or text is over its cap (`Router.utf8Length`);
      - `when < 0`.
    - `notif_removed` is rebuilt with a valid key only.
    - `notif_ready{ok, msg?}` is never relayed as is: it becomes `NotifRelay.state(ok, msg)` to
      lanternd.
    - `public void startNotifs()` sends `notif_sync` to the linked companion now. Every later
      link gets it right after its greeting (order: hello reply, `ime_prev`, `sync`,
      `notif_sync`).
  - `NotifRelay` (pure):
    - `static final String OFF = "notifications off in Lantern settings"`, `NO_COMPANION =
      "companion unavailable"`.
    - `static Msg sessionUpState(boolean wanted, boolean linked)`: null when wanted && linked
      (the companion's `notif_ready` decides); `notif_state{unavailable, OFF}` when not wanted;
      `{unavailable, NO_COMPANION}` when wanted && !linked.
    - `static Msg state(boolean ok, String msg)`: `notif_state{ready}`, or `{unavailable,
      msg or "notification access not granted"}`.
    - `static final class Trampoline { final String pkg, cls, extra, key; final int display,
      flags; }`.
    - `static Trampoline trampoline(int display, String key)`: pkg `dev.lantern.companion`, cls
      `dev.lantern.companion.NotifOpen`, extra `key`, flags `0x10000000` (NEW_TASK only).
      `IllegalArgumentException` for display ≤ 0 or an invalid key.
  - `DeviceTrampoline.start(NotifRelay.Trampoline t)`: `IActivityManager.startActivityAsUser`
    as user 0. It is reflected like `AppDisplay.launch` (DIRECT route), with
    `ActivityOptions.makeBasic().setLaunchDisplayId(display).setShareIdentityEnabled(true)`
    (so `getLaunchedFromUid()` reads 2000). It logs `notif: trampoline display=<d>
    result=<r>`.
  - `Main`:
    - the helper's `CompanionLink` uses `Control.codec(Msg.LINK_TYPES)`;
    - `onSessionUp` sends `NotifRelay.sessionUpState(router.notificationsWanted(), linked[0])`
      when non-null, and calls `startNotifs()` when wanted and `companionRef[0] != null` (as it
      calls `startSync()`): a companion that links after the 3 s connect wait then still gets
      `notif_sync`, and its `notif_ready` replaces the `companion unavailable` state;
    - `Extras.notifOpen` runs `DeviceTrampoline.start` on a daemon thread `lantern-notif-open`
      (queue 4, discards when full), only while `notificationsWanted()` and the companion link
      is alive;
    - the keyboard-less fallback path is unchanged: notifications depend only on the link.

- [ ] **Step 1: Failing tests**
  - `RouterTest`:
    - `helloNotificationsParsed`: absent → true; `false` → false; `"no"` → a protocol error
      naming `hello.notifications`.
    - `notifOpenGoesToItsWindowsDisplay`: open win 32 (the test's `FakeHandle.displayId()` is
      `10 + win`, so display 42), then `notif_open{K, win:32}` on stream 0 →
      `extras.notifOpen(42, K)`.
    - `notifOpenForUnknownWindowIgnored`: no error frame, and a later `open` still works.
    - `notifOpenBadKeyIsProtocolErrorWithoutValue`: key `"ZZZ…"`, and the final error doesn't
      contain it.
    - `notifOpenOnWindowStreamIsProtocolError`.
  - `CompanionLinkTest`:
    - `notifRelayedRebuilt`: an extra field is dropped; `silent` is kept only when true.
    - `malformedNotifDroppedWithoutText`: an over-cap title, a bad key and a bad pkg are not
      relayed, and the captured log lines don't contain the synthetic title.
    - `notifReadyBecomesNotifState`: `{ok:true}` → `notif_state{ready}`; `{ok:false}` →
      unavailable with the companion's msg.
    - `startNotifsReachesALaterLink`, in the order hello, `ime_prev`, `sync`, `notif_sync`.
  - `NotifRelayTest`: `sessionUpStates` (the four combinations), `trampolineSpec` (the values
    above; display 0 and a bad key throw).
- [ ] **Step 2:** Run `python3 tools/build.py helper`. Expected: FAIL.
- [ ] **Step 3:** Implement.
- [ ] **Step 4:** Run `python3 tools/build.py all` and the host tests. Expected: PASS.
- [ ] **Step 5: Device check** (DEFERRED, Task 6 item 41).
- [ ] **Step 6:** Commit with `feat(helper): relay phone notifications, notif_state, hello.notifications, and start the trampoline for notif_open`.

Reviewer risks:
- Privacy: no title/text in a log or ProtocolError.
- Startup order: `notif_sync` goes only from the session-up hook, so nothing enters the pre-hello
  buffer.
- The trampoline starts only for a live window's display and only while the verified companion
  link is up.
- The fallback session and `notifications:false` never fail the session.

### Task 4: lanternd: setting, tray row, `hello.notifications`, access grant and revoke

**Files:**
- Modify: `host/lantern/src/settings.rs`, `tray/menu.rs`, `tray/mod.rs`
- Modify: `host/lantern/src/daemon/session.rs` (`HelloOpts`), `daemon/mod.rs` (starter),
  `daemon/companion.rs` (record, access, notices), `daemon/ipc.rs` (the `set_access_note`
  stub), `host/lantern/src/undo.rs`
- Test: settings/menu/session/companion/undo unit tests; `tests/fake_adb.rs` (script, access and
  undo tests, `start`/`start_with_companion`/`prepare` calls), `tests/fake_helper.rs` and
  `tests/ipc.rs` (`start`/`handshake` calls), `tests/tray.rs` (label list). `Settings {` literals
  are in `settings.rs`, `tray/menu.rs` and `tests/ipc.rs`.
- Modify: `tools/device_test.py` (items 38, 39), `tools/test_device_test.py`

**Interfaces:**
- Consumes: `Control::Hello.notifications` (Task 1).
- Produces:
  - Settings:
    - `Settings.notifications: bool` (default true) and `Key::Notifications` (`"notifications"`,
      `Key::ALL` length 5);
    - a `HEADER` line in the existing `# key: …` style: `# notifications: show a connected
      phone's notifications here (true/false; off closes them at once; the phone stops sending
      them at the next connection).`
  - `SettingsHandle::toggle(&self, key: Key) -> Result<bool>`: one read-modify-write under the
    handle's lock (folded minor). It returns the new value, and the tray's `toggle` uses it for
    every row.
  - Tray:
    - `Action::ToggleNotifications`;
    - `Item::Check { id: 17, text: "Show phone notifications", on: settings.notifications,
      action: Action::ToggleNotifications }` right after row 5; the `toggle(shared,
      Key::Notifications)` arm in `tray/mod.rs`.
  - `session::HelloOpts`:
    - `#[derive(Debug, Clone, Copy, PartialEq, Eq)] pub struct HelloOpts { pub keyboard: bool,
      pub screen_off: bool, pub notifications: bool }`; `Default` is all true (the v1 hello);
    - `HelloOpts::from_settings(&Settings)`;
    - `start(adb, opts)`, `start_with_companion(adb, setup, opts)`, `handshake(stream, token,
      opts)`.
  - `pub notif_note: Option<String>` on `SessionConn` (`None` from `attach`), set with `pub fn
    with_notif_note(self, note: Option<String>) -> Self`.
    `start_with_companion` runs `prepare(adb, opts.notifications)`, then `start(adb, opts)`,
    and returns the session `.with_notif_note(prepared.notif_note)`.
  - `daemon::companion`:
    - Record and listener helpers:
      - `Record.notif_access: bool`; `pub fn set_notif_access(state_dir, serial, on: bool) ->
        Result<bool>` (through `update_record`).
      - `pub const LISTENER: &str = "dev.lantern.companion/.Notifs"` and `LISTENER_FULL =
        "dev.lantern.companion/dev.lantern.companion.Notifs"`.
      - `pub fn listener_listed(list: &str) -> bool`: `:`-split, trimmed, either form;
        `null`/empty → false.
    - `pub enum AccessStep { Grant, Adopt, Revoke, Forget, Unknown, Nothing }` and `pub fn
      access_step(wanted: bool, recorded: bool, companion: bool, listed: Option<bool>) ->
      AccessStep`, a pure table over the one tri-state read of the list (`None` = unreadable),
      Decision 3:

      | wanted | companion | listed | recorded | step |
      |---|---|---|---|---|
      | yes | no | any | any | `Nothing`, note `companion unavailable` |
      | yes | yes | `Some(false)` | any | `Grant` |
      | yes | yes | `Some(true)` | false | `Adopt`: write the record true, nothing on the phone |
      | yes | yes | `Some(true)` | true | `Nothing` |
      | yes | yes | `None` | any | `Unknown`: nothing changes, note `notification access not confirmed` |
      | no | any | `Some(true)` | any | `Revoke` |
      | no | any | `None` | true | `Revoke` (the command is idempotent) |
      | no | any | `Some(false)` | true | `Forget`: write the record false, nothing on the phone |
      | no | any | `Some(false)` or `None` | false | `Nothing` |

      The one-time notice (Decision 4) is shown after a confirmed `Grant` and after an `Adopt`,
      unless this same connection showed the setup notice.
    - `pub struct Prepared { pub install: Option<Install>, pub notif_note: Option<String> }`;
      `Setup::prepare(&self, adb, notifications: bool) -> Prepared` runs the access step after
      `ensure`/`record_setup`/`record_name`, within `ACCESS_LIMIT = 5 s`.
    - The list is read once with `settings --user 0 get secure enabled_notification_listeners`
      (the commands target user 0; the read must too).
    - Grant:
      1. `set_notif_access(true)`.
      2. Run `cmd notification allow_listener dev.lantern.companion/.Notifs 0`. Success = exit
         0 and empty output. On a definite failure (the command ran and reported one):
         `set_notif_access(false)`, note `notification access not granted: <first output line>`.
      3. Read back every 250 ms for up to 3 s. Listed → no note, and the notice (Decision 4);
         not listed → note `notification access not confirmed` (the record stays true; the next
         connection reads the phone again).
    - Revoke: run `disallow_listener`, read back until it is absent (same bound), then
      `set_notif_access(false)`. If the command fails or it isn't confirmed, the record stays
      true (retried next connection) and the failure is only logged.
    - Reads are tri-state: a failed `settings get` (adb error, non-zero exit) counts as neither
      listed nor absent; only a successful read moves the record.
    - The whole step timing out (5 s, also with a hung adb) gives the note `notification access
      not confirmed` and leaves the record as it stands; nothing is rolled back, because the next
      connection reads the phone again. With the setting on and no companion
      (`ensure` failed) it does Nothing, with note `companion unavailable` (`access_step`
      already gives Grant only with the companion; Revoke doesn't need it).
    - Notices:
      - `setup_body(serial, notifications: bool)`: when true, it adds `It can also show the
        phone's notifications here: switch that off with "Show phone notifications" in
        Lantern's tray menu.`
      - `pub fn notif_notice(name: &str) -> (String, String)` = (`Lantern now shows your
        {name}'s notifications here`, `Switch it off with "Show phone notifications" in
        Lantern's tray menu.`). The summary is plain; the body has no name. `name` is the
        record's name, else the serial; it is shown through `Setup`'s notifier.
  - `undo::run_steps`: a new step between `helper --forget` and `companion`:
    - When `read_record(..).notif_access` or `listener_listed(<current list>)`: disallow, then
      read back. Prints `notifications: access removed` or `notifications: FAILED: …` (a
      phone step: `phone_ok = false`).
    - Otherwise it prints `notifications: not granted`.
    - The final record update also writes `notif_access:false` after a confirmed removal. Update
      the module doc's step list.
  - `daemon::run`'s starter: `HelloOpts::from_settings(&session_settings.get())`. The run loop
    calls `hub.set_access_note(serial, session.notif_note.clone())` right after `session_up`.
    Hub's side is Task 6; until then add `pub fn set_access_note(&mut self, serial: &str, note:
    Option<String>)` to `Hub`, storing the note per serial and read by nothing yet.

- [ ] **Step 1: Failing tests**
  - `settings.rs`:
    - `notifications_defaults_on_and_roundtrips` (missing key → true; `false` written and read
      back; unknown keys kept);
    - `toggle_flips_under_the_lock`: two threads toggling the same key 50 times each end at
      the original value; each `toggle` returns the value now in the file.
  - `tray/menu.rs`: `tail()` and the id-order list include row 17 after 5, and `action(&ready,
    17) == Some(Action::ToggleNotifications)`. `tests/tray.rs`'s label list gains it.
  - `session.rs` `handshake_sends_notifications_only_when_off`: `notifications:false` gives
    `{"t":"hello","version":1,"token":"abc","notifications":false}`; `HelloOpts::default()`
    gives the v1 bytes.
  - `companion.rs` units:
    - `listener_listed_reads_both_forms`:
      `a/b.C:dev.lantern.companion/dev.lantern.companion.Notifs` → true; the short form → true;
      `null` → false; `dev.lantern.companion/.NotifsX` → false.
    - `access_step_table`: every row of the table above, all 24 input combinations.
    - `notif_access_roundtrips_keeping_keys`.
  - `tests/fake_adb.rs`. The script gains:
    - `cmd notification allow_listener|disallow_listener`: logs the call. `allow_fail` (file)
      prints `Error: synthetic failure` and exits 1. `allow_listener` copies the file named in
      `record_path` to `record_at_allow`. Each call updates `listeners`.
    - `settings get secure enabled_notification_listeners`: prints `listeners` (absent →
      `null`). `listener_lag` = how many reads still show the old list. The script's existing
      `settings)` arm answers every `settings` call with `device_name`, so split it on `$4`:
      `global` keeps the `device_name` answer, `secure` gets this one.

    Existing `prepare` callers (the `setup_*` tests in `tests/fake_adb.rs`, the unit tests in
    `companion.rs`) pass `notifications: false` with no recorded grant, so `access_step` is
    `Nothing`: their adb call logs and timings stay as they are.

    The tests:
    - `grant_is_recorded_before_the_command_and_confirmed`: `record_at_allow` has
      `"notif_access":true`; the record ends true; a phone with `companion:true` before gets
      exactly one `notif_notice` and a fresh setup gets none (its setup body mentions
      notifications).
    - `failed_grant_clears_the_flag_and_notes_why`: the session start is still Ok; the record
      is false; the note starts `notification access not granted: Error: synthetic failure`.
    - `unconfirmed_grant_keeps_the_flag`: `listener_lag` 100 → note `notification access not
      confirmed`, record true, `prepare` returns within 5.5 s.
    - `setting_off_revokes_at_the_next_connection`: record true, `notifications=false` →
      `disallow_listener` called, the record false once the read-back shows it absent.
    - `recorded_grant_is_not_repeated`: record true and wanted → no `cmd notification` call.
    - `no_companion_no_grant`.
    - `undo_removes_access_when_recorded_or_listed`: both cases print `notifications: access
      removed`, and the record ends `notif_access:false`.
    - `undo_without_access_says_not_granted`.
- [ ] **Step 2:** Run the host tests. Expected: FAIL.
- [ ] **Step 3:** Implement. Update every `Settings {`, `start(`, `start_with_companion(` and
  `handshake(` call site (`grep -rn` across `src` and `tests`).
- [ ] **Step 4:** Run the host tests, clippy and fmt. Expected: PASS; goldens untouched;
  fingerprint clean.
- [ ] **Step 5: Device items** (DEFERRED to Task 7):
  - **Item 38 `notification_access_granted`** (automatic, SERIAL):
    1. With SERIAL ready: `enabled_notification_listeners` lists the companion,
       `device_record()["notif_access"] is True`, and `phone_status()["notifications"]["state"]
       == "ready"` within 10 s.
    2. Save settings.toml. Set `notifications = false`. Run `lantern disconnect SERIAL`, wait
       `restored`, `lantern connect SERIAL`, `wait_ready`.
    3. The list no longer has the companion and equals the earlier list with exactly that entry
       removed: the other entries are byte-identical, in order (`without_listener`; compared
       with `same_list`, which treats an empty list and `null` as equal, as S8 found). The record
       is `notif_access: false`. Status `notifications` is `{"state":"unavailable","msg":
       "notifications off in Lantern settings"}`.
    4. Cleanup (each step guarded): restore settings.toml, reconnect, wait for the grant to be
       listed again.
    Run on the Motorola too (Task 7).
  - **Item 39 `remove_takes_access_back`** (automatic but EXPLICIT: in a new `EXPLICIT` set that
    the default selection in `main` skips, so it runs only when named in `--only`; it removes and
    re-sets up SERIAL):
    0. Guard, before any change: refuse (FAIL, nothing touched) unless `adb_state()` is `device`
       and lanternd serves SERIAL `ready`. Undo-setup with the phone absent would still remove
       SERIAL's menu entries and switch its record off.
    1. Record the list L1 (granted).
    2. `systemctl --user stop lanternd`, then `lantern undo-setup --serial SERIAL`. The output
       has `notifications: access removed` and `companion: uninstalled`, and the list equals
       `without_listener(L1)`.
    3. Start lanternd and `lantern connect SERIAL`. Wait ready (the companion is reinstalled,
       the catalogue resynced) and the list holds the companion again.
    Cleanup guarded: lanternd running, SERIAL connected.
  - `test_device_test.py`:
    - `test_without_listener` (removes only Lantern's entry in either form; keeps the order;
      `null` stays `null`) and `same_list` (`""` equals `null`);
    - `test_explicit_items_not_in_default_run` (39 is selected only by `--only`);
    - `test_item_39_refuses_without_the_phone` (the guard raises before any `systemctl`/`lantern`
      call, with `adb_state` patched to `offline`);
    - the docstring lists 38 and 39.
- [ ] **Step 6:** Commit with `feat: notifications setting and tray row, hello.notifications, notification access grant/revoke recorded per phone; undo-setup takes it back; SettingsHandle::toggle`.

Reviewer risks:
- Isolation (tests that spawn `lantern` or touch records/settings/notify-send).
- Access only through `cmd`, recorded before the change, under the record lock.
- The other apps' listeners are untouched.
- The session is never failed and never delayed past 5 s.
- The undo step reports a failure honestly.

### Task 5: Notification signals, the R10(2) fix, and the notifications task

**Files:**
- Modify: `host/lantern/src/notices.rs`, `connect.rs`, `unlock.rs` (signal API), `lib.rs`
  (`pub mod notifs;` for `tests/notifs.rs`, and `#[cfg(test)] pub(crate) mod test_log;`),
  `adb_locate_tests.rs` (its `capture` module goes; its tests use `crate::test_log`)
- Create: `host/lantern/src/test_log.rs` (moved from the `capture` module in
  `adb_locate_tests.rs`),
  `host/lantern/src/notifs/mod.rs`, `host/lantern/src/notifs/table.rs`
- Modify: `host/lantern/tests/common/mod.rs` (fake server: app name, hints, signals; a
  `capture` module), `tests/connect.rs`, `tests/unlock.rs`
- Create: `host/lantern/tests/notifs.rs`

**Interfaces:**
- Consumes: `NotifText`, `MAX_NOTIF_*` (Task 1); `Settings.notifications` (Task 4);
  `connect::Health`.
- Produces:
  - `notices`:
    ```rust
    pub const CLOSED_EXPIRED: u32 = 1; pub const CLOSED_DISMISSED: u32 = 2;
    pub const CLOSED_BY_CALL: u32 = 3; pub const CLOSED_UNDEFINED: u32 = 4;
    pub enum Signal { Action { id: u32, key: String }, Closed { id: u32, reason: u32 },
                      Token { id: u32, token: String } }
    pub struct Note<'a> { pub app_name: &'a str, pub replaces: u32, pub icon: &'a str,
        pub summary: &'a str, pub body: &'a str, pub actions: &'a [(&'a str, &'a str)],
        pub desktop_entry: Option<&'a str>, pub origin: Option<&'a str> }
    impl Notices {
        // stream: every signal of org.freedesktop.Notifications on its path (not only ActionInvoked)
        pub async fn new(conn: Connection) -> Result<(Notices, MessageStream)>;
        pub fn signal(&self, message: &zbus::Message) -> Option<Signal>; // member-checked, sender = last server unless any_sender
        pub fn action(&self, message: &zbus::Message) -> Option<(u32, String)>; // Signal::Action only
        pub fn set_any_sender(&mut self, on: bool);
        pub async fn show(&mut self, note: &Note<'_>) -> u32; // hints urgency 1, desktop-entry, x-kde-origin-name; timeout -1; logs id/replaces only
    }
    ```
    `notify()` (Lantern's own notices) is unchanged.
  - `connect::run`: `Signal::Closed { id, reason: CLOSED_DISMISSED }` for a shown notice removes
    its `shown` entry (its offered app is dropped). Other reasons keep it.
  - `notifs::table` (pure):
    ```rust
    pub const MAX_TRACKED: usize = 256; pub const BURST: u32 = 5;
    pub const REFILL: Duration = Duration::from_secs(2);
    #[derive(Debug, Clone, PartialEq, Eq)]
    pub struct Tracked { pub id: u32, pub pkg: String, pub user: u32, pub session: u64 }
    pub struct Table;  // per serial: key -> Tracked, insertion-ordered, MAX_TRACKED each
    impl Table { pub fn new() -> Self;
      pub fn get(&self, serial: &str, key: &str) -> Option<&Tracked>;
      pub fn insert(&mut self, serial: &str, key: &str, t: Tracked) -> Option<Tracked>; // the evicted oldest
      pub fn remove(&mut self, serial: &str, key: &str) -> Option<Tracked>;
      pub fn by_id(&self, id: u32) -> Option<(String, String, Tracked)>;           // (serial, key, entry)
      pub fn forget_id(&mut self, id: u32) -> bool;
      pub fn take_phone(&mut self, serial: &str) -> Vec<Tracked>;
      pub fn take_all(&mut self) -> Vec<Tracked>; }
    pub struct Limiter;
    impl Limiter { pub fn new(burst: u32, refill: Duration) -> Self;
      pub fn admit(&mut self, serial: &str, pkg: &str, user: u32, now: Instant) -> bool;
      pub fn take_dropped(&mut self, serial: &str, pkg: &str, user: u32) -> u32; }
    /// (summary, body): the title (else app_label when blank after trim), escape_markup(text).
    pub fn texts(title: &str, text: &str, app_label: &str) -> (String, String);
    ```
  - `notifs`:
    ```rust
    pub const ACTION: &str = "default"; pub const ACTION_LABEL: &str = "Open";
    pub const TOKEN_KEEP: Duration = Duration::from_secs(30);
    pub const ANY_SENDER_ENV: &str = "LANTERN_TEST_NOTIF_ANY_SENDER";
    pub struct Shown { pub serial: String, pub session: u64, pub key: String, pub pkg: String,
        pub user: u32, pub title: NotifText, pub text: NotifText, pub silent: bool,
        pub phone: String, pub app: String, pub desktop_entry: Option<String> }
    pub enum NotifEvent { Show(Box<Shown>), Removed { serial: String, key: String },
                          SessionEnded { serial: String } }
    #[derive(Debug, Clone, PartialEq, Eq)]
    pub struct NotifClick { pub serial: String, pub session: u64, pub key: String,
        pub pkg: String, pub user: u32, pub token: Option<String> }
    pub async fn run(conn: Connection, events: mpsc::Receiver<NotifEvent>,
        clicks: mpsc::Sender<NotifClick>, settings: watch::Receiver<Settings>,
        health: Health, any_sender: bool) -> Result<()>;
    /// Own session-bus connection (5 s to connect); None without a bus. any_sender from ANY_SENDER_ENV == "1".
    pub async fn spawn(events, clicks, settings, health) -> Option<JoinHandle<()>>;
    ```
    Behaviour of `run`:
    - **Health:** while `health` is unhealthy, `run` asks `server_answers` every 3 s (as
      `connect.rs` does) and sets it healthy on an answer.
    - **Show:**
      - Dropped (debug log, no text) when `!settings.notifications` or `!health.healthy()`.
      - `silent`: replaces a tracked key with no limiter; untracked → dropped.
      - Else `Limiter::admit`. On a drop it counts; when admits resume, one `info` line
        `phone notifications from <pkg> over the rate limit: <n> dropped`.
      - The `Note` follows Decision 11 (`replaces` = the tracked id or 0). Id 0 →
        `health.set(false)` and the key forgotten; else it is tracked (an evicted oldest entry
        is only forgotten).
      - Log `phone notification shown` with serial, pkg, user, id and replaces.
    - **Removed:** close and forget. **SessionEnded:** close every one of that serial's
      notifications concurrently (`join_all`). **The setting turning false:** the same for
      every phone.
    - **Events channel closed:** close everything concurrently, then return (lanternd's 3 s
      `close_prompts` bound).
    - **Signals:**
      - `Token` → remembered for `TOKEN_KEEP`.
      - `Action { id, "default" }` for a tracked id → `clicks.try_send(NotifClick { .., token:
        <remembered token for id> })`, logging `phone notification clicked` with serial, pkg,
        user and `token = <bool>`. The entry stays tracked.
      - `Closed` with reason 2 or 3 → `forget_id`; 1 or 4 → kept (Decision 8).

- [ ] **Step 1: Failing tests**
  - Fake server (`tests/common`):
    - `Call::Notify` gains `app_name: String` and `hints: BTreeMap<String, String>` (string
      hints only), and the hard `app_name == "Lantern"` assert moves into the Lantern-notice
      tests;
    - `emit_closed(conn, id, reason)` and `emit_token(conn, id, token)`;
    - `pub mod capture` (the same global-subscriber pattern).
  - `notifs/table.rs` units:
    - `limiter_burst_then_refill` (injected `Instant`s: 5 admitted, the 6th not; +2 s one
      more; `take_dropped` then returns 1 and resets to 0);
    - `limiter_is_per_phone_pkg_user`;
    - `table_evicts_oldest_past_256`;
    - `by_id_and_forget_id`;
    - `texts_blank_title_uses_app_label_and_escapes_body` (`"<b>&"` → `"&lt;b&gt;&amp;"`, the
      summary raw).
  - `tests/notifs.rs` (private bus):
    - `shows_title_and_escaped_body_with_hints`: app_name = app label, icon `""`,
      `desktop-entry`, `x-kde-origin-name`, actions `["default","Open"]`.
    - `no_menu_entry_shows_under_the_phone`: app_name = phone, icon `smartphone`, no
      `desktop-entry`.
    - `update_replaces_by_id`, `removed_closes`.
    - `session_end_closes_only_that_phone`.
    - `setting_off_closes_all_and_drops_new`: a `watch` flip.
    - `burst_of_twenty_shows_five_then_one_per_refill`: 20 new keys of one pkg at once →
      exactly 5 `Notify` within 1 s; 2.1 s later a 21st key → one more `Notify` (the dropped
      count of 15 is `limiter_burst_then_refill`'s `take_dropped` check, not a log capture).
    - `silent_update_replaces_tracked_and_drops_untracked`.
    - `dismissed_forgets_expired_keeps`: reason 2 then `Removed` → no `Close`; reason 1 then
      `Removed` → `Close(id)`.
    - `click_carries_serial_session_and_token`: `ActivationToken(id,"tok")` then
      `ActionInvoked(id,"default")` → a `NotifClick` with `Some("tok")`.
    - `click_without_token`, `click_on_an_unknown_id_does_nothing`.
    - `click_from_another_sender_ignored`, `any_sender_seam_accepts_it`.
    - `unhealthy_server_drops`.
    - `closes_everything_when_events_end`: 50 tracked, all `Close` calls within 3 s.
    - `titles_never_logged`: `current_thread`, `capture`. The synthetic title and text appear in
      no captured line, while `phone notification shown` does.
  - `tests/connect.rs`:
    - `dismissed_offer_drops_its_app`: offer shown, `NotificationClosed(id,2)`, then
      `PluggedIn` → the plain `plugged_notice`; its Connect → `Command::Connect { open: None }`.
    - `expired_offer_keeps_its_app`: reason 1 → `plugged_with_app_notice`.
    - `activation_token_is_not_an_action`: `ActivationToken(id,"connect")` sends no command.
  - `tests/unlock.rs`: the existing action tests still pass through `signal()`.
- [ ] **Step 2:** Run the host tests. Expected: FAIL.
- [ ] **Step 3:** Implement. Not wired into lanternd yet (Task 6).
- [ ] **Step 4:** Run the host tests, clippy and fmt. Then run `for i in $(seq 200); do cargo
  test --offline -p lantern --test notifs titles_never_logged -q || break; done`: 200/200.
  Fingerprint clean, and no `dbus-daemon --nofork` left.
- [ ] **Step 5:** Commit with `feat: phone notifications task (rate limit, replace, close, clicks with activation tokens); notices follow NotificationClosed; a dismissed connect offer drops its app (R10 2)`.

Reviewer risks:
- Isolation: private bus only; the fake server; nothing on the real desktop.
- Privacy: `show()` never logs summary or body.
- `ActivationToken`'s `(u32, String)` body must never read as an action.
- The sender filter, and the seam only behind the env var.
- Every call is bounded at 5 s; closes at exit fit the 3 s bound.

### Task 6: lanternd wiring: hub, focus and `blur`, clicks, status; device items

**Files:**
- Modify: `host/lantern/src/daemon/ipc.rs`, `daemon/mod.rs`, `daemon/control.rs`,
  `daemon/catalog.rs`, `window/mod.rs`, `window/input.rs`; every `PhoneView {` literal (`grep -rn
  'PhoneView {' src tests`: `control.rs`, `daemon/mod.rs`, `tray/menu.rs`, `tray/mod.rs`,
  `tests/tray.rs`, `tests/ipc.rs`, `tests/unlock.rs`) and the `Opener` closure in `tests/ipc.rs`
- Create: `host/lantern/src/daemon/ipc_notif_tests.rs` (`#[path]` module like
  `ipc_phones_tests.rs`)
- Test: `tests/ipc.rs` (run loop); `window/input.rs` units
- Modify: `tools/device_test.py` (items 40–42, `NotifyMonitor` privacy, `NotifyWatch`),
  `tools/test_device_test.py`

**Interfaces:**
- Consumes: everything above. `Hub::set_access_note` (Task 4 stub), `notifs::{NotifEvent, Shown,
  NotifClick, spawn}` (Task 5), `Control::{Notif, NotifRemoved, NotifOpen, NotifState, Blur}`
  (Task 1).
- Produces:
  - `Hub`, state:
    - `pub fn session_up(&mut self, serial, helper, helper_sha) -> u64`: the session number
      (from 1, never reused in a run), stored on the `Link`.
    - `pub fn set_notif_events(&mut self, tx: mpsc::Sender<NotifEvent>)`.
    - `pub fn set_access_note(&mut self, serial: &str, note: Option<String>)`.
    - `pub fn notifications(&self, serial: &str) -> Option<(CompanionState, Option<String>)>`:
      the helper's last `notif_state`. When it is `unavailable` and an access note exists, the
      note replaces its msg; `ready` ignores the note.
    - `focused: Option<u32>`: set by a client's `focus` (still forwarded) and cleared by a
      `blur` from that same window (consumed, never forwarded, never a protocol error) or by its
      `release`. A `blur` from another window leaves it alone: window B's `focus` can reach the
      hub before window A's `blur`.
  - `Hub`, helper frames:
    - `notif` from a live link:
      - Dropped (debug log of key/pkg/user and sizes only; the session lives) when the key is
        invalid, pkg is empty, over 255 chars or outside `[A-Za-z0-9_.]`, user >
        `i32::MAX`, title > `MAX_NOTIF_TITLE` or text > `MAX_NOTIF_TEXT`.
      - Dropped when the focused window is this serial, pkg and user.
      - Else `try_send(NotifEvent::Show(..))` with `phone` = the view's `display_name`, `app` =
        `app_name(pkg, user)` and `desktop_entry` = `catalog.app_id_for(serial, pkg, user)`.
        A full channel is warned once per stretch.
    - `notif_removed` → `Removed`. `session_down` → `SessionEnded`.
  - `Catalog::app_id_for(&self, serial, pkg, user) -> Option<String>`: `naming.app_id(..)`
    when `self.phones(pkg, user)` lists `serial`.
  - Clicks:
    ```rust
    // in daemon::ipc
    pub const CLICK_WAIT: Duration = Duration::from_secs(10);
    #[derive(Debug, Clone, PartialEq, Eq)]
    pub enum ClickOutcome { Sent { win: u32 }, Open, Waiting, Dropped(&'static str) }
    pub async fn notif_click(&mut self, click: NotifClick) -> Result<ClickOutcome, HelperWedged>;
    ```
    - No link for the serial, or its session number differs → `Dropped("session ended or
      replaced")`.
    - The window `serial|pkg:user` exists and got `opened` → its client gets
      `focus{activation_token: click.token}`, the helper gets `notif_open{key, win}` → `Sent`.
    - The window exists but hasn't `opened` yet → pending → `Waiting`.
    - No window → pending → `Open`.
    - A pending click is sent when that window's `opened` arrives on the same session within
      `CLICK_WAIT`. It is dropped (info log with the reason) on an `error` before `opened`, on
      `session_down`, on a session-number change, or once `CLICK_WAIT` has passed (pruned at
      every check; use `tokio::time::Instant`).
  - `PhoneView.notifications: Option<(CompanionState, Option<String>)>` from
    `hub.notifications`. `PhoneView::report` fills `PhoneReport.notifications`.
  - `Opener = Arc<dyn Fn(&str, &str, u32, Option<&str>) + Send + Sync>` (serial, pkg, user,
    activation token). Existing calls pass `None`. The production opener sets
    `XDG_ACTIVATION_TOKEN` on the child when `Some`.
  - `Parts.notif_events: Option<mpsc::Sender<NotifEvent>>` and `Parts.notif_clicks:
    Option<mpsc::Receiver<NotifClick>>`. The run loop gets a select arm for clicks: `Open` →
    `opener(serial, pkg, user, token)`, `Dropped(why)` → info log.
  - `daemon::run`:
    - a channel of 64 for events and 16 for clicks;
    - `notifs::spawn(.., settings.subscribe(), connect_health.clone())`, its handle pushed to
      `prompts`, so it closes everything at exit within `SHUTDOWN_NOTICES`;
    - the `Health` is the connect prompt's when it runs, else a fresh one (the task's own probe
      sets it).
  - The window: `WindowEvent::Focused(false)` sends `Control::Blur` on its stream after the key
    releases, which now go in reverse press order (folded minor).

- [ ] **Step 1: Failing tests** (`ipc_notif_tests.rs`: phones A and B, an events receiver)
  - `notif_becomes_show_with_identity`: phone name from the view; without a catalogue
    `desktop_entry` is None and `app` = pkg.
  - `invalid_notif_dropped_session_lives`: bad key, a 1025-byte title, `user` 2^31, pkg `"a b"`.
    No event, the link stays up, and `crate::test_log` holds no title.
  - `focused_app_is_not_shown`: A's window for pkg sends `focus` → A/pkg is dropped and B/pkg
    shown; a `blur` from another window keeps it dropped; after its own `blur`, A/pkg is shown.
  - `blur_never_reaches_the_helper`: A's helper queue gets `focus`, never `blur`; the client
    isn't dropped.
  - `notif_state_and_note_in_status`: `status().phones[..].notifications` follows the merge
    rule.
  - `session_down_sends_session_ended`.
  - `full_notif_channel_never_blocks_the_hub`: an events channel of 1, never read; 100 `notif`
    frames are handled within 1 s.
  - `click_with_open_window_focuses_and_sends_notif_open`: the client gets
    `focus{activation_token: Some("tok")}` and helper A gets `notif_open{K, win}`.
  - `click_without_window_opens_then_fires_after_opened`: `Open`; a client opens pkg on A, A's
    helper answers `opened` → `notif_open{K, win}`.
  - `click_after_session_ended_does_nothing`: no frame anywhere.
  - `click_for_a_replaced_session_does_nothing`: down then up again, then the old number →
    `Dropped`; the new helper gets nothing.
  - `click_waiting_for_window_dropped_when_session_replaced`.
  - `two_phones_same_app_click_goes_to_its_phone`: windows for pkg on A and B; a click for B →
    only B's helper gets `notif_open` with B's win.
  - `failed_open_drops_the_click`.
  - `click_expires_after_ten_seconds`: `tokio::time::pause`.
  - `tests/ipc.rs` `notif_click_spawns_the_opener_with_token`: the run loop with `notif_clicks`
    and a live fake helper, no window → the opener is called with `(serial, pkg, user,
    Some("tok"))`.
  - `window/input.rs` `focus_lost_releases_in_reverse_press_order`.
- [ ] **Step 2:** Run the host tests. Expected: FAIL.
- [ ] **Step 3:** Implement.
- [ ] **Step 4:** Run the host tests, clippy and fmt. Run the 200-run loop for any new capture
  test. Fingerprint clean.
- [ ] **Step 5: Device items** (DEFERRED to Task 7). They need the real session bus (no
  `--nested` equivalent), lanternd serving SERIAL, and the test screen enabled only during the
  item.
  - Shared helpers:
    - `NotifyWatch(marker)`: `busctl --user monitor org.freedesktop.Notifications` read line by
      line in a thread. Only blocks that contain `marker`, are `NotificationClosed`/
      `ActionInvoked`/`ActivationToken` signals, are `CloseNotification` calls, or are
      `method_return`s whose body is one `UINT32` (the Notify reply that `monitor_calls` needs
      for the id) are kept, in memory, and written to LOG_DIR. Every other block (his own
      notifications) is never stored.
    - `monitor_calls` gains `app` and `hints` (string hints) for Notify.
    - Every other monitor of the suite is changed the same way: `NotifyMonitor` (items 25, 26,
      27, 32, 33, 34) and the raw `busctl monitor` Popens of items 21 and 22 (move those onto
      `NotifyMonitor`). They keep only blocks whose Notify `app_name` is `Lantern`, and blocks
      without text (id-only returns, `CloseNotification`, the signals).
    - `post_permission(serial)`: reads whether `POST_NOTIFICATIONS` is granted (`dumpsys
      package dev.lantern.companion`), grants it with `pm grant` when it isn't, and returns the
      original. **No item revokes it** (controller ruling R8): revoking a runtime permission kills
      the app's process, which would drop the companion mid-session. Each item records the
      original in the suite's state file; the run sheet's final restore revokes it, only if it
      was not granted before, after both phones are disconnected.
    - `test_notify(op, id, title=None, text=None, marker=None)`: the `TEST_NOTIFY` broadcast,
      result 1 required.
    - Synthetic texts: title `Lantern test <marker>`, text `Synthetic text <marker> ✓ <b>&`, with
      `marker = lantern-test-<pid>-<n>`.
  - **Item 40 `phone_notification_shows`** (automatic):
    1. Enable the test screen and grant POST_NOTIFICATIONS. Wait for
       `entry_for(SERIAL, COMPANION)`.
    2. Post id 1. Within 10 s, one Notify with summary = the title, body = the escaped text,
       `hints["desktop-entry"] == app_id_of(COMPANION)`,
       `hints["x-kde-origin-name"] == device_name()`, actions `["default","Open"]`.
    3. Post id 1 again with a new text: a Notify replacing the same id.
    4. Cancel id 1: `CloseNotification(id)` within 5 s.
    5. Open a `Window` on COMPANION with debug steps `focus` and post id 2: no Notify within 5
       s. Close the window, post id 3: a Notify.
    6. Set `notifications = false` (settings saved; a hand edit reaches lanternd through the
       2 s settings poll): within 5 s a `CloseNotification` for id 3's notice; post id 4 → no
       Notify within 5 s.
    7. Cleanup, guarded, in order: restore settings, cancel ids 1–4, disable the test screen.
       The permission stays granted (see `post_permission`).
  - **Item 41 `notification_click_opens_its_app`** (automatic, test seam):
    1. Use `manager_env(set={"LANTERN_TEST_NOTIF_ANY_SENDER": "1"})`, then `wait_ready`. Only
       then enable the test screen and grant POST_NOTIFICATIONS, and wait for
       `entry_for(SERIAL, COMPANION)`: every new link resets the test screen
       (`Link.run` → `LinkReceiver.resetTestActivity`), so enabling it before the restart is
       undone.
    2. No window open. Post id 5 with marker M1. Take its id from Notify. `busctl --user emit
       /org/freedesktop/Notifications org.freedesktop.Notifications ActionInvoked us -- <id>
       default`.
    3. Within 15 s a window for COMPANION is in `lantern status`, and logcat `LanternTest:
       notif=M1 display=<d>` appears with `d` in `display_ids()` and `d != 0`. A
       `CloseNotification(<id>)` follows within 5 s (the companion cancelled it, and
       `notif_removed` came back).
    4. With that window open, minimize it with a KWin script on `app_id_of(COMPANION)`
       (`w.minimized = true`), so it holds no keyboard focus (a focused window rightly suppresses
       id 6 by the focus rule). Then post id 6 (M2) and click: `notif=M2 display=<same d>` and
       still one COMPANION window.
    5. Cleanup: close the window, cancel 5/6, disable the test screen (the permission stays
       granted, see `post_permission`);
       `manager_env` exit restores the environment and restarts lanternd, then `wait_ready`.
  - **Item 42 `notification_real_click`** (manual, real desktop; in `MANUAL` with its `STEPS`
    entry, so `manual_plan` prints them). Like items 40 and 41 it enables the test screen and
    grants POST_NOTIFICATIONS first, and disables the test screen in its cleanup (the
    permission stays granted, see `post_permission`). Steps printed up front:
    1. "When a notification titled 'Lantern test …' pops up, click it once."
    2. "A second one follows: let its popup close by itself, then open the notification
       history (bell in the tray) and click it there."

    The suite:
    - Post A with marker MA. Wait up to MANUAL_WAIT for `notif=MA` in logcat. Then check with
      a KWin script that the active window's `resourceClass` is `app_id_of(COMPANION)`, and
      read the journal's `phone notification clicked … token=<bool>`. Fail at once if a
      `NotificationClosed(idA, 2)` arrives first ("dismissed, not clicked") or the journal
      shows a click for another pkg.
    - Close A's COMPANION window (`kwin_on(COMPANION, CLOSE, …)`) and wait until `lantern
      status` lists none: A's click focused it, and a focused window suppresses B by the focus
      rule.
    - Post B (MB). Record every `NotificationClosed` reason for idB before the click, and
      whether `notif=MB` arrives within MANUAL_WAIT. Print both as observations. The item
      passes on A alone; B is reported, not asserted.
  - `test_device_test.py`:
    - `test_watch_keeps_only_marked_blocks`: a fixture monitor text with a foreign Notify (body
      "PRIVATE") and a marked one; nothing kept contains "PRIVATE".
    - `test_monitor_calls_reads_hints`.
    - `test_notify_monitor_drops_foreign_notifies`.
    - `test_item_42_steps_and_no_stdin`.
    - `test_notification_items_need_the_real_bus` (40–42 refuse `--nested` with a clear
      message).
- [ ] **Step 6:** Commit with `feat: show phone notifications in KDE; clicks open the app's window and fire the notification there; focus rule via blur; per-phone notifications in lantern status`.

Reviewer risks:
- A click can't reach another phone or a later session (serial + session number re-checked where
  `notif_open` is sent).
- `blur` never reaches the helper (it would end the session).
- Privacy in the hub logs and in the suite's monitor logs.
- Isolation: Hub tests in-process, no real bus.
- The run loop never blocks on the notifications task.

### Task 7: Docs and the joined acceptance run sheet

**Files:**
- Modify: `README.md` ("What it does to your phone": notification access, granted over adb and
  taken back by Remove/undo-setup, the tray row), `docs/protocol.md` (final check against the
  code), `docs/HANDOFF.md`, `tools/device_test.py` (docstring items 1–42, counts)

- [ ] **Step 1: Docs.**
  - HANDOFF "Where things stand": Plan 6 on `plan6-notifications`, on top of the unmerged
    `plan5-field-fixes` (merge order: Plan 5, then Plan 6). Also:
    - "Plan 6 decisions" (1–15 above);
    - remove the folded known minor issues (R10(2), the tray toggle race, the key-release
      order);
    - add Plan 6's deferred minors;
    - "Still unverified" gets the open facts below;
    - "Next".
  - Mention the test seam and `TEST_NOTIFY` in protocol.md's companion section.
- [ ] **Step 2: Write the joined run sheet** into HANDOFF as "Plan 5 + Plan 6 device acceptance
  (pending)". It replaces Plan 5's pending sheet, keeping its steps verbatim where unchanged. One
  desk session, desktop unlocked, both phones plugged in, in this order:
  1. **Before installing:**
     - back up the launcher files, menus, Lantern state and settings to scratch;
     - record `systemctl --user is-enabled lanternd` and both phones' `enabled_input_methods`
       (don't clear a Motorola leftover);
     - record both phones' `settings get secure enabled_notification_listeners` (the
       pre-Lantern lists);
     - ask if `lantern status` shows windows he is using.
  2. **Install** the Plan 6 build (it contains Plan 5): `python3 tools/build.py install`.
     Journal: a grant per phone at its next session; each phone set up before this build gets
     "Lantern now shows your <name>'s notifications here" once, at its first session (the
     Xiaomi now, the Motorola at step 3's heal or step 4).
  3. **Plan 5 steps 2–8 as written** (Motorola heal evidence; Pass A; undo-setup after `adb
     kill-server` with lanternd running; Pass B `--pair --manual --only 28 29 30 31`; the Ctrl
     probe and Decision 10; item 26). Pass A now also runs 38, 40 and 41: expect every
     automatic item, 1–7, 9–13, 15–20, 22, 23, 34–38, 40 and 41, to pass. If Decision 10 leads
     to a partial revert, rebuild and reinstall *before* step 4, and re-run 12, 13, 40 and 41.
  4. **Item 38 on the Motorola:** `LANTERN_SERIAL=ZD222LMDFV python3 tools/device_test.py --only
     38`. Sahaj types the PIN if asked. Expect its list afterwards to equal the step 1 list plus
     only the companion's entry.
  5. **Item 39 on the Xiaomi** (removes and re-sets up the Xiaomi; its menu entries are
     rewritten; nothing of his is pinned there): `python3 tools/device_test.py --only 39`. Ask
     him first.
  6. **Item 42** (manual, desktop unlocked): `python3 -u tools/device_test.py --manual --only 42
     | tee <scratch log>`. Give him its two steps in one message, and verify from logcat and the
     journal. Record the observations: whether the click carried a token, whether the window
     came to the front, the `NotificationClosed` reasons of the expired popup, and whether a
     click from the history worked. Then apply the rule: if the history click didn't reach
     lanternd, Decision 8's "keep on 1/4" is harmless; note it.
  7. **Passive, no item:** if a work-profile app's notification arrives on the Motorola during
     the session, read `phone notification shown … user=10` (or its absence) from the journal.
     Nothing is posted into user 10.
  8. **Restore:**
     - Start at login as recorded, `LANTERN_SERIAL` unset;
     - both phones' stay-awake, keyboard and enabled list as recorded;
     - each phone's on/off record as recorded;
     - `POST_NOTIFICATIONS` as found: with both phones disconnected in Lantern, `pm revoke` it
       on each phone where the suite's state file says it was not granted before;
     - both lists equal to step 1 plus at most the companion's entry (the setting is on).

     Tell him which phone is connected and that Lantern now shows his phones' notifications (the
     tray row switches it off).
- [ ] **Step 3: Open facts for the sheet's "check while you're there"** (from the plan's host-fact
  review):
  - whether Plasma sends `ActivationToken` for a default-action click before `ActionInvoked`;
  - which `NotificationClosed` reason an expired popup gets, and whether history clicks invoke
    the action;
  - whether Plasma's signals are targeted or broadcast (harmless either way: ids are filtered);
  - whether `getLaunchedFromUid()` reads 2000 for the helper's start (item 41 fails with
    `notif_open refused: caller uid` if not);
  - whether a trampoline frame flashes;
  - whether the system drops a listener entry by itself when the companion is uninstalled (item
    39 runs `disallow` first anyway);
  - work-profile delivery;
  - the grant after a phone reboot (the design lists it as an acceptance item; a reboot runs
    only with Sahaj's explicit OK, so it is an optional sheet step at the end, Xiaomi only:
    reboot, wait for adb and `lantern status` ready, read the list, the record and status
    `notifications`; skipped and recorded as unverified without his OK).
- [ ] **Step 4:** Run the full host tests, `python3 tools/build.py all`, the suite self-tests and
  syntax check. Expected: PASS, fingerprint clean.
- [ ] **Step 5:** Commit with `docs: Plan 6 notifications, decisions and the joined Plan 5 + Plan 6 acceptance run sheet`.
- [ ] **Steps 6+ (acceptance, with Sahaj, after the final review):** run the sheet. Record
  results in HANDOFF in a separate docs commit.
