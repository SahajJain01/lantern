# Lantern

Run Android apps from a phone plugged into your PC as ordinary KDE Plasma (Wayland) windows.
Each app gets its own window, taskbar entry, Alt-Tab entry, launcher entry with the phone's icon,
and remembered size. Each app also runs on its own virtual display on the phone, so Lantern
doesn't mirror the phone's screen and the apps don't share one canvas. Close the window and the
app quits on the phone. You type into the apps with the PC keyboard (any language, through the
PC's input method), and text copied on either side can be pasted on the other. A connected
phone's notifications show up as KDE notifications; clicking one opens that app's window.

> **Status: pre-release (v0.1.0-alpha).** Lantern is a personal project. It is built and tested on
> one setup: KDE Plasma 6 Wayland on Ubuntu 26.04 with an Intel GPU, plus a Xiaomi 11T Pro on
> Android 17 (LineageOS 24) and a Motorola edge 50 pro on Android 16, over USB. Other phones,
> Android versions, GPUs and desktops may not work. Audio and file drop are not here yet; see
> the [Roadmap](#roadmap).

## How it works

Two parts, both in the one `lantern` binary:

- `lanternd` (`lantern daemon`, a systemd user service) watches adb for the phone and deploys a
  small helper to it. It keeps a session open on every connected phone; several phones can be
  connected at once, each with its own session.
- `lantern open <package>` is one window. It decodes that app's H.265/H.264 stream with VA-API and
  draws it with wgpu. Mouse, scroll and keys go back to the app.

The phone side is a Java helper started over adb as the `shell` user (`app_process`, no root).
It creates one virtual display and hardware encoder per window, injects input, and syncs the
clipboard. It borrows a few wrappers from [scrcpy](https://github.com/Genymobile/scrcpy) 5.0.1
(Apache-2.0, vendored under `android/helper/vendor`). Next to it runs a small companion app,
`dev.lantern.companion`, which lanternd installs: it lists the phone's launcher apps (with
labels and icons, per profile), provides the invisible Lantern keyboard that types PC text
into apps, and passes the phone's notifications on (a notification listener). The helper
hands the companion a private pipe pair through a shell-only content provider, after checking
the companion's package, uid and signing certificate. The wire protocol is in
[`docs/protocol.md`](docs/protocol.md).

## Requirements

- KDE Plasma on Wayland. VA-API is used for hardware decoding; software decoding is the fallback.
- **Runtime libraries:** FFmpeg (`libavcodec`, `libavutil`) and `libva`.
- **To build:**
  - the Rust toolchain;
  - the FFmpeg and libva development packages, plus clang and pkg-config;
  - a JDK and the Android build tools for the helper.
- **Helper toolchain:** `tools/build.py` expects the JDK, Android `build-tools` (`d8`) and
  `platform/android.jar` (API 35+) under `~/.local/opt/pd-toolchain`. Override that path with
  `PD_TC`.
- `adb` (see [How lanternd finds adb](#how-lanternd-finds-adb)), with the phone authorized for USB debugging. The phone must run Android 15 or
  newer (API 35).
- lanternd can serve several phones at once (two are tested); you choose which ones from the
  tray (see [Phones: connect, autoconnect](#phones-connect-autoconnect)). To make lanternd
  serve only one phone and ignore every other, set `LANTERN_SERIAL`: run `systemctl --user edit
  lanternd` and add `[Service]` / `Environment=LANTERN_SERIAL=<serial>`. That phone then
  connects whenever it is plugged in. `adb devices` lists the serials.

### How lanternd finds adb

At boot the systemd user manager can start lanternd before the login session has put
`~/.local/bin` on its `PATH`, so lanternd doesn't rely on `PATH` alone. Before each adb call it
uses the first regular executable file among:

1. `LANTERN_ADB`, if set. It is authoritative: when it is set but not an executable file,
   lanternd logs `LANTERN_ADB=… is not an executable file` and tries nothing else. Use an
   absolute path; a bare name such as `adb` means `./adb` in lanternd's working directory, never
   a `PATH` search.
2. Each absolute entry of lanternd's `PATH` (empty and relative entries are skipped).
3. `$ANDROID_HOME/platform-tools/adb`, `$ANDROID_SDK_ROOT/platform-tools/adb`,
   `~/.local/bin/adb`, `~/Android/Sdk/platform-tools/adb`,
   `/usr/lib/android-sdk/platform-tools/adb`, `/opt/android-sdk/platform-tools/adb`.

The journal (`journalctl --user -u lanternd`) shows `adb found path=… source=…` whenever the path
is found or changes. With no adb it logs one `adb not found; Lantern can't see phones …` line
naming every place searched, and one `failed to start adb track-devices` line per stretch, and
keeps retrying, so an adb installed later is picked up without a restart.

If your adb is elsewhere, point lanternd at it with a drop-in,
`~/.config/systemd/user/lanternd.service.d/adb.conf`:

```ini
[Service]
Environment=LANTERN_ADB=/path/to/adb
```

systemd doesn't expand `~` or `$HOME` there; for an adb under your home directory use `%h`, e.g.
`Environment=LANTERN_ADB=%h/Android/Sdk/platform-tools/adb`. Then `systemctl --user daemon-reload
&& systemctl --user restart lanternd`.

### Prebuilt binary

The [releases](https://github.com/SahajJain01/lantern/releases) page has a prebuilt x86_64
`lantern` with the helper embedded. It is built on Ubuntu 26.04 and links FFmpeg 8
(`libavcodec.so.62`). To install it:

```sh
tar xf lantern-*-x86_64-linux.tar.gz && cd lantern-*/
install -Dm755 lantern ~/.local/bin/lantern
install -Dm644 lanternd.service ~/.config/systemd/user/lanternd.service
systemctl --user daemon-reload && systemctl --user enable --now lanternd
```

## Build and install

```sh
export PD_TC=~/.local/opt/pd-toolchain   # jdk/, build-tools/, platform/android.jar
python3 tools/build.py install
```

`install` builds the phone helper jar and the companion APK (running their host-JVM tests),
embeds both in a release `lantern`, copies that to `~/.local/bin/lantern`, and installs
`~/.config/systemd/user/lanternd.service` and a **Lantern** app-menu entry
(`~/.local/share/applications/dev.lantern.Lantern.desktop`, which runs `systemctl --user start
lanternd.service`, e.g. after Quit in the tray). It then runs `systemctl --user daemon-reload` and
`systemctl --user enable --now lanternd`. Running it again is safe: it restarts a running
daemon only when the binary or the unit changed.

Build only: `python3 tools/build.py helper` (jar), `companion` (APK) or `all` (both +
`cargo build --release`). The companion is signed with a key created on first build at
`~/.local/share/lantern/companion-signing.p12` (`LANTERN_COMPANION_KEY` overrides). The build
pins that key's certificate into the helper, which links only to a companion signed with it.
Tests: `cd host && cargo test`. The KWin script's self-tests need node:
`python3 -m unittest tools/test_kwin_script.py` finds it on `PATH`, then at `$LANTERN_NODE`; without
it they skip with one line `KWIN SCRIPT TESTS SKIPPED: node not found` on stderr, and with
`LANTERN_REQUIRE_NODE=1` they fail instead (the gate runs with `LANTERN_NODE` set and
`LANTERN_REQUIRE_NODE=1`).

## Use

```sh
lantern open com.android.settings     # one window per app; opening it again focuses that window
lantern open --user 10 com.android.settings   # the same app from Android user/profile 10 (e.g. work)
lantern open --phone 20e9318 com.android.settings   # on that phone (adb serial)
lantern status                        # daemon state as JSON
lantern disconnect [<serial>]         # switch the phone off in Lantern (phone restored); it stays off
lantern connect [<serial>]            # switch it on and connect it
lantern mcp                           # an MCP server on stdio for AI agents (see "AI agents (MCP)")
```

You rarely need the command: once a phone has connected, every app on its launcher (each
profile's, work apps too) has an entry with its icon in the KDE application menu (and in
KRunner), in a category of its own named after the phone (for example "Xiaomi 11T Pro" and
"edge 50 pro", next to Games, Internet and the rest; Plasma's launcher shows only top-level
categories, so there is no "Phone" parent any more). Each phone has its own entries, even for an app both phones have, and each entry
opens on its own phone (`lantern open --phone <serial>`). The entries follow the phone while it
is connected: an app installed or removed there is added or removed here. They stay when the
phone is unplugged or switched off, and syncing one phone never touches another phone's entries
(or your pins).

Opening an entry while its phone isn't connected shows a notification **"Connect your Xiaomi
11T Pro"** (the phone's name from its settings) with a **Connect** button: it connects that phone
(other connected phones stay connected) and opens the app once the phone is ready (within 2
minutes). With autoconnect off, plugging the phone in while that notification shows keeps the app: the new
"… is plugged in" notification names it and its **Connect** opens it. If the
phone isn't plugged in, Lantern says "Plug in your …" and opens the app when you plug it in
within 2 minutes. Without `--phone`, `lantern open` picks the connected phone that has the app
(the most recently connected one if several do), else the phone with the app you connected
last. The same app can be open from two phones at once: two windows, two taskbar groups.

The entries are `~/.local/share/applications/lantern.*.desktop` (each with `X-Lantern-Serial=`,
its phone), with icons in `~/.local/share/lantern/icons/`. One phone, the *primary*, keeps the
names Lantern used before it had per-phone folders (`lantern.<pkg>[-u<N>].desktop`); every other
phone's entries end in `-p<serial>` (any character other than a letter, digit or `_` in the
serial becomes `_`; e.g. `lantern.org.lineageos.jelly-p20e9318.desktop`). The
first start of this version splits the old shared entries per phone once and picks as primary
the phone whose entries you pinned to the task manager, so those pins keep working. **Pins of
another phone's apps need re-pinning once** (unpin the old launcher, pin the app again from its
phone's folder): its windows now have a new app_id.

`--user N` (default `0`) picks the Android user or profile the app runs as; `adb shell pm list
users` lists them. Each user's copy of an app is its own window: Wayland app_id
`lantern.<pkg>` for user 0 and `lantern.<pkg>-u<N>` otherwise (plus `-p<serial>` for a phone
other than the primary), and its own remembered size (per phone). The
title (and menu entry) is the app's name on the phone, with ` (work)` for a work-profile app and
` (user N)` for another user, e.g. `Files (work)`. `<pkg>` must be a package name (letters,
digits, `_`, `.`), and `N` a plain decimal number; anything else is a usage error (exit 2).

Typing: keys go to the app as keys (shortcuts such as Ctrl+C work), and text the US layout can't
produce (another layout, dead keys, an input method such as ibus or fcitx5, emoji) is committed
as text through the Lantern keyboard, including composition (preedit). Clipboard: plain text
copied on the PC can be pasted on the phone and the other way round, up to 1 MiB (unless
`clipboard_sync` is off, see below). With several phones connected, a PC copy goes to every
phone, and a phone copy goes to the PC and on to the other phones, never back to the phone it
came from. Passwords stay
put: text a password manager marks secret (KDE's `x-kde-passwordManagerHint`) and Android
clips marked sensitive are never synced. Neither side logs clipboard or typed text.

Work profiles whose admin bars adb (Intune and most MDMs set `no_debugging_features`, so
`am start --user 10` says "Shell does not have permission to access user 10") still open: for a
profile of the current user (work profile, private space, clone) Lantern lists and starts the app
through Android's LauncherApps service, the same cross-profile path the phone's own launcher uses.
Users that are not profiles of the current user and also bar adb cannot be opened. The phone
refuses (and the window prints why) when the user does not exist, is not running or not unlocked
(a paused work profile), or does not have the app. A profile app that already has a task on the
phone (on its screen or in recents) may be moved onto its Lantern window (LauncherApps cannot ask
for a new task); the window then prints `lantern: <pkg> (user N) was already open on the phone; it
moved into this window and closing the window will quit it`.

`lantern status` prints `{"state":"idle|starting|ready|paused","serial":…,"helper":<jar sha256>,"windows":[{"id","pkg","user","phone"}],"companion":"ready|unavailable","phones":[…]}`
(the top level is the *default phone*, the one connected most recently; `windows` lists every
phone's windows, each with its phone; `companion` is omitted until known; `paused` means no
phone is connected and you switched one off in Lantern;
`phones` lists every phone Lantern knows or sees plugged in, with its `state`, `plugged`, `off`
and `connected_at`, and for a connected phone `notifications`: `{"state":"ready"}`, or
`"unavailable"` with a `msg` saying why, see [Phone notifications](#phone-notifications)).
`lantern connect` and `lantern disconnect` print the same report (the state before the command) and exit 1 if lanternd isn't running or refuses. Without a serial they act on
the only plugged-in phone; with several plugged in, name one (the error lists them). A serial
lanternd doesn't know is refused, and so is any phone but `LANTERN_SERIAL`'s while that is set.
A phone you switched off stays off, across unplugging and lanternd restarts, until you connect it
again (tray, notification or `lantern connect`).
Logs: `journalctl --user -u lanternd`. Set `LANTERN_LOG=debug` for more detail.

Exit statuses: 0 ok, 1 runtime failure, 2 usage error, 3 helper protocol mismatch (`daemon`
only; systemd does not restart it).

## Tray and settings

lanternd puts a phone icon in the KDE system tray (when there is a tray; without one it runs as
before). Its tooltip says what Lantern is doing ("Connected to Xiaomi 11T Pro", "Connected to
Xiaomi 11T Pro and edge 50 pro", "Connected to 3 phones", "Reconnecting to …", "2 phones plugged
in, none connected"; a connected phone that isn't ready yet shows first). The menu is the phone
switchboard:

- **One checkmark row per plugged-in phone**, named after it. Checked = connected; several can
  be checked at once. Check a phone to connect it (the others stay connected); uncheck it to
  disconnect it, the same as `lantern disconnect <serial>`. Under a phone's row a
  note shows "Connecting…", "Reconnecting…", "Locked", "Removing Lantern…" or the companion's
  state, and **Unlock {phone}…** while it is locked (see below). "No phone plugged in" when there
  is none.
- **Remember {phone}'s PIN**, a checkmark row in each phone's slot, listed only while that phone
  is plugged in (off by default): Lantern keeps that phone's PIN in KDE Wallet and unlocks the
  phone by itself (see [Locked phones](#locked-phones)). For a phone connected over wireless
  adb, or one with a serial many devices share, the row is a greyed-out "Remember {phone}'s PIN:
  not for a wireless connection" (or "… not for a generic serial").
- **Sync clipboard**, **Type with the Lantern keyboard (from the next connection)**,
  **Connect phones when plugged in** (autoconnect) and **Show phone notifications**: check items
  over the settings file below.
- **Play window apps' sound on this PC (new windows)**, **Use this PC's microphone in window
  apps (on: new windows; off: at once)** and **Remove echo from the microphone**: check items
  over the three audio keys below (see [Window audio](#window-audio)).
- **Start Lantern at login**: whether `lanternd.service` is enabled (`systemctl --user
  enable|disable`); not stored in the settings file.
- **Open settings folder**: `~/.config/lantern/` (the file is created with its defaults).
- **Remove Lantern from a phone… ▸** one entry per known phone (greyed out unless it is plugged
  in): asks first, then ends that phone's session and does what `lantern undo-setup` does for
  it. The phone then stays switched off until you connect it again. If the phone was unplugged
  (or is already being removed) while Lantern was asking, nothing happens and a notification
  says why.
- **Quit Lantern**: stops lanternd (systemd doesn't restart it). Start it again from the
  **Lantern** entry in the app menu, or `systemctl --user start lanternd`.

Settings live in `~/.config/lantern/settings.toml` (`$XDG_CONFIG_HOME` is honoured). A missing
file or key means the default (on, except `autoconnect`); edits by hand apply within 2 s, no restart needed:

```toml
clipboard_sync = true     # copy text between the PC and the phone; applies at once
lantern_keyboard = true   # type through the Lantern keyboard; applies at the next connection
autoconnect = false       # connect a phone as soon as it is plugged in (false: Lantern asks)
notifications = true      # show a connected phone's notifications; off closes them at once
app_sound = true          # window apps play on this PC; applies to windows opened afterwards
pc_microphone = true      # window apps record this PC's microphone; on: new windows, off: at once
echo_cancel = true        # remove echo from the PC microphone; applies at the next capture start
```

A hand edit is read by a poll every 2 s: two edits inside one poll are one change, so a
`pc_microphone = false` undone (set back to `true`) before the next poll has no effect at all. To
be sure the PC microphone is off, untick the tray row (it applies at once), or leave the file at
`false` for a few seconds, until `lantern status` shows the windows' `mic` `unavailable`.

With `lantern_keyboard = false` the session changes only stay-awake: the phone's keyboard settings
are left alone and PC text can't be typed into phone apps (keys and shortcuts still work).
Disconnect then Connect applies a change at once. A value of the wrong type falls back to that
key's default; a file that doesn't parse gives the defaults and the tray shows "Settings file has
an error; using defaults" and won't overwrite it. When the tray writes the file it keeps unknown
keys but rewrites the header comment and drops any other comments.

## Phones: connect, autoconnect

**Autoconnect is off by default**: plugging in a phone doesn't connect it (the phone's screen
stays on and nothing on it changes). Lantern shows a notification **"{phone} is plugged in"**
with a **Connect** button instead; clicking it, checking the phone in the tray, or `lantern connect`
connects it (opening one of its menu entries offers the same button). Turn on **Connect phones when plugged in**
(`autoconnect = true`) to have a plugged-in phone connect by itself, except a phone you switched
off, which stays off until you connect it. Other connected phones make no difference: each
phone that qualifies connects.

- A phone that was connected when lanternd stopped (logout, restart, `build.py install`)
  reconnects by itself when lanternd starts again, without asking. Unplugging it for real (more
  than 10 s), unchecking it, removing Lantern from it or **Quit** ends that.
- A brief USB drop (a loose cable, adb restarting) of up to 10 s is not an unplug: the connected
  phone reconnects at once, and no phone is asked about again.
- With `LANTERN_SERIAL` set, that phone always connects when plugged in and every other phone is
  ignored (no row, no notification).

## Locked phones

A phone with a PIN lock screen (a "secure keyguard") blocks the clipboard while it is locked:
Android hands the phone's clipboard to no one, so pastes on the phone come up empty, and some
apps won't open. Lantern notices this only when the lock gets in the way (a copy, a paste or an
open), and as soon as a phone's session is ready if that phone is locked then (so a PIN phone
asks for its PIN once per connection, unless you had Lantern remember it (below), and then stays
unlocked while connected: the session keeps it awake). It acts only when it is sure the phone is
locked (`dumpsys trust`, `deviceLocked=1`), and shows one notification per locked spell and
phone: **"Unlock your {phone}"**, with an **Enter PIN…** button. The tray's **Unlock {phone}…**
row does the same. Each phone has its own; one phone's lock never affects another's.

- Click it and type the phone's PIN (4–16 digits) into Lantern's password dialog. lanternd sends
  it to the phone once, and only to the phone that was shown when you clicked: the helper wakes
  the phone's own screen, swipes up, checks that the lock screen's PIN pad has focus, types the
  digits there and ENTER, and turns the screen back off. One attempt, no retry. Only one dialog
  is open at a time across phones: a click for another phone waits and its dialog opens after
  the first is answered (if that phone is still locked). A click for a phone whose last PIN is
  still waiting for its result waits too, until that attempt ends: its result comes, 60 s
  pass, the PIN turns out not to have been sent, the phone reconnects, or a late result drops
  it (also when a saved-PIN lookup ends without handing a PIN on). A PIN typed after its phone
  unlocked by itself goes nowhere, and a PIN is only ever sent into the connection it was
  asked for: if the phone reconnected meanwhile, it is wiped unsent.
- The latest PC copy made while the phone was locked is held and lands on the phone right
  after the unlock. Apps whose window failed to open because of the lock in the last 2 minutes open again.
- A wrong PIN gives "That PIN didn't unlock {phone}" with **Try again**. If Lantern couldn't
  confirm the result, or couldn't reach the lock screen, the notification says "Couldn't
  unlock {phone}" with the reason instead, so a doubtful attempt is never counted as a wrong
  PIN (check the phone before trying again: too many wrong PINs lock it for a while).
- The PIN never goes into a log, a command line, an error message, a Lantern file or `lantern
  status`. Lantern stores it only where you ask it to (**Remember {phone}'s PIN**, below), and
  then only in KDE Wallet; otherwise each unlock asks again.
- Unlocking the phone by hand works too: the notification goes away once the phone reads
  unlocked (checked every 2 s). A phone with a swipe lock or none never sees any of this.

### Remember {phone}'s PIN

Tick **Remember {phone}'s PIN** in that phone's slot of the tray menu (off by default, per
phone). Nothing is stored yet: while the row is ticked, the PIN dialog says "Enter the PIN for
{phone}. Lantern will remember it.", and the next PIN you type there that unlocks the phone is
saved (only a PIN the phone accepted, never after "already unlocked", and not if the phone's
connection drops before its result; a later one that unlocks it replaces it). From then on,
whenever that phone is locked and the lock gets in the way (it connects locked, after a reboot,
a PC copy or an app opening while it is locked), lanternd types the saved PIN itself, once per
locked spell, and shows nothing when it works.

- **Who can unlock it:** with the row ticked, the phone's PIN no longer guards that phone
  against anyone or anything using your logged-in PC. A copy on the PC, opening one of the
  phone's apps, plugging the phone in (with it set to connect by itself), or a program or agent
  driving Lantern each makes lanternd unlock it. Lantern doesn't check whether the PC's screen
  is locked: while KDE Wallet stays open, a phone plugged into your locked PC is unlocked too. A
  phone you lock by hand doesn't stay locked while it is connected: the next thing on the PC
  that needs it unlocks it again, a copy on the PC included (clipboard sync). To keep it locked,
  Disconnect it, unplug it or untick the row. Two phones with saved PINs that lock at the same
  moment are both tried: the second PIN waits up to 2 s for its turn, and past that the second
  phone shows the usual notice instead.

- **Where it is kept:** in KDE Wallet (the desktop's Secret Service, `org.freedesktop.secrets`),
  one item per phone named **Lantern PIN for {phone}**, tied to the phone's USB serial. lanternd
  sends it only to the phone with that serial. Lantern's own files say only whether the row is
  ticked and whether an old PIN still has to be deleted, never the PIN. The PIN crosses your own
  session bus to lanternd unencrypted (that bus is local to your login), and any program
  running as you can ask KDE Wallet for it, as it can for your Wi-Fi passwords: the wallet
  guards it against other users and a copied disk, not against your own session.
- **Wallet closed or slow:** Lantern never opens (unlocks) the wallet, never runs a wallet
  prompt and never starts KDE Wallet's service (if it isn't running, the saved PIN isn't used
  and nothing is saved); it checks whether the default wallet is locked before every lookup and
  searches only that wallet. If KDE Wallet shows its own dialog anyway, Lantern doesn't answer
  it: the call times out and the usual notice follows. If the wallet is locked, missing or slow
  (each wallet call is cut off after 5 s and each wallet operation after 10 s; a lookup can also
  wait for that phone's previous save or delete, so the notice can take 20 s or more), you get
  the usual "Unlock your {phone}" notice and type the PIN as before (a PIN typed while the
  wallet is locked is not saved).
- **If it doesn't work:** a saved PIN the phone rejects (you changed it on the phone) costs one
  failed attempt on the phone; Lantern forgets it at once (with KDE Wallet closed then, the item
  stays until the phone next connects or a lock stretch starts with the wallet open, and it is
  never used meanwhile) and says "The saved PIN didn't unlock {phone}" / "Lantern forgot it."
  with **Enter PIN…**. The PIN you type then is saved again. If Lantern can't tell whether the
  PIN was typed (the result can't be read, doesn't come within 60 s, or the phone's connection
  drops first), it forgets the PIN as well, never tries it again, and shows "Couldn't unlock
  {phone}" (check the phone before you type). A connection that drops in the moment Lantern
  looks the PIN up can make it forget a correct PIN that was never typed; you then type it once
  more. If nothing was typed (the lock screen wasn't reached), the PIN is kept and you get the
  usual notice for this time.
- **lanternd stopped while unlocking:** if lanternd stops, crashes or is killed while it is
  unlocking that phone with the saved PIN, it forgets the PIN (it can't know whether the PIN
  was typed), and you type it once more next time.
- **Forgetting it:** untick the row, use **Remove Lantern from a phone…** / `lantern undo-setup`
  (both also untick it, and try the delete even when the phone's Lantern record can't be read),
  or delete **Lantern PIN for {phone}** in KDE Wallet Manager (the row stays ticked, and the
  next PIN you type is saved again). The row is in the tray only while that phone is plugged in:
  to forget the PIN while the phone is away, delete the item in KDE Wallet Manager and untick
  the row the next time you plug the phone in, before you type a PIN into Lantern's dialog. An
  untick while Lantern is unlocking that phone deletes the PIN once that attempt has ended
  (about a minute at most, at once if the phone reconnects meanwhile); a delete that fails (KDE
  Wallet closed) is owed: it is retried when the phone connects or a lock stretch starts (a lock
  that gets in the way), and the item goes at the first of those with the wallet open.
- Only for phones on USB: a phone connected over wireless adb, or one with a generic serial,
  can't use it.

## Phone notifications

While a phone is connected, a notification posted on it shows on the PC as an ordinary KDE
notification: its title as the summary, its text as the body, under the app's name and icon
(from the app's Lantern menu entry on that phone, so Plasma groups it by app and its
per-application notification settings apply; an app without an entry shows under the phone's
name). An update of the same notification replaces the shown one.

- **Which ones:** every app's, work-profile apps' included, except silent ones (low importance
  or held back by the phone's Do Not Disturb), ongoing ones (calls, music, navigation), progress
  bars, group summaries and the system's own. Only notifications posted or updated while the
  phone is connected are shown, not what was already in the phone's shade when it connected.
- **Not while you are in that app:** while the app's Lantern window on that phone has the
  keyboard focus, its notifications are not shown on the PC.
- **Click** (the notification or its **Open** button): Lantern brings that app's window on that
  phone to the front, opening it if needed, and fires the notification's own action there (the
  chat it points to, not just the app's home screen; only on that window's display, never on the
  phone's own screen); the notification then goes away on the
  phone. A click only ever acts on the phone the notification came from. On a PIN-locked phone,
  an app whose window has to be opened asks for the PIN first (see above), and the
  notification's own action is then not fired.
- **Closing:** removed on the phone, it closes on the PC. Dismissing it on the PC leaves it on
  the phone. When a phone's session ends (Disconnect, unplug, lanternd stopping) its
  notifications on the PC close. They also close while the session goes on when the phone can
  no longer act on them (its companion link or its notification listener lost); what arrives
  after it recovers shows as usual.
- **Bursts:** at most 5 popups in a row per app, then one every 2 s; the rest are dropped (a
  busy group chat or a reconnect can't flood the desktop).
- **Switching it off:** uncheck **Show phone notifications** in the tray (`notifications =
  false`). What is shown closes at once and nothing more shows; at the next connection the phone
  stops sending them and Lantern takes its notification access back (a switch while a
  connection is still starting counts for that connection).
- **Access:** the companion needs Android's notification access. Lantern grants it over adb
  (`cmd notification allow_listener`) when a phone connects with the setting on, and says so
  once: "Lantern set up your phone" mentions it for a new phone, and a phone set up before shows
  "Lantern now shows your {phone}'s notifications here". The setting decides at every
  connection: access you remove in the phone's own settings comes back the next time it
  connects (with that notice again), so the tray row is the off switch. Remove / `lantern
  undo-setup` take the access back. Other apps' notification access is never touched.
- `lantern status` shows per phone whether its notifications reach the PC (`notifications`,
  with the reason when they don't: switched off, companion unavailable, access not granted or
  not confirmed). While the tray row is off, every connected phone shows "notifications off in
  Lantern settings".
- **What Lantern reads** from each notification: its title, its text, the app's package, the
  profile user (0, or 10 for a work-profile app) and the post time. That is all that crosses the
  cable. Titles and texts live only in memory (the companion's and lanternd's) while the
  notification is shown: Lantern never writes a title or a text to disk and never logs one, on
  the PC or the phone. What the logs do keep: the lanternd journal (journald stores it on disk)
  has the phone's serial, the app's package name, the profile user, KDE's notification ids and
  counts; the phone's logcat has the package, the user and the title and text sizes. A
  notification Plasma shows also goes into Plasma's own notification history, which is
  Plasma's, not Lantern's. Android may give Lantern a redacted text for one-time codes; Lantern
  shows what it gets.

## AI agents (MCP)

`lantern mcp` is a local [MCP](https://modelcontextprotocol.io) server over stdio (protocol
2025-06-18, tools only). An AI agent on this PC that runs it can use your connected phones
through Lantern windows, the way you do with the mouse and keyboard. It talks to lanternd, so
lanternd must be running.

**Register it:**
- Claude Code: `claude mcp add lantern -- lantern mcp`
- Hermes Agent (`~/.hermes/config.yaml`, key `mcp_servers`):

  ```yaml
  mcp_servers:
    lantern:
      command: lantern
      args: [mcp]
  ```
- Any other MCP client: run `lantern mcp` as a stdio server (no arguments; it needs your
  session's `XDG_RUNTIME_DIR` to find lanternd, which most clients pass on; without it every
  call answers `not_connected`).

**What an agent can do** (tools): list your phones (`list_phones`), connect or disconnect one
(`connect_phone`, `disconnect_phone`), list a phone's apps (`list_apps`), open an app in its
normal Lantern window (`open_app`; an app already open is reused; a window opened for an agent
starts at your remembered size for that app but never changes it, even if you then click that
app and work in the agent's window: a resize you make there is not remembered) and close a window
(`close_window`), list the windows (`list_windows`), read a window's element tree (`read_tree`:
each element's class, text, description, resource id, bounds and flags, from Android's
accessibility API) and take its screenshot (`screenshot`, a PNG of what the window shows), and
tap, long-press, swipe, scroll, press keys and type text in that window (`tap`, `long_press`,
`swipe`, `scroll`, `press_key`, `type_text`). `type_text` adds the text to the end of the field
the agent tapped: Lantern sets the field's text on the phone directly (through the same
accessibility connection as the tree), not through the Lantern keyboard, so it works while you
type in another program on the PC. It never takes the PC's keyboard focus; the phone's own focus
may move to the agent's window for the moment of the type, and Lantern hands it back to your
Lantern window of that phone right after. Like the other actions it waits while you use that
phone (3 s after your last input in any of that phone's windows). Input of yours on that phone
while the text waits keeps any other agent action off that phone until the phone answers; the
phone sets nothing once a second has passed since it got the text, a set that does happen is
reported to the agent as done, and Lantern then hands the phone's focus back to your window; an
app that ignores this
answers `not_applied`, and with no text field focused the agent is told to tap one first. In a
password field the text replaces what is there. Coordinates are the window's pixels; an element
from the last tree read can be named instead of a point (elements the window doesn't show, such
as list rows scrolled out of view, are marked `offscreen` and must be scrolled into view first).
Apps that draw their own content (games, maps, some web views) have little or no tree: the agent
then works from the screenshot.

**The phone's lock, its clipboard and its notifications** (Plan 8b):
- `unlock_phone`: the agent asks for a phone to be unlocked and learns only whether it got
  unlocked: `already_unlocked`, `unlocked`, or `waiting` with a short fixed reason (such as `no
  saved PIN` or `saved PIN already tried`). Lantern does exactly what it does when a PC copy or
  an app hits the lock: with "Remember <phone>'s PIN" ticked, it types your saved PIN by itself,
  once per lock; otherwise (or after that one try) Lantern's unlock notice for that phone is on
  your screen unless you dismissed it (an agent's call never brings a dismissed notice back, and
  after a failed try the notice is the one saying why), and the tray's "Unlock <phone>…" row is
  always there: you type the PIN in Lantern's dialog or unlock the phone yourself. The call
  waits up to 80 s for that outcome (in a rare case, KDE Wallet slow to answer on top of the
  attempt, it answers `timeout` instead; calling again then answers `already_unlocked`,
  `unlocked`, or `waiting` with the lock's reason, usually `saved PIN already tried`). A `busy`
  reason means Lantern could not try the saved PIN at this lock
  (an earlier attempt was still running); calling again does not make it try. The agent never
  gets, types or sees the PIN.
- `read_clipboard` and `write_clipboard`: the agent reads the phone's clipboard (its text; an
  empty clipboard and a non-text clip such as a picture give the same answer, no text) and can
  replace it. Only the phone's: the PC clipboard is never read or changed by these, and your other phones
  never see the agent's text, also with clipboard sync off. On a locked phone neither reads nor
  writes: the call waits for the unlock outcome as `unlock_phone` does and answers `locked`
  (with that outcome); the agent calls again after the unlock.
- `list_notifications` and `open_notification`: the agent sees the titles and texts of the
  phone's notifications that arrived since the phone connected and are still on the phone,
  including those of the app you have focused (which Lantern doesn't pop up for you), and can
  open one in its app's Lantern window, which removes it from the phone as your own click does.
  The open takes no keyboard focus and sends nothing to an open window of that app; if the
  notification's app was already open, your Lantern window of that phone gets the phone's focus
  back right after. When the app's window has to be opened and the phone's lock blocks it, the
  agent gets `locked`, and Lantern reopens the app after the unlock, but not the notification:
  the agent calls `open_notification` again. When the app's window is already open, the agent
  gets `opened` at once, whether or not the phone's lock let the notification through (no lock
  check on that path).
- `write_clipboard` and `open_notification` are refused while you use that phone (the agent is
  told to retry), like the other actions; `unlock_phone`, `read_clipboard` and
  `list_notifications` are not. They are not counted as the phone's one action at a time.

**What it can't do, whatever the agent's settings:**
- Act anywhere but the window it names: input goes only to that window's display on that
  window's phone, never to the phone's own screen (display 0), never to another phone.
- Take your keyboard focus: a window an agent opens comes up behind the window you are using,
  without taking its focus (Lantern loads a small KWin script of its own while lanternd runs, and
  unloads it when lanternd stops; it changes no KWin setting and touches only agents' windows;
  if KWin refuses it, lanternd's log says so once and the window may take focus); if you are in
  one of your Lantern windows of that phone, Lantern also gives that window the phone's focus back
  right after the agent's window opens (with no Lantern window of that phone focused, the phone's
  own focus may stay on the agent's window until it closes), and when an
  agent acts in one window of a phone while you are typing in another window of that phone,
  Lantern gives your window the phone's focus back when the action ends, so your next typing
  lands there. If the action was stopped early (by your input), your next key, typed text or
  scroll in your window first moves the phone's focus back to it; the keyboard takes about
  300 ms to follow, so the first character or two right then may be lost.
- Act while you are using that phone: any input of yours in any window of a phone pauses agent
  actions on that phone for 3 s (the agent is told to retry); a gesture it was making is stopped
  at once and its touch lifted, and text it was waiting to type is not set if the phone got it more than a second ago (a set the
  phone makes before that is reported as done, and your window gets the phone's focus back after it). A mouse button or key you hold down counts as using the phone for
  as long as you hold it, even with the mouse still, and the 3 s run from when you let go.
  Reads (trees, screenshots, lists) keep working. (Only your mouse passing over a window without
  a button pressed is not input: it may spoil an agent's long press or swipe, never your own.)
- Press Home, power, volume, brightness, media, call, camera, assistant, app-switch or other keys
  that act on the whole phone rather than the window (refused; see `docs/protocol.md`). Back,
  Enter, Tab, arrows and the like work.
- Read your PIN: no tool reads the phone's own screen, the lock screen, Lantern's PIN dialog or
  KDE Wallet. A password field's text is never read. `unlock_phone` returns only the outcome. The
  agent never gets the PIN, and the tool makes no unlock attempt of its own; with "Remember
  <phone>'s PIN" ticked, the lock it finds gets Plan 7's one automatic attempt (Lantern, not the
  agent, reads KDE Wallet and types the saved PIN once per lock: see "Who can get your phone
  unlocked" below).
- Set Lantern up or remove it: setup, Remove and `lantern undo-setup` are not tools.

**What it costs you:**
- While an agent reads a tree, the phone's `accessibility_enabled` setting reads 1 and apps can
  see accessibility as switched on (Android does that while a UiAutomation connection is up, and
  puts it back after it closes; Lantern closes it about 2 s after the last read and never writes
  the setting itself). An agent that reads the tree all the time keeps it on all the time.
- Each time that connection closes, Android itself writes the phone's two screen-rotation
  settings (`accelerometer_rotation`, `user_rotation`) back to how they were when it opened.
  Normally that leaves them as you had them; but if you change auto-rotate on the phone while an
  agent keeps reading, your change is undone at the close, and with rotation locked while an app
  had turned the phone's own screen, the lock can end at that app's rotation. Lantern never
  writes these settings (that would fight Android); set the rotation again on the phone if so.
- Another project's UI test or `uiautomator` on the same phone crashes if it starts during those
  seconds; the other way round, while such a tool runs, the agent's `read_tree` is refused "UI
  automation is in use by another tool" (Lantern doesn't retry it by itself).
- `disconnect_phone` is your per-phone choice, as if you had unticked the phone in the tray: the
  phone stays switched off until you or an agent connects it again. `connect_phone` connects it
  and it reconnects by itself from then on, as after your own Connect.
- An agent can operate any app in a Lantern window, Settings included, so it can change a phone
  setting through the Settings app. That is your agent harness's call (what you allow the agent
  to do), not Lantern's.
- Screenshots and trees go to the agent and from there to wherever the agent sends them (for a
  cloud model, its provider). Lantern itself never logs or stores a tree's text, a screenshot or
  typed text: its logs keep window ids, sizes and counts.
- **Locked PC:** untested so far. lanternd doesn't know whether your PC is locked; an agent can
  open a window while it is, and that window probably comes up and answers screenshots, showing
  on your desktop when you unlock. The worst case is that `open_app` answers `timeout` after
  20 s. The acceptance run (R7) checks it.
- **Locked phone:** a PIN-locked phone answers `open_app` with `locked` and Lantern's usual
  "Unlock your …" notice (or its saved PIN, Plan 7) appears. After the unlock Lantern reopens the
  app, still as the agent's window (behind yours, not saving its size).
- **Who can get your phone unlocked:** with "Remember <phone>'s PIN" ticked, any agent you
  register (and anything else that can run `lantern mcp` as you) can make Lantern type the saved
  PIN once per lock, by `unlock_phone`, a clipboard call, or an `open_app` (or a notification
  open that has to open its app) on the locked phone, as a PC copy already can. **A locked PC
  does not stop this**: the saved PIN is tried while the PC is locked too (Plan 7's rule); only
  an unticked row, or KDE Wallet being closed or locked, stops it. Without the saved PIN, nothing
  unlocks without you.
- **Your phone's clipboard goes to the agent, passwords included:** a clip the phone marks
  sensitive (a password you copied there) is returned to the agent, marked `sensitive`, and the
  agent's harness decides what to do with it (Lantern still never sends such a clip to the PC).
  An agent's write never reaches your PC clipboard. On a phone whose clips carry no timestamp,
  that costs you this: if you then copy the very same text on the phone yourself, it is not sent
  to the PC until you copy something else.
  A `read_clipboard` on a locked phone waits (up to about 90 s) for the unlock outcome before it
  answers. An agent's `write_clipboard` replaces what you copied on the phone, and if you copied
  on the PC while the phone was locked, the agent's later write wins over that copy.
- **Notification texts go to the agent** (and from there to wherever the agent sends them),
  also those of the app you are using; an `open_notification` removes the notification from the
  phone. Lantern keeps the list in memory only, per connected phone (at most 256, oldest
  dropped), and empties it when the phone's session ends, when its notifications stop reaching
  the PC, or when you switch "Show phone notifications" off (then the agent gets `notifs_off`).
- None of these texts (clipboard text, notification titles and texts) is logged or stored by
  Lantern: lanternd and the phone keep sizes, counts, ids, package names and serials.
- **Limits** an agent meets: a tree read waits up to 10 s, a screenshot 5 s (a maximised window
  with a busy picture on a 4K screen can take longer: the agent then gets `timeout`, never a
  hang), an open 20 s (also an `open_notification`), `unlock_phone` and the clipboard calls up
  to about 90 s on a locked phone (8 s otherwise); at
  most 2000 elements per tree (longer trees say `truncated`), a screenshot at most 5 MiB (bigger
  ones are halved, up to twice); one action at a time per phone (a second one is `busy`); at most
  16 agents connected at once, each with at most 8 requests waiting.

## Window audio

While an app is open in a Lantern window, **everything that app plays comes out of the PC, and
the PC's microphone is that app's microphone**, over Lantern's own USB link (no Bluetooth, no
root, no phone setting). Each window is its own entry in KDE's volume applet, named "‹app› —
‹phone›", with its own slider and mute. The phone itself stays silent for that app; every other
app on the phone is left alone.

- **What plays where.** The window's app plays through the PC's default output (a headset you
  plug in mid-call is followed). The PC's default input feeds the app **only while the app is
  recording**: KDE's microphone indicator shows it like any PC program's. When the app is not
  recording, the PC microphone is closed. Each time an app starts recording, Lantern checks the
  default input and refuses one that is a monitor of an output (the status says so); a recording
  already running follows the default input and is not checked again until the app's next
  recording start.
- **Three settings** (tray rows, keys in `settings.toml`, all on by default):
  - **Play window apps' sound on this PC** (`app_sound`): applies to windows opened afterwards;
    an open window keeps what it has.
  - **Use this PC's microphone in window apps** (`pc_microphone`): on applies to windows opened
    afterwards; **off applies at once**: every PC microphone Lantern has open closes, and no
    window that was open then gets it again until you reopen it (its app records silence
    meanwhile). A hand edit undone within the 2 s poll has no effect (see above).
  - **Remove echo from the microphone** (`echo_cancel`): runs PipeWire's echo canceller between
    the PC microphone and the app while any window records, with everything the PC plays as its
    reference. It makes no output device, never becomes your default input and moves no other
    program; it is gone when the last microphone closes. A change applies the next time a
    microphone opens, not to one already open. When the canceller can't start, the plain
    default input is used and the window's status reads `echo: unavailable`. **Its default
    depends on a measurement still to be made at this PC** (`tools/audio_leak.py measure`, with
    earphones plugged in and out of the ears): PASS (it lowers this PC's headphone-to-microphone
    leak by at least 15 dB) keeps it on; FAIL or CANNOT_START sets the default off; NO_LEAK or no
    measurement leaves the question open (decided by Sahaj).
- **Limits you will meet:**
  - **Five windows per phone have PC audio** (the phone takes ten audio rules, two per app). A
    sixth window opens and works, but its sound plays on the phone and it uses the phone's
    microphone; `lantern status` says "the phone's limit of audio rules is reached".
  - **A system app's sound stays on the phone** (Settings and other apps that run as the
    system): a rule for them would take the system's own sounds too.
  - **The app's own speaker / earpiece / Bluetooth picker does nothing** while its window is
    open: its sound and microphone are Lantern's.
  - **The phone's volume keys do nothing** for a window app; KDE's slider for that window does.
  - **A window an AI agent opened stays on the phone's speaker and microphone** until you close
    it and open the app again yourself.
  - **Apps that share one Android uid share its audio rules** (rare: shared uids are deprecated):
    if an agent opens a second package that shares the uid of an app in your window, its sound
    plays through your window's PC player and, while your window's PC microphone is open, its
    recordings use the PC microphone too.
  - **A failed PC player or microphone is restarted at most once a minute** per window; in
    between, that window's sound or microphone is missing and the status says why.
  - An app that was already recording when its window opened switches to the PC microphone
    within about a second. Sound keeps playing while a window is minimised. Bluetooth
    headphones on the phone get nothing from window apps while their windows are open.
- **What `lantern status` shows:** each window's `audio`: `sound` and `mic` (`on`, `off`,
  `unavailable` or `pending`, with why), `recording` while its PC microphone is open, and `echo`
  then.
- **What is never logged:** no sound or microphone sample and no level that could tell when
  someone speaks, neither on the phone nor in lanternd's journal; only window ids, states,
  reasons and counts. The phone keeps no setting changed and nothing is journaled: the audio
  rules live in Lantern's helper process and Android removes them within a second when it ends
  (window closed, cable pulled, Lantern stopped or crashed); the app then uses the phone's own
  speaker and microphone again.

## What it does to your phone

While a phone is connected (see [Phones](#phones-connect-autoconnect): you connect it, or it
connects by itself with autoconnect or after a lanternd restart), lanternd keeps a session on it,
even if no window is open:

- **The phone's own screen stays on by default.** Turn on "Turn the phone's screen off" in the
  tray menu (`screen_off = true` in settings.toml; applies from the next connection) to switch
  the panel off while a session runs. The phone stays awake and the apps keep drawing to their
  Lantern displays either way; a panel Lantern turned off comes back on when the session ends.
- **Two settings are changed for the session and restored after it:**
  - "stay awake while charging" (`settings global stay_on_while_plugged_in`) is set to `7`;
  - the keyboard: the Lantern keyboard (`dev.lantern.companion/.LanternIme`) is added to
    `secure enabled_input_methods` and selected as `default_input_method`. It draws nothing, so
    the phone shows no on-screen keyboard in Lantern windows; PC text reaches apps through it.
    If selecting it fails, the session runs without it (no PC text input, `companion` reads
    `unavailable`), and the phone's own keyboard stays hidden on Lantern displays. With
    `lantern_keyboard = false` the keyboard is not touched at all.

  The original values are restored when the session ends, including when the helper is killed
  or the cable is pulled. A separate guard process on the phone does that restore. As a last line
  for the keyboard, the companion keeps your keyboard's id (also on disk, so it survives a
  reboot) and switches back to it by itself 5 s after it loses the helper, or, after a reboot or battery
  death mid-session, 5 s after the phone is unlocked with the Lantern keyboard still selected.
  If your keyboard is gone or won't take, it picks the first other enabled keyboard instead; only
  when there is no other enabled keyboard at all does the Lantern keyboard stay selected (pick
  one in the phone's settings, or plug in again and let the next session restore it). The
  companion can only switch the selected keyboard; the stay-awake value and the enabled-keyboards
  list wait for the next session after such a reboot. The
  original values are also journaled to `/data/local/tmp/lantern-session.json` before anything
  changes, and the file is deleted after a clean restore. If both helper and guard die without
  restoring (reboot, battery death, `kill -9` of both), the next session takes the originals from
  that file rather than the current values, as long as each setting still holds the value Lantern
  wrote, and restores them when it ends. A setting you changed yourself in the meantime is never
  overwritten. A new session
  also waits (up to 10 s) for the previous session's helper processes to exit, killing any still
  alive after that, so two sessions never overlap on the phone.
- **One virtual display per open window**, named `lantern-<id>-<package>`. Each is removed when its
  window closes, and closing a window quits its app's task (close = quit).
- **The helper jar stays in `/data/local/tmp`** as `lantern-helper-<sha256>.jar`, and the helper
  runs as the `shell` user (`app_process`) only during a session. Every session start deletes
  the jars of other Lantern builds (`lantern-helper-*.jar` other than the current one). lanternd
  also adds one `adb forward` for the session and removes it when the session ends.
- **The companion app `dev.lantern.companion` is installed** (and updated with `lantern`). It has
  no launcher icon and no network permission; it can see the launcher apps, and only the shell
  (the helper) can reach its link. It writes no settings; the keyboard fallback above is an
  input method switching itself back. It declares `POST_NOTIFICATIONS` only for the acceptance
  suite's test notifications; Lantern itself never grants it.
- **Notification access for the companion** (while `notifications` is on, the default): lanternd
  grants it over adb before a session starts (`cmd notification allow_listener
  dev.lantern.companion/.Notifs 0`), which adds the companion's entry to `secure
  enabled_notification_listeners`; every other entry stays as it was. It is not a per-session
  change: it stays while the setting is on, and is taken back (`disallow_listener`) at the next
  connection after you switch the setting off, and by Remove / `lantern undo-setup`. The
  companion forwards notifications only while a session that asked for them is up, and only
  over the helper's link; a click fires only the notification's own action. It reads each
  notification's title, text, package, profile user and post time, keeps them in memory only
  while the link is up, and writes no title or text to disk or to its log (logcat gets the
  package, the user and sizes; see [Phone notifications](#phone-notifications)).
- **Window audio rules** (while `app_sound` or `pc_microphone` is on, the default): for each
  open window of an app (not a system app, not an agent's window) the helper registers up to two
  Android audio rules for that app's uid, one per setting that is on: one hands Lantern
  everything the app plays, one makes Lantern its microphone. No setting is written and nothing is journaled; the rules live in the
  helper process, end with the window, and Android drops them within a second if the helper dies.
- **The clipboard is shared while a session runs** (unless `clipboard_sync = false`): a text
  copied on the PC becomes the phone's clipboard, and the other way round (never sensitive or
  password-manager clips).
- **A saved PIN** (only with **Remember {phone}'s PIN** ticked): lanternd types it into the lock
  screen exactly as it types a PIN you enter in its dialog, at most once per locked spell; a
  wrong one counts as one failed attempt toward the phone's lockout (then Lantern forgets it).
  Anyone or anything using your logged-in PC can then get that phone unlocked, also while the
  PC's screen is locked if KDE Wallet stays open. The PIN itself stays on the PC, in KDE Wallet,
  where any program running as you can read it.

The phone is restored whenever the session ends: when you stop lanternd
(`systemctl --user stop lanternd`), unplug the phone, the daemon dies, or you log out. Restored
means the panel is on, the stay-awake and keyboard settings have their old values, there are no
Lantern displays
or helper processes, and only the current jar file remains on the phone (plus
`lantern-session.json` while a session is live, or after one that nothing could restore). A
daemon that stops cleanly also removes its `adb forward`. One that is killed outright
(`SIGKILL`, a crash) cannot, so its forward stays in the PC's adb server until the next session
for that phone starts: every session start first removes that phone's leftover
`localabstract:lantern-*` forwards. To drop one by hand, `adb forward --list` shows it and
`adb forward --remove tcp:<port>` removes it.

## Undo / uninstall

```sh
systemctl --user stop lanternd        # pause: ends the session and restores the phone now
systemctl --user disable --now lanternd   # stop starting it at login

lantern undo-setup [--serial <serial>]   # with lanternd stopped: undo what Lantern did to the phone
                                         # (or "Remove Lantern from a phone…" in the tray, lanternd running)
python3 tools/build.py uninstall      # disable --now, undo-setup (best effort), remove the unit
                                      # and ~/.local/bin/lantern
```

lanternd installs the Lantern companion app (`dev.lantern.companion`: keyboard and app list) on the
phone, and keeps it at the build inside `lantern`. The first time it sets up a phone it shows a
notification "Lantern set up your phone" and records the phone in
`~/.local/state/lantern/devices/<serial>.json`. If the install fails, the session runs without the
companion and one notification per daemon run says so (details in `journalctl --user -u lanternd`).

`lantern undo-setup` refuses whenever lanternd answers on its socket, even when idle (it may be
about to retry a session); use the tray's "Remove Lantern from a phone…" then. It cannot see a lanternd on another runtime dir or another program using
adb on the phone; stop those first. It restores any
setting a dead session left changed, the keyboard included (only where the setting still holds
Lantern's value), deletes Lantern's files from `/data/local/tmp`, takes the companion's
notification access back (`disallow_listener`, other apps' entries untouched), uninstalls the
companion, removes that phone's KDE menu entries, icons and folder (other phones' entries stay),
forgets the phone's saved PIN (its line reads `saved PIN: none`, `saved PIN: forgotten` or
`saved PIN: FAILED: <why>`; a failed delete is retried the next time lanternd connects the
phone), and keeps
the phone's record switched off (so it doesn't reconnect by itself; setting it up again shows
"Lantern set up your phone" again). It prints one
line per step and exits 0 only if every step succeeded. Without `--serial` it uses `$LANTERN_SERIAL`
or the only connected phone.

`uninstall` is idempotent. It runs `lantern undo-setup` after stopping the daemon; if the phone is not
connected then, run it again later (`lantern undo-setup` is gone once `lantern` is removed, so
reinstall or remove the companion with `adb uninstall dev.lantern.companion`).

## Acceptance test (real phone + KDE desktop)

```sh
python3 tools/build.py install && python3 tools/device_test.py   # items 1–7, 9–13, 15–20, 22–23, 34–38, 40–41, 44–49, unattended
python3 tools/device_test.py --manual                            # adds 8, 14, 21, 24–27, 33, 42–43: cable pulls, PIN, clicks
python3 tools/device_test.py --pair --manual --only 28 29 30      # two phones at once (type the Motorola PIN if asked)
python3 tools/device_test.py --pair --manual                     # also 31 (cable pull), 32 (PIN)
python3 tools/device_test.py --only 12 13                        # some items, by number or name (run in item order)
python3 tools/device_test.py --only 39                           # explicit: Remove and set up the phone again
python3 tools/device_test.py --nested                            # windows in a headless nested KWin
python3 tools/device_test.py --signal=KILL                       # item 7 with SIGKILL
python3 tools/device_test.py --state                             # status + phone readbacks
python3 tools/device_test.py --restore-permissions               # after the run: undo the suite's POST_NOTIFICATIONS grants
```

Items: 1 session on plug, 2 open, 3 second open focuses, 4 resize, 5 close quits, 6 app exit
closes the window, 7 daemon kill restores the phone, 8 USB unplug, 9 companion linked, 10 menu
entries follow the phone, 11 title is the app's name, 12 Unicode text and composition reach the
app, 13 clipboard both ways, 14 USB unplug restores the keyboard, 15 another phone's entries
survive this phone's sync, 16 "Connect your …" for another phone's app, 17 clipboard sync off,
18 keyboard setting off, 19 `lantern disconnect`/`connect`, 20 the tray menu (needs the real,
unlocked desktop and its session bus), 21 the unlock prompt (manual: a PIN-locked phone, you
type its PIN into the real dialog; `LANTERN_SERIAL` must name that phone), 22 a phone without a
PIN never gets the unlock prompt, 23 one top-level menu category per phone, 24 autoconnect on
remembers a phone switched off (manual: you replug the phone twice), 25 autoconnect off asks
with "… is plugged in" and connects from the tray row (manual: you replug it once), 26 "Connect
your …" from a menu entry connects the phone and opens the app (manual: you click Connect; real
desktop only), 27 a PIN phone asks for its PIN right after connecting (manual), 28 two phones
live with a Settings window each, 29 the clipboard fans out across the PC and both phones, 30
one phone's helper death and Disconnect leave the other alone, 31 a cable pull on one phone
leaves the other alone (manual), 32 a lock on one phone leaves the other alone (manual, PIN),
33 a replug keeps the app offered by "Connect your …" (manual: you replug and click Connect),
34 a lanternd restart closes the notices it showed, 35 lanternd finds adb without it on `PATH`,
36 a Lantern keyboard left in the phone's originals is cleaned, 37 a keyboard changed
mid-session is logged, 38 notification access is granted and taken back when the setting is off,
39 Remove takes the access back and connecting sets the phone up again (only when named in
`--only`), 40 a test notification shows in KDE (replace, close, the focus rule, the setting off),
41 a click opens its app's window and fires there (through a test-only click), 42 a real click on
a popup and on one in the notification history (manual: you click), 43 the saved PIN on the
PIN-locked Motorola (manual: the suite ticks "Remember {phone}'s PIN", you type the PIN once,
then Lantern unlocks the phone by itself after a lock and after a lanternd restart; the cleanup
unticks the row and checks no item is left in KDE Wallet, which it reads only as item counts),
44–49 act as an AI agent through `lantern mcp`: 44 reads Settings' element tree (and checks
`accessibility_enabled` goes back and another tool can use UiAutomation afterwards), 45 taps an
entry, goes back and takes a screenshot, 46 types into the test screen, 47 your input pauses the
agent, 48 an agent-opened window takes no keyboard focus (real, unlocked desktop), 49 another
tool holding UiAutomation is reported as "in use" (the suite starts that holder itself and kills
only it, by the pid its own shell printed). Each of 44–49 also checks that
`accessibility_enabled` and both rotation settings read as before at its end; 44, 45 and 47–49
refuse to start while Settings already has a Lantern window on the phone (close it first); 44
and 49 print `SKIP … (cannot judge: …)` when one of your accessibility services is on, which is
not a pass. If a run is killed, the next run's cleanup deletes item 44's dump file and closes
only the exact agent windows it recorded (same lanternd run only). Items 51–54 are Plan 8b's agent tools. Items 55–60 are window audio, on a throwaway test app
(`dev.lantern.test.audio`, and `dev.lantern.test.audio.b` for 60) that `build.py testaudio` builds
and the items install and remove: 55 a window's sound reaches the PC, 56 the PC microphone only
while the app records, 57 the audio settings off, 58 an agent's window gets no audio, 59 a killed
helper leaves no audio rule, 60 the rule limit is reported (through the helper's test-only cap
file, so no six real apps are needed). They never play to your speakers or record your
microphone: the suite loads a test sink and a test source into PipeWire and restarts lanternd
pointed at them (the two test seams `LANTERN_DEBUG_AUDIO_SINK`/`_SOURCE`). Before the first tone
or capture each item reads both seams in lanternd's own environment and shows the route: the
app first plays at amplitude 1 of 32767 (inaudible; the helper never sends an all-zero block) until the window's player is linked only to the test sink (a
capture likewise only from the test source); a link anywhere else fails the item at once, a
route not shown within 5 s refuses it. A refusal is `SKIP <n> <name> (REFUSED: <why>)`, never a
pass. Each of 55–60 restarts lanternd at its start and at its end, which closes every Lantern
window (your own windows on that phone too, with their sound) and restarts the phone's Lantern
session. They refuse, before any change, a phone that is not attached, locked or unreadable,
in a call (its audio mode not normal), a missing test APK, a `pactl` that does not answer, and
`app_sound` or `pc_microphone` off in settings.toml. Their cleanup removes the cap file before
lanternd restarts, unloads the test modules only once lanternd is confirmed running without the
seams (or not running: no unit MainPID and no `lantern daemon` process), and uninstalls the test
apps. Item 57 records settings.toml's bytes and what it writes in the suite's state file; a later
run's preflight puts the original back only while the file still holds exactly what item 57
wrote (changed since: nothing written, one warning). Item 20 also checks that the Remember row is there. `--pair` runs 28–32 with
exactly two phones attached (`LANTERN_OTHER_SERIAL`, else the only other one) and puts both phones, both records
and the settings back afterwards. Manual items print every step up front, never read the
keyboard, and wait on what the suite can see (adb, `lantern status`, the lanternd journal,
logcat) for up to `LANTERN_MANUAL_WAIT` seconds (default 3600). The suite never drops the phone
with `adb reconnect` (it once left the Xiaomi in a USB mode without adb until a real replug).

The test restarts lanternd, and serves only `LANTERN_SERIAL`'s phone (default the Xiaomi
`20e9318`) for the run: it sets `LANTERN_SERIAL` in the systemd user environment if needed and
puts the previous value back at the end, so other phones may stay plugged in. Items 24–26 lift
it for their own steps and save/restore `settings.toml`. Item 1 stops it first and reads the phone's own
`stay_on_while_plugged_in`, `default_input_method` and `enabled_input_methods`, which later items
expect to see restored; set `LANTERN_STAY_ON_RESTORED=<value>` to give the first instead.
`--signal=KILL` checks that systemd restarts a SIGKILLed lanternd and that the new session
removes the dead daemon's forward. The test opens only `com.android.settings`,
`org.lineageos.jelly` and the companion's test screen (an EditText enabled only during items 10,
12, 13, 17, 21, 22, 29, 37 and 40–42), briefly, and drives windows through the KWin scripting D-Bus. Items 13, 17, 21 and 22
replace the PC clipboard and put its text back afterwards; items 17 and 18 save
`settings.toml` and restore it (or remove it if it was absent); items 15 and 16 plant and remove
a fake other phone's menu entry and device record. Items 40–42 never use a real app's
notifications: they post synthetic ones titled `Lantern test …` through the companion's test
hook, which posts only while its test screen is enabled (a cancel works without it), and
grant the companion `POST_NOTIFICATIONS` for that (the original is recorded in
`~/.local/state/lantern-device-test/state.json`; no item revokes it, because a revoke kills the
companion's process mid-session). `--restore-permissions` puts it back at the end of a run,
only on attached phones that `lantern status` lists as switched off in Lantern (`off`), or with
lanternd not running, which it judges from two facts that must both hold: lanternd's socket
under `/run/user/<uid>` does not answer, and no `lantern daemon` process of this user exists.
Any other state, the two facts disagreeing, or an unreadable status is refused with nothing
touched, and the state is checked again right before each revoke. A state file it can't read,
or a failing or missing `adb`, exits 1 with nothing touched. Item 41 restarts
lanternd with the test-only click seam `LANTERN_TEST_NOTIF_ANY_SENDER=1`, and items 24–26 and 33
with `LANTERN_UNPLUG_GRACE_MS=0`; neither outlives a run (a killed run's leftover is removed by
the next run's start). The suite's session-bus monitors keep only Lantern's own notices and the
run's test notifications; other apps' notification texts are never stored. Windows get no
frames while the Plasma session is locked, so the window items fail there; `--nested` runs them in a private headless KWin instead
(the clipboard still goes through the real session).

## Layout

- `android/helper/`: the phone helper (Java, no Gradle; vendored scrcpy 5.0.1 wrappers).
- `android/companion/`: the companion app (app list, Lantern keyboard; APK built without Gradle).
- `host/proto/`: wire protocol (`docs/protocol.md`).
- `host/lantern/`: daemon, window and `lantern mcp` (Rust).
- `tools/`: `build.py` (build, install), `device_test.py` (acceptance).

## Roadmap

Plan 1 (core) is done: per-app windows, video, mouse/scroll/keys, resize with relayout, close = quit,
the phone restoring itself, work profiles, install, and an on-device acceptance suite.

Plan 2 (feels like a desktop app) is done: KDE menu entries and icons that follow the phone's
apps, window titles with the app's name (and "(work)"), typing any text through the hidden
Lantern keyboard, text clipboard both ways, `lantern undo-setup`, and phone-safety hardening of
the settings journal.

Plan 3 (phones and tray) is done: menu entries for every phone you use, phone names in "Connect
your …" notices, the tray, `settings.toml` (clipboard sync, the Lantern keyboard), start at
login, and `lantern connect|disconnect`. Plan 4a (unlocking a PIN-locked phone from the PC) is
done.

Plan 4b (phone switchboard) is done: one menu folder per phone with entries that open on their
own phone, the tray's per-phone checkmarks and Remove submenu, autoconnect (default off) with
the "… is plugged in" and "Connect your …" notifications, per-phone "switched off" memory, and
`lantern connect|disconnect [serial]` / `lantern open --phone`.

Plan 4c (many phones) is implemented, with its on-device acceptance still to do: several phones
connected at once, each with its own session; the clipboard shared across the PC and every
phone; unlock per phone with one PIN dialog at a time; a PIN-locked phone asks for its PIN as
soon as it connects (unless its PIN is remembered, Plan 7); and the Plan 4b rough edges (a
replug keeps an offered app, notices close when lanternd stops).

Plan 5 (field fixes) is implemented, with its on-device acceptance still to do: lanternd finds
adb without the login `PATH`, a Lantern keyboard left in a phone's journaled originals is
cleaned, a keyboard changed mid-session is logged, and a probe for Ctrl shortcuts in Microsoft
Windows App (with Linux scan codes on injected keys).

Plan 6 (phone notifications) is implemented on top of Plan 5, with its on-device acceptance
still to do: a connected phone's notifications in KDE under the app's name and icon, a click
that opens that app's window and fires the notification there, the **Show phone notifications**
setting, and notification access granted and taken back over adb.

Plan 7 (saved phone PIN) is implemented on top of Plan 6, with its on-device acceptance still to
do: **Remember {phone}'s PIN** keeps a phone's PIN in KDE Wallet, and Lantern unlocks that
phone by itself once per locked spell, forgetting a PIN the phone rejects.

Plan 8a (AI agents, part A) was accepted on the phones and merged (27 Nov), except its locked-PC
check (an agent's window while the PC is locked), which is still to run: `lantern mcp`, a local
MCP server through which an agent lists phones, apps and windows, opens and closes apps, reads
a window's element tree, takes its screenshot and taps, swipes, scrolls, presses keys and types
in that window. Plan 8b (built, on-device acceptance still to do) adds an unlock tool that asks
Lantern's usual unlock path and reports the outcome, and the phone's clipboard and
notifications for agents; Plan 8c (agents while the PC is locked) only if that locked-PC check
shows it is needed.

**Plan 4: integration (later)**
- Drag and drop files from the PC to the phone, through Android share with a Downloads fallback.
- Phone audio on the PC for apps without a window (notification sounds, background music);
  window apps already play on the PC (see [Window audio](#window-audio)).
- Gamepads, following whichever Lantern window is active.
- Pausing a window's encoder while it is minimised.
- A latency harness, with a target of no more than 5 ms glass-to-glass behind scrcpy.
- A settings window.
- Ctrl shortcuts in Microsoft Windows App's remote sessions.

**Later / ideas**
- Wireless ADB over Tailscale: guided pairing with a phone on the tailnet, automatic discovery and
  reconnect without typing IP addresses, hostnames, ports or adb commands. Endpoint discovery and
  Android/OEM restrictions need a spike; see the [roadmap request](docs/superpowers/specs/2026-11-18-lantern-roadmap-draft.md#new-feature-request-wireless-adb-pairing-and-automatic-reconnect-over-tailscale).
- An optional per-app `--aspect W:H` for apps that letterbox badly. For example, Microsoft Windows
  App's remote-desktop cursor drifts when its session is letterboxed; until then, use its "Match
  current display" resolution.
- Encoding the full display, with nothing cropped to the 16-pixel alignment at the right and
  bottom edges.
- Wider phone, GPU and desktop support.

Not yet verified:
- typing through a real PC input method (ibus, fcitx5) and on a real (unlocked) Plasma desktop;
  so far the composition path ran through test hooks in a headless KWin;
- a real password manager's secret hint (tested with a stand-in client, not KeePassXC);
- phone notifications on a real phone and desktop (Plan 6's acceptance): a real click, a click
  from Plasma's notification history, a work-profile app's notification;
- the saved PIN on a real phone and wallet (Plan 7's acceptance), including the first unlock
  after a phone reboot;
- an agent's window while the PC is locked (Plan 8a's remaining check);
- Plan 8b's agent tools on real phones: the clipboard read and write and their paste, the
  notification list and open (and an open on an already open window of a locked phone), the
  unlock tool with and without the saved PIN, a large clip near Android's own size limit;
- app-initiated rotation on a real device;
- long runs with 5–6 windows;
- interactive play in games.

Design: [`docs/superpowers/specs/2026-11-07-lantern-design.md`](docs/superpowers/specs/2026-11-07-lantern-design.md).
Contributor and agent notes: [`docs/HANDOFF.md`](docs/HANDOFF.md).

## License

Apache-2.0 ([LICENSE](LICENSE)). The vendored scrcpy sources are © Genymobile and Romain Vimont,
Apache-2.0; see `android/helper/vendor/UPSTREAM`.
