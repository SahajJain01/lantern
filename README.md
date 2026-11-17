# Lantern

Run Android apps from a phone plugged into your PC as ordinary KDE Plasma (Wayland) windows.
Each app gets its own window, taskbar entry, Alt-Tab entry, launcher entry with the phone's icon,
and remembered size. Each app also runs on its own virtual display on the phone, so Lantern
doesn't mirror the phone's screen and the apps don't share one canvas. Close the window and the
app quits on the phone. You type into the apps with the PC keyboard (any language, through the
PC's input method), and text copied on either side can be pasted on the other.

> **Status: pre-release (v0.1.0-alpha).** Lantern is a personal project. It is built and tested on
> one setup: KDE Plasma 6 Wayland on Ubuntu 26.04 with an Intel GPU, plus a Xiaomi 11T Pro on
> Android 17 (LineageOS 24) and a Motorola edge 50 pro on Android 16, over USB. Other phones,
> Android versions, GPUs and desktops may not work. Audio, notifications and file drop are not
> here yet; see the [Roadmap](#roadmap).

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
labels and icons, per profile) and provides the invisible Lantern keyboard that types PC text
into apps. The helper hands the companion a private pipe pair through a shell-only content
provider, after checking the companion's package, uid and signing certificate. The wire
protocol is in [`docs/protocol.md`](docs/protocol.md).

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
Tests: `cd host && cargo test`.

## Use

```sh
lantern open com.android.settings     # one window per app; opening it again focuses that window
lantern open --user 10 com.android.settings   # the same app from Android user/profile 10 (e.g. work)
lantern open --phone 20e9318 com.android.settings   # on that phone (adb serial)
lantern status                        # daemon state as JSON
lantern disconnect [<serial>]         # switch the phone off in Lantern (phone restored); it stays off
lantern connect [<serial>]            # switch it on and connect it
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
and `connected_at`). `lantern connect` and `lantern disconnect` print the same report (the state
before the command) and exit 1 if lanternd isn't running or refuses. Without a serial they act on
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
- **Sync clipboard**, **Type with the Lantern keyboard (from the next connection)** and
  **Connect phones when plugged in** (autoconnect): check items over the settings file below.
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
```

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
asks for its PIN once per connection and then stays unlocked while connected: the session keeps
it awake). It acts only when it is sure the phone is locked (`dumpsys trust`, `deviceLocked=1`),
and shows one notification per locked spell and phone: **"Unlock your {phone}"**, with an
**Enter PIN…** button. The tray's **Unlock {phone}…** row does the same. Each phone has its own;
one phone's lock never affects another's.

- Click it and type the phone's PIN (4–16 digits) into Lantern's password dialog. lanternd sends
  it to the phone once, and only to the phone that was shown when you clicked: the helper wakes
  the phone's own screen, swipes up, checks that the lock screen's PIN pad has focus, types the
  digits there and ENTER, and turns the screen back off. One attempt, no retry. Only one dialog
  is open at a time across phones: a click for another phone waits and its dialog opens after
  the first is answered (if that phone is still locked). A PIN typed after its phone unlocked by
  itself goes nowhere.
- The latest PC copy made while the phone was locked is held and lands on the phone right
  after the unlock. Apps whose window failed to open because of the lock in the last 2 minutes open again.
- A wrong PIN gives "That PIN didn't unlock {phone}" with **Try again**. If Lantern couldn't
  confirm the result, or couldn't reach the lock screen, the notification says "Couldn't
  unlock {phone}" with the reason instead, so a doubtful attempt is never counted as a wrong
  PIN (check the phone before trying again: too many wrong PINs lock it for a while).
- The PIN never goes into a log, a command line or an error message, and Lantern never stores
  it: each unlock asks again.
- Unlocking the phone by hand works too: the notification goes away once the phone reads
  unlocked (checked every 2 s). A phone with a swipe lock or none never sees any of this.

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
  no launcher icon and requests no permissions (no network); it can see the launcher apps, and
  only the shell (the helper) can reach its link. It writes no settings; the keyboard fallback
  above is an input method switching itself back.
