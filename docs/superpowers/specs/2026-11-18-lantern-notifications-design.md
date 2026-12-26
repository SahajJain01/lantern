# Lantern — phone notifications in KDE (design, Plan 6)

Date: 2026-11-18 · Builds on Plan 5 (branch `plan5-field-fixes`) · Main design §8.5, roadmap draft
section A (`2026-11-18-lantern-roadmap-draft.md`)

Status: **accepted by default.** Sahaj asked for the next wave to be planned and built
(2026-11-18); the scope question went unanswered, so the roadmap's recommended plan order and its
recommended answers 1–4 stand until he says otherwise. Each is marked "(default)" below and is his
to overturn.

## Intent

A message that arrives on a connected phone should reach Sahaj where he is working: as an ordinary
KDE notification with the app's name and icon. Clicking it should put him in that app's Lantern
window at the place the notification points to (the chat, not the app's home screen). When the
notification goes away on the phone, it goes away on the PC.

## Decisions (roadmap questions 1–4)

1. **Which notifications (default):** every app's, except silent, ongoing and progress ones. A
   per-app mute comes with the settings window; until then Plasma's own per-application
   notification settings apply, because each notification carries the app's desktop entry.
2. **While that app's Lantern window is focused (default):** no PC notification for it.
3. **Dismissal (default):** phone → PC only. Removing it on the phone closes it in KDE. Closing it
   in KDE leaves it on the phone. Clicking it on the PC opens the app and clears it on the phone.
4. **Access (default):** Lantern grants its companion notification access over adb when it sets
   the phone up, says so in a notification, and takes it back on Remove / `undo-setup`.

## Goals

- **N1 Show.** A notification posted on a phone whose session is up appears through
  `org.freedesktop.Notifications` with summary = its title and body = its text. Its
  `desktop-entry` hint is that phone's app id for the app (`lantern.<pkg>[-u<N>][-p<tag>]`), so
  Plasma shows the app's name and icon and groups by app. An app with no menu entry is shown under
  the phone's name with the `smartphone` icon. An update of the same notification replaces the
  shown one instead of stacking.
- **N2 Follow the phone.** Removed on the phone → closed on the PC. When a phone's session ends for
  any reason (Disconnect, unplug, helper death, lanternd stopping), every notification of that
  phone is closed. lanternd stopping closes them within the existing 3 s bound.
- **N3 Click.** The default action brings that app's Lantern window on that phone to the front,
  opening it if needed, then fires the notification's own intent onto that window's display, then
  clears the notification on the phone. If the intent can't be fired, the app's window is still
  there (the fallback of §8.5).
- **N4 Setting.** `notifications` in `settings.toml` (default on) with a tray check row
  "Show phone notifications". Switching it off closes every shown phone notification at once and
  shows no new ones. The phone side follows at the next connection (`hello.notifications:false`,
  omitted when on, so v1 bytes are unchanged).
- **N5 Access is setup, not session state.** The grant is made once per phone and recorded in the
  device record. It is not journaled per session: nothing about it needs restoring when a session
  ends or the phone reboots. It is removed when the setting is off (at the next connection) and by
  Remove / `undo-setup`.
- **N6 Never in the way.** No notification failure ends or delays a session. The helper reports
  `notif_state{state:"ready"|"unavailable", msg?}`; `lantern status` shows it per phone.

## Non-goals

- Dismissing on the PC clearing the phone's notification (decision 3).
- Reply fields, action buttons, images, big-picture styles, per-app mute, a notification history.
- Showing what was already in the phone's shade when it connects: only notifications posted or
  updated while the session is up are shown.
- Notifications of a phone that is plugged in but not connected.
- Reading notifications without the grant (the `dumpsys` fallback of the roadmap).

## Anti-goals (failure even if it works)

- Notification titles or texts in any log, journal line, error message, process argument or test
  output, on either side. Sizes and counts only, as for typed and clipboard text.
- Lantern writing `enabled_notification_listeners` directly, or leaving another app's entry in it
  changed. Access changes go through `cmd notification allow_listener|disallow_listener` only.
- A notification storm on the PC (a busy group chat, a download bar, a reconnect dumping the shade).
- A click that opens or raises a window of the wrong phone, or fires an intent chosen by anything
  but the notification itself.
- The companion acting on notifications for a caller that is not the verified helper link.

## How it works

```
app posts  →  companion `Notifs` (NotificationListenerService, user 0)
              filter, caps, opaque key
           →  link `notif` / `notif_removed`  →  helper relays on stream 0
           →  lanternd: per-phone table key ↔ KDE id, focus rule, rate limit
           →  org.freedesktop.Notifications.Notify (desktop-entry = the app's id)
click      →  ActionInvoked → lanternd focuses or opens the window (activation token)
           →  `notif_open{key, win}` → helper → companion fires the PendingIntent on that
              window's display, then cancels the notification → `notif_removed` flows back
```

### Phone: access

- lanternd grants access where it installs the companion (before a session), only when the
  `notifications` setting is on and the device record doesn't say it is granted:
  `cmd notification allow_listener dev.lantern.companion/.Notifs 0`. It writes
  `notif_access:true` to the device record (under the record lock) once the command succeeded.
- With the setting off and `notif_access:true`, the next connection runs `disallow_listener` and
  clears the flag. `undo-setup` and the tray's Remove run `disallow_listener` before the uninstall
  when the flag is set, and clear it.
- A phone set up for the first time: the "Lantern set up your phone" notice also says that Lantern
  can now show the phone's notifications on the PC. A phone that was already set up gets one
  notice the first time access is granted: "Lantern now shows your {name}'s notifications here",
  with the tray named as the place to turn it off.
- A failed grant is not an error: the session runs, `notif_state` says `unavailable` with the
  reason, and the grant is tried again at the next connection.

### Phone: the listener (companion)

- `Notifs` forwards only while the helper link is up **and** the helper sent the link-only
  `notif_sync` for this link (sent from the session-up hook, like the catalogue's `sync`, and only
  when `hello.notifications` is not false). Without it the listener drops everything.
- **Filter** (a pure predicate, host-JVM tested; the exact fields come from spike S8): skip
  ongoing notifications, group summaries, progress notifications, notifications the phone itself
  treats as silent (importance below default, or suppressed by Do Not Disturb), suspended apps',
  `FLAG_LOCAL_ONLY` ones, notifications with no real user (user id below 0), and the companion's
  own.
- **Key:** an opaque id per Android notification key (hex of a SHA-256 prefix), so no tag or
  package crosses in the key. The companion keeps key → live `StatusBarNotification` for what it
  forwarded, at most 256 per link, oldest dropped first.
- **Caps:** title 1 KiB, text 4 KiB, cut on a character boundary by the companion; the host
  enforces the same caps and validates `pkg` and `user` like `open`'s.
- An update flagged alert-once is sent with `silent:true`.
- Android may hand an untrusted listener a redacted text for one-time codes. Lantern shows what it
  is given.

### PC: lanternd

- One table per live phone: key → (KDE notification id, pkg, user). `notif` for a known key
  replaces (`replaces_id`), for a new key adds. `notif_removed` closes and forgets.
- **Focus rule:** lanternd knows which Lantern window, if any, has the PC's keyboard focus. A
  `notif` for the focused window's app on the same phone is not shown (and not tracked).
- **Rate limit:** per phone and app a small burst (5), then one new popup per 2 s; what is over the
  limit is dropped and counted in one log line per stretch. `silent` updates replace a notification
  that is still tracked and are dropped otherwise.
- **Text:** the summary is plain text; the body is markup, so the text is escaped
  (`notices::escape_markup`). Hints: `desktop-entry`, and the phone's name as the origin where
  Plasma supports it.
- **Closed by the user or expired:** lanternd subscribes to `NotificationClosed`. Dismissed
  (reason 2) or closed (3) forgets the key; expired (1) keeps it, since Plasma keeps expired
  notifications in its history and they can still be clicked. The same subscription fixes the
  deferred R10(2): a dismissed "Connect your …" notice no longer keeps its offered app.
- Every D-Bus call keeps the 5 s timeout. Phone notifications are shown only while the
  notification server is healthy (the existing probe); otherwise they are dropped.
- The setting applies at once: off closes and forgets everything and drops incoming `notif`.

### Click

1. `ActionInvoked(id, "default")` → the phone and key. The serial is the table's own, so a click
   can only act on the phone the notification came from; if that session has ended the click does
   nothing (its notifications were closed with the session).
2. If the app's window on that phone exists, focus it; else start
   `lantern open --phone S [--user N] -- pkg` and wait up to 10 s for `opened`. Either way the
   window comes to the front with the activation token the notification server hands out, so
   KWin's focus-stealing prevention doesn't keep it behind.
3. Send `notif_open{key, win}` to that phone's helper. The helper starts the companion's
   trampoline activity `NotifOpen` on that window's display with the key as its only extra (S8:
   the listener itself may not start activities; an activity started there by the shell may). The
   trampoline looks the key up in the companion's table, sends the notification's own
   `PendingIntent` with `launchDisplayId` = its own display and the sender's background-start mode
   allowed, finishes, and the companion cancels the notification (`cancelNotification`), so
   `notif_removed` flows back. A notification without a content intent is only cancelled. A key
   the companion no longer holds does nothing. The send gives no usable result (a blocked start
   looks like success), so nothing is retried: the app's window is already open.
4. A PIN-locked phone: the open is refused by the lock, the existing `locked{reason:"open"}` path
   asks for the PIN and reopens the app. The notification's own intent is not fired in that case,
   and the notification stays on the phone.

## Protocol (v1, additive)

Stream 0, each with a golden vector:

| Message | Direction | Fields |
|---|---|---|
| `notif` | helper → lanternd | `key`, `pkg`, `user`, `title`, `text`, `when`, optional `silent:true` |
| `notif_removed` | helper → lanternd | `key` |
| `notif_open` | lanternd → helper | `key`, `win` |
| `notif_state` | helper → lanternd | `state:"ready"\|"unavailable"`, optional `msg` |
| `hello.notifications` | lanternd → helper | optional, omitted when true |

Link-only: `notif_sync` (helper → companion), `notif`, `notif_removed`, `notif_ready`
(companion → helper). The click needs no link message: the helper starts the trampoline activity.

Frames that carry `title`/`text` follow the secret-adjacent rules already in force for `ime` and
`clip`: a decode error is logged by size, never by content.

## Who can call what

- `Notifs` is bound only by the system (`BIND_NOTIFICATION_LISTENER_SERVICE`).
- Any activity or receiver added for the click or for tests is shell-only (permission `DUMP`, plus
  a caller-uid check where the platform gives one), like `LinkProvider` and `LinkReceiver`.