- **The clipboard is shared while a session runs** (unless `clipboard_sync = false`): a text
  copied on the PC becomes the phone's clipboard, and the other way round (never sensitive or
  password-manager clips).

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
Lantern's value), deletes Lantern's files from `/data/local/tmp`, uninstalls the companion,
removes that phone's KDE menu entries, icons and folder (other phones' entries stay), and keeps
the phone's record switched off (so it doesn't reconnect by itself; setting it up again shows
"Lantern set up your phone" again). It prints one
line per step and exits 0 only if every step succeeded. Without `--serial` it uses `$LANTERN_SERIAL`
or the only connected phone.

`uninstall` is idempotent. It runs `lantern undo-setup` after stopping the daemon; if the phone is not
connected then, run it again later (`lantern undo-setup` is gone once `lantern` is removed, so
reinstall or remove the companion with `adb uninstall dev.lantern.companion`).

## Acceptance test (real phone + KDE desktop)

```sh
python3 tools/build.py install && python3 tools/device_test.py   # items 1–7, 9–13, 15–20, 22–23, 34, unattended
python3 tools/device_test.py --manual                            # adds 8, 14, 21, 24–27, 33: cable pulls, PIN, Connect clicks
python3 tools/device_test.py --pair --manual --only 28 29 30      # two phones at once (type the Motorola PIN if asked)
python3 tools/device_test.py --pair --manual                     # also 31 (cable pull), 32 (PIN)
python3 tools/device_test.py --only 12 13                        # some items, by number or name
python3 tools/device_test.py --nested                            # windows in a headless nested KWin
python3 tools/device_test.py --signal=KILL                       # item 7 with SIGKILL
python3 tools/device_test.py --state                             # status + phone readbacks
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
34 a lanternd restart closes the notices it showed. `--pair` runs 28–32 with exactly two phones
attached (`LANTERN_OTHER_SERIAL`, else the only other one) and puts both phones, both records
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
12, 13, 17, 21 and 22), briefly, and drives windows through the KWin scripting D-Bus. Items 13, 17, 21 and 22
replace the PC clipboard and put its text back afterwards; items 17 and 18 save
`settings.toml` and restore it (or remove it if it was absent); items 15 and 16 plant and remove
a fake other phone's menu entry and device record. Windows get no frames while the Plasma session is
locked, so the window items fail there; `--nested` runs them in a private headless KWin instead
(the clipboard still goes through the real session).

## Layout

- `android/helper/`: the phone helper (Java, no Gradle; vendored scrcpy 5.0.1 wrappers).
- `android/companion/`: the companion app (app list, Lantern keyboard; APK built without Gradle).
- `host/proto/`: wire protocol (`docs/protocol.md`).
- `host/lantern/`: daemon and window (Rust).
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
soon as it connects; and the Plan 4b rough edges (a replug keeps an offered app, notices close
when lanternd stops).

**Plan 4: integration (later)**
- Phone notifications in KDE. Clicking one opens that app's window.
- Drag and drop files from the PC to the phone, through Android share with a Downloads fallback.
- Phone audio on the PC (one stream).
- Gamepads, following whichever Lantern window is active.
- Pausing a window's encoder while it is minimised.
- A latency harness, with a target of no more than 5 ms glass-to-glass behind scrcpy.
- A settings window.
- Ctrl shortcuts in Microsoft Windows App's remote sessions.

**Later / ideas**
- Wi-Fi or Tailscale transport (the transport is already replaceable).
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
- third-party notification clicks;
- app-initiated rotation on a real device;
- long runs with 5–6 windows;
- interactive play in games.

Design: [`docs/superpowers/specs/2026-11-07-lantern-design.md`](docs/superpowers/specs/2026-11-07-lantern-design.md).
Contributor and agent notes: [`docs/HANDOFF.md`](docs/HANDOFF.md).

## License

Apache-2.0 ([LICENSE](LICENSE)). The vendored scrcpy sources are © Genymobile and Romain Vimont,
Apache-2.0; see `android/helper/vendor/UPSTREAM`.