- The click carries only the opaque key. The intent that is fired is the one the notification
  itself holds in the companion's memory; nothing from the PC chooses an intent, a package or a
  component.
- Notification text leaves the companion only on the verified helper link.

## Testing

- Host: the filter, caps and key table (JVM); proto golden vectors both sides; lanternd against
  the fake helper and a fake notification server on a private bus (show, replace, remove, session
  end, setting off, focus rule, rate limit, dismissed vs expired, click with and without a window,
  two phones with the same app, a click after the session ended). Host-test isolation as in
  Plans 4b–5.
- Device (written by the plan, run in one acceptance with Sahaj): a test notification posted by a
  shell-only hook of the companion while its test screen is enabled; the Notify call read from the
  session bus; the click through a test seam plus one real click by hand; the grant present after
  setup and gone after Remove with the Motorola's other listeners unchanged; a work-profile
  notification on the Motorola.

## Amendments from planning (2026-11-18)

Where this differs from the text above, this section wins.

- **The grant is recorded before the command runs** (`notif_access:true`, cleared if the command
  fails), as for every other phone change. A crash in between leaves a record that only makes the
  next Remove run a harmless `disallow_listener`.
- **The setting decides, at every connection.** Each connection reads the phone's listener list
  once: setting on and not listed → grant; setting off and listed → revoke. The record only says
  whether Lantern has told him (the one-time notice) and lets Remove revoke without a read. No
  crash, timeout or companion reinstall can leave access stuck off. Access he removes on the
  phone itself comes back at the next connection, with the notice shown again; the tray row is
  the off switch.
- **Focus loss** reaches lanternd through a new host-only window message `blur` (never forwarded
  to the phone). Until now a window reported only gaining focus.
- **The notifications task has its own health probe** of the notification server; the existing one
  runs only inside the connect prompt.
- **Test hook:** the companion declares `POST_NOTIFICATIONS` and has a shell-only `TEST_NOTIFY`
  broadcast that posts on channel `lantern-test`. It works only while the test screen is enabled,
  and only that channel is exempt from "skip the companion's own". The device suite grants the
  permission for its items; it is revoked at the end of the acceptance run, with the phones
  disconnected, because a revoke kills the app's process.
- **Access after Remove** is shown on the device by the setting-off item on the Motorola (the same
  `disallow_listener` call, with its other listeners compared) and by Remove on the Xiaomi.
- **Work-profile delivery** is observed passively during acceptance; nothing is posted into the
  work profile.

## Spike S8 findings (binding for the plan)

Measured 2026-11-18 (`docs/spikes/RESULTS.md`, "S8"; script `spikes/s8_notif.py`), Xiaomi
Android 17 in full, Motorola Android 16 passively (locked, no input).

- **Grant:** `cmd notification allow_listener <component> 0` works from the shell with no UI on
  both phones, also for an app that was never opened; nothing is flagged as a restricted setting.
  The setting is written a moment after the command returns, so a read-back needs a short retry.
  The system keeps the list in its own order; removing the entry gave back the Motorola's five
  other entries byte for byte. An empty list equals an absent one. `disallow_listener` works the
  same way. Never write the setting directly.
- **Lifetime:** the grant survives `pm install -r` and `am force-stop`; the system rebinds the
  listener by itself in 0.5–0.7 s. A companion update needs no new grant. The listener's process
  stays bound whether or not a Lantern session exists; without `notif_sync` it drops everything.
- **Delivery:** with nothing of the app on any screen, a notification reaches the listener in
  about 0.2 s and a removal in about 0.35 s, also with the phone dozing behind its keyguard and in
  forced deep idle. On the locked PIN phone the listener connects and titles and texts are present.
- **Filter:** every field the predicate needs is readable. Predicate (true = skip): ongoing, or
  `FLAG_GROUP_SUMMARY`, or `EXTRA_PROGRESS_MAX > 0`, or `EXTRA_PROGRESS_INDETERMINATE`, or the
  ranking's importance set and below `IMPORTANCE_DEFAULT`, or suspended, or not matching the
  interruption filter. The user id is `sbn.getUser().hashCode()`; system notifications carry
  user -1. A notification without a content intent is forwarded.
- **Click:** a `PendingIntent` sent from the listener service is blocked by the background-start
  rules with every option set, and silently (`send` succeeds, the callback reports 0). A
  `Theme.NoDisplay` activity started by the shell on display D, sending with
  `setLaunchDisplayId(D)` and
  `setPendingIntentBackgroundActivityStartMode(MODE_BACKGROUND_ACTIVITY_START_ALLOWED)`, opens the
  other app's activity on D with its extra in 4–34 ms and leaves no task and no recents entry
  (`excludeFromRecents`, `noHistory`, empty `taskAffinity`). Without that sender mode it is
  blocked. No creator-side option is needed.
- **Existing tasks:** a task of the app already on D is reused and gets the intent through
  `onNewIntent`. A task that is only on the phone's own screen is moved onto D (the known
  behaviour of single-task apps under Lantern).
- **Clearing:** the notification stays after such a click (auto-cancel is SystemUI's);
  `cancelNotification(key)` from the listener removes another app's notification.
- **One-time codes:** the Xiaomi delivered the full text. Android 17 has a platform switch that
  redacts them for untrusted listeners; Lantern shows what it gets.
- **Not measured:** a work-profile app's notification reaching the user-0 listener (none was
  active; the device policy records no restriction), the grant after a reboot, and whether the
  trampoline is visible for a frame. The first two are device-acceptance items.
